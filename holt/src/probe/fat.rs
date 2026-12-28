//! Boot-sector filesystems: FAT12/16/32 (ESPs), exFAT and NTFS.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, le16, le32, le64, sub, u8_at};
use crate::json::Obj;

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    let boot_sector = src.read_exact_at(0, 512)?;
    let oem_name = sub(&boot_sector, 3, 8);
    match oem_name {
        b"NTFS    " => ntfs(&boot_sector),
        b"EXFAT   " => exfat(&boot_sector),
        _ => vfat(src, &boot_sector),
    }
}

/// The ID of a FAT or an exFAT, as blkid writes it: `1A2B-3C4D`.
fn volume_id(serial: u32) -> String {
    format!("{:04X}-{:04X}", serial >> 16, serial & 0xffff)
}

fn vfat(src: &dyn ByteSource, b: &[u8]) -> Option<Content> {
    // autoreviewed: original kept
    if b[510] != 0x55 || b[511] != 0xaa {
        // mkfs.fat always writes the signature; very old DOS disks may not,
        // but those don't hold ESPs.
        return None;
    }
    if !(b[0] == 0xeb || b[0] == 0xe9) {
        return None;
    }
    let bps = u64::from(le16(b, 11));
    let spc = u64::from(u8_at(b, 13));
    let reserved = u64::from(le16(b, 14));
    let fats = u64::from(u8_at(b, 16));
    let root_entries = u64::from(le16(b, 17));
    let total16 = u64::from(le16(b, 19));
    let media = u8_at(b, 21);
    let fatsz16 = u64::from(le16(b, 22));
    let total32 = u64::from(le32(b, 32));
    if !matches!(bps, 512 | 1024 | 2048 | 4096)
        || spc == 0
        || !spc.is_power_of_two()
        || reserved == 0
        || fats == 0
        || fats > 4
    {
        return None;
    }
    if !(media == 0xf0 || media >= 0xf8) {
        return None;
    }
    let fatsz = if fatsz16 != 0 {
        fatsz16
    } else {
        u64::from(le32(b, 36))
    };
    let total = if total16 != 0 { total16 } else { total32 };
    if fatsz == 0 || total == 0 {
        return None;
    }
    let root_dir_sectors = (root_entries * 32).div_ceil(bps);
    let meta = reserved + fats * fatsz + root_dir_sectors;
    let clusters = total.checked_sub(meta)? / spc;
    // As blkid decides: a zero 16-bit FAT size means the FAT32 layout
    // (however few clusters); otherwise the cluster count picks 12 or 16.
    let bits = if fatsz16 == 0 {
        32
    } else if clusters < 4085 {
        12
    } else {
        16
    };
    // The extended boot record sits at 36 (FAT12/16) or 64 (FAT32).
    let ebr = if bits == 32 { 64 } else { 36 };
    let has_ebr = u8_at(b, ebr + 2) == 0x29;
    let serial = has_ebr.then(|| le32(b, ebr + 3));
    let bs_label = if has_ebr {
        crate::bytes::label(sub(b, ebr + 7, 11)).filter(|l| l != "NO NAME")
    } else {
        None
    };
    // The label people see is the root directory's volume-label entry; the
    // boot sector's copy is often stale.  FAT32's root directory is a
    // cluster chain: read only its first cluster, where mkfs.fat and fatlabel
    // put the label.  `BPB_RootClus`'s top 4 bits are reserved, as in every
    // FAT32 entry, and masked off as the kernel and fatfs.rs do.
    let root_cluster = le32(b, 44) & 0x0fff_ffff;
    let root_dir_offset = if bits == 32 {
        let root_cluster = u64::from(root_cluster);
        (reserved + fats * fatsz + root_cluster.saturating_sub(2) * spc) * bps
    } else {
        (reserved + fats * fatsz) * bps
    };
    let root_len = if bits == 32 {
        spc * bps
    } else {
        root_dir_sectors * bps
    };
    let dir_label = root_dir_label(&src.read_at(root_dir_offset, root_len.min(65536) as usize));
    let mut d = Obj::new()
        .set("fat_bits", bits)
        .set("bytes_per_sector", bps)
        .set("sectors_per_cluster", spc)
        .set("cluster_size", bps * spc)
        .set("reserved_sectors", reserved)
        .set("fats", fats)
        .set("fat_sectors", fatsz)
        .set("total_sectors", total)
        .set("size_bytes", total * bps)
        .set("clusters", clusters)
        .set("hidden_sectors", le32(b, 28))
        // The geometry the FAT was made for (BPB_SecPerTrk, BPB_NumHeads),
        // which load gives mkfs.fat: it rounds the count to whole tracks.
        .set("sectors_per_track", le16(b, 24))
        .set("heads", le16(b, 26))
        .set("media", format!("0x{media:02x}"))
        .set("oem_name", crate::bytes::label(sub(b, 3, 8)));
    if bits != 32 {
        d.put("root_entries", root_entries);
    } else {
        d.put("root_cluster", root_cluster);
        d.put("fsinfo_sector", le16(b, 48));
        d.put("backup_boot_sector", le16(b, 50));
    }
    d.put("boot_sector_label", bs_label.clone());
    Some(Content {
        kind: "vfat".into(),
        usage: "filesystem",
        uuid: serial.map(|s| format!("{:04X}-{:04X}", s >> 16, s & 0xffff)),
        label: dir_label.or(bs_label),
        version: Some(format!("FAT{bits}")),
        details: d,
        extra: None,
    })
}

