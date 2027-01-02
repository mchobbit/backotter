//! A stick's partition tables (GPT), for `stick update` (renew.rs): read,
//! checked, and made as bytes.
//!
//! A GPT is on the disk twice: at the start (sector 1, its entries from sector 2
//! on) and at the end (the entries, then the header in the very last sector).
//! Each copy has checksums of its own, so a copy that was cut off while it was
//! written is seen to be bad.  carry.rs writes the two one after the other.

use bko_holt::bytes::{ByteSource, OffsetSource, crc32, le32, le64};

pub const SECTOR: u64 = 512;
/// The size of a partition's entry, in bytes.
pub const ENTRY: usize = 128;
/// The entries of the largest table this takes: what fits before sector 64,
/// where the rescue image's partition 1 starts.
const MOST: usize = 248;
/// The number of the partition that holds the backups, and its name.
pub const BACKUPS: usize = 4;
pub const BACKUPS_NAME: &str = "BKOBACKUP";

const HEADER: usize = 92;
/// `SECTOR`, for a buffer.
const SECTOR_LEN: usize = 512;

/// A partition's 128 bytes, as the table has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry(pub [u8; ENTRY]);

impl Entry {
    pub const NONE: Entry = Entry([0; ENTRY]);

    /// Whether it names a partition: its type isn't zero.
    pub fn is_used(&self) -> bool {
        self.0[..16].iter().any(|&b| b != 0)
    }

    pub fn first(&self) -> u64 {
        le64(&self.0, 32)
    }

    pub fn last(&self) -> u64 {
        le64(&self.0, 40)
    }

    /// Where it starts, in bytes.
    pub fn start(&self) -> u64 {
        self.first() * SECTOR
    }

    /// Where it ends, in bytes.
    pub fn end(&self) -> u64 {
        (self.last() + 1) * SECTOR
    }

    /// The partition on SRC, its disk.
    pub fn on<'a>(&self, src: &'a dyn ByteSource) -> OffsetSource<'a> {
        OffsetSource {
            inner: src,
            start: self.start(),
            len: self.end() - self.start(),
        }
    }

    pub fn name(&self) -> String {
        let units = self.0[56..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0);
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    }

    /// The partition's own GUID, as the table has it.
    pub fn guid(&self) -> [u8; 16] {
        let mut guid = [0; 16];
        guid.copy_from_slice(&self.0[16..32]);
        guid
    }

    /// It with the GUID GUID.
    #[must_use]
    pub fn with_guid(mut self, guid: [u8; 16]) -> Self {
        self.0[16..32].copy_from_slice(&guid);
        self
    }
}

/// What both copies of a table say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub guid: [u8; 16],
    pub first_usable: u64,
    pub last_usable: u64,
    /// By number, from 1 on; those not used too.
    pub entries: Vec<Entry>,
}

/// One copy, as read: the table, and where the copy says things are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    pub table: Table,
    /// The header's other place.
    pub other: u64,
    /// Where its entries start.
    pub entries_at: u64,
}

impl Table {
    /// Partition N, counted from 1; `Entry::NONE` when there is none.
    pub fn part(&self, n: usize) -> Entry {
        n.checked_sub(1)
            .and_then(|i| self.entries.get(i))
            .copied()
            .unwrap_or(Entry::NONE)
    }

    /// The numbers of its partitions.
    pub fn numbers(&self) -> Vec<usize> {
        let used = (1..).zip(&self.entries).filter(|(_, e)| e.is_used());
        used.map(|(n, _)| n).collect()
    }

    /// It with PARTS as the partitions from 1 on, and no others.
    #[must_use]
    pub fn with(&self, parts: &[Entry]) -> Self {
        let mut table = self.clone();
        table.entries.fill(Entry::NONE);
        for (place, part) in table.entries.iter_mut().zip(parts) {
            *place = *part;
        }
        table
    }

