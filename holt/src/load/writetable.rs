//! `bko-holt write-table LAYOUT DISK DEVICE SIZE` (not in the usage: run by
//! load's partition stage on systems without sfdisk): writes the source
//! disk's partition table onto DEVICE exactly, GUIDs, names and attributes
//! included, the way parttable.rs reads it back: a GPT (protective MBR,
//! primary and backup headers and entries) or an MBR with up to four
//! primary partitions.  With it go back:
//!   - the source's MBR boot code (`boot_code.code_b64`) and GRUB's
//!     core.img in an MBR disk's gap (`boot_code.gap_b64`);
//!   - the boot areas its partitions held (their `boot_code.image_b64`:
//!     FreeBSD's freebsd-boot, MidnightBSD's mnbsd-boot);
//!   - each ESP the dump kept as its bytes (`esp_image`).  Its whole span is
//!     zeroed first (`zero_spans`), as the image holds only the source's
//!     non-zero runs (of a FAT, only in its metadata and allocated clusters:
//!     free ones come back zeros).
//!
//! SIZE is DEVICE's size in bytes: a BSD's raw disk device doesn't seek to
//! its end.  Such a device also takes only whole sectors (EINVAL
//! otherwise), so every write here is padded to them.

use crate::bytes::{crc32, unbase64};
use crate::json::Value;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

/// A dump's number in any spelling dump writes (a number, decimal text,
/// 0x-hex text): `Value::get_u64_lenient`, load's one rule.
fn u(v: &Value, k: &str) -> Option<u64> {
    v.get_u64_lenient(k)
}

/// The N bytes that H, exactly 2 * N hex digits, spells.  The digits are
/// checked before the string is cut in pairs, so a multibyte character or a
/// '+' (which `from_str_radix` takes as a sign) is None rather than a panic
/// or a wrong byte.
fn hex_bytes<const N: usize>(h: &str) -> Option<[u8; N]> {
    if h.len() != 2 * N || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// "c12a7328-f81f-11d2-ba4b-00a0c93ec93b" to GPT's on-disk bytes (the first
/// three fields little-endian).  None for anything but 32 hex digits and
/// dashes.
pub fn guid_bytes(g: &str) -> Option<[u8; 16]> {
    let mut b: [u8; 16] = hex_bytes(&g.replace('-', ""))?;
    b[0..4].reverse();
    b[4..6].reverse();
    b[6..8].reverse();
    Some(b)
}

/// CHS for an MBR entry (255 heads, 63 sectors; 1023/254/63 past the end
/// of CHS), as fdisk and sfdisk write it.
fn chs(lba: u64) -> [u8; 3] {
    let (c, h, s) = if lba >= CHS_REACH {
        (1023, 254, 63)
    } else {
        (lba / (255 * 63), lba / 63 % 255, lba % 63 + 1)
    };
    // The cylinder's top two bits sit above the sector's six.
    [h as u8, (s as u8) | (((c >> 8) as u8) << 6), c as u8]
}

/// Fills E, an MBR's 16-byte entry.  What 32 bits can't hold is written as
/// their maximum.
fn mbr_entry(e: &mut [u8], boot: bool, ptype: u8, start: u64, sectors: u64) {
    let last = start.saturating_add(sectors.saturating_sub(1));
    let le32 = |n: u64| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
    e[0] = if boot { 0x80 } else { 0 };
    e[1..4].copy_from_slice(&chs(start));
    e[4] = ptype;
    e[5..8].copy_from_slice(&chs(last));
    e[8..12].copy_from_slice(&le32(start));
    e[12..16].copy_from_slice(&le32(sectors));
}

/// A dump's MBR partition type, hex with or without 0x, as its byte.
fn mbr_type(t: &str) -> Option<u8> {
    u8::from_str_radix(t.trim_start_matches("0x"), 16).ok()
}

/// Six hex digits (dump's `chs_start`, `chs_end`) as the 3 CHS bytes.
pub(crate) fn chs_bytes(v: &Value, k: &str) -> Option<[u8; 3]> {
    hex_bytes(v.get_str(k)?)
}

/// The first LBA CHS can't address (1024 cylinders of 255 heads and 63
/// sectors).
pub(crate) const CHS_REACH: u64 = 1024 * 255 * 63;

/// Whether an MBR entry's recorded CHS bytes for sector OLD still hold for
/// sector NEW: the same sector, or both past CHS's reach, where each tool
/// writes its own marker (fe ff ff, ff ff ff), which stays the source's.
/// Otherwise they are computed again, as fdisk does.
pub(crate) fn chs_still(old: u64, new: u64) -> bool {
    old == new || (old >= CHS_REACH && new >= CHS_REACH)
}

/// DISK's `sector_size`, refused unless it is one a disk can have: checked
/// before anything is divided by it.
fn checked_sector_size(disk: &Value) -> Result<u64, String> {
    let ss = sector_size(disk);
    if !(512..=65536).contains(&ss) || !ss.is_power_of_two() {
        return Err(format!(
            "sector size {ss} isn't a power of two in 512..=65536"
        ));
    }
    Ok(ss)
}

/// The byte partition P starts at (0 without a `start_lba`); None where that
/// overflows.
fn part_start(p: &Value, ss: u64) -> Option<u64> {
    u(p, "start_lba").unwrap_or(0).checked_mul(ss)
}

/// Partition P's length in bytes: its `size_bytes`, else its `sectors`.
fn part_len(p: &Value, ss: u64) -> Option<u64> {
    u(p, "size_bytes").or_else(|| u(p, "sectors")?.checked_mul(ss))
}

/// A GPT's protective MBR's four entries, bytes 446..510 of sector 0, as
/// the dump's `protective_mbr.entries` record them (a hybrid MBR's too:
/// audit cmds-4, fit-1).
pub(crate) struct PmbrArea {
    pub bytes: [u8; 64],
    /// The entries left out, as said to the user: a logical or extended
    /// one (whose EBRs this doesn't write), a number past 4, a slot taken
    /// twice.
    pub left_out: Vec<String>,
}

/// The area for a device of TOTAL sectors, from the ENTRIES of a source of
/// SRC_TOTAL.  Those with a number (1-4) go first, each in its own slot, so
/// that one without doesn't take a slot another names; then the rest take
/// the slots left free, in the dump's order.
pub(crate) fn pmbr_area(entries: &[Value], src_total: u64, total: u64) -> PmbrArea {
    // autorewritten
    let mut slots: [Option<&Value>; 4] = [None; 4];
    let mut left_out = Vec::new();
    let type_of = |e: &Value| s(e, "type").unwrap_or_else(|| "?".into());
    for e in entries {
        let Some(n) = u(e, "number") else { continue };
        let ty = type_of(e);
        if e.get_bool("logical") == Some(true) {
            left_out.push(format!("entry {n} (type {ty}, a logical partition)"));
            continue;
        }
        if e.get_bool("extended") == Some(true)
            || mbr_type(&ty).is_some_and(crate::parttable::is_extended)
        {
            left_out.push(format!("entry {n} (type {ty}, an extended partition)"));
            continue;
        }
        match (1..).zip(&mut slots).find(|(number, _)| *number == n) {
            Some((_, slot)) if slot.is_none() => *slot = Some(e),
            Some(_) => left_out.push(format!("a second entry {n} (type {ty})")),
            None => left_out.push(format!("entry {n} (type {ty}), past the MBR's four")),
        }
    }
    for e in entries.iter().filter(|e| u(e, "number").is_none()) {
        match slots.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => *slot = Some(e),
            None => left_out.push(format!("an entry of type {} with no room left", type_of(e))),
        }
    }
    let mut bytes = [0u8; 64];
    for (out, slot) in bytes.chunks_exact_mut(16).zip(slots) {
        if let Some(e) = slot {
            pmbr_entry(out, e, src_total, total);
        }
    }
    PmbrArea { bytes, left_out }
}

/// Entry E's 16 bytes: its type, active flag, start, length and CHS bytes
/// (`chs_start`, `chs_end`; where the dump has none, an older dump's or an
/// entry `--fit-largest` moved, computed as fdisk does).  On a device of
/// another size than the source's, an 0xEE entry that reached the source's
/// end reaches the device's (as sfdisk makes it, up to 2^32 - 1 sectors),
/// its CHS end along with it.
fn pmbr_entry(out: &mut [u8], e: &Value, src_total: u64, total: u64) {
    // autorewritten
    let ty = s(e, "type").and_then(|t| mbr_type(&t)).unwrap_or(0xee);
    let start = u(e, "start_lba").unwrap_or(1);
    let mut len = u(e, "sectors").unwrap_or(total.saturating_sub(1));
    let mut chs_end = chs_bytes(e, "chs_end");
    let reached_end = start.saturating_add(len) >= src_total.min(1 << 32);
    if ty == 0xee && total != src_total && reached_end {
        let last = |len: u64| start.saturating_add(len.saturating_sub(1));
        let old_last = last(len);
        len = total.saturating_sub(start).min(u64::from(u32::MAX));
        // Past CHS's reach on both disks: the source's own bytes for it.
        if !chs_still(old_last, last(len)) {
            chs_end = None;
        }
    }
    let boot = e.get_bool("bootable") == Some(true);
    mbr_entry(out, boot, ty, start, len);
    if let Some(c) = chs_bytes(e, "chs_start") {
        out[1..4].copy_from_slice(&c);
    }
    if let Some(c) = chs_end {
        out[5..8].copy_from_slice(&c);
    }
}

/// A GPT's last usable LBA on a target of TOTAL sectors bigger than the
/// source's SRC_TOTAL, the backup's entries taking ENTRY_SECTORS: the
/// source's tail (the sectors from its last usable LBA, SRC_LAST, to its
/// backup header, SRC_BACKUP) kept before the target's backup header at its
/// end, so the last usable LBA moves by exactly the growth.  A tail worked
/// out from the entry count would hand the source's reserve to the usable
/// range: FreeBSD's gpart ends that on a 4 KiB boundary (40 sectors of tail
/// on a 16 GiB disk, not 33), and illumos' EFI label has 9 entries (3
/// sectors) yet reserves 16 KiB for them (33 sectors of tail, not 4).  The
/// write-table plan, the sfdisk script and --fit-largest's growth all end
/// the usable range here.
///
/// What the dump can't vouch for falls back:
/// - no SRC_LAST: the least tail, the backup entries and header;
/// - a backup header not past SRC_LAST or not on the disk: the disk's last
///   sector.  One short of the disk's end (a disk grown without moving its
///   GPT) does count, so the space past it is the target's to use;
/// - a tail shorter than the least (a last usable LBA in the backup
///   entries): the least, so the result is never past where the backup
///   entries start.
pub(crate) fn gpt_last_kept(
    src_total: u64,
    src_last: Option<u64>,
    src_backup: Option<u64>,
    total: u64,
    entry_sectors: u64,
) -> u64 {
    // autorewritten
    let least = 1 + entry_sectors;
    let tail = src_last.map_or(least, |last| {
        src_backup
            .filter(|&backup| last < backup && backup < src_total)
            .unwrap_or(src_total.saturating_sub(1))
            .saturating_sub(last)
            .max(least)
    });
    total.saturating_sub(1).saturating_sub(tail)
}

/// The writes, as (byte offset, bytes), that put `disk`'s table (its JSON
/// in a dump) on a device of `size` bytes.  The GPT's backup goes at the
/// device's end, and its last usable LBA follows it there when the device
/// is bigger, as far before it as the source's was.
pub fn plan(disk: &Value, size: u64) -> Result<Vec<(u64, Vec<u8>)>, String> {
    writes(disk, size, true)
}

/// Whether write-table takes `disk` for a device of `size` bytes, the bytes
/// of its imaged ESPs apart: load's plan asks before the disks are wiped.
/// (A bug report's copy has other bytes there, and is planned as the dump.)
pub(crate) fn check(disk: &Value, size: u64) -> Result<(), String> {
    writes(disk, size, false)?;
    zero_spans(disk, size).map(|_| ())
}

/// `plan`'s writes, without the imaged ESPs' unless IMAGES.
fn writes(disk: &Value, size: u64, images: bool) -> Result<Vec<(u64, Vec<u8>)>, String> {
    // autorewritten
    let table = disk
        .get("partition_table")
        .filter(|t| !t.is_null())
        .ok_or("the disk has no partition table")?;
    let ss = checked_sector_size(disk)?;
    let total = size / ss;
    if total == 0 {
        return Err(format!(
            "the device ({size} bytes) holds no {ss}-byte sectors"
        ));
    }
    let job = Job {
        disk,
        table,
        parts: disk.arr_at(&["partitions"]),
        size,
        ss,
        total,
        src_total: u(disk, "size_bytes").unwrap_or(size) / ss,
    };
    let mut out = match table.get_str("type") {
        Some("gpt") => gpt_writes(&job)?,
        Some("dos" | "mbr") => vec![(0, dos_sector(&job)?)],
        other => {
            return Err(format!(
                "partition table type {other:?} isn't one write-table writes"
            ));
        }
    };
    out.extend(gap_write(&job)?);
    if images {
        for p in job.parts {
            if let Some(img) = p.get("esp_image") {
                out.extend(esp_writes(p, img, ss, size)?);
            }
        }
    }
    for p in job.parts {
        out.extend(boot_area_write(&job, p)?);
    }
    Ok(out)
}

/// A dump's disk and the device its table is planned for.
struct Job<'a> {
    disk: &'a Value,
    table: &'a Value,
    parts: &'a [Value],
    /// The device's bytes.
    size: u64,
    /// The bytes in a sector, `checked_sector_size`'s.
    ss: u64,
    /// The device's whole sectors, at least 1.
    total: u64,
    /// The source disk's.
    src_total: u64,
}

impl Job<'_> {
    fn smaller_than_source(&self) -> String {
        format!(
            "the device ({} sectors) is smaller than the source disk ({})",
            self.total, self.src_total
        )
    }

    /// Sector 0 with the source's boot code and the signature, its disk
    /// signature and entries still zeros.
    fn boot_sector(&self) -> Vec<u8> {
        let mut mbr = vec![0u8; self.ss as usize];
        let code = blob(self.disk, &["boot_code", "code_b64"]);
        let n = code.len().min(440);
        mbr[..n].copy_from_slice(&code[..n]);
        mbr[510..512].copy_from_slice(&[0x55, 0xaa]);
        mbr
    }
}

/// The bytes V keeps as base64 at PATH; empty where it has none, or text
/// that isn't base64.
fn blob(v: &Value, path: &[&str]) -> Vec<u8> {
    v.str_at(path).and_then(unbase64).unwrap_or_default()
}

/// B with zeros to the end of its last sector: a raw disk device takes only
/// whole ones.
fn pad(b: &mut Vec<u8>, ss: u64) {
    b.resize(b.len().next_multiple_of(ss as usize), 0);
}

/// A GPT's header fields on the device, checked.
struct Gpt {
    disk_guid: [u8; 16],
    /// 1..=4096.
    entry_count: u64,
    /// A power of two in 128..=4096.
    entry_size: u64,
    /// The sectors between the two copies of the entries, all a partition
    /// may use.
    min_first: u64,
    max_last: u64,
    /// The usable range the headers give, inside that.
    first_usable: u64,
    last_usable: u64,
}

impl Gpt {
    fn new(job: &Job<'_>) -> Result<Self, String> {
        // autorewritten
        let &Job {
            table,
            total,
            src_total,
            ..
        } = job;
        let disk_guid = table.get_str("disk_guid").ok_or("no disk GUID")?;
        let disk_guid = guid_bytes(disk_guid).ok_or("a bad disk GUID")?;
        let entry_count = u(table, "entry_count").unwrap_or(128);
        if !(1..=4096).contains(&entry_count) {
            return Err(format!(
                "GPT entry_count {entry_count} is out of range (1..=4096)"
            ));
        }
        let entry_size = u(table, "entry_size").unwrap_or(128);
        if !(128..=4096).contains(&entry_size) || !entry_size.is_power_of_two() {
            return Err(format!(
                "GPT entry_size {entry_size} isn't a power of two in 128..=4096"
            ));
        }
        let entry_sectors = (entry_count * entry_size).div_ceil(job.ss);
        if total < src_total {
            return Err(job.smaller_than_source());
        }
        // The protective MBR, two headers and two copies of the entries.
        let min_sectors = 3 + 2 * entry_sectors;
        if src_total < min_sectors {
            return Err(format!(
                "the device ({total} sectors) is too small for a GPT with {entry_count} entries (needs at least {min_sectors} sectors)"
            ));
        }
        let min_first = 2 + entry_sectors;
        // (The device has room for this: it is no smaller than the source.)
        let max_last = total - 2 - entry_sectors;
        let first_usable = u(table, "first_usable_lba").unwrap_or(min_first);
        let src_last = u(table, "last_usable_lba").unwrap_or(src_total - 2 - entry_sectors);
        let last_usable = if total == src_total {
            src_last
        } else {
            // A partition the source ran into its own tail (a table out of
            // spec) still ends inside the usable range.
            let parts_end = job.parts.iter().filter_map(end_lba).max().unwrap_or(0);
            let backup = u(table, "backup_lba");
            gpt_last_kept(src_total, Some(src_last), backup, total, entry_sectors)
                .max(parts_end)
                .min(max_last)
        };
        if last_usable > max_last {
            return Err(job.smaller_than_source());
        }
        if first_usable < min_first || first_usable > last_usable {
            return Err(format!(
                "GPT usable LBA range {first_usable}..={last_usable} is invalid"
            ));
        }
        Ok(Self {
            disk_guid,
            entry_count,
            entry_size,
            min_first,
            max_last,
            first_usable,
            last_usable,
        })
    }

