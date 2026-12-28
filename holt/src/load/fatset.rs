//! `bko-holt fat-set DEV [--id XXXX-XXXX] [--media 0xNN] [--oem NAME]
//! [--hidden N]` (not in the usage: run by load's format stage on illumos
//! and Haiku, other/load.rs `other_newfs_msdos`).
//!
//! Some FAT formatters can't be told the source's volume ID, media byte,
//! OEM name or hidden-sector count.  illumos' mkfs -F pcfs writes volume ID
//! 0, media 0xF8 and "MSWIN4.1"; Haiku's fat add-on a volume ID from the
//! clock, media 0xF8, "Haiku   " and the partition's size as its hidden
//! sectors.  Their FAT differs from the source's only in those fields, so
//! this sets them in the FAT just made on DEV, in place:
//! - in the boot sector: the OEM name at 3..11, the media byte at 21, the
//!   hidden sectors at 28..32, the volume ID at 39 or, for FAT32, 67;
//! - the same in FAT32's backup boot sector (`BPB_BkBootSec`);
//! - the media byte also in each FAT, whose entry 0 repeats it in its first
//!   byte.
//!
//! Nothing else is written.  Every read and write is a whole sector at a
//! sector's offset, as illumos' raw (character) disk nodes take them.
//!
//! DEV must already hold a FAT with an extended boot record (the volume
//! ID's place).  After writing, the boot sector is read back and probed, and
//! the probe must show the volume ID that was set.

use crate::bytes::{le16, le32};
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;

/// What to set; None leaves a field as the formatter made it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Set {
    pub id: Option<u32>,
    pub media: Option<u8>,
    pub oem: Option<[u8; 8]>,
    pub hidden: Option<u32>,
}

/// A FAT volume ID as bko-holt's probe prints it (XXXX-XXXX, hex), as the
/// boot sector's 32-bit number.
pub fn parse_id(s: &str) -> Option<u32> {
    // autorewritten
    let half = |digits: &str| {
        // from_str_radix alone would take "+123" too.
        if digits.len() != 4 || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(digits, 16).ok()
    };
    let (high, low) = s.split_once('-')?;
    Some((half(high)? << 16) | half(low)?)
}

/// An OEM name as the probe prints it (its trailing spaces dropped): 1 to 8
/// printable ASCII characters, space-padded.
pub fn parse_oem(s: &str) -> Option<[u8; 8]> {
    let printable = s.bytes().all(|c| matches!(c, b' '..=b'~'));
    if !matches!(s.len(), 1..=8) || !printable {
        return None;
    }
    let mut name = [b' '; 8];
    name[..s.len()].copy_from_slice(s.as_bytes());
    Some(name)
}

/// Where a FAT keeps what this file sets, from its boot sector.
#[derive(Debug, Clone, PartialEq)]
struct Geometry {
    /// Bytes per sector.
    bps: u64,
    /// Sectors before the first FAT.
    reserved: u64,
    /// How many FATs there are.
    fats: u64,
    /// Sectors per FAT.
    fatsz: u64,
    /// The extended boot record's offset in the boot sector.
    ebr: usize,
    /// The backup boot sector's number: FAT32's, when it has one inside the
    /// reserved area.
    backup: Option<u64>,
}

/// The geometry in boot sector B, of which the first 512 bytes are enough,
/// or why it isn't that of a FAT with a volume ID.
fn geometry(b: &[u8]) -> Result<Geometry, String> {
    // autorewritten
    if b.len() < 512 || !matches!(b[0], 0xeb | 0xe9) || b[510..512] != [0x55, 0xaa] {
        return Err("no FAT boot sector".into());
    }
    let bps = u64::from(le16(b, 11));
    let reserved = u64::from(le16(b, 14));
    let fats = u64::from(b[16]);
    if !matches!(bps, 512 | 1024 | 2048 | 4096) || reserved == 0 || !matches!(fats, 1..=4) {
        return Err("no FAT boot sector (its BPB isn't a FAT's)".into());
    }
    // A 16-bit FAT size of 0 means the FAT32 layout: the size in 32 bits, the
    // extended boot record further on, and a backup boot sector.
    let (fatsz, ebr, backup) = match le16(b, 22) {
        0 => (u64::from(le32(b, 36)), 64, Some(u64::from(le16(b, 50)))),
        fatsz16 => (u64::from(fatsz16), 36, None),
    };
    if fatsz == 0 {
        return Err("no FAT boot sector (no FAT size)".into());
    }
    if b[ebr + 2] != 0x29 {
        return Err("the FAT has no extended boot record (signature 0x29), so no volume ID".into());
    }
    Ok(Geometry {
        bps,
        reserved,
        fats,
        fatsz,
        ebr,
        // 0 and 0xFFFF both say there is none; 0xFFFF is never below a
        // 16-bit count.
        backup: backup.filter(|n| (1..reserved).contains(n)),
    })
}