/// The volume label entry in a FAT directory, skipping deleted entries and
/// long-name pieces.
fn root_dir_label(dir: &[u8]) -> Option<String> {
    // autoreviewed: original kept
    for e in dir.chunks_exact(32) {
        match e[0] {
            0x00 => return None,
            0xe5 => continue,
            _ => {}
        }
        let attr = e[11];
        if attr & 0x0f == 0x0f {
            continue; // long file name entry
        }
        if attr & 0x08 != 0 && attr & 0x10 == 0 {
            return crate::bytes::label(&e[0..11]).filter(|l| l != "NO NAME");
        }
    }
    None
}

fn exfat(b: &[u8]) -> Option<Content> {
    // autorewritten
    // Both sizes are powers of two, stored as the exponent.
    let sector_shift = u8_at(b, 108);
    let cluster_shift = u8_at(b, 109); // in sectors
    if !matches!(sector_shift, 9..=12) || cluster_shift > 25 {
        return None;
    }
    let details = Obj::new()
        .set("bytes_per_sector", 1u64 << sector_shift)
        .set("cluster_size", 1u64 << (sector_shift + cluster_shift))
        // A damaged length may lose its top bits here, but can't panic.
        .set("size_bytes", le64(b, 72) << sector_shift)
        .set("revision", format!("{}.{}", u8_at(b, 105), u8_at(b, 104)));
    Some(Content {
        kind: "exfat".into(),
        usage: "filesystem",
        uuid: Some(volume_id(le32(b, 100))),
        label: None,
        version: None,
        details,
        extra: None,
    })
}

fn ntfs(b: &[u8]) -> Option<Content> {
    // autorewritten
    let bytes_per_sector = u64::from(le16(b, 11));
    if !matches!(bytes_per_sector, 256 | 512 | 1024 | 2048 | 4096) {
        return None;
    }
    let cluster_size = match u8_at(b, 13) {
        0 => return None,
        sectors @ ..=0x80 => u64::from(sectors) * bytes_per_sector,
        // Values above 0x80 encode a cluster size of 2^(256 - n) bytes
        // (taken as 2^31 at most).
        n => 1 << (256 - u32::from(n)).min(31),
    };
    let sectors = le64(b, 0x28);
    let details = Obj::new()
        .set("bytes_per_sector", bytes_per_sector)
        .set("cluster_size", cluster_size)
        .set("size_bytes", sectors.saturating_mul(bytes_per_sector))
        .set("mft_cluster", le64(b, 0x30));
    Some(Content {
        kind: "ntfs".into(),
        usage: "filesystem",
        uuid: Some(format!("{:016X}", le64(b, 0x48))),
        label: None,
        version: None,
        details,
        extra: None,
    })
}