    /// The table of entries, each partition in the slot of its number.
    fn entries(&self, parts: &[Value]) -> Result<Vec<u8>, String> {
        // autorewritten
        let size = self.entry_size as usize;
        let mut table = vec![0u8; self.entry_count as usize * size];
        for p in parts {
            let num = u(p, "number").ok_or("a partition without a number")?;
            if !(1..=self.entry_count).contains(&num) {
                return Err(format!(
                    "partition {num} is past the table's {} entries",
                    self.entry_count
                ));
            }
            let at = (num as usize - 1) * size;
            self.put_entry(&mut table[at..at + size], p, num)?;
        }
        Ok(table)
    }

    /// Writes partition P, number NUM, into its entry E.
    fn put_entry(&self, e: &mut [u8], p: &Value, num: u64) -> Result<(), String> {
        // autorewritten
        let guid = |k: &str| guid_bytes(p.get_str(k).unwrap_or_default());
        let type_guid = guid("type").ok_or_else(|| format!("partition {num}: a bad type GUID"))?;
        let part_guid = guid("uuid").ok_or_else(|| format!("partition {num}: a bad GUID"))?;
        let start = u(p, "start_lba").ok_or("no start_lba")?;
        let end = if let Some(end) = u(p, "end_lba") {
            end
        } else {
            let more = u(p, "sectors")
                .unwrap_or(1)
                .checked_sub(1)
                .ok_or_else(|| format!("partition {num}: zero sectors"))?;
            start
                .checked_add(more)
                .ok_or_else(|| format!("partition {num}: end LBA overflows"))?
        };
        if start < self.min_first || end < start || end > self.max_last {
            return Err(format!(
                "partition {num} ({start}..={end}) overlaps GPT metadata or exceeds device"
            ));
        }
        let attributes = u(p, "attributes").unwrap_or(0);
        e[0..16].copy_from_slice(&type_guid);
        e[16..32].copy_from_slice(&part_guid);
        e[32..40].copy_from_slice(&start.to_le_bytes());
        e[40..48].copy_from_slice(&end.to_le_bytes());
        e[48..56].copy_from_slice(&attributes.to_le_bytes());
        // The name: 36 UTF-16 units at most.
        let name = p.get_str("partlabel").unwrap_or_default().encode_utf16();
        for (to, unit) in e[56..128].chunks_exact_mut(2).zip(name) {
            to.copy_from_slice(&unit.to_le_bytes());
        }
        Ok(())
    }

    /// The header at sector LBA, a whole sector: the other header is at
    /// OTHER, and this one's entries, of CRC-32 ENTRIES_CRC, at ENTRIES_LBA.
    fn header(&self, ss: u64, lba: u64, other: u64, entries_lba: u64, entries_crc: u32) -> Vec<u8> {
        // autorewritten
        let mut h = vec![0u8; ss as usize];
        let mut put = |at: usize, field: &[u8]| h[at..at + field.len()].copy_from_slice(field);
        put(0, b"EFI PART");
        // Revision 1.0, and the header's length.
        put(8, &0x0001_0000u32.to_le_bytes());
        put(12, &92u32.to_le_bytes());
        put(24, &lba.to_le_bytes());
        put(32, &other.to_le_bytes());
        put(40, &self.first_usable.to_le_bytes());
        put(48, &self.last_usable.to_le_bytes());
        put(56, &self.disk_guid);
        put(72, &entries_lba.to_le_bytes());
        put(80, &(self.entry_count as u32).to_le_bytes());
        put(84, &(self.entry_size as u32).to_le_bytes());
        put(88, &entries_crc.to_le_bytes());
        // The header's own CRC-32, taken with its field zero.
        let crc = crc32(&h[..92]);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
        h
    }
}

/// Partition P's last sector, where the dump gives it or enough to tell.
fn end_lba(p: &Value) -> Option<u64> {
    u(p, "end_lba").or_else(|| {
        let more = u(p, "sectors")?.checked_sub(1)?;
        Some(u(p, "start_lba")?.saturating_add(more))
    })
}

/// A GPT's five writes: the protective MBR, then the primary's header and
/// entries, then the backup's entries and, in the device's last sector, its
/// header.
fn gpt_writes(job: &Job<'_>) -> Result<Vec<(u64, Vec<u8>)>, String> {
    // autorewritten
    let ss = job.ss;
    let gpt = Gpt::new(job)?;
    let mut entries = gpt.entries(job.parts)?;
    let crc = crc32(&entries);
    // illumos' EFI label has 9 entries, 1152 bytes: not whole sectors.
    pad(&mut entries, ss);
    let backup = job.total - 1;
    let backup_entries = gpt.max_last + 1;
    Ok(vec![
        (0, protective_mbr(job)),
        (ss, gpt.header(ss, 1, backup, 2, crc)),
        (2 * ss, entries.clone()),
        (backup_entries * ss, entries),
        (backup * ss, gpt.header(ss, backup, 1, backup_entries, crc)),
    ])
}

/// A GPT's sector 0: the source's entries (a hybrid MBR's too), each in its
/// slot, the 0xee one reaching the new end; one 0xee entry over the whole
/// device where the dump has none.
fn protective_mbr(job: &Job<'_>) -> Vec<u8> {
    // autorewritten
    let entries = job.table.arr_at(&["protective_mbr", "entries"]);
    // An entry's uuid is the disk signature, a dash and its number.
    let signature = entries
        .first()
        .and_then(|e| e.get_str("uuid")?.split('-').next())
        .and_then(|x| u32::from_str_radix(x, 16).ok())
        .unwrap_or(0);
    let mut mbr = job.boot_sector();
    mbr[440..444].copy_from_slice(&signature.to_le_bytes());
    if entries.is_empty() {
        mbr_entry(&mut mbr[446..462], false, 0xee, 1, job.total - 1);
    } else {
        mbr[446..510].copy_from_slice(&pmbr_area(entries, job.src_total, job.total).bytes);
    }
    mbr
}

/// An MBR disk's sector 0.  Every partition must be a primary one with a
/// number of its own, its start and length not zero and in 32 bits, on the
/// device, and apart from the others.
fn dos_sector(job: &Job<'_>) -> Result<Vec<u8>, String> {
    // autorewritten
    if job.total < job.src_total {
        return Err(job.smaller_than_source());
    }
    let signature = job
        .table
        .get_str("disk_signature")
        .and_then(|x| u32::from_str_radix(x.trim_start_matches("0x"), 16).ok())
        .unwrap_or(0);
    // The time FreeBSD's boot0 waits at its menu.
    let bytes_444 = job
        .disk
        .str_at(&["boot_code", "bytes_444"])
        .and_then(|x| u16::from_str_radix(x, 16).ok())
        .unwrap_or(0);
    let mut mbr = job.boot_sector();
    mbr[440..444].copy_from_slice(&signature.to_le_bytes());
    mbr[444..446].copy_from_slice(&bytes_444.to_be_bytes());

    // The partitions so far: number, first sector, first sector past it.
    let mut spans: Vec<(u64, u64, u64)> = Vec::new();
    for p in job.parts {
        let is = |k: &str| p.get_bool(k) == Some(true);
        if is("logical") || is("extended") {
            return Err("extended and logical partitions aren't written by write-table".into());
        }
        let num = u(p, "number").ok_or("a partition without a number")?;
        if !(1..=4).contains(&num) {
            return Err(format!("MBR partition {num} isn't a primary one"));
        }
        if spans.iter().any(|&(n, ..)| n == num) {
            return Err(format!("MBR partition {num} is listed twice"));
        }
        let ptype = p
            .get_str("type")
            .and_then(mbr_type)
            .ok_or_else(|| format!("partition {num}: a bad type"))?;
        let start = u(p, "start_lba").unwrap_or(0);
        let sectors = u(p, "sectors").unwrap_or(0);
        let end = start
            .checked_add(sectors)
            .ok_or_else(|| format!("partition {num}: end LBA overflows"))?;
        let fits = |n: u64| (1..=u64::from(u32::MAX)).contains(&n);
        if !fits(start) || !fits(sectors) || end > job.total {
            return Err(format!(
                "partition {num} ({start}+{sectors} sectors) overlaps MBR, overflows 32-bit LBA, or exceeds device"
            ));
        }
        if let Some((other, ..)) = spans.iter().find(|&&(_, s, e)| start < e && s < end) {
            return Err(format!("MBR partitions {other} and {num} overlap"));
        }
        spans.push((num, start, end));
        let at = 446 + 16 * (num as usize - 1);
        mbr_entry(&mut mbr[at..at + 16], is("bootable"), ptype, start, sectors);
    }
    Ok(mbr)
}

/// GRUB's core.img, back in an MBR disk's gap from sector 1 (offline.rs's
/// `gap_b64`).  It may end inside a sector, as the dump drops the gap's
/// last zero 512-byte blocks (`other::image_b64`); padded it still ends
/// before the first partition, which starts on a sector.
fn gap_write(job: &Job<'_>) -> Result<Option<(u64, Vec<u8>)>, String> {
    // autorewritten
    let mut gap = blob(job.disk, &["boot_code", "gap_b64"]);
    if gap.is_empty() {
        return Ok(None);
    }
    pad(&mut gap, job.ss);
    let end = job.ss + gap.len() as u64;
    if end > job.size {
        return Err("MBR boot gap exceeds device size".into());
    }
    let starts = job.parts.iter().filter_map(|p| u(p, "start_lba"));
    if let Some(first) = starts.filter(|&lba| lba > 0).min() {
        if end > first.saturating_mul(job.ss) {
            return Err(format!(
                "MBR boot gap ({} bytes) overlaps first partition at LBA {first}",
                gap.len()
            ));
        }
    }
    Ok(Some((job.ss, gap)))
}

/// The boot area partition P held, back where it was.
fn boot_area_write(job: &Job<'_>, p: &Value) -> Result<Option<(u64, Vec<u8>)>, String> {
    // autorewritten
    let mut img = blob(p, &["boot_code", "image_b64"]);
    if img.is_empty() {
        return Ok(None);
    }
    pad(&mut img, job.ss);
    let len = img.len() as u64;
    let num = u(p, "number").unwrap_or(0);
    let start = part_start(p, job.ss).ok_or("boot_code start_lba overflows")?;
    if len > part_len(p, job.ss).unwrap_or(0) {
        return Err(format!(
            "partition {num}'s boot code is bigger than the partition"
        ));
    }
    if start.checked_add(len).is_none_or(|end| end > job.size) {
        return Err(format!("partition {num}'s boot code exceeds device size"));
    }
    Ok(Some((start, img)))
}

/// The writes that put back partition P's `esp_image` (IMG) on a device of
/// SIZE bytes: the dump's chunks are the source's non-zero 512-byte runs
/// (`other::esp_image`), and they go on in whole SS-byte sectors: merged per
/// sector, two runs sharing one 4096-byte sector included, with zeros
/// between them, as the source had there.  Whole sectors with no chunk are
/// left to `zero_spans`.
///
/// A chunk that can't be written as the source's (no offset, no or bad
/// base64, bytes a bug report left out, an image that isn't a list) is
/// refused: the span is zeroed first, so skipping one would leave the ESP
/// empty or torn.  So is an image that isn't what the dump says it is
/// (`esp_checksum`).
fn esp_writes(p: &Value, img: &Value, ss: u64, size: u64) -> Result<Vec<(u64, Vec<u8>)>, String> {
    // autorewritten
    let n = u(p, "number").unwrap_or(0);
    let bad = |why: String| esp_error(p, &why);
    let chunks = img
        .as_array()
        .ok_or_else(|| esp_error(p, "isn't a list of chunks"))?;
    let want = esp_checksum(p).map_err(bad)?;
    let (start, plen) = esp_span(p, ss)?;
    let mut out: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut prev_end = 0u64;
    let (mut crc, mut stored) = (0u32, 0u64);
    for (off, b64) in esp_chunks(chunks).map_err(bad)? {
        let b = unbase64(b64).ok_or_else(|| bad(format!("the chunk at {off} isn't base64")))?;
        if b.is_empty() {
            continue;
        }
        crc = crate::other::esp_crc_update(crc, off, &b);
        stored += b.len() as u64;
        let end = off
            .checked_add(b.len() as u64)
            .ok_or("ESP image chunk overflows offset")?;
        if end > plen {
            return Err(format!("partition {n}'s esp_image exceeds partition size"));
        }
        if off < prev_end {
            return Err(bad(format!(
                "the chunk at {off} overlaps the one before it"
            )));
        }
        prev_end = end;
        let abs_end = start.checked_add(end).ok_or("ESP image offset overflows")?;
        if abs_end > size {
            return Err(format!("partition {n}'s esp_image exceeds device size"));
        }
        // No overflow: OFF is no more than END.
        let abs = start + off;
        // The chunk's sectors.  The partition is whole sectors from a sector,
        // so they stay inside it, and it is on the device or `zero_spans`
        // refuses it.
        let lo = abs / ss * ss;
        let hi = abs_end.div_ceil(ss) * ss;
        // The chunks are sorted and apart, so one that starts in or right
        // after the write before makes that one longer.
        let (at, mut buf) = out
            .pop_if(|(at, buf)| lo <= *at + buf.len() as u64)
            .unwrap_or((lo, Vec::new()));
        buf.resize((hi - at) as usize, 0);
        let i = (abs - at) as usize;
        buf[i..i + b.len()].copy_from_slice(&b);
        out.push((at, buf));
    }
    if let Some((want_crc, want_len)) = want {
        if crc != want_crc || want_len.is_some_and(|l| l != stored) {
            return Err(bad(format!(
                "its {stored} bytes' CRC-32 is {crc:#010x}, and the dump's is {want_crc:#010x} ({} bytes): the image is damaged (or a redacted copy), so the ESP can't be written back",
                want_len.map_or("?".to_string(), |l| l.to_string())
            )));
        }
    }
    Ok(out)
}

/// What is wrong with partition P's `esp_image`, said to the user.
fn esp_error(p: &Value, why: &str) -> String {
    format!(
        "partition {}'s esp_image: {why}",
        u(p, "number").unwrap_or(0)
    )
}

/// Partition P's (byte offset, length), whole SS-byte sectors.
fn esp_span(p: &Value, ss: u64) -> Result<(u64, u64), String> {
    let start = part_start(p, ss).ok_or("ESP start_lba overflows byte offset")?;
    let len = part_len(p, ss).ok_or_else(|| esp_error(p, "the partition has no size"))?;
    if len % ss != 0 {
        let why = format!("the partition ({len} bytes) isn't whole {ss}-byte sectors");
        return Err(esp_error(p, &why));
    }
    Ok((start, len))
}

/// What partition P's `esp_image_format` says of its image: the CRC-32
/// (`other::esp_crc_update`) and, where given, the number of stored bytes.
/// A dump since 2026-12-18 has it, with a version (another than
/// `other::ESP_IMAGE_VERSION` is refused) and a kind (`fat` for a FAT's
/// metadata and allocated clusters, `raw` for all of the partition; another
/// is refused).  None for an older dump's whole-partition image, which
/// loads unchecked.
fn esp_checksum(p: &Value) -> Result<Option<(u32, Option<u64>)>, String> {
    // autorewritten
    let Some(f) = p.get("esp_image_format") else {
        return Ok(None);
    };
    let version = u(f, "version").ok_or("its esp_image_format has no version")?;
    if version != crate::other::ESP_IMAGE_VERSION {
        return Err(format!(
            "its format is version {version}, and this bko-holt reads version {}",
            crate::other::ESP_IMAGE_VERSION
        ));
    }
    let kind = f.get_str("kind");
    if !matches!(kind, Some("fat" | "raw")) {
        return Err(format!("its format's kind ({kind:?}) isn't fat or raw"));
    }
    let crc = u(f, "crc32")
        .and_then(|c| u32::try_from(c).ok())
        .ok_or("its esp_image_format has no crc32")?;
    Ok(Some((crc, u(f, "stored_bytes"))))
}

/// Every chunk's offset and base64 text, in offset order, all checked
/// before any is decoded.
fn esp_chunks(chunks: &[Value]) -> Result<Vec<(u64, &str)>, String> {
    // autorewritten
    let mut list = Vec::with_capacity(chunks.len());
    for (i, c) in chunks.iter().enumerate() {
        if c.get("b64_omitted").is_some() {
            return Err(format!(
                "chunk {i}'s bytes were left out (a bug report's layout), so the ESP can't be written back"
            ));
        }
        let off = u(c, "offset").ok_or_else(|| format!("chunk {i} has no offset"))?;
        let b64 = c
            .get_str("b64")
            .ok_or_else(|| format!("chunk {i} has no b64"))?;
        list.push((off, b64));
    }
    list.sort_by_key(|&(off, _)| off);
    Ok(list)
}

/// The most bytes write-table zeroes for one imaged ESP: the dump images
/// none bigger (`other::esp_image`).
pub const ESP_ZERO_MAX: u64 = 4 << 30;

