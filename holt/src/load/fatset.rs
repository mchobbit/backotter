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
    use super::*;
    use crate::probe::fat::sample::{fat16, fat32};

    fn file_with(tag: &str, img: &[u8]) -> (crate::testutil::TempDir, std::path::PathBuf) {
        let t = crate::testutil::TempDir::new(tag);
        let p = t.path().join("fat.img");
        std::fs::write(&p, img).unwrap();
        (t, p)
    }

    /// A FAT32 as mkfs -F pcfs leaves one (volume ID 0, "MSWIN4.1", media
    /// 0xF8, a backup boot sector at 6, FAT entry 0 0x0FFFFFF8 in both
    /// FATs): the source's ID, media, OEM name and hidden sectors set in
    /// the boot sector, its backup and both FATs, and nothing else.
    #[test]
    fn sets_a_fat32s_fields_everywhere_they_are() {
        // autoreviewed: original kept
        let mut img = fat32(70000, 0, "NONAME");
        img[3..11].copy_from_slice(b"MSWIN4.1");
        img[28..32].copy_from_slice(&0u32.to_le_bytes());
        let boot: Vec<u8> = img[..512].to_vec();
        img[6 * 512..7 * 512].copy_from_slice(&boot);
        let fatsz = le32(&img, 36) as usize;
        for i in 0..2 {
            let o = (32 + i * fatsz) * 512;
            img[o..o + 8].copy_from_slice(&[0xf8, 0xff, 0xff, 0x0f, 0xff, 0xff, 0xff, 0x0f]);
        }
        let (_t, p) = file_with("fatset-32", &img);
        let f = OpenOptions::new().read(true).write(true).open(&p).unwrap();
        let s = Set {
            id: Some(0xbc00_0001),
            media: Some(0xf0),
            oem: parse_oem("BSD4.4"),
            hidden: Some(40),
        };
        let said = set(&f, &s).unwrap();
        assert_eq!(
            said,
            [
                "volume ID BC00-0001",
                "media 0xf0 (boot sector and 2 FATs)",
                "backup boot sector 6",
                "OEM name \"BSD4.4\"",
                "hidden sectors 40"
            ]
        );
        let out = std::fs::read(&p).unwrap();
        for sec in [0, 6] {
            let b = &out[sec * 512..(sec + 1) * 512];
            assert_eq!(
                (le32(b, 67), b[21], &b[3..11], le32(b, 28)),
                (0xbc00_0001, 0xf0, &b"BSD4.4  "[..], 40),
                "sector {sec}"
            );
        }
        for i in 0..2 {
            let o = (32 + i * fatsz) * 512;
            assert_eq!(
                &out[o..o + 8],
                &[0xf0, 0xff, 0xff, 0x0f, 0xff, 0xff, 0xff, 0x0f]
            );
        }
        // Every other byte is as it was.
        let mut want = img.clone();
        for sec in [0, 6] {
            let b = &mut want[sec * 512..(sec + 1) * 512];
            b[67..71].copy_from_slice(&0xbc00_0001u32.to_le_bytes());
            b[21] = 0xf0;
            b[3..11].copy_from_slice(b"BSD4.4  ");
            b[28..32].copy_from_slice(&40u32.to_le_bytes());
        }
        for i in 0..2 {
            want[(32 + i * fatsz) * 512] = 0xf0;
        }
        assert!(out == want);
        let c = crate::probe::fat::probe(&crate::bytes::MemSource(out)).unwrap();
        assert_eq!(c.uuid.as_deref(), Some("BC00-0001"));
    }

    /// FAT16: the volume ID at 39, no backup boot sector; the volume ID
    /// alone leaves the FATs as they are.
    #[test]
    fn sets_a_fat16s_volume_id() {
        // autoreviewed: original kept
        let img = fat16(8192, 0x1234_5678, "ESP");
        let (_t, p) = file_with("fatset-16", &img);
        let f = OpenOptions::new().read(true).write(true).open(&p).unwrap();
        assert_eq!(
            set(
                &f,
                &Set {
                    id: parse_id("0A0B-0C0D"),
                    ..Set::default()
                }
            )
            .unwrap(),
            ["volume ID 0A0B-0C0D"]
        );
        let out = std::fs::read(&p).unwrap();
        assert_eq!(le32(&out, 39), 0x0a0b_0c0d);
        let mut want = img.clone();
        want[39..43].copy_from_slice(&0x0a0b_0c0du32.to_le_bytes());
        assert!(out == want);
    }

    /// Not a FAT, or one without an extended boot record: refused, nothing
    /// written.
    #[test]
    fn refuses_what_isnt_a_fat_with_a_volume_id() {
        // autoreviewed: original kept
        let (_t, p) = file_with("fatset-none", &vec![0u8; 8192]);
        let f = OpenOptions::new().read(true).write(true).open(&p).unwrap();
        assert_eq!(
            set(
                &f,
                &Set {
                    id: Some(1),
                    ..Set::default()
                }
            )
            .unwrap_err(),
            "no FAT boot sector"
        );
        let mut img = fat16(8192, 1, "X");
        img[38] = 0;
        let (_t2, p2) = file_with("fatset-noebr", &img);
        let f = OpenOptions::new().read(true).write(true).open(&p2).unwrap();
        assert!(
            set(
                &f,
                &Set {
                    id: Some(1),
                    ..Set::default()
                }
            )
            .unwrap_err()
            .contains("no extended boot record")
        );
        assert!(std::fs::read(&p2).unwrap() == img);
    }

    #[test]
    fn arguments() {
        // autoreviewed: original kept
        let a = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(
            parse(&a(
                "/dev/rdsk/c1t0d0s0 --id BC00-0001 --media 0xf0 --oem BSD4.4 --hidden 40"
            )),
            Some((
                "/dev/rdsk/c1t0d0s0".into(),
                Set {
                    id: Some(0xbc00_0001),
                    media: Some(0xf0),
                    oem: parse_oem("BSD4.4"),
                    hidden: Some(40)
                }
            ))
        );
        for bad in [
            "",
            "/dev/x",
            "--id BC00-0001",
            "/dev/x --id BC000001",
            "/dev/x --media f8",
            "/dev/x --media 0x12",
            "/dev/x --id BC00-0001 --id BC00-0002",
            "/dev/x --oem 123456789",
            "/dev/x --hidden -1",
            "/dev/x --size 1",
        ] {
            assert_eq!(parse(&a(bad)), None, "{bad:?}");
        }
        assert_eq!(parse_id("0000-0000"), Some(0));
        assert_eq!(parse_oem("MSWIN4.1"), Some(*b"MSWIN4.1"));
    }
}