#[cfg(test)]
pub mod sample {
    /// A FAT32 filesystem's boot sector and root directory, as `mkfs.fat -F
    /// 32 -n LABEL` lays them out: 512-byte sectors, 1 sector/cluster.
    /// Only the start of the volume is materialised (through the first
    /// root directory cluster), so big volumes stay cheap.
    pub fn fat32(total_sectors: u32, serial: u32, label: &str) -> Vec<u8> {
        // autorewritten
        let fat_sectors = total_sectors / 128 + 1;
        let root_dir = (32 + 2 * fat_sectors as usize) * 512;
        let label = padded(label);
        let mut img = vec![0u8; root_dir + 8 * 512];
        write(
            &mut img,
            &[
                (0, &[0xeb, 0x58, 0x90]), // the jump over the fields
                (3, b"mkfs.fat"),
                (11, &512u16.to_le_bytes()),  // bytes per sector
                (13, &[1]),                   // sectors per cluster
                (14, &32u16.to_le_bytes()),   // reserved sectors
                (16, &[2]),                   // FATs
                (21, &[0xf8]),                // media: a hard disk
                (28, &2048u32.to_le_bytes()), // hidden sectors
                (32, &total_sectors.to_le_bytes()),
                (36, &fat_sectors.to_le_bytes()),
                (44, &2u32.to_le_bytes()), // root directory's cluster
                (48, &1u16.to_le_bytes()), // FSInfo sector
                (50, &6u16.to_le_bytes()), // backup boot sector
                (66, &[0x29]),             // extended boot record
                (67, &serial.to_le_bytes()),
                (71, &label),
                (82, b"FAT32   "),
                (510, &[0x55, 0xaa]),
                (root_dir, &label),
                (root_dir + 11, &[0x08]), // a volume label
            ],
        );
        img
    }

    /// FAT16 like `mkfs.fat -F 16`: 4 sectors/cluster, 512 root entries.
    /// The label is in the boot sector only.
    pub fn fat16(total_sectors: u16, serial: u32, label: &str) -> Vec<u8> {
        // autorewritten
        let label = padded(if label.is_empty() { "NO NAME" } else { label });
        let mut img = vec![0u8; total_sectors as usize * 512];
        write(
            &mut img,
            &[
                (0, &[0xeb, 0x3c, 0x90]), // the jump over the fields
                (3, b"mkfs.fat"),
                (11, &512u16.to_le_bytes()), // bytes per sector
                (13, &[4]),                  // sectors per cluster
                (14, &4u16.to_le_bytes()),   // reserved sectors
                (16, &[2]),                  // FATs
                (17, &512u16.to_le_bytes()), // root directory entries
                (19, &total_sectors.to_le_bytes()),
                (21, &[0xf8]),              // media: a hard disk
                (22, &64u16.to_le_bytes()), // sectors per FAT
                (38, &[0x29]),              // extended boot record
                (39, &serial.to_le_bytes()),
                (43, &label),
                (54, b"FAT16   "),
                (510, &[0x55, 0xaa]),
            ],
        );
        img
    }

    /// Writes each of FIELDS, bytes at an offset, into IMG.
    fn write(img: &mut [u8], fields: &[(usize, &[u8])]) {
        for &(at, bytes) in fields {
            img[at..][..bytes.len()].copy_from_slice(bytes);
        }
    }

    fn padded(label: &str) -> [u8; 11] {
        let mut field = [b' '; 11];
        field[..label.len()].copy_from_slice(label.as_bytes());
        field
    }
}

#[cfg(test)]
mod tests {
    use super::sample::*;
    use super::*;
    use crate::bytes::MemSource;
    use crate::json::Value;
    use std::cell::RefCell;

    /// IMG with each of FIELDS, bytes at an offset, written over it (and
    /// zeros added up to there, if it ends before).
    fn with(mut img: Vec<u8>, fields: &[(usize, &[u8])]) -> Vec<u8> {
        for &(at, bytes) in fields {
            let end = at + bytes.len();
            img.resize(img.len().max(end), 0);
            img[at..end].copy_from_slice(bytes);
        }
        img
    }

    /// An exFAT or NTFS boot sector: its OEM name, and FIELDS.
    fn boot_sector(oem_name: &[u8], fields: &[(usize, &[u8])]) -> Vec<u8> {
        with(with(vec![0; 512], &[(3, oem_name)]), fields)
    }

    fn found(img: Vec<u8>) -> Content {
        probe(&MemSource(img)).expect("not recognised")
    }