    fn entry_bytes(&self) -> Vec<u8> {
        self.entries.iter().flat_map(|e| e.0).collect()
    }

    /// How many sectors its entries take.
    fn entry_sectors(&self) -> u64 {
        (self.entries.len() as u64 * ENTRY as u64).div_ceil(SECTOR)
    }

    fn header(&self, own: u64, other: u64, entries_at: u64) -> [u8; SECTOR_LEN] {
        let mut h = [0; SECTOR_LEN];
        let mut put = |at: usize, b: &[u8]| h[at..at + b.len()].copy_from_slice(b);
        put(0, b"EFI PART");
        put(8, &0x0001_0000u32.to_le_bytes());
        put(12, &92u32.to_le_bytes());
        put(24, &own.to_le_bytes());
        put(32, &other.to_le_bytes());
        put(40, &self.first_usable.to_le_bytes());
        put(48, &self.last_usable.to_le_bytes());
        put(56, &self.guid);
        put(72, &entries_at.to_le_bytes());
        let count = u32::try_from(self.entries.len()).unwrap_or(u32::MAX);
        put(80, &count.to_le_bytes());
        put(84, &128u32.to_le_bytes());
        put(88, &crc32(&self.entry_bytes()).to_le_bytes());
        let crc = crc32(&h[..HEADER]);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
        h
    }

    /// The copy at the start of a disk of SECTORS: where it goes, in bytes, and
    /// its bytes.
    pub fn at_start(&self, sectors: u64) -> (u64, Vec<u8>) {
        let mut b = self.header(1, sectors - 1, 2).to_vec();
        b.extend(self.entry_bytes());
        b.resize(b.len().next_multiple_of(SECTOR_LEN), 0);
        (SECTOR, b)
    }

    /// The copy at the end of it, likewise.
    pub fn at_end(&self, sectors: u64) -> (u64, Vec<u8>) {
        let entries_at = sectors - 1 - self.entry_sectors();
        let mut b = self.entry_bytes();
        b.resize(b.len().next_multiple_of(SECTOR_LEN), 0);
        b.extend(self.header(sectors - 1, 1, entries_at));
        (entries_at * SECTOR, b)
    }
}

/// The copy whose header is in sector AT of SRC.
///
/// # Errors
///
/// It isn't a good one, in words.
pub fn copy(src: &dyn ByteSource, at: u64) -> Result<Copy, String> {
    let place = at.checked_mul(SECTOR).ok_or("no such sector")?;
    let h = src
        .read_exact_at(place, SECTOR_LEN)
        .ok_or("it can't be read")?;
    if &h[..8] != b"EFI PART" {
        return Err("there is none".into());
    }
    if le32(&h, 8) != 0x0001_0000 || le32(&h, 12) as usize != HEADER {
        return Err("its header is of another kind".into());
    }
    let mut plain = h[..HEADER].to_vec();
    plain[16..20].fill(0);
    if crc32(&plain) != le32(&h, 16) {
        return Err("its header's checksum is wrong".into());
    }
    if le64(&h, 24) != at {
        return Err("its header belongs in another place".into());
    }
    let count = le32(&h, 80) as usize;
    if le32(&h, 84) as usize != ENTRY || !(BACKUPS..=MOST).contains(&count) {
        return Err(format!("it has {count} entries of {} bytes", le32(&h, 84)));
    }
    let entries_at = le64(&h, 72);
    let bytes = entries_at
        .checked_mul(SECTOR)
        .and_then(|place| src.read_exact_at(place, count * ENTRY))
        .ok_or("its entries can't be read")?;
    if crc32(&bytes) != le32(&h, 88) {
        return Err("its entries' checksum is wrong".into());
    }
    let (chunks, _) = bytes.as_chunks::<ENTRY>();
    let mut guid = [0; 16];
    guid.copy_from_slice(&h[56..72]);
    let table = Table {
        guid,
        first_usable: le64(&h, 40),
        last_usable: le64(&h, 48),
        entries: chunks.iter().map(|c| Entry(*c)).collect(),
    };
    // (So no start, end or size overflows.)
    let fits = |e: &Entry| {
        e.first() >= table.first_usable && e.first() <= e.last() && e.last() <= table.last_usable
    };
    let used = || table.entries.iter().filter(|e| e.is_used());
    let sectors = src.size() / SECTOR;
    if table.last_usable >= sectors || !used().all(fits) {
        return Err("a partition is outside the disk".into());
    }
    let mut ranges: Vec<_> = used().map(|e| (e.first(), e.last())).collect();
    ranges.sort_unstable();
    if ranges.windows(2).any(|w| w[1].0 <= w[0].1) {
        return Err("two partitions overlap".into());
    }
    Ok(Copy {
        table,
        other: le64(&h, 32),
        entries_at,
    })
}