/// The spans, as (byte offset, length), write-table zeroes before its
/// writes: each partition the dump kept as its bytes (`esp_image`), whole.
/// The image holds only the source's non-zero 512-byte runs, so between
/// them the source had zeros; without this the target's old bytes would
/// stay there (stale FAT and directory sectors: lost clusters, fsck errors,
/// an ESP that isn't the source's).
pub fn zero_spans(disk: &Value, size: u64) -> Result<Vec<(u64, u64)>, String> {
    // autorewritten
    let ss = checked_sector_size(disk)?;
    let mut out = Vec::new();
    for p in disk.arr_at(&["partitions"]) {
        if p.get("esp_image").is_none() {
            continue;
        }
        let (start, len) = esp_span(p, ss)?;
        if len > ESP_ZERO_MAX {
            let why = format!(
                "the partition ({len} bytes) is bigger than an imaged ESP can be ({ESP_ZERO_MAX})"
            );
            return Err(esp_error(p, &why));
        }
        if start == 0 || start.checked_add(len).is_none_or(|end| end > size) {
            let why = format!(
                "the partition ({start}+{len} bytes) overlaps the table or exceeds device size"
            );
            return Err(esp_error(p, &why));
        }
        out.push((start, len));
    }
    Ok(out)
}

/// The zeros go on in writes of this many bytes, from one buffer.
const ZERO_STEP: usize = 1 << 20;

/// Where `write_to` writes: the device, or a test's recorder.
trait WriteAt {
    fn write_all_at(&mut self, b: &[u8], off: u64) -> std::io::Result<()>;
}

impl WriteAt for &std::fs::File {
    fn write_all_at(&mut self, b: &[u8], off: u64) -> std::io::Result<()> {
        std::os::unix::fs::FileExt::write_all_at(*self, b, off)
    }
}

/// The sector size write-table writes DISK's table in (`plan` checks it).
pub(crate) fn sector_size(disk: &Value) -> u64 {
    disk.get("partition_table")
        .and_then(|t| u(t, "sector_size"))
        .unwrap_or(512)
}

/// Writes onto F (DEV) ZEROS (`zero_spans`, in `ZERO_STEP` writes from one
/// buffer) and then WRITES (`plan`'s), so an imaged ESP ends as the
/// source's byte for byte.  Every write is whole SS-byte sectors, as a
/// BSD's raw disk device takes only those; one that isn't is refused
/// before anything is written.
fn write_to(
    f: &mut impl WriteAt,
    dev: &str,
    ss: u64,
    zeros: &[(u64, u64)],
    writes: &[(u64, Vec<u8>)],
) -> Result<(), String> {
    // autorewritten
    if ss == 0 || ZERO_STEP as u64 % ss != 0 {
        return Err(format!(
            "{dev}: sector size {ss} doesn't divide a zeroing write"
        ));
    }
    let spans = writes.iter().map(|(off, b)| (*off, b.len() as u64));
    if let Some((off, len)) = zeros
        .iter()
        .copied()
        .chain(spans)
        .find(|(off, len)| off % ss != 0 || len % ss != 0)
    {
        return Err(format!(
            "{dev}: a write of {len} bytes at {off} isn't whole {ss}-byte sectors"
        ));
    }
    // Most disks have no imaged ESP, and need no buffer.
    let buf = if zeros.is_empty() {
        Vec::new()
    } else {
        vec![0u8; ZERO_STEP]
    };
    for &(start, len) in zeros {
        for done in (0..len).step_by(ZERO_STEP) {
            let n = (len - done).min(ZERO_STEP as u64) as usize;
            let off = start + done;
            f.write_all_at(&buf[..n], off)
                .map_err(|e| format!("{dev}: zeroing {n} bytes at {off} (an imaged ESP): {e}"))?;
        }
    }
    for (off, b) in writes {
        f.write_all_at(b, *off)
            .map_err(|e| format!("{dev}: writing {} bytes at {off}: {e}", b.len()))?;
    }
    Ok(())
}

/// Whether E, from fsync on the device, says only that the device takes no
/// fsync: POSIX's EINVAL ("not a file on which this operation is
/// possible") or ENOSYS, which a raw disk device on some systems may give
/// (std's `InvalidInput` and Unsupported; ENOTSUP/EOPNOTSUPP is Unsupported
/// too).  Its writes are done (`write_all_at` returned), so that one is let
/// go; any other error (EIO) is the table not reaching the disk.
pub(crate) fn sync_unsupported(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported
    )
}

pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let [layout, disk, dev, size] = args else {
        eprintln!("usage: bko-holt write-table LAYOUT DISK DEVICE SIZE_BYTES");
        return 2;
    };
    match write_table(layout, disk, dev, size) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("bko-holt write-table: {e}");
            1
        }
    }
}

