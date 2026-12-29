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

/// The writes that put back partition P's `esp_image` (IMG): the dump's
/// chunks are the source's non-zero 512-byte runs (`other::esp_image`), and
/// they go on in whole `ss`-byte sectors, as a BSD's raw disk device takes
/// only those (EINVAL otherwise): the chunks are merged per sector, two
/// runs sharing one 4096-byte sector included, with zeros between them, as
/// the source had there; whole sectors with no chunk are left to
/// `zero_spans`.  A chunk that can't be written as the source's (no
/// offset, no or bad base64, bytes a bug report left out, an image that
/// isn't a list) is refused: the span is zeroed first, so skipping one
/// would leave the ESP empty or torn.  A dump since 2026-12-18 says what
/// the image is (`esp_image_format`: `other::ESP_IMAGE_VERSION`, kind
/// `fat` for a FAT's metadata and allocated clusters, `raw` for all of
/// it) and gives its checksum (`other::esp_crc_update`): another version,
/// or bytes that don't match it (damaged, or a redacted copy's), are
/// refused.  One without (an older dump's whole-partition image) loads as
/// it always has.
fn esp_writes(p: &Value, img: &Value, ss: u64, size: u64) -> Result<Vec<(u64, Vec<u8>)>, String> {
    let n = u(p, "number").unwrap_or(0);
    let bad = |why: String| format!("partition {n}'s esp_image: {why}");
    let chunks = img
        .as_array()
        .ok_or_else(|| bad("isn't a list of chunks".into()))?;
    // (crc32, stored_bytes) the image must have, when it says.
    let want = match p.get("esp_image_format") {
        None => None,
        Some(f) => {
            let v = u(f, "version")
                .ok_or_else(|| bad("its esp_image_format has no version".into()))?;
            if v != crate::other::ESP_IMAGE_VERSION {
                return Err(bad(format!(
                    "its format is version {v}, and this bko-holt reads version {}",
                    crate::other::ESP_IMAGE_VERSION
                )));
            }
            match f.get("kind").and_then(Value::as_str) {
                Some("fat" | "raw") => {}
                k => return Err(bad(format!("its format's kind ({k:?}) isn't fat or raw"))),
            }
            let crc = u(f, "crc32")
                .and_then(|c| u32::try_from(c).ok())
                .ok_or_else(|| bad("its esp_image_format has no crc32".into()))?;
            Some((crc, u(f, "stored_bytes")))
        }
    };
    let start = u(p, "start_lba")
        .unwrap_or(0)
        .checked_mul(ss)
        .ok_or("ESP start_lba overflows byte offset")?;
    let plen = u(p, "size_bytes")
        .or_else(|| u(p, "sectors").and_then(|x| x.checked_mul(ss)))
        .ok_or_else(|| bad("the partition has no size".into()))?;
    if plen % ss != 0 {
        return Err(bad(format!(
            "the partition ({plen} bytes) isn't whole {ss}-byte sectors"
        )));
    }
    // Every chunk's offset and base64 text, checked before any is decoded.
    let mut list: Vec<(u64, &str)> = Vec::with_capacity(chunks.len());
    for (i, c) in chunks.iter().enumerate() {
        if c.get("b64_omitted").is_some() {
            return Err(bad(format!(
                "chunk {i}'s bytes were left out (a bug report's layout), so the ESP can't be written back"
            )));
        }
        let off = u(c, "offset").ok_or_else(|| bad(format!("chunk {i} has no offset")))?;
        let b64 = c
            .get("b64")
            .and_then(Value::as_str)
            .ok_or_else(|| bad(format!("chunk {i} has no b64")))?;
        list.push((off, b64));
    }
    list.sort_by_key(|&(off, _)| off);
    let mut out: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut prev_end = 0u64;
    let (mut crc, mut stored) = (0u32, 0u64);
    for (off, b64) in list {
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
            return Err(bad(format!("the chunk at {off} overlaps the one before it")));
        }
        prev_end = end;
        let abs = start.checked_add(off).ok_or("ESP image offset overflows")?;
        let abs_end = start
            .checked_add(end)
            .ok_or("ESP image offset overflows")?;
        if abs_end > size {
            return Err(format!("partition {n}'s esp_image exceeds device size"));
        }
        // The chunk's sectors; the partition is whole sectors from a
        // sector, so they stay inside it (and the device).
        let lo = abs / ss * ss;
        let hi = abs_end.div_ceil(ss) * ss;
        match out.last_mut() {
            // Sorted and apart, so this chunk starts in or right after the
            // write before: that one grows.
            Some((at, buf)) if lo <= *at + buf.len() as u64 => buf.resize((hi - *at) as usize, 0),
            _ => out.push((lo, vec![0u8; (hi - lo) as usize])),
        }
        let Some((at, buf)) = out.last_mut() else {
            unreachable!("a write was just pushed or grown")
        };
        let i = (abs - *at) as usize;
        buf[i..i + b.len()].copy_from_slice(&b);
    }
    if let Some((want_crc, want_len)) = want {
        if want_len.is_some_and(|l| l != stored) || crc != want_crc {
            return Err(bad(format!(
                "its {stored} bytes' CRC-32 is {crc:#010x}, and the dump's is {want_crc:#010x} ({} bytes): the image is damaged (or a redacted copy), so the ESP can't be written back",
                want_len.map_or("?".to_string(), |l| l.to_string())
            )));
        }
    }
    Ok(out)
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
    let ss = disk
        .get("partition_table")
        .and_then(|t| u(t, "sector_size"))
        .unwrap_or(512);
    if !(512..=65536).contains(&ss) || !ss.is_power_of_two() {
        return Err(format!("sector size {ss} isn't a power of two in 512..=65536"));
    }
    let mut out = Vec::new();
    for p in disk
        .get("partitions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|p| p.get("esp_image").is_some())
    {
        let n = u(p, "number").unwrap_or(0);
        let start = u(p, "start_lba")
            .unwrap_or(0)
            .checked_mul(ss)
            .ok_or("ESP start_lba overflows byte offset")?;
        let len = u(p, "size_bytes")
            .or_else(|| u(p, "sectors").and_then(|x| x.checked_mul(ss)))
            .ok_or(format!("partition {n}'s esp_image: the partition has no size"))?;
        if len % ss != 0 {
            return Err(format!(
                "partition {n}'s esp_image: the partition ({len} bytes) isn't whole {ss}-byte sectors"
            ));
        }
        if len > ESP_ZERO_MAX {
            return Err(format!(
                "partition {n}'s esp_image: the partition ({len} bytes) is bigger than an imaged ESP can be ({ESP_ZERO_MAX})"
            ));
        }
        if start == 0 || start.checked_add(len).is_none_or(|end| end > size) {
            return Err(format!(
                "partition {n}'s esp_image: the partition ({start}+{len} bytes) overlaps the table or exceeds device size"
            ));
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
    if ss == 0 || ZERO_STEP as u64 % ss != 0 {
        return Err(format!("{dev}: sector size {ss} doesn't divide a zeroing write"));
    }
    if let Some((off, len)) = zeros
        .iter()
        .copied()
        .chain(writes.iter().map(|(o, b)| (*o, b.len() as u64)))
        .find(|(o, l)| o % ss != 0 || l % ss != 0)
    {
        return Err(format!(
            "{dev}: a write of {len} bytes at {off} isn't whole {ss}-byte sectors"
        ));
    }
    if !zeros.is_empty() {
        let buf = vec![0u8; ZERO_STEP];
        for &(at, len) in zeros {
            let mut off = 0u64;
            while off < len {
                let n = (len - off).min(ZERO_STEP as u64) as usize;
                f.write_all_at(&buf[..n], at + off).map_err(|e| {
                    format!("{dev}: zeroing {n} bytes at {} (an imaged ESP): {e}", at + off)
                })?;
                off += n as u64;
            }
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
/// (std's `InvalidInput` and Unsupported).  ENOTSUP/EOPNOTSUPP is Unsupported
/// too (1.85.1's std called it Uncategorized, 1.94.1's doesn't).  Its writes
/// are done (`write_all_at` returned), so that one is let go; any other error
/// (EIO) is the table not reaching the disk.
pub(crate) fn sync_unsupported(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported
    )
}

pub fn main(args: &[String]) -> u8 {
    let [layout, disk, dev, size] = args else {
        eprintln!("usage: bko-holt write-table LAYOUT DISK DEVICE SIZE_BYTES");
        return 2;
    };
    let run = || -> Result<(), String> {
        let text =
            crate::bytes::read_to_string_bounded(std::path::Path::new(layout), crate::LAYOUT_MAX)
                .map_err(|e| format!("{layout}: {e}"))?;
        let v = crate::json::parse(&text).map_err(|e| format!("{layout}: {e:?}"))?;
        let d = v
            .at(&["storage", "disks"])
            .and_then(Value::as_array)
            .and_then(|a| {
                a.iter()
                    .find(|x| s(x, "name").as_deref() == Some(disk.as_str()))
            })
            .ok_or(format!("the layout has no disk {disk}"))?;
        // auto: found by reading (Haiku's raw disks report no size).
        let size: u64 = if size == "auto" {
            crate::other::haiku::probe_size(std::path::Path::new(dev))
                .ok_or(format!("{dev}: can't tell its size"))?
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
        // File's flush does nothing: sync_all is what puts the table on
        // the disk, so its error is the write's (the cache took the writes,
        // the disk failed them), and the partition stage mustn't go on.
        match f.sync_all() {
            Err(e) if !sync_unsupported(&e) => Err(format!("{dev}: sync: {e}")),
            _ => Ok(()),
        }
    };
    match run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("bko-holt write-table: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::MemSource;
    use crate::parttable::{Table, read_table};

    /// A device in memory that records each write's (offset, length).
    struct Recorder {
        img: Vec<u8>,
        log: Vec<(u64, usize)>,
    }

    impl WriteAt for Recorder {
        fn write_all_at(&mut self, b: &[u8], off: u64) -> std::io::Result<()> {
            self.log.push((off, b.len()));
            self.img[off as usize..off as usize + b.len()].copy_from_slice(b);
            Ok(())
        }
    }

    /// WRITES onto a zeroed device of SIZE bytes, through `write_to` (so
    /// each is whole 512-byte sectors at least).
    fn apply(writes: &[(u64, Vec<u8>)], size: usize) -> Vec<u8> {
        let mut r = Recorder {
            img: vec![0u8; size],
            log: vec![],
        };
        write_to(&mut r, "mem", 512, &[], writes).unwrap();
        r.img
    }

    const GPT: &str = r#"{"name": "vtbd0", "size_bytes": 16777216, "partition_table": {"type": "gpt", "sector_size": 512, "disk_guid": "d837c5f1-d686-11f1-83e1-03e680c1a8f0", "first_usable_lba": 40, "last_usable_lba": 32727, "entry_count": 128, "entry_size": 128,
      "protective_mbr": {"entries": [{"number": 1, "start_lba": 1, "sectors": 32767, "type": "0xee", "bootable": true, "uuid": "00000000-01"}]}},
      "boot_code": {"kind": "freebsd-pmbr", "code_b64": "/DHAjsCO2I7Q"},
      "partitions": [
        {"number": 1, "start_lba": 40, "end_lba": 1063, "sectors": 1024, "size_bytes": 524288, "type": "83bd6b9d-7f41-11dc-be0b-001560b84f0f", "uuid": "d837c62b-d686-11f1-83e1-03e680c1a8f0", "partlabel": "gptboot0", "attributes": "0x0000000000000000", "boot_code": {"image_b64": "QlRY"}},
        {"number": 3, "start_lba": 2048, "end_lba": 32727, "sectors": 30680, "size_bytes": 15708160, "type": "516e7cba-6ecf-11d6-8ff8-00022d09712b", "uuid": "d8380a2b-d686-11f1-83e1-03e680c1a8f0", "partlabel": "zfs0", "attributes": "0x0000000000000004"}]}"#;

    #[test]
    fn gpt_round_trip() {
        let d = crate::json::parse(GPT).unwrap();
        for size in [16_777_216_usize, 16_777_216 + (1 << 20)] {
            let img = apply(&plan(&d, size as u64).unwrap(), size);
            let Some(Table::Gpt { pmbr, gpt }) = read_table(&MemSource(img.clone()), 512) else {
                panic!("no GPT")
            };
            assert!(gpt.primary_ok);
            assert_eq!(gpt.backup, crate::parttable::GptBackup::Ok);
            assert_eq!(gpt.disk_guid, "d837c5f1-d686-11f1-83e1-03e680c1a8f0");
            assert_eq!(gpt.first_usable_lba, 40);
            // The source's 40-sector tail kept: on the bigger device the
            // last usable LBA moves by the growth.
            assert_eq!(
                gpt.last_usable_lba,
                32727 + (size as u64 - 16_777_216) / 512
            );
            assert_eq!(gpt.backup_lba, size as u64 / 512 - 1);
            assert_eq!(gpt.parts.len(), 2);
            let p = &gpt.parts[0];
            assert_eq!(
                (p.number, p.first_lba, p.last_lba, p.name.as_str()),
                (1, 40, 1063, "gptboot0")
            );
            assert_eq!(p.type_guid, "83bd6b9d-7f41-11dc-be0b-001560b84f0f");
            assert_eq!(p.uuid, "d837c62b-d686-11f1-83e1-03e680c1a8f0");
            assert_eq!(gpt.parts[1].attributes, 4);
            assert_eq!(pmbr.parts[0].ptype, 0xee);
            assert_eq!(pmbr.parts[0].boot_flag, 0x80);
            assert_eq!(u64::from(pmbr.parts[0].sectors), size as u64 / 512 - 1);
            assert_eq!(
                &img[0..9],
                &[0xfc, 0x31, 0xc0, 0x8e, 0xc0, 0x8e, 0xd8, 0x8e, 0xd0]
            );
            assert_eq!(&img[40 * 512..40 * 512 + 3], b"BTX");
        }
        assert!(plan(&d, 8 << 20).unwrap_err().contains("smaller"));
    }

    /// illumos' EFI label (oi2610's, BackShot2 case `oi2610-0ca64b880c84b351`):
    /// 9 entries, yet 33 sectors between its last usable LBA and the backup
    /// header.  On a bigger device the last usable LBA moves by exactly the
    /// growth, that tail kept, not cut to the 9 entries' 3 sectors.
    #[test]
    fn an_illumos_label_keeps_its_tail_on_a_bigger_device() {
        // A sparse image: the head and tail in place, zeros between.
        struct Sparse(Vec<u8>, Vec<u8>, u64);
        impl crate::bytes::ByteSource for Sparse {
            fn size(&self) -> u64 {
                self.2
            }
            fn read_at(&self, off: u64, len: usize) -> Vec<u8> {
                let tail_at = self.2 - self.1.len() as u64;
                (off..(off + len as u64).min(self.2))
                    .map(|at| {
                        if at < self.0.len() as u64 {
                            self.0[at as usize]
                        } else if at >= tail_at {
                            self.1[(at - tail_at) as usize]
                        } else {
                            0
                        }
                    })
                    .collect()
            }
        }
        let src: u64 = 17_179_869_184; // 33554432 sectors
        let d = crate::json::parse(&format!(
            r#"{{"name": "c2t0d0", "size_bytes": {src}, "partition_table": {{"type": "gpt", "sector_size": 512, "disk_guid": "5de9e518-b474-6f45-8c55-dececc8817ec", "first_usable_lba": 34, "last_usable_lba": 33554398, "entry_count": 9, "entry_size": 128,
              "protective_mbr": {{"entries": [{{"number": 1, "start_lba": 1, "sectors": 33554431, "type": "0xee", "uuid": "00000000-01"}}]}}}},
              "partitions": [
                {{"number": 1, "start_lba": 256, "end_lba": 524543, "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "uuid": "11111111-2222-4333-8444-555555555555", "partlabel": "loader"}},
                {{"number": 2, "start_lba": 524544, "end_lba": 33538014, "type": "6a898cc3-1dd2-11b2-99a6-080020736631", "uuid": "66666666-7777-4888-9999-aaaaaaaaaaaa", "partlabel": "zfs"}},
                {{"number": 9, "start_lba": 33538015, "end_lba": 33554398, "type": "6a945a3b-1dd2-11b2-99a6-080020736631", "uuid": "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff"}}]}}"#
        ))
        .unwrap();
        let grow: u64 = 507_788_800; // the case's target_size edit
        let read = |size: u64| {
            // Only the head and the tail: the device is sparse in between.
            let w = plan(&d, size).unwrap();
            let mut head = vec![0u8; 64 << 10];
            let mut tail = vec![0u8; 64 << 10];
            let tail_at = size - tail.len() as u64;
            for (off, b) in &w {
                if *off < head.len() as u64 {
                    head[*off as usize..*off as usize + b.len()].copy_from_slice(b);
                } else {
                    let o = (off - tail_at) as usize;
                    tail[o..o + b.len()].copy_from_slice(b);
                }
            }
            let Some(Table::Gpt { gpt, .. }) = read_table(&Sparse(head, tail, size), 512) else {
                panic!("no GPT")
            };
            assert!(gpt.primary_ok);
            assert_eq!(gpt.backup, crate::parttable::GptBackup::Ok);
            (gpt.last_usable_lba, gpt.backup_lba)
        };
        assert_eq!(read(src), (33_554_398, 33_554_431));
        assert_eq!(
            read(src + grow),
            (33_554_398 + grow / 512, 33_554_431 + grow / 512)
        );
        // One sector more (case oi2610-bios-a2b3d5fe76c6d6ad): one more.
        assert_eq!(read(src + 512), (33_554_399, 33_554_432));
    }

    /// `gpt_last_kept`, the rule's edges: the source's tail to its backup
    /// header kept, never less than the backup's own entries and header.
    #[test]
    fn gpt_last_kept_keeps_the_sources_tail() {
        let (src, big) = (32_768u64, 40_960u64);
        // sfdisk's or parted's 33 (32 entry sectors and the header): as
        // before this rule, the backup entries' start.
        assert_eq!(gpt_last_kept(src, Some(src - 34), Some(src - 1), big, 32), big - 34);
        // FreeBSD's 4 KiB-aligned end (ghostbsd26-af1ea92d38c793c9,
        // freebsd15-1401ca62724b2d49): 40, kept.
        assert_eq!(gpt_last_kept(src, Some(32_727), Some(src - 1), big, 32), 32_727 + 8192);
        // illumos' 9 entries (3 sectors) with 33 of tail: 33, not 4.
        assert_eq!(gpt_last_kept(src, Some(src - 34), None, big, 3), big - 34);
        // No last usable LBA: the least tail.
        assert_eq!(gpt_last_kept(src, None, None, big, 32), big - 34);
        // A last usable LBA in the backup entries, or past the disk: the
        // least tail, never past where the target's backup entries start.
        for l in [src - 20, src - 1, src, u64::MAX] {
            assert_eq!(gpt_last_kept(src, Some(l), Some(src - 1), big, 32), big - 34, "{l}");
        }
        // A backup header short of the disk's end (a disk grown without
        // moving its GPT): the tail is measured to it, the room past it the
        // target's, as before this rule.
        assert_eq!(
            gpt_last_kept(src, Some(16_384 - 41), Some(16_383), big, 32),
            big - 41
        );
        // A backup header the dump can't vouch for (not past the last
        // usable LBA, or off the disk): the disk's last sector.
        for b in [100, 32_727, src, u64::MAX] {
            assert_eq!(gpt_last_kept(src, Some(32_727), Some(b), big, 32), 32_727 + 8192, "{b}");
        }
        // 4096-byte sectors: 4 entry sectors, a tail of 5 at least.
        assert_eq!(gpt_last_kept(4096, Some(4090), Some(4095), 8192, 4), 8186);
        assert_eq!(gpt_last_kept(4096, Some(4086), Some(4095), 8192, 4), 8182);
    }

    /// A hybrid MBR's entries go back slot for slot (audit cmds-4, fit-1):
    /// type, active flag, start, length and the recorded CHS bytes, an
    /// empty slot left empty, CHS computed where the dump has none; on a
    /// bigger device only an 0xEE entry that reached the source's end
    /// follows the device's; an extended entry is left out.
    #[test]
    fn a_hybrid_mbr_goes_back_slot_for_slot() {
        let pm = crate::json::parse(
            r#"[{"number": 1, "start_lba": 2048, "sectors": 20480, "type": "0x0c", "bootable": true, "chs_start": "202100", "chs_end": "fe3f05"},
                {"number": 2, "start_lba": 1, "sectors": 2047, "type": "0xee", "bootable": false, "chs_start": "000200", "chs_end": "1f2000"},
                {"number": 4, "start_lba": 22528, "sectors": 100, "type": "0x83", "bootable": false}]"#,
        )
        .unwrap();
        let pm = pm.as_array().unwrap();
        let le = |n: u32| n.to_le_bytes();
        let entry = |boot: u8, c0: [u8; 3], ty: u8, c1: [u8; 3], start: u32, n: u32| {
            let mut e = vec![boot];
            e.extend(c0);
            e.push(ty);
            e.extend(c1);
            e.extend(le(start));
            e.extend(le(n));
            e
        };
        let a = pmbr_area(pm, 32768, 32768);
        assert!(a.left_out.is_empty(), "{:?}", a.left_out);
        assert_eq!(a.bytes[0..16], entry(0x80, [0x20, 0x21, 0], 0x0c, [0xfe, 0x3f, 5], 2048, 20480)[..]);
        assert_eq!(a.bytes[16..32], entry(0, [0, 2, 0], 0xee, [0x1f, 0x20, 0], 1, 2047)[..]);
        assert_eq!(a.bytes[32..48], [0u8; 16]);
        assert_eq!(a.bytes[48..64], entry(0, chs(22528), 0x83, chs(22627), 22528, 100)[..]);
        // A bigger device: the 0xEE entry didn't reach the end, so stays.
        assert_eq!(pmbr_area(pm, 32768, 65536).bytes, a.bytes);
        // One that did reaches the new end, its CHS end with it.
        let whole = crate::json::parse(
            r#"[{"number": 1, "start_lba": 1, "sectors": 32767, "type": "0xee", "chs_start": "000200", "chs_end": "ffffff"},
                {"number": 3, "start_lba": 2048, "sectors": 8, "type": "0x05", "extended": true}]"#,
        )
        .unwrap();
        let b = pmbr_area(whole.as_array().unwrap(), 32768, 65536);
        assert_eq!(b.bytes[0..16], entry(0, [0, 2, 0], 0xee, chs(65535), 1, 65535)[..]);
        assert_eq!(b.bytes[32..48], [0u8; 16]);
        assert_eq!(b.left_out, vec!["entry 3 (type 0x05, an extended partition)"]);
        // The same size: the source's own figures, all of them.
        let c = pmbr_area(whole.as_array().unwrap(), 32768, 32768);
        assert_eq!(c.bytes[0..16], entry(0, [0, 2, 0], 0xee, [0xff; 3], 1, 32767)[..]);
        // Past CHS's reach on both disks, the recorded CHS end stays.
        let past = crate::json::parse(
            r#"[{"number": 1, "start_lba": 1, "sectors": 19999999, "type": "0xee", "chs_start": "000200", "chs_end": "feffff"}]"#,
        )
        .unwrap();
        let d = pmbr_area(past.as_array().unwrap(), 20_000_000, 40_000_000);
        assert_eq!(d.bytes[5..8], [0xfe, 0xff, 0xff]);
        assert_eq!(d.bytes[12..16], le(39_999_999));
    }

    /// write-table writes the hybrid MBR beside the GPT as the dump has it.
    #[test]
    fn write_table_keeps_a_hybrid_mbr() {
        let hy = GPT.replace(
            r#""entries": [{"number": 1, "start_lba": 1, "sectors": 32767, "type": "0xee", "bootable": true, "uuid": "00000000-01"}]"#,
            r#""entries": [{"number": 1, "start_lba": 2048, "sectors": 30680, "type": "0xa5", "bootable": true, "uuid": "00000000-01", "chs_start": "012233", "chs_end": "445566"},
                           {"number": 3, "start_lba": 1, "sectors": 32767, "type": "0xee", "bootable": false, "uuid": "00000000-03"}]"#,
        );
        assert_ne!(hy, GPT);
        let d = crate::json::parse(&hy).unwrap();
        let img = apply(&plan(&d, 16_777_216).unwrap(), 16_777_216);
        let Some(Table::Gpt { pmbr, gpt }) = read_table(&MemSource(img.clone()), 512) else {
            panic!("no GPT")
        };
        assert_eq!(gpt.parts.len(), 2);
        let got: Vec<_> = pmbr
            .parts
            .iter()
            .map(|p| (p.number, p.boot_flag, p.ptype, p.start, p.sectors, p.chs))
            .collect();
        assert_eq!(
            got,
            vec![
                (1, 0x80, 0xa5, 2048, 30680, [1, 0x22, 0x33, 0x44, 0x55, 0x66]),
                (3, 0, 0xee, 1, 32767, {
                    let (a, b) = (chs(1), chs(32767));
                    [a[0], a[1], a[2], b[0], b[1], b[2]]
                }),
            ]
        );
        assert_eq!(&img[462..478], &[0u8; 16]);
    }

    #[test]
    fn mbr_round_trip() {
        let d = crate::json::parse(r#"{"name": "wd0", "size_bytes": 8392704, "partition_table": {"type": "dos", "sector_size": 512, "disk_signature": "1234abcd"},
          "partitions": [{"number": 1, "start_lba": 63, "sectors": 16321, "type": "0xa6", "bootable": true}, {"number": 4, "start_lba": 16384, "sectors": 8, "type": "0x83"}]}"#).unwrap();
        let img = apply(&plan(&d, 8_392_704).unwrap(), 8_392_704);
        let Some(Table::Mbr(m)) = read_table(&MemSource(img), 512) else {
            panic!("no MBR")
        };
        assert_eq!(m.disk_signature, 0x1234_abcd);
        assert_eq!(
            m.parts
                .iter()
                .map(|p| (p.number, p.ptype, p.start, p.sectors, p.boot_flag))
                .collect::<Vec<_>>(),
            vec![(1, 0xa6, 63, 16321, 0x80), (4, 0x83, 16384, 8, 0)]
        );
        assert_eq!(
            guid_bytes("c12a7328-f81f-11d2-ba4b-00a0c93ec93b").unwrap()[..4],
            [0x28, 0x73, 0x2a, 0xc1]
        );
    }

    #[test]
    fn hostile_and_malformed_tables_return_err_without_panic() {
        for (js, sz) in [
            (
                r#"{"partition_table": {"type": "gpt", "sector_size": 0, "disk_guid": "d837c5f1-d686-11f1-83e1-03e680c1a8f0"}}"#,
                1 << 20,
            ),
            (
                r#"{"partition_table": {"type": "gpt", "sector_size": 513, "disk_guid": "d837c5f1-d686-11f1-83e1-03e680c1a8f0"}}"#,
                1 << 20,
            ),
            (
                r#"{"partition_table": {"type": "gpt", "sector_size": 512, "disk_guid": "d837c5f1-d686-11f1-83e1-03e680c1a8f0", "entry_count": 1000000000}}"#,
                1 << 20,
            ),
            (
                r#"{"partition_table": {"type": "gpt", "sector_size": 512, "disk_guid": "d837c5f1-d686-11f1-83e1-03e680c1a8f0", "entry_size": 24}}"#,
                1 << 20,
            ),
            (
                r#"{"size_bytes": 1024, "partition_table": {"type": "gpt", "sector_size": 512, "disk_guid": "d837c5f1-d686-11f1-83e1-03e680c1a8f0"}}"#,
                1024,
            ),
            (
                r#"{"size_bytes": 1048576, "partition_table": {"type": "gpt", "sector_size": 512, "disk_guid": "d837c5f1-d686-11f1-83e1-03e680c1a8f0"}, "partitions": [{"number": 1, "start_lba": 0, "sectors": 0, "type": "83bd6b9d-7f41-11dc-be0b-001560b84f0f", "uuid": "d837c62b-d686-11f1-83e1-03e680c1a8f0"}]}"#,
                1_048_576,
            ),
            (
                r#"{"size_bytes": 8192, "partition_table": {"type": "dos", "sector_size": 512}, "boot_code": {"gap_b64": "QlRY"}, "partitions": [{"number": 1, "start_lba": 1, "sectors": 8, "type": "0x83"}]}"#,
                8192,
            ),
            (
                r#"{"size_bytes": 8192, "partition_table": {"type": "dos", "sector_size": 512}, "partitions": [{"number": 1, "start_lba": 1, "sectors": 2, "size_bytes": 1024, "type": "0xef", "esp_image": [{"offset": 2048, "b64": "QlRY"}]}]}"#,
                8192,
            ),
        ] {
            let v = crate::json::parse(js).unwrap();
            assert!(plan(&v, sz).is_err(), "accepted: {js}");
        }
    }

    /// OG4 C-LOAD (4Kn): a GPT on 4096-byte logical sectors.  The protective
    /// MBR at byte 0, the primary header at LBA 1 (byte 4096), its entries at
    /// LBA 2, 128 x 128-byte entries in 4 sectors so the first usable LBA is
    /// 6, the backup header at the device's last LBA and its entries the 4
    /// sectors before it.  parttable reads it back at 4096 to the input.
    #[test]
    fn gpt_on_4096_byte_sectors_round_trips() {
        const SS: u64 = 4096;
        let size: u64 = 64 << 20; // 16384 sectors
        let total = size / SS;
        let js = format!(
            r#"{{"name": "nvme0n1", "size_bytes": {size}, "partition_table": {{"type": "gpt", "sector_size": 4096, "disk_guid": "0a1b2c3d-4e5f-4061-8293-a4b5c6d7e8f9", "first_usable_lba": 6, "last_usable_lba": {last}, "entry_count": 128, "entry_size": 128}},
              "partitions": [
                {{"number": 1, "start_lba": 256, "end_lba": 2303, "sectors": 2048, "size_bytes": 8388608, "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "uuid": "11111111-2222-4333-8444-555555555555", "partlabel": "EFI System Partition"}},
                {{"number": 2, "start_lba": 2304, "end_lba": {last}, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "uuid": "66666666-7777-4888-9999-aaaaaaaaaaaa", "partlabel": "root", "attributes": "0x8000000000000000"}}]}}"#,
            last = total - 6
        );
        let d = crate::json::parse(&js).unwrap();
        let w = plan(&d, size).unwrap();
        // Where each write goes, in bytes.
        let offs: Vec<(u64, usize)> = w.iter().map(|(o, b)| (*o, b.len())).collect();
        assert_eq!(
            offs,
            vec![
                (0, 4096),
                (SS, 4096),
                (2 * SS, 4 * 4096),
                ((total - 5) * SS, 4 * 4096),
                ((total - 1) * SS, 4096),
            ]
        );
        let img = apply(&w, size as usize);
        assert_eq!(&img[510..512], &[0x55, 0xaa], "pMBR signature at byte 510");
        assert_eq!(&img[4096..4104], b"EFI PART", "primary header at byte 4096");
        assert_eq!(
            &img[((total - 1) * SS) as usize..((total - 1) * SS) as usize + 8],
            b"EFI PART",
            "backup header at the last LBA"
        );
        // The 512-byte reading finds no GPT at byte 512.
        assert!(!matches!(
            read_table(&MemSource(img.clone()), 512),
            Some(Table::Gpt { .. })
        ));
        let Some(Table::Gpt { pmbr, gpt }) = read_table(&MemSource(img), SS) else {
            panic!("no GPT at 4096")
        };
        assert!(gpt.primary_ok);
        assert_eq!(gpt.backup, crate::parttable::GptBackup::Ok);
        assert_eq!(
            (
                gpt.my_lba,
                gpt.alternate_lba,
                gpt.entries_lba,
                gpt.backup_lba
            ),
            (1, total - 1, 2, total - 1)
        );
        assert_eq!((gpt.first_usable_lba, gpt.last_usable_lba), (6, total - 6));
        assert_eq!(gpt.disk_guid, "0a1b2c3d-4e5f-4061-8293-a4b5c6d7e8f9");
        assert_eq!(
            gpt.parts
                .iter()
                .map(|p| (
                    p.number,
                    p.first_lba,
                    p.last_lba,
                    p.type_guid.as_str(),
                    p.uuid.as_str(),
                    p.name.as_str(),
                    p.attributes
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    1,
                    256,
                    2303,
                    "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
                    "11111111-2222-4333-8444-555555555555",
                    "EFI System Partition",
                    0
                ),
                (
                    2,
                    2304,
                    total - 6,
                    "0fc63daf-8483-4772-8e79-3d69d8477de4",
                    "66666666-7777-4888-9999-aaaaaaaaaaaa",
                    "root",
                    1 << 63
                ),
            ]
        );
        // The protective entry covers the disk in 4096-byte sectors.
        assert_eq!(pmbr.parts[0].ptype, 0xee);
        assert_eq!(
            (pmbr.parts[0].start, u64::from(pmbr.parts[0].sectors)),
            (1, total - 1)
        );
        // A bigger device: the backup moves to its new last 4096-byte LBA.
        let big = size + (8 << 20);
        let img = apply(&plan(&d, big).unwrap(), big as usize);
        let Some(Table::Gpt { gpt, .. }) = read_table(&MemSource(img), SS) else {
            panic!("no GPT on the bigger device")
        };
        assert_eq!(gpt.backup_lba, big / SS - 1);
        assert_eq!(gpt.last_usable_lba, big / SS - 6);
        assert_eq!(gpt.backup, crate::parttable::GptBackup::Ok);
        // A partition inside the 4096-unit metadata (LBA 5 < 6) is refused.
        let bad = js.replace(r#""start_lba": 256"#, r#""start_lba": 5"#);
        assert!(
            plan(&crate::json::parse(&bad).unwrap(), size)
                .unwrap_err()
                .contains("overlaps GPT metadata")
        );
    }

    /// OG4 C-LOAD (4Kn): a DOS table on 4096-byte sectors: one 4096-byte
    /// sector at byte 0, its entries in 4096-byte units, read back at 4096.
    #[test]
    fn dos_on_4096_byte_sectors_round_trips() {
        let size: u64 = 32 << 20; // 8192 sectors
        let d = crate::json::parse(&format!(
            r#"{{"name": "sda", "size_bytes": {size}, "partition_table": {{"type": "dos", "sector_size": 4096, "disk_signature": "0xcafe4096"}},
              "partitions": [{{"number": 1, "start_lba": 256, "sectors": 2048, "type": "0x83", "bootable": true}}, {{"number": 2, "start_lba": 2304, "sectors": 5888, "type": "0x8e"}}]}}"#
        ))
        .unwrap();
        let w = plan(&d, size).unwrap();
        assert_eq!(
            w.iter().map(|(o, b)| (*o, b.len())).collect::<Vec<_>>(),
            vec![(0, 4096)]
        );
        let img = apply(&w, size as usize);
        let Some(Table::Mbr(m)) = read_table(&MemSource(img), 4096) else {
            panic!("no MBR at 4096")
        };
        assert_eq!(m.disk_signature, 0xcafe_4096);
        assert_eq!(
            m.parts
                .iter()
                .map(|p| (p.number, p.ptype, p.start, p.sectors, p.boot_flag))
                .collect::<Vec<_>>(),
            vec![(1, 0x83, 256, 2048, 0x80), (2, 0x8e, 2304, 5888, 0)]
        );
        // The end is checked in 4096-byte sectors: one past it is refused.
        let over = crate::json::parse(&format!(
            r#"{{"size_bytes": {size}, "partition_table": {{"type": "dos", "sector_size": 4096}},
              "partitions": [{{"number": 1, "start_lba": 256, "sectors": 7937, "type": "0x83"}}]}}"#
        ))
        .unwrap();
        assert!(plan(&over, size).unwrap_err().contains("exceeds device"));
    }

    /// OG4 C-LOAD (H7-09): an ESP the dump kept as its bytes (`esp_image`,
    /// as alpinebsd's 0xf0 one: the corpus's own bytes are redacted) goes
    /// back whole with the table, its boot sector first, so the BPB's media
    /// byte (offset 21) is the source's 0xf0 with no mkfs to choose another;
    /// a chunk further in lands at its offset, on 4096-byte sectors too.
    #[test]
    fn an_imaged_esp_goes_back_with_its_media_byte() {
        for ss in [512u64, 4096] {
            let mut bs = vec![0u8; ss as usize];
            bs[0..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
            bs[3..11].copy_from_slice(b"NetBSD  ");
            bs[11..13].copy_from_slice(&(ss as u16).to_le_bytes());
            bs[21] = 0xf0;
            bs[510] = 0x55;
            bs[511] = 0xaa;
            let fat = [0xf0u8, 0xff, 0xff, 0x0f];
            let size = 32u64 << 20;
            let (start, sectors) = (1024 * 1024 / ss, 8 * 1024 * 1024 / ss);
            let d = crate::json::parse(&format!(
                r#"{{"size_bytes": {size}, "partition_table": {{"type": "dos", "sector_size": {ss}}},
                  "partitions": [{{"number": 1, "start_lba": {start}, "sectors": {sectors}, "type": "0xef",
                    "content": {{"type": "vfat", "media": "0xf0", "bytes_per_sector": {ss}}},
                    "esp_image": [{{"offset": 0, "b64": "{}"}}, {{"offset": {}, "b64": "{}"}}]}}]}}"#,
                crate::bytes::base64(&bs),
                32 * ss,
                crate::bytes::base64(&fat)
            ))
            .unwrap();
            let img = apply(&plan(&d, size).unwrap(), size as usize);
            let at = (start * ss) as usize;
            assert_eq!(img[at + 21], 0xf0, "{ss}: the BPB's media byte");
            assert_eq!(&img[at..at + ss as usize], &bs[..], "{ss}");
            // The FAT's first entry carries the media byte too.
            let f = at + 32 * ss as usize;
            assert_eq!(&img[f..f + 4], &fat, "{ss}");
        }
    }

    /// An imaged ESP (`esp_image`: only the source's non-zero 512-byte
    /// runs) goes onto a target full of old bytes: write-table zeroes the
    /// partition's whole span first, so the gaps between the runs come
    /// back as the source's zeros, not as stale FAT sectors, and the
    /// partition ends byte-identical to the source's; the bytes past its
    /// end are left alone.  The chunks are the dump's own (other::esp_image
    /// of the source), the span bigger than one zeroing write and not a
    /// whole number of them, on 512- and 4096-byte sectors, through
    /// write-table's own main.
    #[test]
    fn an_imaged_esp_over_junk_ends_as_the_source() {
        use crate::json::Obj;
        for ss in [512u64, 4096] {
            let size = 16u64 << 20;
            let start = (1 << 20) / ss;
            let sectors = (3 << 20) / ss + 3;
            let (at, len) = ((start * ss) as usize, (sectors * ss) as usize);
            // The source disk: an ESP of a boot sector, a FAT, a directory
            // and file data among zeros, and its last sector not zero.
            let mut src = vec![0u8; size as usize];
            let esp = &mut src[at..at + len];
            esp[0..3].copy_from_slice(&[0xeb, 0x3c, 0x90]);
            esp[3..11].copy_from_slice(b"BSD4.4  ");
            esp[510] = 0x55;
            esp[511] = 0xaa;
            esp[1024..1028].copy_from_slice(&[0xf8, 0xff, 0xff, 0x0f]);
            esp[5000..5100].fill(0x41);
            esp[(1 << 20) + 7..(1 << 20) + 300].fill(0x42);
            esp[len - 3] = 0x43;
            let mut json = Obj::new();
            json.put("type", crate::parttable::ESP);
            let f = crate::other::Found {
                name: "vtbd0p1".into(),
                number: 1,
                start: start * ss,
                size: len as u64,
                json,
                contents: vec![],
            };
            let mut extra = Obj::new();
            crate::other::esp_image(&MemSource(src.clone()), &f, &[], &mut extra);
            let img = extra.build();
            let chunks = img.get("esp_image").expect("an esp_image");
            let d = crate::json::parse(&format!(
                r#"{{"name": "vtbd0", "size_bytes": {size}, "partition_table": {{"type": "dos", "sector_size": {ss}}},
                  "partitions": [{{"number": 1, "start_lba": {start}, "sectors": {sectors}, "size_bytes": {len}, "type": "0xef",
                    "content": {{"type": "vfat"}}, "esp_image": {}}}]}}"#,
                chunks.compact()
            ))
            .unwrap();
            assert_eq!(zero_spans(&d, size).unwrap(), vec![(at as u64, len as u64)]);
            let t = crate::testutil::TempDir::new("writetable-esp");
            let dev = t.path().join("dev");
            let junk: Vec<u8> = (0..size).map(|i| (i % 251) as u8 | 1).collect();
            std::fs::write(&dev, &junk).unwrap();
            let layout = t.path().join("layout.json");
            std::fs::write(
                &layout,
                format!(r#"{{"storage": {{"disks": [{}]}}}}"#, d.compact()),
            )
            .unwrap();
            let arg = |p: &std::path::Path| p.to_string_lossy().into_owned();
            assert_eq!(
                main(&[arg(&layout), "vtbd0".into(), arg(&dev), size.to_string()]),
                0,
                "{ss}"
            );
            let out = std::fs::read(&dev).unwrap();
            assert!(out[at..at + len] == src[at..at + len], "{ss}: the ESP isn't the source's");
            assert!(out[at + len..] == junk[at + len..], "{ss}: past the ESP");
            assert!(out[ss as usize..at] == junk[ss as usize..at], "{ss}: before the ESP");
        }
    }

    /// The spans write-table zeroes: only an imaged ESP's (an empty image,
    /// an all-zero ESP, included), whole; one with no size, bigger than an
    /// imaged ESP can be, or past the device's end is refused.
    #[test]
    fn zero_spans_are_the_imaged_esps_only() {
        let disk = |parts: &str| {
            crate::json::parse(&format!(
                r#"{{"size_bytes": 8388608, "partition_table": {{"type": "gpt", "sector_size": 512}}, "partitions": [{parts}]}}"#
            ))
            .unwrap()
        };
        let d = disk(
            r#"{"number": 1, "start_lba": 40, "sectors": 100, "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"},
               {"number": 2, "start_lba": 140, "sectors": 200, "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "esp_image": []},
               {"number": 3, "start_lba": 340, "size_bytes": 4096, "sectors": 8, "type": "0xef", "esp_image": [{"offset": 0, "b64": "QlRY"}]}"#,
        );
        assert_eq!(
            zero_spans(&d, 8 << 20).unwrap(),
            vec![(140 * 512, 200 * 512), (340 * 512, 4096)]
        );
        assert!(zero_spans(&disk(""), 8 << 20).unwrap().is_empty());
        for (p, why) in [
            (r#"{"number": 1, "start_lba": 40, "esp_image": []}"#, "no size"),
            (
                r#"{"number": 1, "start_lba": 40, "sectors": 8388609, "esp_image": []}"#,
                "bigger than an imaged ESP",
            ),
            (
                r#"{"number": 1, "start_lba": 16000, "sectors": 400, "esp_image": []}"#,
                "exceeds device size",
            ),
            (r#"{"number": 1, "start_lba": 0, "sectors": 4, "esp_image": []}"#, "overlaps the table"),
        ] {
            let e = zero_spans(&disk(p), 8 << 20).unwrap_err();
            assert!(e.contains(why), "{p}: {e}");
        }
    }

    /// A FreeBSD raw disk device takes only whole sectors (EINVAL
    /// otherwise): an imaged ESP's 512-byte runs go on in whole `ss`-byte
    /// sectors, two runs sharing one 4096-byte sector merged into one write
    /// with the source's zeros between them, never a chunk padded by
    /// itself; so does a GRUB gap that ends inside a sector.  Every write
    /// write_to issues (zeros, table, ESP, gap) is whole sectors, on 512-
    /// and 4096-byte sectors, and over a target full of old bytes the ESP
    /// ends byte-identical to the source's, the bytes past it untouched.
    #[test]
    fn an_imaged_esp_goes_on_in_whole_sectors() {
        use crate::json::Obj;
        for ss in [512u64, 4096] {
            let size = 8u64 << 20;
            let start = (1 << 20) / ss;
            let len = 2u64 << 20;
            let at = (start * ss) as usize;
            // Runs: two sharing the first 4096-byte sector (a zero block
            // between), one ending a sector and one starting the next,
            // one alone deep in, one across the producer's 1 MiB step, and
            // the partition's last block.
            let mut src = vec![0u8; size as usize];
            let esp = &mut src[at..at + len as usize];
            for (o, n, v) in [
                (0usize, 512usize, 0x11u8),
                (1024, 1024, 0x22),
                (2 * 4096 - 512, 512, 0x33),
                (2 * 4096, 512, 0x44),
                (40960 + 1536, 512, 0x55),
                ((1 << 20) - 512, 1024, 0x66),
                (len as usize - 512, 512, 0x77),
            ] {
                esp[o..o + n].fill(v);
                esp[o + 7] = 0; // not all one byte
            }
            let mut json = Obj::new();
            json.put("type", crate::parttable::ESP);
            let f = crate::other::Found {
                name: "da0p1".into(),
                number: 1,
                start: start * ss,
                size: len,
                json,
                contents: vec![],
            };
            let mut extra = Obj::new();
            crate::other::esp_image(&MemSource(src.clone()), &f, &[], &mut extra);
            let img = extra.build();
            let chunks = img.get("esp_image").expect("an esp_image");
            assert!(chunks.as_array().unwrap().len() >= 7, "{ss}: the runs");
            let gap = crate::bytes::base64(&[0x5au8; 600]);
            let d = crate::json::parse(&format!(
                r#"{{"name": "da0", "size_bytes": {size}, "partition_table": {{"type": "dos", "sector_size": {ss}}},
                  "boot_code": {{"gap_b64": "{gap}"}},
                  "partitions": [{{"number": 1, "start_lba": {start}, "sectors": {}, "type": "0xef", "esp_image": {}}}]}}"#,
                len / ss,
                chunks.compact()
            ))
            .unwrap();
            let writes = plan(&d, size).unwrap();
            let zeros = zero_spans(&d, size).unwrap();
            let junk: Vec<u8> = (0..size).map(|i| (i % 253) as u8 | 0x80).collect();
            let mut r = Recorder {
                img: junk.clone(),
                log: vec![],
            };
            write_to(&mut r, "mem", ss, &zeros, &writes).unwrap();
            for &(o, l) in &r.log {
                assert!(o % ss == 0 && l as u64 % ss == 0, "{ss}: a write of {l} at {o}");
            }
            let out = &r.img;
            assert!(out[at..at + len as usize] == src[at..at + len as usize], "{ss}: the ESP");
            assert!(out[at + len as usize..] == junk[at + len as usize..], "{ss}: past the ESP");
            // The gap: its bytes, then zeros to the end of its sector.
            let g = ss as usize;
            assert_eq!(&out[g..g + 600], &[0x5au8; 600][..], "{ss}: the gap");
            let gpad = 600usize.div_ceil(g) * g;
            assert!(out[g + 600..g + gpad].iter().all(|&b| b == 0), "{ss}: the gap's sector");
            assert!(out[g + gpad..at] == junk[g + gpad..at], "{ss}: between the gap and the ESP");
            // The ESP's writes: the two runs in the first 4096-byte sector
            // are one write at 4096, as are the runs either side of a
            // sector boundary; no ESP write is bigger than its runs' sectors.
            let esp_writes: Vec<(u64, usize)> = writes
                .iter()
                .filter(|(o, _)| *o >= at as u64)
                .map(|(o, b)| (*o - at as u64, b.len()))
                .collect();
            if ss == 4096 {
                assert_eq!(
                    esp_writes,
                    vec![
                        (0, 3 * 4096),
                        (40960, 4096),
                        ((1 << 20) - 4096, 2 * 4096),
                        (len - 4096, 4096)
                    ]
                );
            } else {
                assert_eq!(
                    esp_writes,
                    vec![
                        (0, 512),
                        (1024, 1024),
                        (2 * 4096 - 512, 1024),
                        (40960 + 1536, 512),
                        ((1 << 20) - 512, 1024),
                        (len - 512, 512)
                    ]
                );
            }
            // The in-memory path ends the same over zeros.
            assert!(apply(&writes, size as usize)[at..at + len as usize] == src[at..at + len as usize]);
        }
    }

    /// write_to refuses a write that isn't whole sectors before it writes
    /// anything.
    #[test]
    fn write_to_refuses_a_part_sector_before_writing() {
        let mut r = Recorder {
            img: vec![7u8; 16384],
            log: vec![],
        };
        let e = write_to(&mut r, "mem", 4096, &[(4096, 4096)], &[(0, vec![1; 4096]), (8192, vec![1; 512])])
            .unwrap_err();
        assert!(e.contains("whole 4096-byte sectors"), "{e}");
        assert!(r.log.is_empty());
        let e = write_to(&mut r, "mem", 512, &[(100, 512)], &[]).unwrap_err();
        assert!(e.contains("whole 512-byte sectors"), "{e}");
        assert!(r.log.is_empty());
    }

    /// A chunk write-table can't write as the source's is refused, not
    /// skipped (the span is zeroed first, so a skipped one would leave the
    /// ESP empty or torn): no b64, b64 that isn't base64, bytes a bug
    /// report left out, no offset, chunks that overlap, an image that is
    /// null or not a list, a partition that isn't whole sectors.
    #[test]
    fn a_malformed_esp_image_is_refused() {
        let d = |img: &str, extra: &str| {
            crate::json::parse(&format!(
                r#"{{"size_bytes": 8388608, "partition_table": {{"type": "dos", "sector_size": 512}},
                  "partitions": [{{"number": 1, "start_lba": 2048, "sectors": 4096, {extra} "type": "0xef", "esp_image": {img}}}]}}"#
            ))
            .unwrap()
        };
        assert!(plan(&d(r#"[{"offset": 0, "b64": "QlRY"}]"#, ""), 8 << 20).is_ok());
        assert!(plan(&d("[]", ""), 8 << 20).is_ok());
        for (img, extra, why) in [
            (r#"[{"offset": 0}]"#, "", "chunk 0 has no b64"),
            (r#"[{"offset": 0, "b64": "QlRY"}, {"offset": 512, "b64": "!!not base64!!"}]"#, "", "the chunk at 512 isn't base64"),
            (r#"[{"offset": 0, "b64_omitted": {"bytes": 6000}}]"#, "", "left out"),
            (r#"[{"b64": "QlRY"}]"#, "", "chunk 0 has no offset"),
            (r#"[{"offset": 0, "b64": "QlRYQlRY"}, {"offset": 4, "b64": "QlRY"}]"#, "", "overlaps"),
            ("null", "", "isn't a list"),
            (r#"{"offset": 0, "b64": "QlRY"}"#, "", "isn't a list"),
            ("[]", r#""size_bytes": 1000,"#, "isn't whole 512-byte sectors"),
        ] {
            let e = plan(&d(img, extra), 8 << 20).unwrap_err();
            assert!(e.contains(why) && e.contains("partition 1"), "{img}: {e}");
        }
    }

    /// `RustAudit1` H7-11: an fsync error is write-table's, except one that
    /// says the device takes no fsync.
    #[test]
    fn only_an_unsupported_sync_is_let_go() {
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

    /// `RustAudit1` H7-10: a GUID of 32 bytes that aren't 32 hex digits (a
    /// multibyte character cut mid-way, a sign) is None, and `plan()` says
    /// which partition's GUID is bad instead of panicking.
    #[test]
    fn a_guid_with_multibyte_or_sign_characters_is_rejected() {
        let wide = format!("a{}a", "\u{e9}".repeat(15));
        assert_eq!(wide.len(), 32);
        assert_eq!(guid_bytes(&wide), None);
        assert_eq!(guid_bytes("+c12a7328f81f11d2ba4b00a0c93ec93"), None);
        assert_eq!(guid_bytes("c12a7328-f81f-11d2-ba4b-00a0c93ec93g"), None);
        assert!(guid_bytes("C12A7328-F81F-11D2-BA4B-00A0C93EC93B").is_some());
        let js = GPT.replace("83bd6b9d-7f41-11dc-be0b-001560b84f0f", &wide);
        assert_eq!(
            plan(&crate::json::parse(&js).unwrap(), 16_777_216).unwrap_err(),
            "partition 1: a bad type GUID"
        );
        let js = GPT.replace("d837c62b-d686-11f1-83e1-03e680c1a8f0", &wide);
        assert_eq!(
            plan(&crate::json::parse(&js).unwrap(), 16_777_216).unwrap_err(),
            "partition 1: a bad GUID"
        );
    }

    // ---- Audit 2026-12-14, integer math and sizes (r2numbers) --------------

    /// The layout of a 16 MiB GPT disk wd0 (SS-byte sectors) whose one
    /// partition, at 1 MiB, is an unmounted ESP holding ESP: its `esp_image`
    /// is what a dump keeps of that disk (`other::esp_image`).  With the
    /// ESP's byte offset and the disk's size.
    fn imaged_esp(ss: u64, esp: &[u8]) -> (Value, usize, usize) {
        let (at, size) = (1usize << 20, 16usize << 20);
        let mut src = vec![0u8; size];
        src[at..at + esp.len()].copy_from_slice(esp);
        let found = crate::other::Found {
            name: "dk0".into(),
            number: 1,
            start: at as u64,
            size: esp.len() as u64,
            json: crate::json::Obj::new().set("type", crate::parttable::ESP),
            contents: Vec::new(),
        };
        let mut extra = crate::json::Obj::new();
        crate::other::esp_image(&MemSource(src), &found, &[], &mut extra);
        let chunks = extra
            .0
            .into_iter()
            .find(|(k, _)| k == "esp_image")
            .unwrap()
            .1;
        let mut d = crate::json::parse(&format!(
            r#"{{"name": "wd0", "size_bytes": {size}, "partition_table": {{"type": "gpt", "sector_size": {ss}, "disk_guid": "0a1b2c3d-4e5f-4061-8293-a4b5c6d7e8f9"}},
              "partitions": [{{"number": 1, "start_lba": {}, "sectors": {}, "size_bytes": {}, "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "uuid": "11111111-2222-4333-8444-555555555555"}}]}}"#,
            at as u64 / ss,
            esp.len() as u64 / ss,
            esp.len()
        ))
        .unwrap();
        d.at_mut(&["partitions", "0"])
            .unwrap()
            .put("esp_image", chunks);
        (d, at, size)
    }

    /// Audit r2numbers-1: an imaged ESP is to come back byte for byte
    /// (`esp_image`: "write back as they were"), also on a used disk, the
    /// source's own after a bad upgrade say.  The dump keeps the non-zero
    /// sectors, so what was zero on the source must be made zero again:
    /// neither `--erase` (the disk's first MiB, or its signatures) nor a
    /// format stage does it.
    #[test]
    fn audit_r2numbers1_an_imaged_esp_goes_back_whole_onto_a_used_disk() {
        // 2 MiB: a boot sector, a zero sector, a FAT sector, a zeroed rest
        // of the FAT, and at 1 MiB a loader with a zero-filled stretch.
        let mut esp = vec![0u8; 4096 * 512];
        esp[..512].fill(0x11);
        esp[2 * 512..3 * 512].fill(0xf8);
        esp[2048 * 512..2056 * 512].fill(0x22);
        esp[2064 * 512..2072 * 512].fill(0x33);
        let (d, at, size) = imaged_esp(512, &esp);
        let t = crate::testutil::TempDir::new("audit-r2numbers1");
        let layout = t.path().join("l.json");
        let dev = t.path().join("dev");
        std::fs::write(
            &layout,
            format!(r#"{{"storage": {{"disks": [{}]}}}}"#, d.compact()),
        )
        .unwrap();
        // write-table as load runs it, onto a device that held OLD bytes:
        // the ESP's 512-byte sectors that aren't the source's after it.
        let restored_onto = |old: u8| -> Vec<usize> {
            std::fs::write(&dev, vec![old; size]).unwrap();
            let args = [
                layout.display().to_string(),
                "wd0".into(),
                dev.display().to_string(),
                size.to_string(),
            ];
            assert_eq!(main(&args), 0);
            let img = std::fs::read(&dev).unwrap();
            esp.chunks(512)
                .zip(img[at..at + esp.len()].chunks(512))
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(i, _)| i)
                .collect()
        };
        // Control: a blank disk.
        assert_eq!(restored_onto(0), Vec::<usize>::new());
        let wrong = restored_onto(0xaa);
        assert!(
            wrong.is_empty(),
            "{} of the ESP's 4096 sectors keep the used disk's bytes (all of them zero on the source: {}): sector 1 {}, the loader's zero stretch (2056..2064) {}",
            wrong.len(),
            wrong
                .iter()
                .all(|&i| crate::bytes::is_zero(&esp[i * 512..(i + 1) * 512])),
            wrong.contains(&1),
            (2056..2064).all(|i| wrong.contains(&i)),
        );
    }

    /// Audit r2numbers-4: NetBSD's and OpenBSD's raw disk devices, which
    /// write-table writes, take only whole sectors (EINVAL else), and
    /// OpenBSD's only ones that start on a sector too.  On a 4Kn disk an
    /// imaged ESP's writes must be so, as the table's are: a FAT's boot
    /// sector and first FAT sector are zero past byte 512.
    #[test]
    fn audit_r2numbers4_a_4kn_esp_image_is_written_in_whole_sectors() {
        const SS: usize = 4096;
        let mut esp = vec![0u8; 512 * SS];
        esp[..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
        esp[11..13].copy_from_slice(&(SS as u16).to_le_bytes());
        esp[510..512].copy_from_slice(&[0x55, 0xaa]);
        esp[SS..SS + 4].copy_from_slice(&[0xf8, 0xff, 0xff, 0x0f]);
        // A file's sector whose data starts 512 bytes in.
        esp[3 * SS + 512..3 * SS + 1024].fill(0x22);
        let (d, at, size) = imaged_esp(SS as u64, &esp);
        let writes = plan(&d, size as u64).unwrap();
        // Control: the writes make the source's ESP (on a blank disk).
        assert_eq!(&apply(&writes, size)[at..at + esp.len()], &esp[..]);
        let bad: Vec<(u64, usize)> = writes
            .iter()
            .filter(|(off, b)| off % SS as u64 != 0 || b.len() % SS != 0)
            .map(|(off, b)| (*off, b.len()))
            .collect();
        assert!(
            bad.is_empty(),
            "writes (offset, length) that a 4096-byte-sector raw device refuses (the ESP is at {at}): {bad:?}"
        );
    }
}

#[cfg(test)]
mod esp_tests;