/// A stick's two copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Both {
    pub start: Result<Table, String>,
    pub end: Result<Table, String>,
}

impl Both {
    /// The table in force: the one at the start, if it is good.
    pub fn table(&self) -> Option<&Table> {
        self.start.as_ref().or(self.end.as_ref()).ok()
    }

    /// Whether the two are good and name different backups.
    pub fn at_odds(&self) -> bool {
        match (&self.start, &self.end) {
            (Ok(a), Ok(b)) => a.part(BACKUPS) != b.part(BACKUPS),
            _ => false,
        }
    }

    /// Whether the two are good, and differ in another way than an update that
    /// was stopped leaves them: one has partition 4 alone, and is the other but
    /// for partitions 1 to 3.
    pub fn is_odd(&self) -> bool {
        let closed = |t: &Table| t.with(&[Entry::NONE, Entry::NONE, Entry::NONE, t.part(BACKUPS)]);
        match (&self.start, &self.end) {
            (Ok(a), Ok(b)) => a != b && closed(a) != *b && closed(b) != *a,
            _ => false,
        }
    }
}

/// The two copies on the stick SRC, each one only when it is where this program
/// puts it, with the last one's entries right before its header.
pub fn both(src: &dyn ByteSource) -> Both {
    let sectors = src.size() / SECTOR;
    if sectors < 3 {
        let none = || Err("the disk is too small".to_string());
        return Both {
            start: none(),
            end: none(),
        };
    }
    let usual = |at: u64, other: u64| {
        let copy = copy(src, at)?;
        let t = copy.table;
        let took = t.entry_sectors();
        let entries_at = if at == 1 { 2 } else { at.saturating_sub(took) };
        // (The data must leave both copies their room.)
        let room = t.first_usable >= 2 + took && t.last_usable + 1 + took < sectors;
        if copy.entries_at == entries_at && copy.other == other && room {
            Ok(t)
        } else {
            Err("its parts aren't where this program would put them".into())
        }
    };
    Both {
        start: usual(1, sectors - 1),
        end: usual(sectors - 1, 1),
    }
}

/// The table of the rescue image SRC: both its copies good and alike, its
/// partitions 1, 2 and 3 in that order, and no other.
///
/// # Errors
///
/// It isn't so, in words.
pub fn of_image(src: &dyn ByteSource) -> Result<Table, String> {
    let start = copy(src, 1).map_err(|e| format!("its partition table is bad: {e}"))?;
    let end =
        copy(src, start.other).map_err(|e| format!("its second partition table is bad: {e}"))?;
    if end.table != start.table || end.other != 1 {
        return Err("its two partition tables differ".into());
    }
    let t = start.table;
    if t.numbers() != [1, 2, 3] {
        return Err(format!(
            "it has the partitions {:?}, not 1, 2 and 3",
            t.numbers()
        ));
    }
    let [a, b, c] = [1, 2, 3].map(|n| t.part(n));
    if a.last() >= b.first() || b.last() >= c.first() {
        return Err("its partitions aren't in their order".into());
    }
    Ok(t)
}