    fn refused(img: Vec<u8>) -> bool {
        probe(&MemSource(img)).is_none()
    }

    fn detail(img: Vec<u8>, key: &str) -> Value {
        let details = found(img).details.build();
        details.get(key).expect(key).clone()
    }

    fn version(img: Vec<u8>) -> String {
        found(img).version.unwrap()
    }

    /// Checks everything that `probe` says of IMG, the details' order too.
    /// EXPECTED is JSON, its white space only for the reader.
    #[track_caller]
    fn assert_content(img: Vec<u8>, expected: &str) {
        // autorewritten
        let c = found(img);
        let all = Obj::new()
            .set("kind", c.kind)
            .set("usage", c.usage)
            .set("uuid", c.uuid)
            .set("label", c.label)
            .set("version", c.version)
            .set("extra", c.extra)
            .set("details", c.details);
        let expected: String = expected.split_whitespace().collect();
        assert_eq!(all.build().compact(), expected);
    }

    /// The reads of IMG that `probe` asks for: offsets and lengths.
    fn reads(img: Vec<u8>) -> Vec<(u64, usize)> {
        // autorewritten
        struct Recorder(MemSource, RefCell<Vec<(u64, usize)>>);
        impl ByteSource for Recorder {
            fn size(&self) -> u64 {
                panic!("the size isn't needed")
            }
            fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
                self.1.borrow_mut().push((offset, len));
                self.0.read_at(offset, len)
            }
        }
        let src = Recorder(MemSource(img), RefCell::default());
        probe(&src);
        src.1.into_inner()
    }

    /// A directory entry: a name, padded, and its attributes.
    fn entry(name: &[u8; 11], attributes: u8) -> [u8; 32] {
        let mut e = [0; 32];
        e[..11].copy_from_slice(name);
        e[11] = attributes;
        e
    }

    #[test]
    fn fat32_esp() {
        // autorewritten
        assert_content(
            fat32(1_048_576, 0x1a2b_3c4d, "EFI"),
            r#"{"kind": "vfat", "usage": "filesystem", "uuid": "1A2B-3C4D",
                "label": "EFI", "version": "FAT32", "extra": null, "details": {
                "fat_bits": 32, "bytes_per_sector": 512, "sectors_per_cluster": 1,
                "cluster_size": 512, "reserved_sectors": 32, "fats": 2,
                "fat_sectors": 8193, "total_sectors": 1048576,
                "size_bytes": 536870912, "clusters": 1032158,
                "hidden_sectors": 2048, "sectors_per_track": 0, "heads": 0,
                "media": "0xf8", "oem_name": "mkfs.fat", "root_cluster": 2,
                "fsinfo_sector": 1, "backup_boot_sector": 6,
                "boot_sector_label": "EFI"}}"#,
        );
    }

    /// No two numbers alike.  The geometry (`BPB_SecPerTrk` at 24,
    /// `BPB_NumHeads` at 26) is what load gives mkfs.fat (the review of F5,
    /// 2026-12-16).  The root directory's label wins over the boot sector's.
    #[test]
    fn fat32_every_field() {
        // autorewritten
        let root_dir = (40 + 3 * 290 + (5 - 2) * 4) * 1024;
        let img = with(
            fat32(20_000, 0x0bad_cafe, "OLD"),
            &[
                (3, b"MSWIN4.1"),
                (11, &1024u16.to_le_bytes()),
                (13, &[4]),
                (14, &40u16.to_le_bytes()),
                (16, &[3]),
                (21, &[0xf0]),
                (24, &63u16.to_le_bytes()),
                (26, &255u16.to_le_bytes()),
                (28, &0x0012_3456u32.to_le_bytes()),
                (32, &300_000u32.to_le_bytes()),
                (36, &290u32.to_le_bytes()),
                (44, &5u32.to_le_bytes()),
                (48, &7u16.to_le_bytes()),
                (50, &9u16.to_le_bytes()),
                (root_dir, &entry(b"NEWLABEL   ", 0x08)),
            ],
        );
        assert_content(
            img,
            r#"{"kind": "vfat", "usage": "filesystem", "uuid": "0BAD-CAFE",
                "label": "NEWLABEL", "version": "FAT32", "extra": null, "details": {
                "fat_bits": 32, "bytes_per_sector": 1024, "sectors_per_cluster": 4,
                "cluster_size": 4096, "reserved_sectors": 40, "fats": 3,
                "fat_sectors": 290, "total_sectors": 300000,
                "size_bytes": 307200000, "clusters": 74772,
                "hidden_sectors": 1193046, "sectors_per_track": 63, "heads": 255,
                "media": "0xf0", "oem_name": "MSWIN4.1", "root_cluster": 5,
                "fsinfo_sector": 7, "backup_boot_sector": 9,
                "boot_sector_label": "OLD"}}"#,
        );
    }

    /// As above.  The root directory's 100 entries are rounded up to two
    /// whole sectors, 128 entries, and its label is the last of these.
    #[test]
    fn fat16_every_field() {
        // autorewritten
        let root_dir = (3 + 200) * 2048;
        let files = entry(b"FILE    TXT", 0x20).repeat(127);
        let img = with(
            fat16(50_000, 0xdead_beef, "OLD"),
            &[
                (3, b"        "),
                (11, &2048u16.to_le_bytes()),
                (13, &[2]),
                (14, &3u16.to_le_bytes()),
                (16, &[1]),
                (17, &100u16.to_le_bytes()),
                (21, &[0xf9]),
                (22, &200u16.to_le_bytes()),
                (24, &18u16.to_le_bytes()),
                (26, &80u16.to_le_bytes()),
                (28, &77u32.to_le_bytes()),
                (root_dir, &files),
                (root_dir + files.len(), &entry(b"NEWLABEL   ", 0x08)),
            ],
        );
        assert_content(
            img,
            r#"{"kind": "vfat", "usage": "filesystem", "uuid": "DEAD-BEEF",
                "label": "NEWLABEL", "version": "FAT16", "extra": null, "details": {
                "fat_bits": 16, "bytes_per_sector": 2048, "sectors_per_cluster": 2,
                "cluster_size": 4096, "reserved_sectors": 3, "fats": 1,
                "fat_sectors": 200, "total_sectors": 50000,
                "size_bytes": 102400000, "clusters": 24897,
                "hidden_sectors": 77, "sectors_per_track": 18, "heads": 80,
                "media": "0xf9", "oem_name": null, "root_entries": 100,
                "boot_sector_label": "OLD"}}"#,
        );
    }

    /// The FAT size's field, not the cluster count, makes a FAT32; the count
    /// tells FAT12 from FAT16.
    #[test]
    fn fat_kinds() {
        // autorewritten
        assert_eq!(version(fat32(20_000, 1, "TINY")), "FAT32");
        // 4 reserved, 128 of FATs, 32 of root directory; 4 sectors/cluster.
        let metadata = 164;
        assert_eq!(version(fat16(2880, 5, "FLOPPY")), "FAT12");
        assert_eq!(version(fat16(metadata + 4085 * 4 - 1, 5, "")), "FAT12");
        assert_eq!(version(fat16(metadata + 4085 * 4, 5, "")), "FAT16");
        // No room for a cluster, and none for the metadata.
        assert_eq!(detail(fat16(metadata, 5, ""), "clusters"), 0u64.into());
        assert!(refused(fat16(metadata - 1, 5, "")));
        // More clusters than a FAT16 can have.
        let total = 1_000_000u32.to_le_bytes();
        let img = with(fat16(200, 5, ""), &[(19, &[0, 0]), (32, &total)]);
        assert_eq!(version(img), "FAT16");
    }

    /// A 16-bit count that isn't 0 wins over the 32-bit one.
    #[test]
    fn old_counts_first() {
        let img = with(fat32(20_000, 1, ""), &[(19, &5000u16.to_le_bytes())]);
        assert_eq!(detail(img.clone(), "total_sectors"), 5000u64.into());
        assert_eq!(version(img), "FAT32");
        let new_fields: &[(usize, &[u8])] = &[(32, &[1; 4]), (36, &[1; 4])];
        let img = with(fat16(5000, 1, ""), new_fields);
        assert_eq!(detail(img.clone(), "total_sectors"), 5000u64.into());
        assert_eq!(detail(img, "fat_sectors"), 64u64.into());
    }

    #[test]
    fn boot_sector_checks() {
        // autorewritten
        let good = fat32(65536 * 2, 1, "X");
        let accepted = |at: usize, bytes: &[u8]| !refused(with(good.clone(), &[(at, bytes)]));
        let ok: &[(usize, &[u8])] = &[
            (0, &[0xe9]),
            (2, &[0]),
            (11, &512u16.to_le_bytes()),
            (11, &1024u16.to_le_bytes()),
            (11, &2048u16.to_le_bytes()),
            (11, &4096u16.to_le_bytes()),
            (13, &[2]),
            (13, &[128]),
            (14, &[1, 0]),
            (16, &[1]),
            (16, &[4]),
            (21, &[0xf0]),
            (21, &[0xf8]),
            (21, &[0xff]),
        ];
        for &(at, bytes) in ok {
            assert!(accepted(at, bytes), "{bytes:x?} at {at} refused");
        }
        let bad: &[(usize, &[u8])] = &[
            (510, &[0]),
            (511, &[0]),
            (0, &[0]),
            (0, &[0xea]),
            (11, &[0, 0]),
            (11, &256u16.to_le_bytes()),
            (11, &[0, 0x03]),
            (11, &513u16.to_le_bytes()),
            (11, &8192u16.to_le_bytes()),
            (13, &[0]),
            (13, &[3]),
            (14, &[0, 0]),
            (16, &[0]),
            (16, &[5]),
            (21, &[0x12]),
            (21, &[0xef]),
            (21, &[0xf1]),
            (21, &[0xf7]),
            (32, &[0; 4]), // no sectors
            (36, &[0; 4]), // no FAT
        ];
        for &(at, bytes) in bad {
            assert!(!accepted(at, bytes), "{bytes:x?} at {at} accepted");
        }
        // An MBR (GRUB, no BPB) isn't FAT.
        assert!(refused(crate::bootcode::samples::grub2_boot_img(1)));
    }

    /// load probes the boot sector alone: nothing after it is no error.  A
    /// part of it is nothing, whatever the OEM name.
    #[test]
    fn short_sources() {
        // autorewritten
        for mut img in [
            fat32(20_000, 1, "BACKOTTER"),
            fat16(5000, 1, "BACKOTTER"),
            boot_sector(b"NTFS    ", &[(11, &[0, 2]), (13, &[8])]),
            boot_sector(b"EXFAT   ", &[(108, &[9])]),
        ] {
            img.truncate(512);
            assert!(!refused(img.clone()));
            img.truncate(511);
            assert!(refused(img));
        }
        let mut img = fat32(20_000, 1, "BACKOTTER");
        img.truncate(512);
        assert_eq!(found(img).label.as_deref(), Some("BACKOTTER"));
    }

    /// The boot sector, then the root directory's start: 64 KiB at most, and
    /// of FAT32's its first cluster.
    #[test]
    fn root_dir_reads() {
        // autorewritten
        let fat32_with = |fields| reads(with(fat32(20_000, 1, ""), fields));
        let after_fats = 32 + 2 * 157;
        assert_eq!(fat32_with(&[]), [(0, 512), (after_fats * 512, 512)]);
        // 128 sectors of 1024 bytes are over 64 KiB.
        assert_eq!(
            fat32_with(&[(11, &[0, 4]), (13, &[128])])[1],
            (after_fats * 1024, 65536)
        );
        // The 512 entries of an old root directory, which a FAT32 shouldn't
        // have, take their 32 sectors but don't move it.
        let entries: &[(usize, &[u8])] = &[(17, &[0, 2])];
        assert_eq!(fat32_with(entries)[1], (after_fats * 512, 512));
        let clusters = detail(with(fat32(20_000, 1, ""), entries), "clusters");
        assert_eq!(clusters, (20_000 - after_fats - 32).into());
        // A cluster far past the end.
        assert_eq!(
            fat32_with(&[(13, &[8]), (44, &[0xff; 4])])[1],
            ((after_fats + 0x0fff_fffd * 8) * 512, 4096)
        );

        let fat16_with = |entries: u16| {
            let entries = entries.to_le_bytes();
            reads(with(fat16(5000, 1, ""), &[(17, &entries)]))[1]
        };
        let after_fats = (4 + 2 * 64) * 512;
        assert_eq!(fat16_with(0), (after_fats, 0));
        assert_eq!(fat16_with(1), (after_fats, 512));
        assert_eq!(fat16_with(17), (after_fats, 1024));
        assert_eq!(fat16_with(4096), (after_fats, 65536));

        // No FAT, no second read.
        assert_eq!(reads(vec![0; 4096]), [(0, 512)]);
    }

    /// ext-audit 011: `BPB_RootClus`'s reserved top 4 bits set: the root
    /// directory is still cluster 2's, its label read there, and the dump
    /// says 2.
    #[test]
    fn root_cluster_reserved_bits_masked() {
        // autorewritten
        let root_dir = (32 + 2 * 157) * 512;
        for (field, cluster) in [(0xf000_0002_u32, 2u64), (0, 0), (0x1000_0001, 1)] {
            let img = with(
                fat32(20_000, 1, "OLD"),
                &[(root_dir, b"NEWLABEL   "), (44, &field.to_le_bytes())],
            );
            assert_eq!(detail(img.clone(), "root_cluster"), cluster.into());
            // Clusters 0 and 1 don't exist: the first one is read then.
            assert_eq!(found(img).label.as_deref(), Some("NEWLABEL"));
        }
    }

    /// Without the extended boot record's 0x29 there is no ID, and no label
    /// but the root directory's.
    #[test]
    fn no_extended_boot_record() {
        // autorewritten
        for signature in [0, 0x28] {
            let c = found(with(fat32(20_000, 1, "EFI"), &[(66, &[signature])]));
            assert_eq!((c.uuid, c.label.as_deref()), (None, Some("EFI")));
            assert!(
                c.details
                    .build()
                    .get("boot_sector_label")
                    .unwrap()
                    .is_null()
            );
            let c = found(with(fat16(5000, 1, "EFI"), &[(38, &[signature])]));
            assert_eq!((c.uuid, c.label), (None, None));
        }
    }

    #[test]
    fn boot_sector_labels() {
        // autorewritten
        assert_eq!(found(fat16(5000, 0, "")).uuid.as_deref(), Some("0000-0000"));
        for (label, seen) in [
            ("ELEVENCHARS", Some("ELEVENCHARS")),
            ("no name", Some("no name")),
            ("NO NAME", None),
            ("", None), // the sample's NO NAME
            (" ", None),
        ] {
            let img = fat16(5000, 1, label);
            assert_eq!(found(img.clone()).label.as_deref(), seen);
            assert_eq!(detail(img, "boot_sector_label"), seen.into());
        }
    }

    #[test]
    fn root_dir_labels() {
        // autorewritten
        let label = |entries: &[[u8; 32]]| root_dir_label(&entries.concat());
        let home = entry(b"HOME       ", 0x08);
        let found = Some("HOME".to_string());
        assert_eq!(label(&[]), None);
        assert_eq!(label(&[home]), found);

        // Entries that aren't labels are passed over.
        for (name, attributes) in [
            (b"\xe5LD        ", 0x08), // deleted
            (b"FILE    TXT", 0x20),
            (b"SUBDIR     ", 0x10),
            (b"SUBDIR     ", 0x18),      // a directory, whatever 0x08 says
            (b"Al\0o\0n\0g\0 \0", 0x0f), // a piece of a long name
            (b"Al\0o\0n\0g\0 \0", 0x4f),
        ] {
            let other = entry(name, attributes);
            assert_eq!(label(&[other]), None, "{attributes:#x}");
            assert_eq!(label(&[other, home]), found, "{attributes:#x}");
        }
        // Other attributes don't matter to a label.
        for attributes in [0x28, 0x0b, 0x0e, 0xc8] {
            assert_eq!(label(&[entry(b"HOME       ", attributes)]), found);
        }

        // The first label decides, even one that says none.
        let first = label(&[entry(b"FIRST-LABEL", 0x08), home]);
        assert_eq!(first.as_deref(), Some("FIRST-LABEL"));
        assert_eq!(label(&[entry(b"NO NAME    ", 0x08), home]), None);
        assert_eq!(label(&[entry(b"           ", 0x08), home]), None);
        // 0x05 for a first 0xe5 stays as it is.
        let escaped = label(&[entry(b"\x05LD        ", 0x08)]);
        assert_eq!(escaped.as_deref(), Some("\u{5}LD"));
        // A zero first byte is the directory's end.
        assert_eq!(label(&[entry(b"\0          ", 0x20), home]), None);
        // A piece of an entry is none.
        assert_eq!(root_dir_label(&home[..31]), None);
    }

    #[test]
    fn exfat_fields() {
        // autorewritten
        let good = boot_sector(
            b"EXFAT   ",
            &[
                (72, &(1u64 << 21).to_le_bytes()),
                (100, &0x02ab_cdefu32.to_le_bytes()),
                (104, &[2, 1]),
                (108, &[9, 8]),
            ],
        );
        assert_content(
            good.clone(),
            r#"{"kind": "exfat", "usage": "filesystem", "uuid": "02AB-CDEF",
                "label": null, "version": null, "extra": null, "details": {
                "bytes_per_sector": 512, "cluster_size": 131072,
                "size_bytes": 1073741824, "revision": "1.2"}}"#,
        );
        let shifts = |sector, cluster| with(good.clone(), &[(108, &[sector, cluster])]);
        assert_eq!(detail(shifts(12, 25), "cluster_size"), (1u64 << 37).into());
        for (sector, cluster) in [(8, 8), (13, 8), (9, 26), (255, 255)] {
            assert!(refused(shifts(sector, cluster)), "{sector} {cluster}");
        }
        // A length's bits that the shift pushes out are lost.
        let damaged = ((1u64 << 55) + 3).to_le_bytes();
        let img = with(good.clone(), &[(72, &damaged)]);
        assert_eq!(detail(img, "size_bytes"), 1536u64.into());
    }

    #[test]
    fn ntfs_fields() {
        // autorewritten
        let good = boot_sector(
            b"NTFS    ",
            &[
                (11, &1024u16.to_le_bytes()),
                (13, &[8]),
                (0x28, &2_097_151u64.to_le_bytes()),
                (0x30, &786_432u64.to_le_bytes()),
                (0x48, &0x0123_4567_89ab_cdefu64.to_le_bytes()),
            ],
        );
        assert_content(
            good.clone(),
            r#"{"kind": "ntfs", "usage": "filesystem", "uuid": "0123456789ABCDEF",
                "label": null, "version": null, "extra": null, "details": {
                "bytes_per_sector": 1024, "cluster_size": 8192,
                "size_bytes": 2147482624, "mft_cluster": 786432}}"#,
        );

        let sector = |bytes: u16| with(good.clone(), &[(11, &bytes.to_le_bytes())]);
        for bytes in [256, 512, 4096] {
            assert_eq!(detail(sector(bytes), "bytes_per_sector"), bytes.into());
        }
        for bytes in [0, 128, 300, 8192] {
            assert!(refused(sector(bytes)), "{bytes}-byte sectors accepted");
        }

        // Up to 0x80 a number of sectors, above it 2^(256 - n) bytes.
        let cluster = |n: u8| with(good.clone(), &[(13, &[n])]);
        for (n, bytes) in [
            (3, 3072u64),
            (0x80, 128 << 10),
            (0x81, 1 << 31),
            (0xe0, 1 << 31),
            (0xe1, 1 << 31),
            (0xe2, 1 << 30),
            (0xf4, 4096),
            (0xff, 2),
        ] {
            assert_eq!(detail(cluster(n), "cluster_size"), bytes.into(), "{n:#x}");
        }
        assert!(refused(cluster(0)));

        let img = with(good.clone(), &[(0x28, &[0xff; 8])]);
        assert_eq!(detail(img, "size_bytes"), u64::MAX.into());
    }

    /// The OEM name alone says exFAT or NTFS, to the letter.  What has one of
    /// theirs is no FAT, though all else in it says so.
    #[test]
    fn oem_names() {
        let named = |name: &[u8; 8]| with(fat32(20_000, 1, ""), &[(3, name)]);
        assert_eq!(found(named(b"NTFS    ")).kind, "ntfs");
        assert!(refused(named(b"EXFAT   ")));
        for name in [b"ntfs    ", b"NTFS   1", b"exfat   "] {
            assert_eq!(found(named(name)).kind, "vfat");
        }
    }
}