/// S set in the FAT on F: what changed, as words for the log.
///
/// # Errors
///
/// When F holds no FAT with a volume ID (nothing is written then), a sector
/// can't be read or written, or what was written doesn't read back.
pub fn set(f: &File, s: &Set) -> Result<Vec<String>, String> {
    // autorewritten
    // The sector size isn't known yet; 512 bytes hold all the fields.
    let mut boot = read(f, 0, 512)?;
    let g = geometry(&boot)?;
    if g.bps > 512 {
        boot = read(f, 0, g.bps)?;
    }

    // Entry 0 of each FAT repeats the media byte: those first, the backup
    // boot sector next, the boot sector last, so a FAT whose boot sector
    // says the new media byte has it everywhere.
    if let Some(media) = s.media {
        for i in 0..g.fats {
            let at = (g.reserved + i * g.fatsz) * g.bps;
            let mut sector = read(f, at, g.bps)?;
            sector[0] = media;
            write(f, at, &sector)?;
        }
    }
    let mut patched_backup = None;
    if let Some(n) = g.backup {
        let at = n * g.bps;
        let mut sector = read(f, at, g.bps)?;
        // Only a backup that is the boot sector's copy (its signature and
        // BPB geometry) is one to keep in step.
        if geometry(&sector).is_ok_and(|its| its == g) {
            patch(&mut sector, &g, s);
            write(f, at, &sector)?;
            patched_backup = Some(n);
        }
    }
    patch(&mut boot, &g, s);
    write(f, 0, &boot)?;
    f.sync_all().map_err(|e| format!("sync: {e}"))?;
    check_written(f, &boot, s.id)?;

    let words = [
        s.id.map(|id| format!("volume ID {}", id_text(id))),
        s.media
            .map(|m| format!("media 0x{m:02x} (boot sector and {} FATs)", g.fats)),
        patched_backup.map(|n| format!("backup boot sector {n}")),
        s.oem.map(|oem| {
            let name = String::from_utf8_lossy(&oem);
            format!("OEM name {:?}", name.trim_end())
        }),
        s.hidden.map(|n| format!("hidden sectors {n}")),
    ];
    Ok(words.into_iter().flatten().collect())
}

/// S's fields written into boot sector B (the primary or its backup).
fn patch(b: &mut [u8], g: &Geometry, s: &Set) {
    // autorewritten
    if let Some(oem) = s.oem {
        b[3..11].copy_from_slice(&oem);
    }
    if let Some(media) = s.media {
        b[21] = media;
    }
    if let Some(hidden) = s.hidden {
        b[28..32].copy_from_slice(&hidden.to_le_bytes());
    }
    if let Some(id) = s.id {
        b[g.ebr + 3..g.ebr + 7].copy_from_slice(&id.to_le_bytes());
    }
}

/// Reads the boot sector back from F: it must be BOOT, and probe as a FAT
/// with volume ID ID, if one was set.
fn check_written(f: &File, boot: &[u8], id: Option<u32>) -> Result<(), String> {
    // autorewritten
    let back = read(f, 0, boot.len() as u64)?;
    if back != boot {
        return Err("the boot sector read back isn't what was written".into());
    }
    let probed = crate::probe::fat::probe(&crate::bytes::MemSource(back))
        .ok_or("the FAT doesn't probe as one after writing")?;
    if let Some(want) = id.map(id_text) {
        // The OEM names of NTFS and exFAT make the probe see one of those,
        // with its ID from another place.
        if probed.uuid.as_ref() != Some(&want) {
            return Err(format!(
                "its volume ID reads back as {:?}, not {want}",
                probed.uuid
            ));
        }
    }
    Ok(())
}