/// A boot sector that only says "this disk has a GPT", of SECTORS: no boot
/// code, so no BIOS starts from it.
pub fn protective(sectors: u64) -> Vec<u8> {
    let mut b = vec![0; SECTOR_LEN];
    b[446..454].copy_from_slice(&[0, 0, 2, 0, 0xee, 0xff, 0xff, 0xff]);
    b[454..458].copy_from_slice(&1u32.to_le_bytes());
    let size = u32::try_from(sectors - 1).unwrap_or(u32::MAX);
    b[458..462].copy_from_slice(&size.to_le_bytes());
    b[510..].copy_from_slice(&[0x55, 0xaa]);
    b
}

/// The UUID TEXT as a table has it: its first three parts turned round.
pub fn guid_of(text: &str) -> Option<[u8; 16]> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    let b = unhex(&hex)?;
    let b: [u8; 16] = b.try_into().ok()?;
    Some([
        b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13],
        b[14], b[15],
    ])
}

/// The bytes that HEX spells.
pub fn unhex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

/// B in hexadecimal.
pub fn hex(b: &[u8]) -> String {
    use std::fmt::Write as _;
    b.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Tables for tests.
#[doc(hidden)]
pub mod sample {
    use super::{ENTRY, Entry, SECTOR, Table};

    /// A partition NAME from FIRST to LAST, its type and GUID made of N.
    pub fn part(n: u8, name: &str, first: u64, last: u64) -> Entry {
        let mut b = [0; ENTRY];
        b[..16].fill(0xa0 + n);
        b[16..32].fill(n);
        b[32..40].copy_from_slice(&first.to_le_bytes());
        b[40..48].copy_from_slice(&last.to_le_bytes());
        b[48] = n;
        for (at, unit) in (56..).step_by(2).zip(name.encode_utf16()) {
            b[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }
        Entry(b)
    }

    /// A table of 248 entries on a disk of SECTORS, with PARTS and the GUID of
    /// G's.
    pub fn table(g: u8, sectors: u64, parts: &[Entry]) -> Table {
        let empty = Table {
            guid: [g; 16],
            first_usable: 64,
            last_usable: sectors - 64,
            entries: vec![Entry::NONE; 248],
        };
        empty.with(parts)
    }

    /// T's two copies put on DISK.
    pub fn put(disk: &mut [u8], t: &Table) {
        let sectors = disk.len() as u64 / SECTOR;
        for (at, b) in [t.at_start(sectors), t.at_end(sectors)] {
            let at = usize::try_from(at).unwrap_or_default();
            disk[at..at + b.len()].copy_from_slice(&b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sample::{part, put, table};
    use super::*;
    use bko_holt::bytes::MemSource;

    const SECTORS: u64 = 4096;

    fn four() -> [Entry; 4] {
        [
            part(1, "ISO", 64, 999),
            part(2, "EFI", 1000, 1099),
            part(3, "config", 1100, 1999),
            // Up to the very sector before the last copy.
            part(4, BACKUPS_NAME, 2048, SECTORS - 64),
        ]
    }

    fn disk(t: &Table) -> Vec<u8> {
        let mut disk = vec![0; 4096 * 512];
        put(&mut disk, t);
        disk
    }

    /// FIELD of the header in sector AT made B, and the header's sum right.
    fn header(disk: &mut [u8], at: usize, field: usize, b: &[u8]) {
        let h = &mut disk[at * 512..][..HEADER];
        h[field..field + b.len()].copy_from_slice(b);
        h[16..20].fill(0);
        let crc = crc32(h);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
    }

    #[test]
    fn a_table_is_read_as_it_was_made() {
        let t = table(9, SECTORS, &four());
        let disk = disk(&t);
        let both = both(&MemSource(disk.clone()));
        assert_eq!(both.start, Ok(t.clone()));
        assert_eq!(both.end, Ok(t.clone()));
        assert_eq!((both.table(), both.at_odds()), (Some(&t), false));
        assert_eq!(t.numbers(), [1, 2, 3, 4]);
        let p4 = t.part(4);
        assert_eq!((p4.name().as_str(), p4.guid()), (BACKUPS_NAME, [4; 16]));
        assert_eq!((p4.start(), p4.end()), (2048 * 512, (SECTORS - 63) * 512));
        // 63 sectors at the end, 63 after the boot sector.
        assert!(
            disk[(4096 - 64) * 512..(4096 - 63) * 512]
                .iter()
                .all(|&b| b == 0)
        );
        assert_eq!(t.at_start(SECTORS).1.len(), 63 * 512);
        assert_eq!(t.at_end(SECTORS).0, (SECTORS - 63) * 512);
        // bko-holt's own reader takes it too.
        let holt = bko_holt::parttable::read_gpt(&MemSource(disk), 512);
        assert!(holt.is_some());
    }

    #[test]
    fn the_closed_table_lists_the_backups_alone() {
        let t = table(9, SECTORS, &four());
        let none = Entry::NONE;
        let closed = t.with(&[none, none, none, t.part(4)]);
        assert_eq!(closed.numbers(), [4]);
        assert_eq!(closed.part(4), t.part(4));
        assert_eq!((closed.guid, closed.entries.len()), (t.guid, 248));
        let read = both(&MemSource(disk(&closed)));
        assert_eq!((read.start, read.end), (Ok(closed.clone()), Ok(closed)));
    }

    #[test]
    fn a_damaged_copy_is_seen_and_the_other_serves() {
        let t = table(9, SECTORS, &four());
        let other = t.with(&[
            Entry::NONE,
            Entry::NONE,
            Entry::NONE,
            part(4, "x", 2048, 2049),
        ]);
        // Any byte of the two copies, but the zeros after a header's fields.
        for at in [512, 512 + 91, 1024, 1024 + 31743] {
            let mut d = disk(&t);
            d[at] ^= 1;
            let got = both(&MemSource(d));
            assert!(got.start.is_err() && got.end.is_ok(), "{at}");
            assert_eq!(got.table(), Some(&t));
        }
        let end = 4096 * 512;
        for at in [end - 512, end - 512 + 91, end - 63 * 512, end - 513] {
            let mut d = disk(&t);
            d[at] ^= 1;
            let got = both(&MemSource(d));
            assert!(got.start.is_ok() && got.end.is_err(), "{at}");
        }
        assert!(both(&MemSource(vec![0; 4096 * 512])).table().is_none());
        assert!(both(&MemSource(vec![0; 600])).table().is_none());
        // Good ones that name other backups.
        let mut d = disk(&t);
        let (at, b) = other.at_end(SECTORS);
        d[usize::try_from(at).unwrap()..].copy_from_slice(&b);
        assert!(both(&MemSource(d)).at_odds());
    }

    #[test]
    fn two_good_copies_that_differ() {
        let full = table(9, SECTORS, &four());
        let none = Entry::NONE;
        let closed = full.with(&[none, none, none, full.part(4)]);
        let mut other = closed.clone();
        other.guid = [8; 16];
        let less = full.with(&[full.part(1), none, none, full.part(4)]);
        let is_odd = |a: &Table, b: &Table| {
            let both = Both {
                start: Ok(a.clone()),
                end: Ok(b.clone()),
            };
            assert!(!both.at_odds());
            both.is_odd()
        };
        // What an update that was stopped leaves, and nothing else.
        for (a, b) in [(&full, &full), (&full, &closed), (&closed, &full)] {
            assert!(!is_odd(a, b));
        }
        for (a, b) in [(&full, &other), (&less, &full), (&full, &less)] {
            assert!(is_odd(a, b));
        }
    }

    #[test]
    fn a_table_of_another_shape_is_none() {
        let t = table(9, SECTORS, &four());
        for (field, b, why) in [
            (8, &[0, 0, 2, 0][..], "another kind"),
            (12, &[96], "another kind"),
            (24, &[2], "another place"),
            (80, &[3, 0], "3 entries"),
            (80, &[249, 0], "249 entries"),
            (84, &[0, 1], "entries of 256"),
            (72, &[3], "entries' checksum"),
            (48, &[0xff; 4], "outside the disk"),
            (40, &[65], "outside the disk"),
            (32, &[9], "where this program"),
        ] {
            let mut d = disk(&t);
            header(&mut d, 1, field, b);
            let got = both(&MemSource(d)).start.unwrap_err();
            assert!(got.contains(why), "{field}: {got}");
        }
        // Partitions past the room for the data, or one in another.
        for p4 in [
            part(4, "x", 2048, SECTORS - 63),
            part(4, "x", 1999, 2100),
            part(4, "x", 2100, 2099),
        ] {
            let mut parts = four();
            parts[3] = p4;
            let d = disk(&table(9, SECTORS, &parts));
            assert!(both(&MemSource(d)).table().is_none());
        }
        // Data right up to the last copy's header leaves its entries no room.
        let mut wide = table(9, SECTORS, &four());
        wide.last_usable = SECTORS - 63;
        assert!(both(&MemSource(disk(&wide))).table().is_none());
    }

    /// An image's second copy isn't in its last sector: padding follows.
    #[test]
    fn an_images_table() {
        let three = &four()[..3];
        let t = table(7, 2100, three);
        let mut small = vec![0; 2100 * 512];
        put(&mut small, &t);
        small.resize(2900 * 512, 0);
        let check = |d: &[u8]| of_image(&MemSource(d.to_vec()));
        assert_eq!(check(&small), Ok(t.clone()));

        let mut bad = small.clone();
        bad[2099 * 512 + 60] ^= 1;
        assert!(check(&bad).unwrap_err().contains("second partition table"));
        let mut bad = small.clone();
        bad[1024] ^= 1;
        assert!(check(&bad).unwrap_err().starts_with("its partition table"));
        // Two good ones that differ.
        let mut bad = small;
        let (at, b) = table(8, 2100, three).at_end(2100);
        let at = usize::try_from(at).unwrap();
        bad[at..at + b.len()].copy_from_slice(&b);
        assert!(check(&bad).unwrap_err().contains("differ"));

        let of = |parts: &[Entry]| {
            let mut d = vec![0; 4096 * 512];
            put(&mut d, &table(7, SECTORS, parts));
            check(&d).unwrap_err()
        };
        assert!(of(&four()).contains("[1, 2, 3, 4]"));
        assert!(of(&three[..2]).contains("[1, 2]"));
        assert!(of(&[three[1], three[0], three[2]]).contains("order"));
    }

    #[test]
    fn the_protective_boot_sector_has_no_code() {
        let b = protective(SECTORS);
        assert_eq!(b.len(), 512);
        assert!(b[..446].iter().all(|&x| x == 0));
        assert_eq!(
            b[446..462],
            [0, 0, 2, 0, 0xee, 255, 255, 255, 1, 0, 0, 0, 255, 15, 0, 0]
        );
        assert_eq!(protective(1 << 33)[458..462], [255; 4]);
        assert_eq!(b[510..], [0x55, 0xaa]);
    }

    #[test]
    fn guids_and_hex() {
        let guid = guid_of("00112233-4455-6677-8899-aabbccddeeff").unwrap();
        assert_eq!(hex(&guid), "33221100554477668899aabbccddeeff");
        assert_eq!(unhex("0aff"), Some(vec![10, 255]));
        assert_eq!((unhex("0"), unhex("+1"), guid_of("00")), (None, None, None));
    }
}