/// `main`'s work, its arguments as they were given.
fn write_table(layout: &str, disk: &str, dev: &str, size: &str) -> Result<(), String> {
    // autorewritten
    let text =
        crate::bytes::read_to_string_bounded(std::path::Path::new(layout), crate::LAYOUT_MAX)
            .map_err(|e| format!("{layout}: {e}"))?;
    let v = crate::json::parse(&text).map_err(|e| format!("{layout}: {e:?}"))?;
    let d = v
        .arr_at(&["storage", "disks"])
        .iter()
        .find(|d| d.get_str("name") == Some(disk))
        .ok_or_else(|| format!("the layout has no disk {disk}"))?;
    // auto: found by reading (Haiku's raw disks report no size).
    let size: u64 = if size == "auto" {
        crate::other::haiku::probe_size(std::path::Path::new(dev))
            .ok_or_else(|| format!("{dev}: can't tell its size"))?
    } else {
        size.parse()
            .map_err(|_| format!("SIZE_BYTES {size:?} isn't a number"))?
    };
    // Planned and checked whole before the device is opened.
    let writes = plan(d, size)?;
    let zeros = zero_spans(d, size)?;
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(dev)
        .map_err(|e| format!("{dev}: {e}"))?;
    write_to(&mut &f, dev, sector_size(d), &zeros, &writes)?;
    // File's flush does nothing: sync_all is what puts the table on the
    // disk, so its error is the write's (the cache took the writes, the disk
    // failed them), and the partition stage mustn't go on.
    match f.sync_all() {
        Err(e) if !sync_unsupported(&e) => Err(format!("{dev}: sync: {e}")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{ByteSource, MemSource, base64};
    use crate::json::{Obj, parse};
    use crate::other::ESP_IMAGE_VERSION;
    use crate::parttable::{Gpt as ReadGpt, GptBackup, Mbr, Table, read_table};
    use crate::testutil::TempDir;

    // ---- Layouts, and what is done with them ----

    const MIB: usize = 1 << 20;

    /// A FreeBSD disk of 32768 sectors.  Its GPT has room for partitions in
    /// 34..=32734, and 40..=32727 is its usable range.
    const GPT: &str = r#"{"name": "vtbd0", "size_bytes": 16777216, "partition_table": {"type": "gpt", "sector_size": 512, "disk_guid": "d837c5f1-d686-11f1-83e1-03e680c1a8f0", "first_usable_lba": 40, "last_usable_lba": 32727, "entry_count": 128, "entry_size": 128,
      "protective_mbr": {"entries": [{"number": 1, "start_lba": 1, "sectors": 32767, "type": "0xee", "bootable": true, "uuid": "00000000-01"}]}},
      "boot_code": {"kind": "freebsd-pmbr", "code_b64": "/DHAjsCO2I7Q"},
      "partitions": [
        {"number": 1, "start_lba": 40, "end_lba": 1063, "sectors": 1024, "size_bytes": 524288, "type": "83bd6b9d-7f41-11dc-be0b-001560b84f0f", "uuid": "d837c62b-d686-11f1-83e1-03e680c1a8f0", "partlabel": "gptboot0", "attributes": "0x0000000000000000", "boot_code": {"image_b64": "QlRY"}},
        {"number": 3, "start_lba": 2048, "end_lba": 32727, "sectors": 30680, "size_bytes": 15708160, "type": "516e7cba-6ecf-11d6-8ff8-00022d09712b", "uuid": "d8380a2b-d686-11f1-83e1-03e680c1a8f0", "partlabel": "zfs0", "attributes": "0x0000000000000004"}]}"#;
    const GPT_SIZE: u64 = 16_777_216;

    /// An MBR disk of 16392 sectors, its two partitions side by side and the
    /// second up to the disk's end.
    const MBR: &str = r#"{"name": "wd0", "size_bytes": 8392704, "partition_table": {"type": "dos", "sector_size": 512, "disk_signature": "1234abcd"},
      "partitions": [{"number": 1, "start_lba": 63, "sectors": 16321, "type": "0xa6", "bootable": true}, {"number": 4, "start_lba": 16384, "sectors": 8, "type": "0x83"}]}"#;
    const MBR_SIZE: u64 = 8_392_704;

    /// An 8 MiB disk with one partition, an imaged ESP of 4096 sectors.
    const ESP: &str = r#"{"size_bytes": 8388608, "partition_table": {"type": "dos", "sector_size": 512},
      "partitions": [{"number": 1, "start_lba": 2048, "sectors": 4096, "type": "0xef", "esp_image": [{"offset": 0, "b64": "QlRY"}]}]}"#;
    const ESP_SIZE: u64 = 8 << 20;

    /// The JSON text JS with EDITS: each a path ("partitions.0.type") and
    /// the JSON text to put there, "" to take the key out.
    fn edited(js: &str, edits: &[(&str, &str)]) -> Value {
        // autorewritten
        let mut d = parse(js).unwrap();
        for (path, text) in edits {
            let mut steps: Vec<&str> = path.split('.').collect();
            let key = steps.pop().unwrap();
            let Some(Value::Obj(at)) = d.at_mut(&steps) else {
                panic!("no {path}")
            };
            at.retain(|(k, _)| k != key);
            if !text.is_empty() {
                at.push((key.into(), parse(text).unwrap()));
            }
        }
        d
    }

    /// Runs WHAT on each line of CASES, "SIZE | EDITS | what it says": the
    /// layout JS on a device of SIZE bytes (`=` the source's, `=+N`, `=-N`),
    /// with `edited`'s EDITS, "PATH=JSON; PATH=JSON" (`p0`, `p1`: the
    /// partitions, `t`: the table).  So in
    /// `=+512 | p0.type="0x83"; t.sector_size= | ok` the device is 512 bytes
    /// bigger, the first partition's type 0x83 and the table without a sector
    /// size, and WHAT is to say "ok".
    fn says(js: &str, cases: &str, what: impl Fn(&Value, u64) -> String) {
        // autorewritten
        let own = parse(js).unwrap().get_u64("size_bytes").unwrap();
        for case in cases.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let fields: Vec<&str> = case.split('|').map(str::trim).collect();
            let [size, edits, want] = fields[..] else {
                panic!("{case}")
            };
            let size = match size.strip_prefix('=') {
                Some("") => own,
                Some(more) => own.strict_add_signed(more.parse().unwrap()),
                None => size.parse().unwrap(),
            };
            let edits: Vec<(String, &str)> = edits
                .split("; ")
                .filter(|e| !e.is_empty())
                .map(|e| {
                    let (path, text) = e.split_once('=').expect(case);
                    let (first, rest) = path.split_once('.').unwrap_or((path, ""));
                    let first = match first {
                        "p0" => "partitions.0",
                        "p1" => "partitions.1",
                        "t" => "partition_table",
                        _ => return (path.to_string(), text),
                    };
                    (format!("{first}.{rest}"), text)
                })
                .collect();
            let edits: Vec<(&str, &str)> = edits.iter().map(|(p, x)| (p.as_str(), *x)).collect();
            assert_eq!(what(&edited(js, &edits), size), want, "{case}");
        }
    }

    /// `says` of `plan` and `check` both: "ok", or refused with these words.
    fn plan_says(js: &str, cases: &str) {
        says(js, cases, |d, size| {
            let got = plan(d, size).err();
            assert_eq!(check(d, size).err(), got, "check");
            got.unwrap_or("ok".into())
        });
    }

    /// Where WRITES go, and how long each is.
    fn places(writes: &[(u64, Vec<u8>)]) -> Vec<(u64, usize)> {
        writes.iter().map(|(off, b)| (*off, b.len())).collect()
    }

    /// B with zeros up to LEN bytes.
    fn padded(b: &[u8], len: usize) -> Vec<u8> {
        let mut v = b.to_vec();
        v.resize(len, 0);
        v
    }

    /// A device of the second field's bytes, zeros but for these writes.
    struct Written(Vec<(u64, Vec<u8>)>, u64);

    impl ByteSource for Written {
        fn size(&self) -> u64 {
            self.1
        }
        fn read_at(&self, off: u64, len: usize) -> Vec<u8> {
            // autorewritten
            let end = (off + len as u64).min(self.1);
            let mut out = vec![0u8; end.saturating_sub(off) as usize];
            for (at, b) in &self.0 {
                for (i, x) in (*at..).zip(b) {
                    if (off..end).contains(&i) {
                        out[(i - off) as usize] = *x;
                    }
                }
            }
            out
        }
    }

    /// D's GPT and protective MBR, read back from a blank device of SIZE
    /// bytes in SS-byte sectors: both headers and their CRCs sound.
    fn gpt_back(d: &Value, size: u64, ss: u64) -> (Mbr, ReadGpt) {
        let dev = Written(plan(d, size).unwrap(), size);
        let Some(Table::Gpt { pmbr, gpt }) = read_table(&dev, ss) else {
            panic!("no GPT")
        };
        assert!(gpt.primary_ok);
        assert_eq!(gpt.backup, GptBackup::Ok);
        assert_eq!(gpt.backup_lba, size / ss - 1);
        (pmbr, gpt)
    }

    /// D's MBR, read back.
    fn mbr_back(d: &Value, size: u64, ss: u64) -> Mbr {
        let dev = Written(plan(d, size).unwrap(), size);
        let Some(Table::Mbr(m)) = read_table(&dev, ss) else {
            panic!("no MBR")
        };
        m
    }

    /// Number, type, start, sectors and active flag of M's partitions.
    fn mbr_parts(m: &Mbr) -> Vec<(u32, u8, u64, u64, u8)> {
        m.parts
            .iter()
            .map(|p| (p.number, p.ptype, p.start, p.sectors, p.boot_flag))
            .collect()
    }

    /// A device in memory that records each write's (offset, length), and
    /// fails the write after the first `room`.
    struct Recorder {
        img: Vec<u8>,
        log: Vec<(u64, usize)>,
        room: usize,
    }

    impl Recorder {
        fn new(img: Vec<u8>) -> Self {
            Self {
                img,
                log: vec![],
                room: usize::MAX,
            }
        }
    }

    impl WriteAt for Recorder {
        fn write_all_at(&mut self, b: &[u8], off: u64) -> std::io::Result<()> {
            if self.log.len() == self.room {
                return Err(std::io::Error::other("the disk is gone"));
            }
            self.log.push((off, b.len()));
            self.img[off as usize..off as usize + b.len()].copy_from_slice(b);
            Ok(())
        }
    }

    /// D restored onto a device that held JUNK, by write-table's own main.
    fn restored_onto(d: &Value, junk: &[u8]) -> Vec<u8> {
        // autorewritten
        let t = TempDir::new("writetable");
        let (layout, dev) = (t.path().join("layout.json"), t.path().join("dev"));
        std::fs::write(&dev, junk).unwrap();
        let text = format!(r#"{{"storage": {{"disks": [{}]}}}}"#, d.compact());
        std::fs::write(&layout, text).unwrap();
        let args = [
            layout.display().to_string(),
            d.get_str("name").unwrap().to_string(),
            dev.display().to_string(),
            junk.len().to_string(),
        ];
        assert_eq!(main(&args), 0);
        std::fs::read(&dev).unwrap()
    }

    fn old_bytes(size: usize) -> Vec<u8> {
        (0..size).map(|i| (i % 251) as u8 | 1).collect()
    }

    /// The layout of a 16 MiB disk wd0 with a TYPE table of SS-byte sectors,
    /// whose one partition, at 1 MiB, is an unmounted ESP holding ESP: its
    /// `esp_image` is what a dump keeps of that disk (`other::esp_image`).
    fn imaged_esp(ty: &str, ss: usize, esp: &[u8]) -> Value {
        // autorewritten
        let mut src = vec![0u8; 16 * MIB];
        src[MIB..MIB + esp.len()].copy_from_slice(esp);
        let found = crate::other::Found {
            name: "dk0".into(),
            number: 1,
            start: MIB as u64,
            size: esp.len() as u64,
            json: Obj::new().set("type", crate::parttable::ESP),
            contents: Vec::new(),
        };
        let mut part = Obj::new()
            .set("number", 1u64)
            .set("start_lba", MIB / ss)
            .set("sectors", esp.len() / ss)
            .set("size_bytes", esp.len())
            .set("uuid", "11111111-2222-4333-8444-555555555555");
        part.put(
            "type",
            if ty == "gpt" {
                crate::parttable::ESP
            } else {
                "0xef"
            },
        );
        crate::other::esp_image(&MemSource(src), &found, &[], &mut part);
        assert!(part.0.iter().any(|(k, _)| k == "esp_image"));
        let table = Obj::new()
            .set("type", ty)
            .set("sector_size", ss)
            .set("disk_guid", "0a1b2c3d-4e5f-4061-8293-a4b5c6d7e8f9");
        Obj::new()
            .set("name", "wd0")
            .set("size_bytes", 16 * MIB)
            .set("partition_table", table)
            .set("partitions", vec![part])
            .build()
    }

    // ---- Encoders ----

    #[test]
    fn a_guid_is_mixed_endian() {
        // autorewritten
        let want = [
            0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e,
            0xc9, 0x3b,
        ];
        for g in [
            "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
            "C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            "c12a7328f81f11d2ba4b00a0c93ec93b",
        ] {
            assert_eq!(guid_bytes(g), Some(want), "{g}");
        }
        for g in [
            "",
            "c12a7328-f81f-11d2-ba4b-00a0c93ec93",
            "c12a7328-f81f-11d2-ba4b-00a0c93ec93bb",
            "c12a7328-f81f-11d2-ba4b-00a0c93ec93b00",
        ] {
            assert_eq!(guid_bytes(g), None, "{g}");
        }
    }

    /// `RustAudit1` H7-10: a GUID of 32 bytes that aren't 32 hex digits (a
    /// multibyte character cut mid-way, a sign) is None, and `plan()` says
    /// which partition's GUID is bad instead of panicking.
    #[test]
    fn a_guid_with_multibyte_or_sign_characters_is_rejected() {
        // autorewritten
        let wide = format!("a{}a", "\u{e9}".repeat(15));
        assert_eq!(wide.len(), 32);
        assert_eq!(guid_bytes(&wide), None);
        assert_eq!(guid_bytes("+c12a7328f81f11d2ba4b00a0c93ec93"), None);
        assert_eq!(guid_bytes("c12a7328-f81f-11d2-ba4b-00a0c93ec93g"), None);
        let cases = r#"
            = | p0.type="WIDE"; p0.uuid="WIDE" | partition 1: a bad type GUID
            = | p0.uuid="WIDE" | partition 1: a bad GUID"#;
        plan_says(GPT, &cases.replace("WIDE", &wide));
    }

    #[test]
    fn chs_counts_sectors_heads_and_cylinders() {
        // autorewritten
        const CYLINDER: u64 = 255 * 63;
        for (lba, want) in [
            (0, [0, 1, 0]),
            (62, [0, 63, 0]),
            (63, [1, 1, 0]),
            (CYLINDER - 1, [254, 63, 0]),
            (CYLINDER, [0, 1, 1]),
            // The cylinder's bits 8 and 9 are the sector byte's 6 and 7.
            (256 * CYLINDER, [0, 0x41, 0]),
            (513 * CYLINDER + 64, [1, 0x82, 1]),
            (1023 * CYLINDER, [0, 0xc1, 0xff]),
            (CHS_REACH - 2, [254, 0xfe, 0xff]),
            (CHS_REACH, [254, 0xff, 0xff]),
            (CHS_REACH + 5000, [254, 0xff, 0xff]),
            (u64::MAX, [254, 0xff, 0xff]),
        ] {
            assert_eq!(chs(lba), want, "{lba}");
        }
    }

    #[test]
    fn an_mbr_entry_fills_its_16_bytes() {
        // autorewritten
        let entry = |boot, ty, start, sectors| {
            let mut e = [0xffu8; 16];
            mbr_entry(&mut e, boot, ty, start, sectors);
            e
        };
        assert_eq!(
            entry(true, 0xa5, 63, 0x0102_0304),
            [
                0x80, 1, 1, 0, 0xa5, 254, 0xff, 0xff, 63, 0, 0, 0, 4, 3, 2, 1
            ]
        );
        assert_eq!(
            entry(false, 0x83, 63, 63),
            [0, 1, 1, 0, 0x83, 1, 63, 0, 63, 0, 0, 0, 63, 0, 0, 0]
        );
        // No sectors: the last one is the first.
        assert_eq!(entry(false, 1, 63, 0)[5..8], [1, 1, 0]);
        // What 32 bits can't hold is their maximum, never a low half.
        let max = u64::from(u32::MAX);
        for (n, want) in [
            (max - 1, [0xfe, 0xff, 0xff, 0xff]),
            (max, [0xff; 4]),
            (max + 1, [0xff; 4]),
            (u64::MAX, [0xff; 4]),
        ] {
            assert_eq!(entry(false, 1, n, 1)[8..12], want, "start {n}");
            assert_eq!(entry(false, 1, 1, n)[12..16], want, "{n} sectors");
        }
        assert_eq!(entry(false, 1, u64::MAX, u64::MAX)[8..16], [0xff; 8]);
        // Nor does its last sector start again at 0.
        assert_eq!(entry(false, 1, u64::MAX, 2)[5..8], [254, 0xff, 0xff]);
    }

    #[test]
    fn dump_fields_are_read_in_each_spelling() {
        // autorewritten
        let v = parse(
            r#"{"n": 31, "dec": "31", "hex": "0x1f", "bad": "1f", "neg": -1, "null": null,
                "chs": "0fE1a2", "short": "0fe1a", "long": "0fe1a2b", "sign": "+fe1a2", "wide": "é1234", "num": 102030}"#,
        )
        .unwrap();
        for k in ["n", "dec", "hex"] {
            assert_eq!(u(&v, k), Some(31), "{k}");
        }
        for k in ["bad", "neg", "null", "none"] {
            assert_eq!(u(&v, k), None, "{k}");
        }
        assert_eq!(s(&v, "dec").as_deref(), Some("31"));
        assert_eq!((s(&v, "n"), s(&v, "none")), (None, None));
        assert_eq!(chs_bytes(&v, "chs"), Some([0x0f, 0xe1, 0xa2]));
        for k in ["short", "long", "sign", "wide", "num", "none"] {
            assert_eq!(chs_bytes(&v, k), None, "{k}");
        }
        for (t, want) in [
            ("0xee", Some(0xee)),
            ("a5", Some(0xa5)),
            ("0XEE", None),
            ("0x100", None),
            ("", None),
            ("linux", None),
        ] {
            assert_eq!(mbr_type(t), want, "{t}");
        }
    }

    #[test]
    fn recorded_chs_holds_for_the_same_sector_or_past_its_reach() {
        // autorewritten
        assert_eq!(CHS_REACH, 16_450_560);
        for (old, new, holds) in [
            (5, 5, true),
            (5, 6, false),
            (CHS_REACH, CHS_REACH + 9, true),
            (CHS_REACH + 9, CHS_REACH, true),
            (CHS_REACH - 1, CHS_REACH, false),
            (CHS_REACH, CHS_REACH - 1, false),
            (CHS_REACH - 1, CHS_REACH - 1, true),
        ] {
            assert_eq!(chs_still(old, new), holds, "{old} {new}");
        }
    }

    // ---- The protective MBR ----

    /// `pmbr_area` of the entries in this JSON text.
    fn area(entries: &str, src_total: u64, total: u64) -> PmbrArea {
        pmbr_area(
            parse(entries).unwrap().as_array().unwrap(),
            src_total,
            total,
        )
    }

    fn entry(boot: u8, first: [u8; 3], ty: u8, last: [u8; 3], start: u32, n: u32) -> Vec<u8> {
        let (start, n) = (start.to_le_bytes(), n.to_le_bytes());
        [&[boot], &first[..], &[ty], &last, &start, &n].concat()
    }

    /// A hybrid MBR's entries go back slot for slot (audit cmds-4, fit-1):
    /// type, active flag, start, length and the recorded CHS bytes, an
    /// empty slot left empty, CHS computed where the dump has none; on a
    /// bigger device only an 0xEE entry that reached the source's end
    /// follows the device's; an extended entry is left out.
    #[test]
    fn a_hybrid_mbr_goes_back_slot_for_slot() {
        // autorewritten
        let hybrid = r#"[{"number": 1, "start_lba": 2048, "sectors": 20480, "type": "0x0c", "bootable": true, "chs_start": "202100", "chs_end": "fe3f05"},
            {"number": 2, "start_lba": 1, "sectors": 2047, "type": "0xee", "bootable": false, "chs_start": "000200", "chs_end": "1f2000"},
            {"number": 4, "start_lba": 22528, "sectors": 100, "type": "0x83", "bootable": false}]"#;
        let a = area(hybrid, 32768, 32768);
        assert!(a.left_out.is_empty(), "{:?}", a.left_out);
        let want = [
            entry(0x80, [0x20, 0x21, 0], 0x0c, [0xfe, 0x3f, 5], 2048, 20480),
            entry(0, [0, 2, 0], 0xee, [0x1f, 0x20, 0], 1, 2047),
            vec![0; 16],
            entry(0, chs(22528), 0x83, chs(22627), 22528, 100),
        ];
        assert_eq!(a.bytes[..], want.concat());
        // A bigger device: the 0xEE entry didn't reach the end, so stays.
        assert_eq!(area(hybrid, 32768, 65536).bytes, a.bytes);
        // One that did reaches the new end, its CHS end with it.
        let whole = r#"[{"number": 1, "start_lba": 1, "sectors": 32767, "type": "0xee", "chs_start": "000200", "chs_end": "ffffff"},
            {"number": 3, "start_lba": 2048, "sectors": 8, "type": "0x05", "extended": true}]"#;
        let b = area(whole, 32768, 65536);
        assert_eq!(
            b.bytes[..16],
            entry(0, [0, 2, 0], 0xee, chs(65535), 1, 65535)
        );
        assert_eq!(b.bytes[16..], [0u8; 48]);
        assert_eq!(b.left_out, ["entry 3 (type 0x05, an extended partition)"]);
        // The same size: the source's own figures, all of them.
        let c = area(whole, 32768, 32768);
        assert_eq!(
            c.bytes[..16],
            entry(0, [0, 2, 0], 0xee, [0xff; 3], 1, 32767)
        );
        // Past CHS's reach on both disks, the recorded CHS end stays.
        let past = r#"[{"number": 1, "start_lba": 1, "sectors": 19999999, "type": "0xee", "chs_start": "000200", "chs_end": "feffff"}]"#;
        let d = area(past, 20_000_000, 40_000_000);
        assert_eq!(
            d.bytes[..16],
            entry(0, [0, 2, 0], 0xee, [0xfe, 0xff, 0xff], 1, 39_999_999)
        );
    }

    /// Only an 0xEE entry that reached the source's end is changed, on a
    /// smaller device too, and the end is the source's or 2^32's, whichever
    /// is first.
    #[test]
    fn a_protective_entry_follows_the_devices_end() {
        // autorewritten
        const MAX: u64 = u32::MAX as u64;
        const TIB4: u64 = 1 << 33; // sectors
        for (ty, start, sectors, src, total, want) in [
            ("0xee", 1, 999, 1000, 2000, 1999),
            ("0xee", 1, 1000, 1000, 2000, 1999),
            ("0xee", 1, 998, 1000, 2000, 998),
            ("0xee", 11, 989, 1000, 2000, 1989),
            ("0xee", 1, 999, 1000, 500, 499),
            ("0xee", 600, 400, 1000, 500, 0),
            ("0xee", 1, 5000, 1000, 1000, 5000),
            ("0xa5", 1, 999, 1000, 2000, 999),
            ("0xee", 1, 999, 1000, TIB4, MAX),
            ("0xee", 1, MAX, TIB4, 2000, 1999),
            ("0xee", 1, MAX - 1, TIB4, 2000, MAX - 1),
        ] {
            let e = format!(
                r#"[{{"number": 1, "type": "{ty}", "start_lba": {start}, "sectors": {sectors}, "chs_end": "010203"}}]"#
            );
            let b = area(&e, src, total).bytes;
            // The recorded CHS end holds while the last sector does.
            let end = if want == sectors {
                [1, 2, 3]
            } else {
                chs((start + want).max(start + 1) - 1)
            };
            let ty = mbr_type(ty).unwrap();
            assert_eq!(
                b[..16],
                entry(0, chs(start), ty, end, start as u32, want as u32),
                "{e} {src} {total}"
            );
        }
        // Its CHS end is computed again unless both ends are past CHS's reach.
        for (sectors, end) in [(CHS_REACH - 1, [254, 0xff, 0xff]), (CHS_REACH, [1, 2, 3])] {
            let e = format!(
                r#"[{{"type": "0xee", "start_lba": 1, "sectors": {sectors}, "chs_end": "010203"}}]"#
            );
            assert_eq!(area(&e, sectors + 1, TIB4).bytes[5..8], end, "{sectors}");
        }
        // Nothing wraps, so the recorded CHS end holds: (start, sectors,
        // source, device), and the sectors then.
        for (start, sectors, src, total, want) in
            [(u64::MAX, 2, 1000, 2000, 0), (1000, 0, 1000, 1001, 1)]
        {
            let e =
                format!(r#"[{{"start_lba": {start}, "sectors": {sectors}, "chs_end": "010203"}}]"#);
            let b = area(&e, src, total).bytes;
            assert_eq!((b[5..8].to_vec(), b[12]), (vec![1, 2, 3], want), "{e}");
        }
        assert_eq!(area("[{}]", 0, 0).bytes[12..16], [0; 4]);
    }

    /// Numbered entries first, each in its slot; the rest in the free ones.
    #[test]
    fn protective_entries_find_their_slots_or_are_left_out() {
        // autorewritten
        // (The entries by their types: the slots' types, the ones left out.)
        let case = |entries: &str| {
            let a = area(entries, 1000, 1000);
            ([4, 20, 36, 52].map(|at| a.bytes[at]), a.left_out)
        };
        assert_eq!(
            case(
                r#"[{"type": "0x01"}, {"type": "0x02"}, {"number": 1, "type": "0x03"}, {"number": "3", "type": "0x04"}, {"type": "0x07"}, {}]"#
            ),
            (
                [3, 1, 4, 2],
                vec![
                    "an entry of type 0x07 with no room left".to_string(),
                    "an entry of type ? with no room left".to_string()
                ]
            )
        );
        assert_eq!(
            case(
                r#"[{"type": "0x01"}, {"number": 0, "type": "0x02"}, {"number": 4, "type": "0x03"}, {"number": 5, "type": "0x04"}, {"number": 4, "type": "0x06"},
                    {"number": 2, "type": "0x07", "logical": true, "extended": true}, {"number": 2, "extended": true}, {"number": 9, "type": "0x0f"},
                    {"number": 2, "type": "0x08", "logical": false, "extended": false}]"#
            ),
            (
                [1, 8, 0, 3],
                [
                    "entry 0 (type 0x02), past the MBR's four",
                    "entry 5 (type 0x04), past the MBR's four",
                    "a second entry 4 (type 0x06)",
                    "entry 2 (type 0x07, a logical partition)",
                    "entry 2 (type ?, an extended partition)",
                    "entry 9 (type 0x0f, an extended partition)",
                ]
                .map(String::from)
                .to_vec()
            )
        );
        // A type that isn't one is 0xee.
        assert_eq!(
            case(r#"[{"number": 2, "type": "zz"}]"#),
            ([0, 0xee, 0, 0], vec![])
        );
        // An entry that says nothing is the whole disk's protective one.
        assert_eq!(
            area("[{}]", 1000, 1000).bytes[..16],
            entry(0, [0, 2, 0], 0xee, chs(999), 1, 999)
        );
    }

    /// write-table writes the hybrid MBR beside the GPT as the dump has it.
    #[test]
    fn write_table_keeps_a_hybrid_mbr() {
        // autorewritten
        let d = edited(
            GPT,
            &[(
                "partition_table.protective_mbr.entries",
                r#"[{"number": 1, "start_lba": 2048, "sectors": 30680, "type": "0xa5", "bootable": true, "uuid": "89abcdef-01", "chs_start": "012233", "chs_end": "445566"},
                    {"number": 3, "start_lba": 1, "sectors": 32767, "type": "0xee", "bootable": false, "uuid": "00000000-03"}]"#,
            )],
        );
        let (pmbr, gpt) = gpt_back(&d, GPT_SIZE, 512);
        assert_eq!(gpt.parts.len(), 2);
        assert_eq!(pmbr.disk_signature, 0x89ab_cdef);
        assert_eq!(
            mbr_parts(&pmbr),
            [(1, 0xa5, 2048, 30680, 0x80), (3, 0xee, 1, 32767, 0)]
        );
        assert_eq!(pmbr.parts[0].chs, [1, 0x22, 0x33, 0x44, 0x55, 0x66]);
        assert_eq!(pmbr.parts[1].chs[..], [chs(1), chs(32767)].concat());
        // On a bigger device the 0xEE one alone grows.
        let (pmbr, _) = gpt_back(&d, GPT_SIZE + 512, 512);
        assert_eq!(
            mbr_parts(&pmbr),
            [(1, 0xa5, 2048, 30680, 0x80), (3, 0xee, 1, 32768, 0)]
        );
    }

    // ---- GPT ----

    #[test]
    fn gpt_round_trip() {
        // autorewritten
        let d = parse(GPT).unwrap();
        for grow in [0, 1 << 20] {
            let size = GPT_SIZE + grow;
            let (pmbr, gpt) = gpt_back(&d, size, 512);
            assert_eq!(gpt.disk_guid, "d837c5f1-d686-11f1-83e1-03e680c1a8f0");
            // The source's 40-sector tail kept: on the bigger device the
            // last usable LBA moves by the growth.
            assert_eq!(
                (gpt.first_usable_lba, gpt.last_usable_lba),
                (40, 32727 + grow / 512)
            );
            let parts: Vec<_> = gpt
                .parts
                .iter()
                .map(|p| {
                    (
                        p.number,
                        p.first_lba,
                        p.last_lba,
                        p.name.as_str(),
                        p.attributes,
                    )
                })
                .collect();
            assert_eq!(
                parts,
                [(1, 40, 1063, "gptboot0", 0), (3, 2048, 32727, "zfs0", 4)]
            );
            let p = &gpt.parts[0];
            assert_eq!(p.type_guid, "83bd6b9d-7f41-11dc-be0b-001560b84f0f");
            assert_eq!(p.uuid, "d837c62b-d686-11f1-83e1-03e680c1a8f0");
            assert_eq!(mbr_parts(&pmbr), [(1, 0xee, 1, size / 512 - 1, 0x80)]);
            assert_eq!(pmbr.disk_signature, 0);
            assert_eq!(
                pmbr.boot_code[..10],
                [0xfc, 0x31, 0xc0, 0x8e, 0xc0, 0x8e, 0xd8, 0x8e, 0xd0, 0]
            );
            let w = plan(&d, size).unwrap();
            let end = size - 512;
            assert_eq!(
                places(&w),
                [
                    (0, 512),
                    (512, 512),
                    (1024, 16384),
                    (end - 16384, 16384),
                    (end, 512),
                    (40 * 512, 512)
                ]
            );
            assert_eq!(w[5].1[..4], *b"BTX\0");
        }
        plan_says(
            GPT,
            "8388608 | | the device (16384 sectors) is smaller than the source disk (32768)",
        );
    }

    /// Every byte of a GPT's five writes, spelled out from the UEFI
    /// specification's layout: entries of 256 bytes that end inside a
    /// sector (their CRC-32 is without the padding), a name cut at 36
    /// UTF-16 units, boot code cut at 440 bytes; on the source's size and on
    /// a bigger device.
    #[test]
    fn a_gpts_writes_byte_for_byte() {
        // autorewritten
        let guid = |n: u8| {
            let g = format!("{n:02x}112233-4455-6677-8899-aabbccddeeff");
            let raw = [
                0x33, 0x22, 0x11, n, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
                0xee, 0xff,
            ];
            (g, raw)
        };
        let ((disk, disk_raw), (ty, ty_raw), (part, part_raw)) = (guid(1), guid(2), guid(3));
        let name = format!("h\u{e9}\u{1f600}{}", "x".repeat(40));
        let code: Vec<u8> = (0..450u32).map(|i| (i % 250) as u8 + 1).collect();
        for (ss, entry_sectors) in [(512u64, 3u64), (4096, 1)] {
            let n = ss as usize;
            let d = parse(&format!(
                r#"{{"size_bytes": {}, "boot_code": {{"code_b64": "{}", "bytes_444": "ffff"}},
                  "partition_table": {{"type": "gpt", "sector_size": {ss}, "disk_guid": "{disk}", "first_usable_lba": 8, "last_usable_lba": 89, "backup_lba": 99, "entry_count": 5, "entry_size": 256,
                    "protective_mbr": {{"entries": [{{"number": 2, "start_lba": 1, "sectors": 99, "type": "0xee", "uuid": "12345678-02"}}]}}}},
                  "partitions": [{{"number": 5, "start_lba": 20, "sectors": 11, "type": "{ty}", "uuid": "{part}", "partlabel": "{name}", "attributes": "0x8000000000000005"}},
                                 {{"number": 2, "start_lba": 10, "end_lba": 10, "sectors": 7, "type": "{part}", "uuid": "{ty}"}},
                                 {{"number": 1, "start_lba": 12, "type": "{ty}", "uuid": "{ty}"}}]}}"#,
                100 * ss,
                base64(&code)
            ))
            .unwrap();
            let gpt_entry =
                |ty: [u8; 16], id: [u8; 16], first: u64, last: u64, attributes: u64, name: &str| {
                    let units: Vec<u8> = name
                        .encode_utf16()
                        .take(36)
                        .flat_map(u16::to_le_bytes)
                        .collect();
                    let e = [
                        &ty[..],
                        &id,
                        &first.to_le_bytes(),
                        &last.to_le_bytes(),
                        &attributes.to_le_bytes(),
                        &units,
                    ]
                    .concat();
                    padded(&e, 256)
                };
            let entries = [
                gpt_entry(ty_raw, ty_raw, 12, 12, 0, ""),
                gpt_entry(part_raw, ty_raw, 10, 10, 0, ""),
                vec![0; 512],
                gpt_entry(ty_raw, part_raw, 20, 30, 0x8000_0000_0000_0005, &name),
            ]
            .concat();
            for (total, last) in [(100u64, 89u64), (130, 119)] {
                let header = |my: u64, other: u64, entries_lba: u64| {
                    let with = |crc: u32| {
                        [
                            &b"EFI PART\0\0\x01\0\x5c\0\0\0"[..],
                            &crc.to_le_bytes(),
                            &[0; 4],
                            &my.to_le_bytes(),
                            &other.to_le_bytes(),
                            &8u64.to_le_bytes(),
                            &last.to_le_bytes(),
                            &disk_raw,
                            &entries_lba.to_le_bytes(),
                            &5u32.to_le_bytes(),
                            &256u32.to_le_bytes(),
                            &crc32(&entries).to_le_bytes(),
                        ]
                        .concat()
                    };
                    padded(&with(crc32(&with(0))), n)
                };
                let mbr = [
                    &code[..440],
                    &[0x78, 0x56, 0x34, 0x12, 0, 0],
                    &[0; 16],
                    &entry(0, chs(1), 0xee, chs(total - 1), 1, total as u32 - 1),
                    &[0; 32],
                    &[0x55, 0xaa],
                ]
                .concat();
                let table = padded(&entries, entry_sectors as usize * n);
                let backup = total - 1;
                let backup_entries = backup - entry_sectors;
                let want = [
                    (0, padded(&mbr, n)),
                    (ss, header(1, backup, 2)),
                    (2 * ss, table.clone()),
                    (backup_entries * ss, table),
                    (backup * ss, header(backup, 1, backup_entries)),
                ];
                // The device may end inside a sector.
                for size in [total * ss, total * ss + ss - 1] {
                    let got = plan(&d, size).unwrap();
                    assert_eq!(places(&got), places(&want), "{ss} {total}");
                    for (g, w) in got.iter().zip(&want) {
                        assert!(g == w, "{ss} {total}: the write at {}", w.0);
                    }
                }
            }
        }
    }

    /// What a dump leaves out: 128 entries of 128 bytes, the whole usable
    /// range, 512-byte sectors, a one-sector partition, the device's size
    /// for the source's, one 0xee entry over the device.
    #[test]
    fn gpt_defaults() {
        // autorewritten
        let d = edited(
            GPT,
            &[
                ("size_bytes", ""),
                ("partition_table.sector_size", ""),
                ("partition_table.entry_count", ""),
                ("partition_table.entry_size", ""),
                ("partition_table.first_usable_lba", ""),
                ("partition_table.last_usable_lba", ""),
                ("partition_table.protective_mbr", ""),
                ("partitions.0.end_lba", ""),
                ("partitions.0.sectors", ""),
                ("partitions.0.partlabel", ""),
                ("partitions.0.attributes", ""),
                (
                    "partitions.1.partlabel",
                    r#""0123456789abcdefghijklmnopqrstuvwxyzTOO LONG""#,
                ),
            ],
        );
        let (pmbr, gpt) = gpt_back(&d, GPT_SIZE, 512);
        assert_eq!(mbr_parts(&pmbr), [(1, 0xee, 1, 32767, 0)]);
        assert_eq!(pmbr.disk_signature, 0);
        assert_eq!((gpt.first_usable_lba, gpt.last_usable_lba), (34, 32734));
        let (a, b) = (&gpt.parts[0], &gpt.parts[1]);
        assert_eq!((a.first_lba, a.last_lba, a.name.as_str()), (40, 40, ""));
        assert_eq!(b.name, "0123456789abcdefghijklmnopqrstuvwxyz");
        // The entries' number and size, as the header has them.
        let w = plan(&d, GPT_SIZE).unwrap();
        assert_eq!(w[1].1[80..88], [128, 0, 0, 0, 128, 0, 0, 0]);
    }

    /// The order the checks run in decides what the user reads, so some
    /// cases have two faults, the first of them named.
    #[test]
    fn gpt_faults_and_their_order() {
        // autorewritten
        let cases = r#"
            = | | ok
            =+511 | | ok
            0 | partition_table=null | the disk has no partition table
            = | partition_table= | the disk has no partition table

            0 | t.sector_size=0 | sector size 0 isn't a power of two in 512..=65536
            = | t.sector_size=256 | sector size 256 isn't a power of two in 512..=65536
            = | t.sector_size=513 | sector size 513 isn't a power of two in 512..=65536
            = | t.sector_size=768 | sector size 768 isn't a power of two in 512..=65536
            = | t.sector_size=131072 | sector size 131072 isn't a power of two in 512..=65536
            = | t.sector_size=65536; BARE | ok
            511 | t.type= | the device (511 bytes) holds no 512-byte sectors
            = | t.type="apm"; t.disk_guid= | partition table type Some("apm") isn't one write-table writes
            = | t.type= | partition table type None isn't one write-table writes

            = | t.disk_guid=; t.entry_count=0 | no disk GUID
            = | t.disk_guid="x"; t.entry_count=0 | a bad disk GUID
            = | t.entry_count=0; t.entry_size=0 | GPT entry_count 0 is out of range (1..=4096)
            = | t.entry_count=4097 | GPT entry_count 4097 is out of range (1..=4096)
            = | t.entry_count=1; partitions=[] | ok
            = | t.entry_count=4096; BARE | ok
            512 | t.entry_size=64 | GPT entry_size 64 isn't a power of two in 128..=4096
            = | t.entry_size=192 | GPT entry_size 192 isn't a power of two in 128..=4096
            = | t.entry_size=8192 | GPT entry_size 8192 isn't a power of two in 128..=4096
            = | t.entry_size=4096; BARE | ok

            =-1 | | the device (32767 sectors) is smaller than the source disk (32768)
            512 | | the device (1 sectors) is smaller than the source disk (32768)
            = | t.entry_count=4096; t.entry_size=4096 | the device (32768 sectors) is too small for a GPT with 4096 entries (needs at least 65539 sectors)
            33792 | size_bytes=33792 | the device (66 sectors) is too small for a GPT with 128 entries (needs at least 67 sectors)
            = | size_bytes=33792 | the device (32768 sectors) is too small for a GPT with 128 entries (needs at least 67 sectors)
            34304 | size_bytes=; BARE | GPT usable LBA range 34..=33 is invalid
            34816 | size_bytes=; BARE | ok

            = | t.last_usable_lba=32734 | ok
            = | t.last_usable_lba=32735; t.first_usable_lba=0 | the device (32768 sectors) is smaller than the source disk (32768)
            = | t.first_usable_lba=34 | ok
            = | t.first_usable_lba=33; p0.number= | GPT usable LBA range 33..=32727 is invalid
            = | t.first_usable_lba=32727 | ok
            = | t.first_usable_lba=32728 | GPT usable LBA range 32728..=32727 is invalid

            = | p0.number=; p0.type= | a partition without a number
            = | p0.number=0; p0.type= | partition 0 is past the table's 128 entries
            = | p0.number=128 | ok
            = | p0.number=129 | partition 129 is past the table's 128 entries
            = | p1.number=18446744073709551615 | partition 18446744073709551615 is past the table's 128 entries
            = | t.entry_count=3 | ok
            = | t.entry_count=2 | partition 3 is past the table's 2 entries
            = | p0.type=; p0.uuid= | partition 1: a bad type GUID
            = | p0.uuid=; p0.start_lba= | partition 1: a bad GUID
            = | p1.type=; p0.start_lba= | no start_lba
            = | p0.end_lba=; p0.sectors=0; p0.start_lba=0 | partition 1: zero sectors
            = | p0.end_lba=; p0.sectors=18446744073709551577 | partition 1: end LBA overflows
            = | p0.end_lba=; p0.sectors=18446744073709551576 | partition 1 (40..=18446744073709551615) overlaps GPT metadata or exceeds device
            = | p0.start_lba=34 | ok
            = | p0.start_lba=33; p1.number= | partition 1 (33..=1063) overlaps GPT metadata or exceeds device
            = | p0.end_lba=40 | ok
            = | p0.end_lba=39 | partition 1 (40..=39) overlaps GPT metadata or exceeds device
            = | p1.end_lba=32734 | ok
            = | p1.end_lba=32735 | partition 3 (2048..=32735) overlaps GPT metadata or exceeds device
            = | t.entry_count=4096; t.first_usable_lba=; t.last_usable_lba= | partition 1 (40..=1063) overlaps GPT metadata or exceeds device"#;
        // No partitions, and the usable range left to its defaults.
        let bare = "partitions=[]; t.first_usable_lba=; t.last_usable_lba=";
        plan_says(GPT, &cases.replace("BARE", bare));
    }

    #[test]
    fn hostile_and_malformed_tables_return_err_without_panic() {
        // autorewritten
        plan_says(
            GPT,
            r"
            = | t.entry_count=1000000000 | GPT entry_count 1000000000 is out of range (1..=4096)
            1024 | size_bytes= | the device (2 sectors) is too small for a GPT with 128 entries (needs at least 67 sectors)
            18446744073709551615 | t.sector_size=18446744073709551615 | sector size 18446744073709551615 isn't a power of two in 512..=65536",
        );
        // The biggest device there can be is no fault.
        for js in [GPT, MBR] {
            let (d, size) = (parse(js).unwrap(), u64::MAX);
            let w = plan(&d, size).unwrap();
            assert!(
                w.iter()
                    .all(|(off, b)| off.checked_add(b.len() as u64).is_some())
            );
        }
        // Not a list, no list: no partitions.
        for parts in ["", "null", "{}"] {
            for (js, size, n) in [(GPT, GPT_SIZE, 5), (MBR, MBR_SIZE, 1)] {
                let d = edited(js, &[("partitions", parts)]);
                assert_eq!(plan(&d, size).unwrap().len(), n);
                assert_eq!(zero_spans(&d, size), Ok(vec![]));
            }
        }
    }

    /// illumos' EFI label (oi2610's, BackShot2 case `oi2610-0ca64b880c84b351`):
    /// 9 entries, yet 33 sectors between its last usable LBA and the backup
    /// header.  On a bigger device the last usable LBA moves by exactly the
    /// growth, that tail kept, not cut to the 9 entries' 3 sectors.
    #[test]
    fn an_illumos_label_keeps_its_tail_on_a_bigger_device() {
        // autorewritten
        let src: u64 = 17_179_869_184; // 33554432 sectors
        let d = parse(
            r#"{"name": "c2t0d0", "size_bytes": 17179869184, "partition_table": {"type": "gpt", "sector_size": 512, "disk_guid": "5de9e518-b474-6f45-8c55-dececc8817ec", "first_usable_lba": 34, "last_usable_lba": 33554398, "entry_count": 9, "entry_size": 128,
              "protective_mbr": {"entries": [{"number": 1, "start_lba": 1, "sectors": 33554431, "type": "0xee", "uuid": "00000000-01"}]}},
              "partitions": [
                {"number": 1, "start_lba": 256, "end_lba": 524543, "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "uuid": "11111111-2222-4333-8444-555555555555", "partlabel": "loader"},
                {"number": 2, "start_lba": 524544, "end_lba": 33538014, "type": "6a898cc3-1dd2-11b2-99a6-080020736631", "uuid": "66666666-7777-4888-9999-aaaaaaaaaaaa", "partlabel": "zfs"},
                {"number": 9, "start_lba": 33538015, "end_lba": 33554398, "type": "6a945a3b-1dd2-11b2-99a6-080020736631", "uuid": "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff"}]}"#,
        )
        .unwrap();
        // The same size; the case's target_size edit; one sector more (case
        // oi2610-bios-a2b3d5fe76c6d6ad).
        for grow in [0, 507_788_800, 512] {
            let (_, gpt) = gpt_back(&d, src + grow, 512);
            assert_eq!(gpt.last_usable_lba, 33_554_398 + grow / 512);
            assert_eq!(gpt.parts.len(), 3);
        }
    }

    /// `gpt_last_kept`, the rule's edges: the source's tail to its backup
    /// header kept, never less than the backup's own entries and header.
    #[test]
    fn gpt_last_kept_keeps_the_sources_tail() {
        // autorewritten
        let (src, big) = (32_768u64, 40_960u64);
        let last = |last, backup| gpt_last_kept(src, last, backup, big, 32);
        // sfdisk's or parted's 33 (32 entry sectors and the header): the
        // backup entries' start.
        assert_eq!(last(Some(src - 34), Some(src - 1)), big - 34);
        assert_eq!(last(Some(src - 35), Some(src - 1)), big - 35);
        // FreeBSD's 4 KiB-aligned end (ghostbsd26-af1ea92d38c793c9,
        // freebsd15-1401ca62724b2d49): 40, kept.
        assert_eq!(last(Some(32_727), Some(src - 1)), 32_727 + 8192);
        // illumos' 9 entries (3 sectors) with 33 of tail: 33, not 4.
        assert_eq!(gpt_last_kept(src, Some(src - 34), None, big, 3), big - 34);
        // No last usable LBA: the least tail.
        assert_eq!(last(None, None), big - 34);
        assert_eq!(last(None, Some(100)), big - 34);
        // A last usable LBA in the backup entries, or past the disk: the
        // least tail, never past where the target's backup entries start.
        for l in [src - 33, src - 20, src - 1, src, u64::MAX] {
            assert_eq!(last(Some(l), Some(src - 1)), big - 34, "{l}");
        }
        // A backup header short of the disk's end (a disk grown without
        // moving its GPT): the tail is measured to it, the room past it the
        // target's.
        assert_eq!(last(Some(16_384 - 41), Some(16_383)), big - 41);
        // A backup header the dump can't vouch for (not past the last
        // usable LBA, or off the disk): the disk's last sector.
        for b in [100, 32_727, src, u64::MAX] {
            assert_eq!(last(Some(32_727), Some(b)), 32_727 + 8192, "{b}");
        }
        // 4096-byte sectors: 4 entry sectors, a tail of 5 at least.
        assert_eq!(gpt_last_kept(4096, Some(4090), Some(4095), 8192, 4), 8186);
        assert_eq!(gpt_last_kept(4096, Some(4086), Some(4095), 8192, 4), 8182);
        // Nothing to measure in.
        assert_eq!(gpt_last_kept(0, Some(0), None, 0, 32), 0);
        assert_eq!(gpt_last_kept(0, Some(0), None, 100, 32), 66);
        assert_eq!(gpt_last_kept(10, Some(5), None, 20, 32), 0);
    }

    /// The last usable LBA on a bigger device, from the dump's fields: the
    /// tail to `backup_lba`; and never before the end of a partition the
    /// source ran into its own tail, nor in the backup entries.
    #[test]
    fn gpt_last_usable_lba_on_a_bigger_device() {
        // autorewritten
        const END: &str = "partitions.1.end_lba";
        const SECTORS: &str = "partitions.1.sectors";
        const LAST: &str = "partition_table.last_usable_lba";
        const BACKUP: &str = "partition_table.backup_lba";
        let cases = [
            (8, &[][..], 32735),
            (8, &[(LAST, "")], 32742),
            (8, &[(BACKUP, "32760")], 32742),
            (8, &[(BACKUP, "32767")], 32735),
            // Partition 3 to 32734, 7 sectors past the usable range.
            (0, &[(END, "32734")], 32727),
            (1, &[(END, "32734")], 32734),
            (1, &[(END, ""), (SECTORS, "30687")], 32734),
            (8, &[(END, "32734")], 32735),
            // Its length is only read where it has no end.
            (1, &[(SECTORS, "30687")], 32728),
        ];
        for (grow, edits, want) in cases {
            let d = edited(GPT, edits);
            let (_, gpt) = gpt_back(&d, GPT_SIZE + grow * 512, 512);
            assert_eq!(gpt.last_usable_lba, want, "{grow} {edits:?}");
        }
        // One past every end there is: its own fault, not the header's.
        plan_says(
            GPT,
            r"
            =+512 | p1.end_lba=32736 | partition 3 (2048..=32736) overlaps GPT metadata or exceeds device
            =+4096 | t.first_usable_lba=32740; p0.end_lba=; p0.start_lba=2; p0.sectors=18446744073709551615 | partition 1: end LBA overflows",
        );
    }

    /// OG4 C-LOAD (4Kn): a GPT on 4096-byte logical sectors.  The protective
    /// MBR at byte 0, the primary header at LBA 1 (byte 4096), its entries at
    /// LBA 2, 128 x 128-byte entries in 4 sectors so the first usable LBA is
    /// 6, the backup header at the device's last LBA and its entries the 4
    /// sectors before it.  parttable reads it back at 4096 to the input.
    #[test]
    fn gpt_on_4096_byte_sectors_round_trips() {
        // autorewritten
        const SS: u64 = 4096;
        const JS: &str = r#"{"name": "nvme0n1", "size_bytes": 67108864, "partition_table": {"type": "gpt", "sector_size": 4096, "disk_guid": "0a1b2c3d-4e5f-4061-8293-a4b5c6d7e8f9", "first_usable_lba": 6, "last_usable_lba": 16378, "entry_count": 128, "entry_size": 128},
          "partitions": [
            {"number": 1, "start_lba": 256, "end_lba": 2303, "sectors": 2048, "size_bytes": 8388608, "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "uuid": "11111111-2222-4333-8444-555555555555", "partlabel": "EFI System Partition"},
            {"number": 2, "start_lba": 2304, "end_lba": 16378, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "uuid": "66666666-7777-4888-9999-aaaaaaaaaaaa", "partlabel": "root", "attributes": "0x8000000000000000"}]}"#;
        let (size, total) = (64u64 << 20, 16384);
        let d = parse(JS).unwrap();
        let w = plan(&d, size).unwrap();
        assert_eq!(
            places(&w),
            [
                (0, 4096),
                (SS, 4096),
                (2 * SS, 4 * 4096),
                ((total - 5) * SS, 4 * 4096),
                ((total - 1) * SS, 4096),
            ]
        );
        assert_eq!(w[0].1[510..512], [0x55, 0xaa], "pMBR signature at byte 510");
        // The 512-byte reading finds no GPT at byte 512.
        assert!(!matches!(
            read_table(&Written(w, size), 512),
            Some(Table::Gpt { .. })
        ));
        let (pmbr, gpt) = gpt_back(&d, size, SS);
        assert_eq!(
            (gpt.my_lba, gpt.alternate_lba, gpt.entries_lba),
            (1, total - 1, 2)
        );
        assert_eq!((gpt.first_usable_lba, gpt.last_usable_lba), (6, total - 6));
        assert_eq!(gpt.disk_guid, "0a1b2c3d-4e5f-4061-8293-a4b5c6d7e8f9");
        let parts: Vec<_> = gpt
            .parts
            .iter()
            .map(|p| {
                let ids = (p.type_guid.as_str(), p.uuid.as_str(), p.name.as_str());
                (p.number, p.first_lba, p.last_lba, ids, p.attributes)
            })
            .collect();
        let esp = (
            "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
            "11111111-2222-4333-8444-555555555555",
            "EFI System Partition",
        );
        let root = (
            "0fc63daf-8483-4772-8e79-3d69d8477de4",
            "66666666-7777-4888-9999-aaaaaaaaaaaa",
            "root",
        );
        assert_eq!(
            parts,
            [(1, 256, 2303, esp, 0), (2, 2304, total - 6, root, 1 << 63)]
        );
        // The protective entry covers the disk in 4096-byte sectors.
        assert_eq!(mbr_parts(&pmbr), [(1, 0xee, 1, total - 1, 0)]);
        // A bigger device: the backup moves to its new last 4096-byte LBA.
        let big = size + (8 << 20);
        let (_, gpt) = gpt_back(&d, big, SS);
        assert_eq!(gpt.last_usable_lba, big / SS - 6);
        // A partition inside the 4096-unit metadata (LBA 5 < 6) is refused.
        plan_says(
            JS,
            "= | p0.start_lba=5 | partition 1 (5..=2303) overlaps GPT metadata or exceeds device",
        );
    }

    // ---- MBR ----

    #[test]
    fn mbr_round_trip() {
        // autorewritten
        let parts = [(1, 0xa6, 63, 16321, 0x80), (4, 0x83, 16384, 8, 0)];
        let d = parse(MBR).unwrap();
        assert_eq!(places(&plan(&d, MBR_SIZE).unwrap()), [(0, 512)]);
        let m = mbr_back(&d, MBR_SIZE, 512);
        assert_eq!(m.disk_signature, 0x1234_abcd);
        assert_eq!(mbr_parts(&m), parts);
        // The type's other name, and the signature with 0x.
        let d = edited(
            MBR,
            &[
                ("partition_table.type", r#""mbr""#),
                ("partition_table.disk_signature", r#""0xcafe4096""#),
            ],
        );
        let m = mbr_back(&d, MBR_SIZE + 512, 512);
        assert_eq!(m.disk_signature, 0xcafe_4096);
        assert_eq!(mbr_parts(&m), parts);
        // None, or one that isn't hex.
        for sig in ["", r#""none""#] {
            let d = edited(MBR, &[("partition_table.disk_signature", sig)]);
            assert_eq!(mbr_back(&d, MBR_SIZE, 512).disk_signature, 0);
        }
    }

    /// Every byte of an MBR: the boot code, 440 bytes of it at most, the disk
    /// signature, the two bytes after it (FreeBSD boot0's menu wait) and the
    /// entries.
    #[test]
    fn an_mbrs_sector_byte_for_byte() {
        // autorewritten
        let code: Vec<u8> = (0..446u32).map(|i| (i % 250) as u8 + 1).collect();
        let sector = |code: &str, after: &str| {
            let d = parse(&format!(
                r#"{{"size_bytes": 8192, "partition_table": {{"type": "dos", "disk_signature": "01020304"}},
                  "boot_code": {{"code_b64": "{code}", "bytes_444": {after}}},
                  "partitions": [{{"number": 3, "start_lba": 2, "sectors": 3, "type": "07", "bootable": true}}, {{"number": 1, "start_lba": 5, "sectors": 11, "type": "0x83"}}]}}"#
            ));
            plan(&d.unwrap(), 8192).unwrap()
        };
        let want = |code: &[u8], after: [u8; 2]| {
            let mut b = padded(code, 440);
            b.extend([4, 3, 2, 1]);
            b.extend(after);
            b.extend(entry(0, [0, 6, 0], 0x83, [0, 16, 0], 5, 11));
            b.extend([0; 16]);
            b.extend(entry(0x80, [0, 3, 0], 7, [0, 5, 0], 2, 3));
            b.extend([0; 16]);
            b.extend([0x55, 0xaa]);
            [(0, b)]
        };
        for (len, after, raw) in [
            (446, r#""b612""#, [0xb6, 0x12]),
            (440, r#""0012""#, [0, 0x12]),
            (439, r#""menu""#, [0, 0]),
            (1, "null", [0, 0]),
        ] {
            let got = sector(&base64(&code[..len]), after);
            assert_eq!(got, want(&code[..len.min(440)], raw), "{len} {after}");
        }
        // Boot code that isn't base64 is none.
        assert_eq!(sector("!!", "null"), want(&[], [0, 0]));
    }

    /// (HUGE has room for a partition past 32 bits.)
    #[test]
    fn mbr_faults_and_their_order() {
        // autorewritten
        let cases = r#"
            = | | ok
            = | size_bytes= | ok
            =-1 | p0.number= | the device (16391 sectors) is smaller than the source disk (16392)
            = | p0.logical=true; p0.number= | extended and logical partitions aren't written by write-table
            = | p1.extended=true | extended and logical partitions aren't written by write-table
            = | p1.extended=false; p1.logical=false | ok
            = | p0.number=; p0.type= | a partition without a number
            = | p0.number=0; p0.type= | MBR partition 0 isn't a primary one
            = | p1.number=5 | MBR partition 5 isn't a primary one
            = | p1.number=18446744073709551615 | MBR partition 18446744073709551615 isn't a primary one
            = | p1.number=1; p1.type= | MBR partition 1 is listed twice
            = | p0.type=; p0.start_lba=18446744073709551615 | partition 1: a bad type
            = | p1.type="0x183" | partition 4: a bad type
            = | p0.start_lba=18446744073709551615; p0.sectors=1 | partition 1: end LBA overflows

            = | p0.start_lba=1 | ok
            = | p0.start_lba=0 | partition 1 (0+16321 sectors) BAD
            = | p0.start_lba= | partition 1 (0+16321 sectors) BAD
            = | p0.sectors=0 | partition 1 (63+0 sectors) BAD
            = | p0.sectors= | partition 1 (63+0 sectors) BAD
            = | p0.sectors=16330 | partition 1 (63+16330 sectors) BAD
            = | p1.sectors=9 | partition 4 (16384+9 sectors) BAD
            HUGE | p0.start_lba=4294967295; p0.sectors=10 | ok
            HUGE | p0.start_lba=4294967296; p0.sectors=9 | partition 1 (4294967296+9 sectors) BAD
            HUGE | partitions=[{"number": 1, "start_lba": 1, "sectors": 4294967295, "type": "0x83"}] | ok
            HUGE | p0.start_lba=1; p0.sectors=4294967296 | partition 1 (1+4294967296 sectors) BAD

            = | p0.sectors=16322 | MBR partitions 1 and 4 overlap
            = | p1.start_lba=60; p1.sectors=3 | ok
            = | p1.start_lba=60; p1.sectors=4 | MBR partitions 1 and 4 overlap"#;
        let bad = "overlaps MBR, overflows 32-bit LBA, or exceeds device";
        let huge = ((1u64 << 32) + 9) * 512;
        plan_says(
            MBR,
            &cases.replace("BAD", bad).replace("HUGE", &huge.to_string()),
        );
    }

    /// OG4 C-LOAD (4Kn): a DOS table on 4096-byte sectors: one 4096-byte
    /// sector at byte 0, its entries in 4096-byte units, read back at 4096.
    #[test]
    fn dos_on_4096_byte_sectors_round_trips() {
        // autorewritten
        const JS: &str = r#"{"name": "sda", "size_bytes": 33554432, "partition_table": {"type": "dos", "sector_size": 4096, "disk_signature": "0xcafe4096"},
          "partitions": [{"number": 1, "start_lba": 256, "sectors": 2048, "type": "0x83", "bootable": true}, {"number": 2, "start_lba": 2304, "sectors": 5888, "type": "0x8e"}]}"#;
        let size = 32 << 20; // 8192 sectors
        let d = parse(JS).unwrap();
        assert_eq!(places(&plan(&d, size).unwrap()), [(0, 4096)]);
        let m = mbr_back(&d, size, 4096);
        assert_eq!(m.disk_signature, 0xcafe_4096);
        assert_eq!(
            mbr_parts(&m),
            [(1, 0x83, 256, 2048, 0x80), (2, 0x8e, 2304, 5888, 0)]
        );
        // The end is checked in 4096-byte sectors: one past it is refused.
        plan_says(
            JS,
            "= | p1.sectors=5889 | partition 2 (2304+5889 sectors) overlaps MBR, overflows 32-bit LBA, or exceeds device",
        );
    }

    // ---- Boot code beside the table ----

    /// GRUB's gap goes from sector 1, in whole sectors, up to the first
    /// partition on the disk at most (not the first listed) or the device's
    /// end.
    #[test]
    fn a_gap_fits_before_the_first_partition() {
        // autorewritten
        let gap = |n: usize| format!(r#"{{"gap_b64": "{}"}}"#, base64(&vec![0x5a; n]));
        let over = |n: usize, lba| {
            format!("MBR boot gap ({n} bytes) overlaps first partition at LBA {lba}")
        };
        // Partition 4 moved before partition 1, listed after it.
        let before = [
            ("partitions.1.start_lba", "60"),
            ("partitions.1.sectors", "3"),
        ];
        for (n, first, places_or_why) in [
            (0, 63, Ok(None)),
            (1, 63, Ok(Some(512))),
            (513, 63, Ok(Some(1024))),
            (62 * 512, 63, Ok(Some(62 * 512))),
            (62 * 512 + 1, 63, Err(over(63 * 512, 63))),
            (59 * 512, 60, Ok(Some(59 * 512))),
            (59 * 512 + 1, 60, Err(over(60 * 512, 60))),
        ] {
            let boot = gap(n);
            let mut edits = vec![("boot_code", boot.as_str())];
            if first == 60 {
                edits.extend(before);
            }
            let got = plan(&edited(MBR, &edits), MBR_SIZE).map(|w| {
                assert_eq!(w[0].0, 0);
                w.get(1).map(|(off, b)| {
                    assert_eq!(*off, 512);
                    assert!(b[..n].iter().all(|x| *x == 0x5a), "{n}");
                    assert!(crate::bytes::is_zero(&b[n..]), "{n}");
                    b.len()
                })
            });
            assert_eq!(got, places_or_why, "{n} {first}");
        }
        let whole = MBR_SIZE as usize - 512;
        let cases = r#"
            = | boot_code=FITS; partitions=[] | ok
            = | boot_code=LONG | MBR boot gap exceeds device size
            = | boot_code={"gap_b64": "QlRY"}; p0.start_lba=1 | MBR boot gap (512 bytes) overlaps first partition at LBA 1
            = | boot_code={"gap_b64": "!!"} | ok"#;
        let cases = cases.replace("FITS", &gap(whole));
        plan_says(MBR, &cases.replace("LONG", &gap(whole + 1)));
    }

    /// A partition's boot area goes to its start in whole sectors, and must
    /// fit in the partition and on the device.  (Partition 4 is the disk's
    /// last 8 sectors.)
    #[test]
    fn a_boot_area_fits_its_partition() {
        // autorewritten
        let code = |n: usize| base64(&vec![0x42; n]);
        let cases = r#"
            = | C={"image_b64": "4096B"} | ok
            = | C={"image_b64": "4097B"} | partition 4's boot code is bigger than the partition
            = | C={"image_b64": "4096B"}; p1.size_bytes=4096 | ok
            = | C={"image_b64": "3585B"}; p1.size_bytes=4095 | partition 4's boot code is bigger than the partition
            = | C={"image_b64": ""}; p1.size_bytes=0 | ok
            = | C={"image_b64": "!!"}; p1.size_bytes=0 | ok
            = | C={"image_b64": "4097B"}; p1.size_bytes=18446744073709551615 | partition 4's boot code exceeds device size
            =+512 | C={"image_b64": "4097B"}; p1.size_bytes=9999 | ok
            = | C={"image_b64": "4097B"}; boot_code={"gap_b64": "32256B"} | MBR boot gap (32256 bytes) overlaps first partition at LBA 63"#;
        let mut cases = cases.replace("C=", "p1.boot_code=");
        for n in [4096, 4097, 3585, 32256] {
            cases = cases.replace(&format!("{n}B"), &code(n));
        }
        plan_says(MBR, &cases);
        // At the end of the biggest device there can be.
        let case = r#"18446744073709551615 | p1.start_lba=36028797018963933; p1.end_lba=36028797018963933; p1.size_bytes=18446744073709551615; p1.boot_code={"image_b64": "CODE"} | partition 3's boot code exceeds device size"#;
        plan_says(GPT, &case.replace("CODE", &code(20480)));
        let boot = format!(r#"{{"image_b64": "{}"}}"#, code(3585));
        let w = plan(&edited(MBR, &[("partitions.1.boot_code", &boot)]), MBR_SIZE).unwrap();
        assert_eq!(places(&w), [(0, 512), (16384 * 512, 4096)]);
        assert_eq!(w[1].1[..3585], [0x42; 3585]);
        assert_eq!(w[1].1[3585..], [0; 511]);
    }

    /// The table, the gap, the ESPs and the boot areas, in that order, the
    /// partitions in the dump's; `check` leaves out the ESPs' bytes but not
    /// their spans.
    #[test]
    fn the_order_of_writes_and_what_check_leaves_out() {
        // autorewritten
        const PARTS: &str = r#"[
            {"number": 2, "start_lba": 40, "sectors": 8, "type": "0xef", "esp_image": [{"offset": 0, "b64": "QlRY"}], "boot_code": {"image_b64": "QlRY"}},
            {"number": 1, "start_lba": 20, "sectors": 8, "type": "0xef", "esp_image": [{"offset": 512, "b64": "QlRY"}], "boot_code": {"image_b64": "QlRY"}}]"#;
        const LOST: (&str, &str) = ("partitions.0.esp_image", r#"[{"offset": 0}]"#);
        const NO_ROOM: (&str, &str) = ("partitions.1.size_bytes", "0");
        const HALF: (&str, &str) = ("partitions.1.size_bytes", "1000");
        let base = [
            ("partitions", PARTS),
            ("boot_code", r#"{"gap_b64": "QlRY"}"#),
        ];
        let with = |more: &[(&str, &str)]| edited(MBR, &[&base[..], more].concat());
        let d = with(&[]);
        let starts: Vec<u64> = plan(&d, MBR_SIZE)
            .unwrap()
            .iter()
            .map(|(off, _)| off / 512)
            .collect();
        assert_eq!(starts, [0, 1, 40, 21, 40, 20]);
        assert_eq!(check(&d, MBR_SIZE), Ok(()));
        let err = |d: &Value| {
            (
                plan(d, MBR_SIZE).err().unwrap_or_default(),
                check(d, MBR_SIZE).err().unwrap_or_default(),
            )
        };
        let lost = "partition 2's esp_image: chunk 0 has no b64".to_string();
        let big = "partition 1's boot code is bigger than the partition".to_string();
        let half =
            "partition 1's esp_image: the partition (1000 bytes) isn't whole 512-byte sectors"
                .to_string();
        assert_eq!(err(&with(&[LOST])), (lost.clone(), String::new()));
        assert_eq!(err(&with(&[LOST, NO_ROOM])), (lost, big));
        assert_eq!(err(&with(&[HALF])), (half.clone(), half));
        // Spans only `check` looks at: an ESP bigger than the dump images.
        let d = edited(ESP, &[("partitions.0.sectors", "8388609")]);
        let size = 5 << 30;
        assert!(plan(&d, size).is_ok());
        assert_eq!(check(&d, size), zero_spans(&d, size).map(|_| ()));
        assert!(check(&d, size).is_err());
    }

    // ---- Imaged ESPs ----

    /// OG4 C-LOAD (H7-09): an ESP the dump kept as its bytes (`esp_image`,
    /// as alpinebsd's 0xf0 one: the corpus's own bytes are redacted) goes
    /// back whole with the table, its boot sector first, so the BPB's media
    /// byte (offset 21) is the source's 0xf0 with no mkfs to choose another;
    /// a chunk further in lands at its offset, on 4096-byte sectors too.
    #[test]
    fn an_imaged_esp_goes_back_with_its_media_byte() {
        // autorewritten
        for ss in [512, 4096] {
            let mut bs = vec![0u8; ss];
            bs[0..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
            bs[3..11].copy_from_slice(b"NetBSD  ");
            bs[11..13].copy_from_slice(&(ss as u16).to_le_bytes());
            bs[21] = 0xf0;
            bs[510..512].copy_from_slice(&[0x55, 0xaa]);
            // The FAT's first entry carries the media byte too.
            let fat = [0xf0, 0xff, 0xff, 0x0f];
            let image = format!(
                r#"[{{"offset": 0, "b64": "{}"}}, {{"offset": {}, "b64": "{}"}}]"#,
                base64(&bs),
                32 * ss,
                base64(&fat)
            );
            let d = edited(
                ESP,
                &[
                    ("partition_table.sector_size", &ss.to_string()),
                    ("partitions.0.start_lba", &(MIB / ss).to_string()),
                    ("partitions.0.sectors", &(2 * MIB / ss).to_string()),
                    ("partitions.0.esp_image", &image),
                ],
            );
            let w = plan(&d, ESP_SIZE).unwrap();
            assert_eq!(
                places(&w),
                [(0, ss), (MIB as u64, ss), ((MIB + 32 * ss) as u64, ss)]
            );
            assert_eq!(w[1].1, bs, "{ss}");
            assert_eq!(w[2].1[..4], fat, "{ss}");
        }
    }

    /// An imaged ESP (`esp_image`: only the source's non-zero 512-byte
    /// runs) goes onto a target full of old bytes: write-table zeroes the
    /// partition's whole span first, so the gaps between the runs come
    /// back as the source's zeros, not as stale FAT sectors, and the
    /// partition ends byte-identical to the source's; the bytes around it
    /// are left alone.  The span is bigger than one zeroing write and not a
    /// whole number of them, on 512- and 4096-byte sectors.
    #[test]
    fn an_imaged_esp_over_junk_ends_as_the_source() {
        // autorewritten
        for ss in [512, 4096] {
            let len = 3 * MIB + 3 * ss;
            // A boot sector, a FAT, a directory and file data among zeros,
            // and its last sector not zero.
            let mut esp = vec![0u8; len];
            esp[0..3].copy_from_slice(&[0xeb, 0x3c, 0x90]);
            esp[3..11].copy_from_slice(b"BSD4.4  ");
            esp[510..512].copy_from_slice(&[0x55, 0xaa]);
            esp[1024..1028].copy_from_slice(&[0xf8, 0xff, 0xff, 0x0f]);
            esp[5000..5100].fill(0x41);
            esp[MIB + 7..MIB + 300].fill(0x42);
            esp[len - 3] = 0x43;
            let d = imaged_esp("dos", ss, &esp);
            assert_eq!(zero_spans(&d, 16 << 20), Ok(vec![(MIB as u64, len as u64)]));
            let junk = old_bytes(16 * MIB);
            let out = restored_onto(&d, &junk);
            assert!(
                out[MIB..MIB + len] == esp,
                "{ss}: the ESP isn't the source's"
            );
            assert!(out[MIB + len..] == junk[MIB + len..], "{ss}: past the ESP");
            assert!(out[ss..MIB] == junk[ss..MIB], "{ss}: before the ESP");
        }
    }

    /// Audit r2numbers-1: an imaged ESP is to come back byte for byte
    /// (`esp_image`: "write back as they were"), also on a used disk, the
    /// source's own after a bad upgrade say.  The dump keeps the non-zero
    /// sectors, so what was zero on the source must be made zero again:
    /// neither `--erase` (the disk's first MiB, or its signatures) nor a
    /// format stage does it.
    #[test]
    fn audit_r2numbers1_an_imaged_esp_goes_back_whole_onto_a_used_disk() {
        // autorewritten
        // 2 MiB: a boot sector, a zero sector, a FAT sector, a zeroed rest
        // of the FAT, and at 1 MiB a loader with a zero-filled stretch.
        let mut esp = vec![0u8; 4096 * 512];
        esp[..512].fill(0x11);
        esp[2 * 512..3 * 512].fill(0xf8);
        esp[2048 * 512..2056 * 512].fill(0x22);
        esp[2064 * 512..2072 * 512].fill(0x33);
        let d = imaged_esp("gpt", 512, &esp);
        // (A blank disk is the control.)
        for old in [0, 0xaa] {
            let img = restored_onto(&d, &vec![old; 16 * MIB]);
            let wrong: Vec<usize> = (0..4096)
                .filter(|i| {
                    let at = i * 512..(i + 1) * 512;
                    esp[at.clone()] != img[MIB..][at]
                })
                .collect();
            assert!(wrong.is_empty(), "{old:#x}: not the source's: {wrong:?}");
        }
    }

    /// Audit r2numbers-4: NetBSD's and OpenBSD's raw disk devices, which
    /// write-table writes, take only whole sectors (EINVAL else), and
    /// OpenBSD's only ones that start on a sector too.  On a 4Kn disk an
    /// imaged ESP's writes must be so, as the table's are: a FAT's boot
    /// sector and first FAT sector are zero past byte 512.
    #[test]
    fn audit_r2numbers4_a_4kn_esp_image_is_written_in_whole_sectors() {
        // autorewritten
        const SS: usize = 4096;
        let mut esp = vec![0u8; 512 * SS];
        esp[..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
        esp[11..13].copy_from_slice(&(SS as u16).to_le_bytes());
        esp[510..512].copy_from_slice(&[0x55, 0xaa]);
        esp[SS..SS + 4].copy_from_slice(&[0xf8, 0xff, 0xff, 0x0f]);
        // A file's sector whose data starts 512 bytes in.
        esp[3 * SS + 512..3 * SS + 1024].fill(0x22);
        let size = 16 << 20;
        let w = plan(&imaged_esp("gpt", SS, &esp), size).unwrap();
        assert_eq!(
            places(&w)[5..],
            [(MIB as u64, 2 * SS), ((MIB + 3 * SS) as u64, SS)]
        );
        let back = Written(w, size).read_at(MIB as u64, esp.len());
        assert!(back == esp, "the source's ESP, on a blank disk");
    }

    /// A FreeBSD raw disk device takes only whole sectors (EINVAL
    /// otherwise): an imaged ESP's 512-byte runs go on in whole `ss`-byte
    /// sectors, two runs sharing one 4096-byte sector merged into one write
    /// with the source's zeros between them, never a chunk padded by
    /// itself; so does a GRUB gap that ends inside a sector.  Every write
    /// `write_to` issues (zeros, table, ESP, gap) is whole sectors.
    #[test]
    fn an_imaged_esp_goes_on_in_whole_sectors() {
        // autorewritten
        let len = 2 * MIB;
        // Runs: two sharing the first 4096-byte sector (a zero block
        // between), one ending a sector and one starting the next, one alone
        // deep in, one across the producer's 1 MiB step, and the partition's
        // last block.
        let mut esp = vec![0u8; len];
        for (at, n, v) in [
            (0, 512, 0x11),
            (1024, 1024, 0x22),
            (2 * 4096 - 512, 512, 0x33),
            (2 * 4096, 512, 0x44),
            (40960 + 1536, 512, 0x55),
            (MIB - 512, 1024, 0x66),
            (len - 512, 512, 0x77),
        ] {
            esp[at..at + n].fill(v);
            esp[at + 7] = 0; // not all one byte
        }
        for (ss, runs) in [
            (
                512,
                vec![
                    (0, 512),
                    (1024, 1024),
                    (2 * 4096 - 512, 1024),
                    (40960 + 1536, 512),
                    (MIB - 512, 1024),
                    (len - 512, 512),
                ],
            ),
            (
                4096,
                vec![
                    (0, 3 * 4096),
                    (40960, 4096),
                    (MIB - 4096, 2 * 4096),
                    (len - 4096, 4096),
                ],
            ),
        ] {
            let mut d = imaged_esp("dos", ss, &esp);
            assert!(d.arr_at(&["partitions", "0", "esp_image"]).len() >= 7);
            d.put("boot_code", Obj::new().set("gap_b64", base64(&[0x5a; 600])));
            let size = 16 << 20;
            let writes = plan(&d, size).unwrap();
            let zeros = zero_spans(&d, size).unwrap();
            let junk = old_bytes(16 * MIB);
            let mut r = Recorder::new(junk.clone());
            write_to(&mut r, "mem", ss as u64, &zeros, &writes).unwrap();
            // The zeros, sector 0, the gap, then the ESP's runs.
            let gap = 600usize.next_multiple_of(ss);
            let mut want = vec![(MIB, MIB), (2 * MIB, MIB), (0, ss), (ss, gap)];
            want.extend(runs.iter().map(|(at, n)| (MIB + at, *n)));
            let want: Vec<(u64, usize)> = want.iter().map(|(at, n)| (*at as u64, *n)).collect();
            assert_eq!(r.log, want, "{ss}");
            let out = &r.img;
            assert!(out[MIB..MIB + len] == esp, "{ss}: the ESP");
            assert!(out[MIB + len..] == junk[MIB + len..], "{ss}: past the ESP");
            // The gap: its bytes, then zeros to the end of its sector.
            assert_eq!(out[ss..ss + 600], [0x5a; 600], "{ss}: the gap");
            assert!(crate::bytes::is_zero(&out[ss + 600..ss + gap]), "{ss}");
            assert!(
                out[ss + gap..MIB] == junk[ss + gap..MIB],
                "{ss}: after the gap"
            );
        }
    }

    /// The spans write-table zeroes: only an imaged ESP's (an empty image,
    /// an all-zero ESP, included), whole; one with no size, bigger than an
    /// imaged ESP can be, or past the device's end is refused.
    #[test]
    fn zero_spans_are_the_imaged_esps_only() {
        // autorewritten
        assert_eq!(ESP_ZERO_MAX, 4 << 30);
        let d = edited(
            ESP,
            &[(
                "partitions",
                r#"[{"number": 1, "start_lba": 40, "sectors": 100},
                    {"number": 2, "start_lba": 140, "sectors": 200, "esp_image": []},
                    {"number": 3, "start_lba": 340, "size_bytes": 4096, "sectors": 9, "esp_image": [{"offset": 0, "b64": "QlRY"}]}]"#,
            )],
        );
        assert_eq!(
            zero_spans(&d, ESP_SIZE),
            Ok(vec![(140 * 512, 200 * 512), (340 * 512, 4096)])
        );
        let cases = r"
            = | | [(1048576, 2097152)]
            = | partitions=[] | []
            = | p0.esp_image=null | [(1048576, 2097152)]
            = | p0.sectors= | partition 1's esp_image: the partition has no size
            = | p0.sectors=; p0.number= | partition 0's esp_image: the partition has no size
            = | p0.sectors=36028797018963968 | partition 1's esp_image: the partition has no size
            = | p0.sectors=; p0.start_lba=36028797018963968 | ESP start_lba overflows byte offset
            = | p0.start_lba=0; p0.size_bytes=1000 | partition 1's esp_image: the partition (1000 bytes) isn't whole 512-byte sectors
            6442450944 | p0.sectors=8388608 | [(1048576, 4294967296)]
            = | p0.sectors=8388609; p0.start_lba=0 | partition 1's esp_image: the partition (4294967808 bytes) is bigger than an imaged ESP can be (4294967296)
            = | p0.start_lba=12288 | [(6291456, 2097152)]
            = | p0.start_lba=12289 | partition 1's esp_image: the partition (6291968+2097152 bytes) OUT
            18446744073709551615 | p0.start_lba=36028797018963967; p0.sectors=1 | partition 1's esp_image: the partition (18446744073709551104+512 bytes) OUT
            = | p0.start_lba=1 | [(512, 2097152)]
            = | p0.start_lba=0 | partition 1's esp_image: the partition (0+2097152 bytes) OUT
            = | p0.start_lba= | partition 1's esp_image: the partition (0+2097152 bytes) OUT

            33554432 | t.sector_size=4096 | [(8388608, 16777216)]
            = | partition_table= | [(1048576, 2097152)]
            = | t.sector_size=0 | sector size 0 isn't a power of two in 512..=65536
            = | t.sector_size=256 | sector size 256 isn't a power of two in 512..=65536
            = | t.sector_size=513 | sector size 513 isn't a power of two in 512..=65536
            = | t.sector_size=131072 | sector size 131072 isn't a power of two in 512..=65536";
        let out = "overlaps the table or exceeds device size";
        says(ESP, &cases.replace("OUT", out), |d, size| {
            zero_spans(d, size).map_or_else(|e| e, |spans| format!("{spans:?}"))
        });
    }

    /// `says` of `esp_writes`, of the one partition: where its writes go.
    fn esp_says(cases: &str) {
        says(ESP, cases, |d, size| {
            let p = d.at(&["partitions", "0"]).unwrap();
            esp_writes(p, p.get("esp_image").unwrap(), 512, size)
                .map_or_else(|e| e, |w| format!("{:?}", places(&w)))
        });
    }

    /// A chunk write-table can't write as the source's is refused, not
    /// skipped (the span is zeroed first, so a skipped one would leave the
    /// ESP empty or torn): no b64, b64 that isn't base64, bytes a bug
    /// report left out, no offset, chunks that overlap, an image that is
    /// null or not a list, a partition that isn't whole sectors.
    #[test]
    fn a_malformed_esp_image_is_refused() {
        // autorewritten
        // (SIX: six bytes at 0.  An empty chunk is none, wherever it is.)
        let cases = r#"
            = | p0.esp_image=[] | []
            = | p0.esp_image=[{"offset": 6, "b64": "QlRY"}, SIX, {"offset": 3, "b64": ""}, {"offset": 9999999, "b64": ""}] | [(1048576, 512)]
            = | p0.esp_image=[{"offset": 0}] | P1: chunk 0 has no b64
            = | p0.esp_image=[SIX, {"offset": 0, "b64": 5}] | P1: chunk 1 has no b64
            = | p0.esp_image=[SIX, {}] | P1: chunk 1 has no offset
            = | p0.esp_image=[{"b64_omitted": {"bytes": 6000}}] | P1: chunk 0's bytes were left out (a bug report's layout), so the ESP can't be written back
            = | p0.esp_image=[{"offset": 512, "b64": "!!not base64!!"}, SIX] | P1: the chunk at 512 isn't base64
            = | p0.esp_image=[{"offset": 0, "b64": "!"}, {"b64": "QlRY"}] | P1: chunk 1 has no offset
            = | p0.esp_image=[{"offset": 5, "b64": "QlRY"}, SIX] | P1: the chunk at 5 overlaps the one before it
            = | p0.esp_image=null | P1: isn't a list of chunks
            = | p0.esp_image=SIX; p0.esp_image_format={} | P1: isn't a list of chunks
            = | p0.esp_image=[{}]; p0.size_bytes=1000 | P1: the partition (1000 bytes) isn't whole 512-byte sectors"#;
        esp_says(
            &cases
                .replace("SIX", r#"{"offset": 0, "b64": "QlRYQlRY"}"#)
                .replace("P1", "partition 1's esp_image"),
        );
    }

    /// A chunk ends inside its partition and on the device, and nothing
    /// overflows; of two faults, past the partition is named before
    /// overlapping, and that before past the device.
    #[test]
    fn esp_chunks_stay_inside_the_partition_and_the_device() {
        // autorewritten
        esp_says(
            r#"
            = | p0.esp_image=[{"offset": 2097149, "b64": "QlRY"}] | [(3145216, 512)]
            = | p0.esp_image=[{"offset": 2097150, "b64": "QlRY"}] | partition 1's esp_image exceeds partition size
            = | p0.number=; p0.esp_image=[{"offset": 2097150, "b64": "QlRY"}] | partition 0's esp_image exceeds partition size
            1049600 | p0.esp_image=[{"offset": 1021, "b64": "QlRY"}] | [(1049088, 512)]
            1049600 | p0.esp_image=[{"offset": 1022, "b64": "QlRY"}] | partition 1's esp_image exceeds device size
            = | p0.esp_image=[{"offset": 18446744073709551615, "b64": "QlRY"}] | ESP image chunk overflows offset
            = | p0.size_bytes=512; p0.esp_image=[{"offset": 512, "b64": "QlRY"}] | partition 1's esp_image exceeds partition size
            = | p0.sectors= | partition 1's esp_image: the partition has no size
            = | p0.sectors=; p0.start_lba=36028797018963968 | ESP start_lba overflows byte offset
            18446744073709551615 | p0.start_lba=36028797018963967; p0.esp_image=[{"offset": 512, "b64": "QlRY"}] | ESP image offset overflows
            18446744073709551615 | p0.start_lba=36028797018963967; p0.esp_image=[{"offset": 510, "b64": "QlRY"}] | ESP image offset overflows
            = | p0.start_lba= | [(0, 512)]
            = | p0.esp_image=[{"offset": 2097145, "b64": "QlRYQlRY"}, {"offset": 2097150, "b64": "QlRY"}] | partition 1's esp_image exceeds partition size
            1049088 | p0.esp_image=[{"offset": 506, "b64": "QlRYQlRY"}, {"offset": 511, "b64": "QlRY"}] | partition 1's esp_image: the chunk at 511 overlaps the one before it"#,
        );
        // Two runs in one sector and one across two, sorted, zeros between.
        let p = parse(r#"{"start_lba": 1, "sectors": 4}"#).unwrap();
        let img = parse(
            r#"[{"offset": 1022, "b64": "QlRY"}, {"offset": 1, "b64": "QlRY"}, {"offset": 1600, "b64": "QlRY"}]"#,
        )
        .unwrap();
        let mut want = vec![0u8; 2048];
        for at in [1, 1022, 1600] {
            want[at..at + 3].copy_from_slice(b"BTX");
        }
        assert_eq!(esp_writes(&p, &img, 512, 8192), Ok(vec![(512, want)]));
    }

    /// `esp_image_format`: an image of another version or kind, or whose
    /// bytes aren't the ones the dump took the checksum of, is refused.
    /// (`esp_tests` has the dump's own images.)
    #[test]
    fn an_esp_image_must_be_what_its_format_says() {
        // autorewritten
        // The checksum is of the chunks in offset order.
        let crc = crate::other::esp_crc_update(0, 0, b"BTX");
        let crc = crate::other::esp_crc_update(crc, 512, b"BTXBTX");
        let v = ESP_IMAGE_VERSION;
        let cases = r#"
            = | {F}={"version": {V}, "kind": "fat", "crc32": {CRC}, "stored_bytes": 9} | [(1048576, 1024)]
            = | {F}={"version": {V}, "kind": "raw", "crc32": {CRC}} | [(1048576, 1024)]
            = | {F}=null; p0.sectors= | {P1}: its esp_image_format has no version
            = | {F}={"kind": "zip"} | {P1}: its esp_image_format has no version
            = | {F}={"version": 1, "kind": "zip"} | {P1}: its format is version 1, and this bko-holt reads version {V}
            = | {F}={"version": {NEXT}, "kind": "fat", "crc32": {CRC}} | {P1}: its format is version {NEXT}, and this bko-holt reads version {V}
            = | {F}={"version": {V}, "kind": "zip"} | {P1}: its format's kind (Some("zip")) isn't fat or raw
            = | {F}={"version": {V}, "crc32": {CRC}} | {P1}: its format's kind (None) isn't fat or raw
            = | {F}={"version": {V}, "kind": "fat"} | {P1}: its esp_image_format has no crc32
            = | {F}={"version": {V}, "kind": "fat", "crc32": 4294967296} | {P1}: its esp_image_format has no crc32
            = | {F}={"version": {V}, "kind": "fat", "crc32": 7} | {P1}: its 9 bytes' CRC-32 is {HEX}, and the dump's is 0x00000007 (? bytes): {DAMAGED}
            = | {F}={"version": {V}, "kind": "fat", "crc32": {CRC}, "stored_bytes": 8} | {P1}: its 9 bytes' CRC-32 is {HEX}, and the dump's is {HEX} (8 bytes): {DAMAGED}"#;
        let mut cases = cases.to_string();
        for (mark, text) in [
            (
                "{F}",
                r#"p0.esp_image=[{"offset": 512, "b64": "QlRYQlRY"}, {"offset": 0, "b64": "QlRY"}]; p0.esp_image_format"#
                    .to_string(),
            ),
            ("{P1}", "partition 1's esp_image".into()),
            (
                "{DAMAGED}",
                "the image is damaged (or a redacted copy), so the ESP can't be written back"
                    .into(),
            ),
            ("{CRC}", crc.to_string()),
            ("{HEX}", format!("{crc:#010x}")),
            ("{NEXT}", (v + 1).to_string()),
            ("{V}", v.to_string()),
        ] {
            cases = cases.replace(mark, &text);
        }
        esp_says(&cases);
    }

    // ---- Writing ----

    /// The zeros first, in steps, then the writes in their order; a failed
    /// one is the last.
    #[test]
    fn write_to_zeroes_in_steps_and_stops_at_an_error() {
        // autorewritten
        let zeros = [(512, 2 * MIB as u64 + 1024), (0, 0), (4 << 20, 512)];
        let writes = [(1024, vec![1u8; 512]), (0, vec![2u8; 1024])];
        let log = [
            (512, MIB),
            (512 + MIB as u64, MIB),
            (512 + 2 * MIB as u64, 1024),
            (4 << 20, 512),
            (1024, 512),
            (0, 1024),
        ];
        let run = |room| {
            let mut r = Recorder::new(vec![7u8; 5 * MIB]);
            r.room = room;
            let done = write_to(&mut r, "/dev/x", 512, &zeros, &writes);
            assert_eq!(r.log, log[..room.min(6)]);
            (done, r.img)
        };
        let (done, img) = run(usize::MAX);
        assert_eq!(done, Ok(()));
        let end = 2 * MIB + 1536;
        assert_eq!(img[..1024], [2; 1024]);
        assert_eq!(img[1024..1536], [1; 512]);
        assert!(crate::bytes::is_zero(&img[1536..end]));
        assert_eq!((img[end], img[(4 << 20) - 1]), (7, 7));
        assert_eq!((img[4 << 20], img[(4 << 20) + 512]), (0, 7));
        for (room, why) in [
            (
                1,
                "zeroing 1048576 bytes at 1049088 (an imaged ESP): the disk is gone",
            ),
            (
                2,
                "zeroing 1024 bytes at 2097664 (an imaged ESP): the disk is gone",
            ),
            (5, "writing 1024 bytes at 0: the disk is gone"),
        ] {
            assert_eq!(run(room).0, Err(format!("/dev/x: {why}")));
        }
    }

    /// `write_to` refuses a write that isn't whole sectors before it writes
    /// anything.
    #[test]
    fn write_to_refuses_a_part_sector_before_writing() {
        // autorewritten
        let part = |ss, len, off| {
            format!("mem: a write of {len} bytes at {off} isn't whole {ss}-byte sectors")
        };
        let size = |ss| format!("mem: sector size {ss} doesn't divide a zeroing write");
        let cases = [
            (
                4096,
                &[(4096, 4096)][..],
                &[(0, 4096), (8192, 512)][..],
                part(4096, 512, 8192),
            ),
            (4096, &[], &[(512, 4096)], part(4096, 4096, 512)),
            (512, &[(100, 512)], &[], part(512, 512, 100)),
            (512, &[(512, 100)], &[(1, 512)], part(512, 100, 512)),
            (0, &[], &[], size(0)),
            (768, &[], &[], size(768)),
            (2 << 20, &[], &[], size(2 << 20)),
            (3, &[(1, 1)], &[], size(3)),
        ];
        for (ss, zeros, writes, want) in cases {
            let writes: Vec<_> = writes.iter().map(|&(off, n)| (off, vec![1; n])).collect();
            let mut r = Recorder::new(vec![7u8; 16384]);
            assert_eq!(write_to(&mut r, "mem", ss, zeros, &writes), Err(want));
            assert!(r.log.is_empty());
        }
        let mut r = Recorder::new(vec![]);
        assert_eq!(write_to(&mut r, "mem", 1 << 20, &[], &[]), Ok(()));
    }

    /// `RustAudit1` H7-11: an fsync error is write-table's, except one that
    /// says the device takes no fsync.
    #[test]
    fn only_an_unsupported_sync_is_let_go() {
        // autoreviewed: original kept
        use std::io::{Error, ErrorKind};
        assert!(sync_unsupported(&Error::from(ErrorKind::InvalidInput)));
        assert!(sync_unsupported(&Error::from(ErrorKind::Unsupported)));
        assert!(!sync_unsupported(&Error::other("EIO")));
        assert!(!sync_unsupported(&Error::from(ErrorKind::PermissionDenied)));
        #[cfg(target_os = "linux")]
        {
            assert!(!sync_unsupported(&Error::from_raw_os_error(5)), "EIO");
            assert!(sync_unsupported(&Error::from_raw_os_error(22)), "EINVAL");
            assert!(sync_unsupported(&Error::from_raw_os_error(38)), "ENOSYS");
        }
    }

    /// The disk by its name among others, and "auto": the size is what
    /// reads (Haiku's raw disks report none), so the backup is at its end.
    /// A refusal leaves the device as it was.
    #[test]
    fn main_finds_the_disk_and_its_size() {
        // autorewritten
        let t = TempDir::new("writetable-main");
        let (layout, dev) = (t.path().join("layout.json"), t.path().join("dev"));
        std::fs::write(
            &layout,
            format!(r#"{{"storage": {{"disks": [{{}}, {MBR}, {GPT}]}}}}"#),
        )
        .unwrap();
        let size = GPT_SIZE + 5 * 512;
        let junk = old_bytes(size as usize);
        let mut want = junk.clone();
        for (off, b) in plan(&parse(GPT).unwrap(), size).unwrap() {
            want[off as usize..off as usize + b.len()].copy_from_slice(&b);
        }
        let exact = size.to_string();
        for (name, said, status, after) in [
            ("vtbd0", "auto", 0, &want),
            ("vtbd0", exact.as_str(), 0, &want),
            ("vtbd0", "512", 1, &junk),
            ("vtbd0", "16M", 1, &junk),
            ("vtbd1", "auto", 1, &junk),
        ] {
            std::fs::write(&dev, &junk).unwrap();
            let [layout, dev_arg] = [&layout, &dev].map(|p| p.display().to_string());
            let args = [layout, name.into(), dev_arg, said.into()];
            assert_eq!(main(&args), status, "{args:?}");
            assert!(std::fs::read(&dev).unwrap() == *after, "{args:?}");
        }
    }

    /// What main says and its exit status, from this same test in a child
    /// process, whose standard error can be read (its environment has a line
    /// of arguments for each run, tabs between them).  Everything is checked
    /// before the device is opened, so the device that isn't there is the
    /// last fault named.
    #[cfg(target_os = "linux")]
    #[test]
    fn main_says_why_not() {
        // autorewritten
        const CHILD: &str = "BKO_HOLT_WRITETABLE_MAIN";
        const USAGE: &str = "usage: bko-holt write-table LAYOUT DISK DEVICE SIZE_BYTES";
        const ENOENT: &str = "No such file or directory (os error 2)";
        if let Ok(args) = std::env::var(CHILD) {
            for args in args.lines() {
                let args: Vec<String> = args.split('\t').map(String::from).collect();
                eprintln!("exit status {}", main(&args));
            }
            return;
        }
        let t = TempDir::new("writetable-says");
        let path = |name: &str| t.path().join(name).display().to_string();
        let (layout, broken, none) = (path("layout"), path("broken"), path("none"));
        // An ESP too big to zero, which `plan` alone takes.
        let mut big = edited(ESP, &[("partitions.0.sectors", "8388609")]);
        big.put("name", "big");
        std::fs::write(
            &layout,
            format!(
                r#"{{"storage": {{"disks": [{MBR}, {GPT}, {}]}}}}"#,
                big.compact()
            ),
        )
        .unwrap();
        std::fs::write(&broken, "{").unwrap();
        let ours = |why: String| format!("bko-holt write-table: {why}");
        let cases = [
            (String::from("x"), 2, USAGE.into()),
            (format!("{layout}\twd0\t{none}"), 2, USAGE.into()),
            (format!("{layout}\twd0\t{none}\t{MBR_SIZE}\tx"), 2, USAGE.into()),
            (format!("{none}\twd0\t{none}\t1"), 1, ours(format!("{none}: {ENOENT}"))),
            (
                format!("{broken}\twd0\t{none}\t1"),
                1,
                ours(format!("{broken}: {:?}", parse("{").unwrap_err())),
            ),
            (format!("{layout}\twd9\t{none}\t1x"), 1, ours("the layout has no disk wd9".into())),
            (format!("{layout}\twd0\t{none}\t1x"), 1, ours(r#"SIZE_BYTES "1x" isn't a number"#.into())),
            (format!("{layout}\twd0\t{none}\tauto"), 1, ours(format!("{none}: can't tell its size"))),
            (
                format!("{layout}\twd0\t{none}\t512"),
                1,
                ours("the device (1 sectors) is smaller than the source disk (16392)".into()),
            ),
            (
                format!("{layout}\tbig\t{none}\t{}", 5u64 << 30),
                1,
                ours(
                    "partition 1's esp_image: the partition (4294967808 bytes) is bigger than an imaged ESP can be (4294967296)"
                        .into(),
                ),
            ),
            (format!("{layout}\twd0\t{none}\t{MBR_SIZE}"), 1, ours(format!("{none}: {ENOENT}"))),
            (
                format!("{layout}\twd0\t/dev/full\t{MBR_SIZE}"),
                1,
                ours("/dev/full: writing 512 bytes at 0: No space left on device (os error 28)".into()),
            ),
            // /dev/null takes no fsync (EINVAL), which is let go.
            (format!("{layout}\twd0\t/dev/null\t{MBR_SIZE}"), 0, String::new()),
        ];
        let args: Vec<&str> = cases.iter().map(|(args, _, _)| args.as_str()).collect();
        let (_, module) = module_path!().split_once("::").unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("{module}::main_says_why_not"),
                "--nocapture",
            ])
            .env(CHILD, args.join("\n"))
            .output()
            .unwrap();
        let mut want = Vec::new();
        for (_, status, why) in cases {
            if !why.is_empty() {
                want.push(why);
            }
            want.push(format!("exit status {status}"));
        }
        let said = String::from_utf8_lossy(&child.stderr);
        assert_eq!(said.lines().collect::<Vec<_>>(), want);
        assert!(!t.path().join("none").exists(), "made a device");
    }
}

#[cfg(test)]
mod esp_tests;