/// A volume ID as the probe prints it.
fn id_text(id: u32) -> String {
    format!("{:04X}-{:04X}", id >> 16, id & 0xffff)
}

fn read(f: &File, at: u64, len: u64) -> Result<Vec<u8>, String> {
    let mut b = vec![0; len as usize];
    f.read_exact_at(&mut b, at)
        .map_err(|e| format!("reading {len} bytes at {at}: {e}"))?;
    Ok(b)
}

fn write(f: &File, at: u64, b: &[u8]) -> Result<(), String> {
    f.write_all_at(b, at)
        .map_err(|e| format!("writing {} bytes at {at}: {e}", b.len()))
}

const USAGE: &str =
    "usage: bko-holt fat-set DEV [--id XXXX-XXXX] [--media 0xNN] [--oem NAME] [--hidden N]";

/// The arguments: DEV and what to set, or None when they aren't a usage.
pub fn parse(args: &[String]) -> Option<(String, Set)> {
    // autorewritten
    let (dev, options) = args.split_first()?;
    if dev.starts_with('-') {
        return None;
    }
    let mut s = Set::default();
    for option in options.chunks(2) {
        let [name, value] = option else {
            return None; // the last one has no value
        };
        // Each at most once.
        match name.as_str() {
            "--id" if s.id.is_none() => s.id = Some(parse_id(value)?),
            "--media" if s.media.is_none() => s.media = Some(media_byte(value)?),
            "--oem" if s.oem.is_none() => s.oem = Some(parse_oem(value)?),
            "--hidden" if s.hidden.is_none() => s.hidden = Some(value.parse().ok()?),
            _ => return None,
        }
    }
    (s != Set::default()).then(|| (dev.clone(), s))
}

/// A FAT's media byte, 0xF0 or 0xF8 to 0xFF, written as 0xNN.
fn media_byte(s: &str) -> Option<u8> {
    let byte = u8::from_str_radix(s.strip_prefix("0x")?, 16).ok()?;
    matches!(byte, 0xf0 | 0xf8..).then_some(byte)
}

/// The command; its exit code.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let Some((dev, s)) = parse(args) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let done = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&dev)
        .map_err(|e| e.to_string())
        .and_then(|f| set(&f, &s));
    match done {
        Ok(changed) => {
            println!("fat-set: {dev}: {}", changed.join(", "));
            0
        }
        Err(e) => {
            eprintln!("bko-holt fat-set: {dev}: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Set, main, parse, parse_id, parse_oem, set};
    use crate::bytes::MemSource;
    use crate::probe::fat::{probe, sample};
    use crate::testutil::TempDir;
    use std::fs::{self, File, OpenOptions};
    use std::path::PathBuf;

    /// Bytes at an offset.
    type Field<'a> = (usize, &'a [u8]);

    /// What `everything` sets in a FAT32's boot sector, and in a FAT16's.
    const IN_FAT32: [Field<'_>; 4] = [
        (3, b"BSD4.4  "),
        (21, &[0xf0]),
        (28, &[40, 0, 0, 0]),
        (67, &[0x01, 0x00, 0x00, 0xbc]),
    ];
    const IN_FAT16: [Field<'_>; 4] = [
        IN_FAT32[0],
        IN_FAT32[1],
        IN_FAT32[2],
        (39, &[0x01, 0x00, 0x00, 0xbc]),
    ];

    fn everything() -> Set {
        Set {
            media: Some(0xf0),
            ..all_but_media()
        }
    }

    fn all_but_media() -> Set {
        Set {
            id: Some(0xbc00_0001),
            media: None,
            oem: Some(*b"BSD4.4  "),
            hidden: Some(40),
        }
    }

    /// IMG with FIELDS written over it, their offsets counted from START.
    fn with(img: &[u8], start: usize, fields: &[Field<'_>]) -> Vec<u8> {
        let mut img = img.to_vec();
        for &(at, bytes) in fields {
            img[start + at..][..bytes.len()].copy_from_slice(bytes);
        }
        img
    }

    /// A FAT32 in sectors of BPS bytes: the boot sector, its copy at sector
    /// 6, and from sector 32 FATS FATs of 8 sectors each.  Every other byte,
    /// the rest of a sector over 512 bytes too, is 0xA5, so a stray write
    /// shows.
    fn fat32(bps: u16, fats: u8) -> Vec<u8> {
        let boot = with(
            &sample::fat32(1000, 0x1234_5678, "NONAME")[..512],
            0,
            &[(11, &bps.to_le_bytes()), (16, &[fats])],
        );
        let sectors = 32 + 8 * usize::from(fats) + 1;
        let img = vec![0xa5; sectors * usize::from(bps)];
        with(&img, 0, &[(0, &boot), (6 * usize::from(bps), &boot)])
    }

    /// The same with its boot sector's copy at sector N, and N as its number.
    fn fat32_with_backup_at(n: u16) -> Vec<u8> {
        let img = with(&fat32(512, 2), 0, &[(50, &n.to_le_bytes())]);
        with(&img, usize::from(n) * 512, &[(0, &img[..512])])
    }

    fn file_of(img: &[u8]) -> (TempDir, PathBuf) {
        let dir = TempDir::new("fatset");
        let path = dir.path().join("fat.img");
        fs::write(&path, img).unwrap();
        (dir, path)
    }

    /// S set in a file that holds IMG: what `set` says, and what the file
    /// holds then.
    fn set_in(img: &[u8], s: &Set) -> (Result<Vec<String>, String>, Vec<u8>) {
        let (_dir, path) = file_of(img);
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        (set(&f, s), fs::read(&path).unwrap())
    }

    /// The boot sector, its backup and every FAT get what was set, and
    /// nothing else changes, whatever the sector size and the FAT count.
    #[test]
    fn sets_a_fat32s_fields_everywhere_they_are() {
        // autorewritten
        for (bps, fats) in [
            (512, 2),
            (512, 1),
            (512, 4),
            (1024, 2),
            (2048, 3),
            (4096, 2),
        ] {
            let img = fat32(bps, fats);
            let (said, after) = set_in(&img, &everything());
            assert_eq!(
                said.unwrap(),
                [
                    "volume ID BC00-0001",
                    &format!("media 0xf0 (boot sector and {fats} FATs)"),
                    "backup boot sector 6",
                    "OEM name \"BSD4.4\"",
                    "hidden sectors 40",
                ]
            );
            let sector = usize::from(bps);
            let mut want = with(&img, 0, &IN_FAT32);
            want = with(&want, 6 * sector, &IN_FAT32);
            for i in 0..usize::from(fats) {
                want[(32 + 8 * i) * sector] = 0xf0;
            }
            assert!(after == want, "{fats} FATs, sectors of {bps}");
            let probed = probe(&MemSource(after)).unwrap();
            assert_eq!(probed.uuid.as_deref(), Some("BC00-0001"));
        }
    }

    /// A FAT16 has its volume ID elsewhere and no backup boot sector: what
    /// stands at a FAT32's backup number is part of the label.
    #[test]
    fn sets_a_fat16s_fields() {
        // autorewritten
        let img = sample::fat16(200, 0x1234_5678, "ESP");
        let img = with(&img, 0, &[(50, &[2, 0])]);
        let img = with(&img, 2 * 512, &[(0, &img[..512])]);

        let (said, after) = set_in(&img, &everything());
        assert_eq!(
            said.unwrap(),
            [
                "volume ID BC00-0001",
                "media 0xf0 (boot sector and 2 FATs)",
                "OEM name \"BSD4.4\"",
                "hidden sectors 40",
            ]
        );
        let fats: [Field<'_>; 2] = [(4 * 512, &[0xf0]), (68 * 512, &[0xf0])];
        assert!(after == with(&with(&img, 0, &IN_FAT16), 0, &fats));

        // Without a media byte the FATs stay as they are.
        let id_alone = Set {
            id: parse_id("0A0B-0C0D"),
            ..Set::default()
        };
        let (said, after) = set_in(&img, &id_alone);
        assert_eq!(said.unwrap(), ["volume ID 0A0B-0C0D"]);
        assert!(after == with(&img, 0, &[(39, &[0x0d, 0x0c, 0x0b, 0x0a])]));
    }

    /// A field alone changes nothing else, and 0 is a value like another.
    #[test]
    fn sets_one_field_alone() {
        // autorewritten
        let img = fat32(512, 2);
        let nothing = Set::default;
        let cases: [(Set, &[&str], &[Field<'_>]); 4] = [
            (nothing(), &["backup boot sector 6"], &[]),
            (
                Set {
                    id: Some(0),
                    ..nothing()
                },
                &["volume ID 0000-0000", "backup boot sector 6"],
                &[(67, &[0; 4])],
            ),
            (
                Set {
                    hidden: Some(0),
                    ..nothing()
                },
                &["backup boot sector 6", "hidden sectors 0"],
                &[(28, &[0; 4])],
            ),
            (
                Set {
                    oem: Some(*b"MSWIN4.1"),
                    ..nothing()
                },
                &["backup boot sector 6", "OEM name \"MSWIN4.1\""],
                &[(3, b"MSWIN4.1")],
            ),
        ];
        for (s, words, fields) in cases {
            let (said, after) = set_in(&img, &s);
            assert_eq!(said.unwrap(), words);
            let want = with(&with(&img, 0, fields), 6 * 512, fields);
            assert!(after == want, "{s:?}");
        }
    }

    /// Not a FAT, or one without an extended boot record: refused, nothing
    /// written.  Of two things wrong, the first one checked is named.
    #[test]
    fn refuses_what_isnt_a_fat_with_a_volume_id() {
        // autorewritten
        const NO_BOOT_SECTOR: &str = "no FAT boot sector";
        const NO_BPB: &str = "no FAT boot sector (its BPB isn't a FAT's)";
        const NO_SIZE: &str = "no FAT boot sector (no FAT size)";
        const NO_EBR: &str =
            "the FAT has no extended boot record (signature 0x29), so no volume ID";
        let fat32 = fat32(512, 2);
        let fat16 = sample::fat16(200, 1, "X");
        let cases: [(&[u8], &[Field<'_>], &str); 15] = [
            (&[0; 8192], &[], NO_BOOT_SECTOR),
            (&fat32, &[(0, &[0xe8])], NO_BOOT_SECTOR),
            (&fat32, &[(510, &[0])], NO_BOOT_SECTOR),
            (&fat32, &[(511, &[0]), (11, &[0, 0])], NO_BOOT_SECTOR),
            (&fat32, &[(11, &[0, 1])], NO_BPB),
            (&fat32, &[(11, &[0, 32])], NO_BPB),
            (&fat32, &[(11, &[1, 2])], NO_BPB),
            (&fat32, &[(14, &[0, 0])], NO_BPB),
            (&fat32, &[(16, &[0])], NO_BPB),
            (&fat32, &[(16, &[5]), (36, &[0; 4])], NO_BPB),
            (&fat32, &[(36, &[0; 4])], NO_SIZE),
            (&fat32, &[(36, &[0; 4]), (66, &[0])], NO_SIZE),
            (&fat32, &[(66, &[0x28])], NO_EBR),
            (&fat16, &[(38, &[0])], NO_EBR),
            // A 16-bit FAT size makes it a FAT16, its record at 36.
            (&fat32, &[(22, &[8, 0])], NO_EBR),
        ];
        for (img, damage, error) in cases {
            let img = with(img, 0, damage);
            let (said, after) = set_in(&img, &everything());
            assert_eq!(said.unwrap_err(), error, "{damage:?}");
            assert!(after == img, "{damage:?}");
        }
    }

    /// Either jump may start a boot sector.
    #[test]
    fn takes_a_near_jump() {
        let img = with(&fat32(512, 2), 0, &[(0, &[0xe9])]);
        assert!(set_in(&img, &everything()).0.is_ok());
    }

    /// The backup boot sector is patched only when its signature and
    /// geometry are the boot sector's; anything else in it may differ, and
    /// stays.
    #[test]
    fn leaves_a_backup_that_isnt_the_boot_sectors_copy() {
        // autorewritten
        const BACKUP: usize = 6 * 512;
        let cases: [(Field<'_>, bool); 14] = [
            ((0, &[0]), false),
            ((11, &[0, 4]), false),
            ((14, &[31]), false),
            ((16, &[1]), false),
            ((22, &[8]), false),
            ((36, &[9]), false),
            ((50, &[7]), false),
            ((66, &[0]), false),
            ((510, &[0]), false),
            ((3, b"another"), true),
            ((13, &[8]), true),
            ((21, &[0xff]), true),
            ((67, &[9; 4]), true),
            ((100, b"boot code"), true),
        ];
        for (difference, patched) in cases {
            let img = with(&fat32(512, 2), BACKUP, &[difference]);
            let (said, after) = set_in(&img, &all_but_media());
            let said = said.unwrap();
            let named = said.iter().any(|w| w == "backup boot sector 6");
            assert_eq!(named, patched, "{difference:?}");
            let fields: Vec<Field<'_>> = IN_FAT32.into_iter().filter(|f| f.0 != 21).collect();
            let mut want = with(&img, 0, &fields);
            if patched {
                want = with(&want, BACKUP, &fields);
            }
            assert!(after == want, "{difference:?}");
        }
    }

    /// 0 and 0xFFFF mean no backup boot sector, and one past the reserved
    /// area (here in a FAT) isn't one.
    #[test]
    fn finds_the_backup_in_the_reserved_area_alone() {
        // autorewritten
        for (n, there) in [(1, true), (31, true), (32, false), (33, false)] {
            let (said, _) = set_in(&fat32_with_backup_at(n), &all_but_media());
            let word = format!("backup boot sector {n}");
            assert_eq!(said.unwrap().contains(&word), there, "{n}");
        }
        for none in [[0, 0], [0xff, 0xff]] {
            let img = with(&fat32(512, 2), 0, &[(50, &none)]);
            let (said, after) = set_in(&img, &everything());
            assert_eq!(said.unwrap().len(), 4);
            assert!(after[512..32 * 512] == img[512..32 * 512]);
        }
    }

    /// Where a device ends too soon, the error says what couldn't be read,
    /// and the boot sector is as it was.
    #[test]
    fn a_failed_read_leaves_the_boot_sector() {
        // autorewritten
        let small = fat32(512, 2);
        let big = fat32(4096, 2);
        let huge = with(&small, 0, &[(36, &[0xff; 4])]);
        let (all, no_media) = (everything(), all_but_media());
        let first_fat: &[Field<'_>] = &[(32 * 512, &[0xf0])];
        let cases: [(&[u8], &Set, &str, &[Field<'_>]); 7] = [
            (&[], &all, "512 bytes at 0", &[]),
            (&small[..511], &all, "512 bytes at 0", &[]),
            (&big[..4095], &all, "4096 bytes at 0", &[]),
            (&small[..6 * 512 + 511], &no_media, "512 bytes at 3072", &[]),
            (&small[..32 * 512], &all, "512 bytes at 16384", &[]),
            (&small[..40 * 512], &all, "512 bytes at 20480", first_fat),
            // The second FAT further off than 32 bits can say.
            (&huge, &all, "512 bytes at 2199023271424", first_fat),
        ];
        for (img, s, what, changed) in cases {
            let (said, after) = set_in(img, s);
            assert_eq!(
                said.unwrap_err(),
                format!("reading {what}: failed to fill whole buffer")
            );
            assert!(after == with(img, 0, changed), "{what}");
        }
    }

    /// Opened for reading alone, a FAT fails at the first write: a FAT's
    /// sector, else the backup, else the boot sector.
    #[test]
    fn a_failed_write_says_where() {
        // autorewritten
        let fat16 = sample::fat16(200, 1, "X");
        for (img, s, at) in [
            (fat32(512, 2), everything(), 16384),
            (fat32(512, 2), all_but_media(), 3072),
            (fat16, all_but_media(), 0),
        ] {
            let (_dir, path) = file_of(&img);
            let error = set(&File::open(&path).unwrap(), &s).unwrap_err();
            let start = format!("writing 512 bytes at {at}: ");
            assert!(error.starts_with(&start), "{error}");
            assert!(fs::read(&path).unwrap() == img);
        }
    }

    /// The FATs are written first and the boot sector last, so one that says
    /// the new media byte has it everywhere; and only whole sectors are
    /// written.  Linux appends every write to a file opened so, wherever it
    /// was meant to go: the file's end is a log of them.
    #[cfg(target_os = "linux")]
    #[test]
    fn writes_the_boot_sector_last() {
        // autorewritten
        const BPS: usize = 1024;
        // A mark in each sector tells them apart.
        let marks: [Field<'_>; 3] = [
            (6 * BPS + 600, b"backup"),
            (32 * BPS + 600, b"FAT 1"),
            (40 * BPS + 600, b"FAT 2"),
        ];
        let img = with(&fat32(1024, 2), 0, &marks);
        let (said, after) = set_in(&img, &everything());
        said.unwrap();

        let (_dir, path) = file_of(&img);
        let f = OpenOptions::new()
            .read(true)
            .append(true)
            .open(&path)
            .unwrap();
        assert_eq!(
            set(&f, &everything()).unwrap_err(),
            "the boot sector read back isn't what was written"
        );
        let log = fs::read(&path).unwrap().split_off(img.len());
        let sectors = [32, 40, 6, 0].map(|n| &after[n * BPS..][..BPS]);
        assert!(log == sectors.concat());
    }

    /// What the probe refuses is written first and reported then.
    #[test]
    fn probes_what_it_wrote() {
        // autorewritten
        let img = fat32(512, 2);
        let bad_media = Set {
            media: Some(0x12),
            ..Set::default()
        };
        let (said, after) = set_in(&img, &bad_media);
        assert_eq!(
            said.unwrap_err(),
            "the FAT doesn't probe as one after writing"
        );
        let everywhere = [21, 6 * 512 + 21, 32 * 512, 40 * 512].map(|at| (at, &[0x12][..]));
        assert!(after == with(&img, 0, &everywhere));

        // With this OEM name the probe sees an NTFS, whose ID is in what
        // is a FAT32's label.
        let ntfs = Set {
            oem: Some(*b"NTFS    "),
            ..Set::default()
        };
        assert_eq!(
            set_in(&img, &ntfs).0.unwrap(),
            ["backup boot sector 6", "OEM name \"NTFS\""]
        );
        let ntfs_with_id = Set {
            id: Some(0x0a0b_0c0d),
            ..ntfs
        };
        assert_eq!(
            set_in(&img, &ntfs_with_id).0.unwrap_err(),
            "its volume ID reads back as Some(\"202020454D414E4F\"), not 0A0B-0C0D"
        );
    }

    /// The log's OEM name is quoted, without the white space at its end.
    #[test]
    fn says_the_oem_name() {
        // autorewritten
        for (oem, word) in [
            (b"Haiku   ", r#"OEM name "Haiku""#),
            (b"  a b   ", r#"OEM name "  a b""#),
            (b"a\"b\\    ", r#"OEM name "a\"b\\""#),
            (b"        ", r#"OEM name """#),
            (b"IBM\0\0\0\0\0", r#"OEM name "IBM\0\0\0\0\0""#),
            (b"abcdef\xff\n", "OEM name \"abcdef\u{fffd}\""),
        ] {
            let s = Set {
                oem: Some(*oem),
                ..Set::default()
            };
            let (said, _) = set_in(&fat32(512, 2), &s);
            assert_eq!(said.unwrap().last().unwrap(), word);
        }
    }

    #[test]
    fn volume_ids() {
        // autorewritten
        assert_eq!(parse_id("0000-0000"), Some(0));
        assert_eq!(parse_id("BC00-0001"), Some(0xbc00_0001));
        assert_eq!(parse_id("12ab-CDef"), Some(0x12ab_cdef));
        assert_eq!(parse_id("FFFF-FFFF"), Some(u32::MAX));
        for bad in [
            "",
            "-",
            "BC000001",
            "BC00-001",
            "C00-00001",
            "BC00-00001",
            "BC00-0001-",
            "BC00--001",
            "+C00-0001",
            "BC00-+001",
            "BC00-000G",
            " C00-0001",
            "BC00-0001 ",
            "é00-0001",
        ] {
            assert_eq!(parse_id(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn oem_names() {
        assert_eq!(parse_oem("MSWIN4.1"), Some(*b"MSWIN4.1"));
        assert_eq!(parse_oem("BSD4.4"), Some(*b"BSD4.4  "));
        assert_eq!(parse_oem(" ~"), Some(*b" ~      "));
        assert_eq!(parse_oem(" "), Some([b' '; 8]));
        for bad in ["", "123456789", "a\tb", "a\x1f", "a\x7f", "é"] {
            assert_eq!(parse_oem(bad), None, "{bad:?}");
        }
    }

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn arguments() {
        // autorewritten
        for line in [
            "/dev/rdsk/c1t0d0s0 --id BC00-0001 --media 0xf0 --oem BSD4.4 --hidden 40",
            "/dev/rdsk/c1t0d0s0 --hidden 40 --oem BSD4.4 --media 0xF0 --id bc00-0001",
        ] {
            let want = ("/dev/rdsk/c1t0d0s0".to_string(), everything());
            assert_eq!(parse(&words(line)), Some(want));
        }
        for bad in [
            "",
            "/dev/x",
            "--id BC00-0001",
            "--id BC00-0001 /dev/x",
            "-x --id BC00-0001",
            "/dev/x --id",
            "/dev/x --id BC00-0001 --oem",
            "/dev/x --id BC000001",
            "/dev/x --id BC00-0001 --id BC00-0002",
            "/dev/x --media 0xf0 --media 0xf0",
            "/dev/x --oem A --oem B",
            "/dev/x --hidden 0 --hidden 1",
            "/dev/x --oem 123456789",
            "/dev/x --size 1",
            "/dev/x --id BC00-0001 --size 1",
        ] {
            assert_eq!(parse(&words(bad)), None, "{bad:?}");
        }
        // A value may look like an option, and hold spaces.
        for name in ["--id", "a b "] {
            let args = ["/dev/x", "--oem", name].map(str::to_string);
            let (_, s) = parse(&args).unwrap();
            assert_eq!(s.oem, parse_oem(name));
        }
    }

    /// A FAT's media byte is 0xF0, or 0xF8 to 0xFF.
    #[test]
    fn media_bytes_and_hidden_sectors() {
        // autorewritten
        let one = |option: &str, value: &str| {
            let args = ["/dev/x", option, value].map(str::to_string);
            parse(&args).map(|(_, s)| s)
        };
        for (value, media) in [("0xf0", 0xf0), ("0xf8", 0xf8), ("0xFF", 0xff)] {
            assert_eq!(one("--media", value).unwrap().media, Some(media));
        }
        for bad in [
            "", "0x", "f8", "0Xf8", "248", "0x12", "0xef", "0xf1", "0xf7", "0x1f0",
        ] {
            assert_eq!(one("--media", bad), None, "{bad:?}");
        }
        for (value, hidden) in [("0", 0), ("2048", 2048), ("4294967295", u32::MAX)] {
            assert_eq!(one("--hidden", value).unwrap().hidden, Some(hidden));
        }
        for bad in ["", " 4", "-1", "0x10", "4294967296"] {
            assert_eq!(one("--hidden", bad), None, "{bad:?}");
        }
    }

    #[test]
    fn exit_codes() {
        // autorewritten
        let (dir, path) = file_of(&fat32(512, 2));
        let run = |dev: &str| main(&words(&format!("{dev} --id BC00-0001")));
        assert_eq!(run(path.to_str().unwrap()), 0);
        assert_eq!(fs::read(&path).unwrap()[67..71], [0x01, 0x00, 0x00, 0xbc]);

        let missing = dir.path().join("missing");
        assert_eq!(run(missing.to_str().unwrap()), 1);
        assert!(!missing.exists());

        fs::write(&path, [0; 512]).unwrap();
        assert_eq!(run(path.to_str().unwrap()), 1);
        assert_eq!(main(&[]), 2);
    }
}
