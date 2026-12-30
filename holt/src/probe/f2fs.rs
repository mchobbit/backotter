//! F2FS: its superblock, at 1 KiB (and a backup copy one block later).  It is
//! the kernel's packed, little-endian struct `f2fs_super_block`
//! (`include/linux/f2fs_fs.h`): each field read here has the struct's name
//! beside its offset.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, le16, le32, le64, sub, utf16le, uuid};
use crate::json::Obj;

const MAGIC: u32 = 0xF2F5_2010;

/// The first LEN bytes of SRC's superblock; None if it isn't an F2FS's.
fn superblock(src: &dyn ByteSource, len: usize) -> Option<Vec<u8>> {
    let sb = src.read_exact_at(1024, len)?;
    (le32(&sb, 0) == MAGIC).then_some(sb)
}

/// Where the F2FS on SRC keeps its checkpoints, the first thing that using it
/// changes: from which byte on, and how many.  They come with its second
/// zone, which mkfs.f2fs's -s and -z put further in.
pub fn checkpoints(src: &dyn ByteSource) -> Option<(u64, u64)> {
    // autorewritten
    let sb = superblock(src, 84)?;
    let log_blocksize = le32(&sb, 16);
    let cp_blkaddr = u64::from(le32(&sb, 76));
    // The segment information table (SIT) comes right after them.
    let sit_blkaddr = u64::from(le32(&sb, 80));

    // Any block size will do here, unlike in probe: a u64 is the only limit.
    let block = 1u64.checked_shl(log_blocksize)?;
    let start = cp_blkaddr.checked_mul(block)?;
    let len = sit_blkaddr.saturating_sub(cp_blkaddr).checked_mul(block)?;
    Some((start, len))
}

const CASEFOLD: u32 = 0x1000;

/// The superblock's feature bits, by the names mkfs.f2fs -O takes (`blkzoned`
/// and `atomic_write`, which it doesn't take, by the kernel's).
pub const FEATURES: &[(u32, &str)] = &[
    (0x0001, "encrypt"),
    (0x0002, "blkzoned"),
    (0x0004, "atomic_write"),
    (0x0008, "extra_attr"),
    (0x0010, "project_quota"),
    (0x0020, "inode_checksum"),
    (0x0040, "flexible_inline_xattr"),
    (0x0080, "quota"),
    (0x0100, "inode_crtime"),
    (0x0200, "lost_found"),
    (0x0400, "verity"),
    (0x0800, "sb_checksum"),
    (CASEFOLD, "casefold"),
    (0x2000, "compression"),
    (0x4000, "ro"),
];

/// The names of the bits set in FEATURE, the lowest first; a bit that has no
/// name goes by its number.
fn feature_names(feature: u32) -> Vec<String> {
    (0..u32::BITS)
        .filter(|bit| feature & (1 << bit) != 0)
        .map(|bit| {
            let known = FEATURES.iter().find(|(flag, _)| *flag == 1 << bit);
            known.map_or_else(|| format!("feature_bit{bit}"), |(_, name)| name.to_string())
        })
        .collect()
}

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let sb = superblock(src, 3072)?;
    let major_ver = le16(&sb, 4);
    let minor_ver = le16(&sb, 6);
    let log_sectorsize = le32(&sb, 8);
    let log_blocksize = le32(&sb, 16);
    let log_blocks_per_seg = le32(&sb, 20);
    let segs_per_sec = le32(&sb, 24);
    let secs_per_zone = le32(&sb, 28);
    let blocks = le64(&sb, 36); // block_count
    let segment_count = le32(&sb, 48);
    let volume_uuid = sub(&sb, 108, 16); // uuid
    // 512 units of UTF-16; a name that fills them all has no zero after it.
    let volume_name = sub(&sb, 124, 1024);
    let feature = le32(&sb, 2180);
    let s_encoding = le16(&sb, 2758);

    // From a sector to 64 KiB: Linux mounts only blocks of its page's size,
    // which is seldom larger.
    if !(9..=16).contains(&log_blocksize) {
        return None;
    }
    let block = 1u64 << log_blocksize;
    let casefold = feature & CASEFOLD != 0;
    // 1 is UTF-8 (12.1), the only one the kernel knows.
    let encoding = if s_encoding == 1 { "utf8" } else { "unknown" };

    Some(Content {
        kind: "f2fs".into(),
        usage: "filesystem",
        uuid: Some(uuid(volume_uuid)),
        label: Some(utf16le(volume_name)).filter(|name| !name.is_empty()),
        version: Some(format!("{major_ver}.{minor_ver}")),
        details: Obj::new()
            .set("block_size", block)
            .set("blocks", blocks)
            .set("size_bytes", blocks * block)
            // Nothing has checked these two logarithms: capped at 2^16, the
            // largest block's 64 KiB.
            .set("sector_size", 1u64 << log_sectorsize.min(16))
            .set("blocks_per_segment", 1u64 << log_blocks_per_seg.min(16))
            .set("segments_per_section", segs_per_sec)
            .set("sections_per_zone", secs_per_zone)
            .set("segment_count", segment_count)
            .set("features", feature_names(feature))
            .set_some("encoding", casefold.then_some(encoding)),
        extra: None,
    })
}

#[cfg(test)]
pub mod sample {
    /// An F2FS superblock at 1 KiB in a 64 KiB image.
    pub fn image(label: &str, feature: u32) -> Vec<u8> {
        // autorewritten
        let mut img = vec![0u8; 65536];
        let sb = &mut img[1024..4096];
        let mut put = |offset: usize, bytes: &[u8]| {
            sb[offset..offset.saturating_add(bytes.len())].copy_from_slice(bytes);
        };
        put(0, &super::MAGIC.to_le_bytes());
        put(4, &1u16.to_le_bytes()); // major_ver
        put(6, &16u16.to_le_bytes()); // minor_ver
        put(8, &9u32.to_le_bytes()); // log_sectorsize
        put(12, &3u32.to_le_bytes()); // log_sectors_per_block
        put(16, &12u32.to_le_bytes()); // log_blocksize
        put(20, &9u32.to_le_bytes()); // log_blocks_per_seg
        put(24, &1u32.to_le_bytes()); // segs_per_sec
        put(28, &1u32.to_le_bytes()); // secs_per_zone
        put(36, &3_407_872u64.to_le_bytes()); // block_count
        put(48, &6655u32.to_le_bytes()); // segment_count
        put(72, &512u32.to_le_bytes()); // segment0_blkaddr
        put(76, &512u32.to_le_bytes()); // cp_blkaddr
        put(80, &1536u32.to_le_bytes()); // sit_blkaddr
        let uuid = b"\x80\x81\x82\x83\x84\x85\x86\x87\x88\x89\x8a\x8b\x8c\x8d\x8e\x8f";
        put(108, uuid);
        // volume_name: one that is too long runs on into the fields after it.
        for (offset, unit) in (124..).step_by(2).zip(label.encode_utf16()) {
            put(offset, &unit.to_le_bytes());
        }
        put(2180, &feature.to_le_bytes());
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{MemSource, hex};
    use crate::json::{Value, parse};
    use std::cell::RefCell;

    // Where the superblock has the fields that the tests change.
    const MAJOR_VER: usize = 4;
    const LOG_SECTORSIZE: usize = 8;
    const LOG_BLOCKSIZE: usize = 16;
    const LOG_BLOCKS_PER_SEG: usize = 20;
    const SEGS_PER_SEC: usize = 24;
    const BLOCK_COUNT: usize = 36;
    const SEGMENT_COUNT: usize = 48;
    const CP_BLKADDR: usize = 76;
    const SIT_BLKADDR: usize = 80;
    const VOLUME_NAME: usize = 124;
    const FEATURE: usize = 2180;
    const S_ENCODING: usize = 2758;

    // The start of a superblock, as od shows it.  It was made in a file of
    // 600 MiB by mkfs.f2fs 1.16.0 with -s 3 -z 2 -l "Zoë 𝄞 disk" -C utf8
    // -U 12345678-9abc-def0-0123-456789abcdef
    // -O extra_attr,inode_checksum,sb_checksum,inode_crtime,compression,casefold
    const MKFS: [u8; 160] = *b"\
        \x10\x20\xf5\xf2\x01\x00\x10\x00\x09\x00\x00\x00\x03\x00\x00\x00\
        \x0c\x00\x00\x00\x09\x00\x00\x00\x03\x00\x00\x00\x02\x00\x00\x00\
        \xfc\x0b\x00\x00\x00\x58\x02\x00\x00\x00\x00\x00\x5e\x00\x00\x00\
        \x26\x01\x00\x00\x02\x00\x00\x00\x02\x00\x00\x00\x02\x00\x00\x00\
        \x06\x00\x00\x00\x1a\x01\x00\x00\x00\x0c\x00\x00\x00\x0c\x00\x00\
        \x00\x10\x00\x00\x00\x14\x00\x00\x00\x18\x00\x00\x00\x24\x00\x00\
        \x03\x00\x00\x00\x01\x00\x00\x00\x02\x00\x00\x00\x12\x34\x56\x78\
        \x9a\xbc\xde\xf0\x01\x23\x45\x67\x89\xab\xcd\xef\x5a\x00\x6f\x00\
        \xeb\x00\x20\x00\x34\xd8\x1e\xdd\x20\x00\x64\x00\x69\x00\x73\x00\
        \x6b\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";

    /// The mkfs.f2fs image's first 4 KiB, with other bytes at some offsets of
    /// the superblock.
    fn image(changes: &[(usize, &[u8])]) -> MemSource {
        // autorewritten
        let mut img = vec![0; 4096];
        let mkfs: [(usize, &[u8]); 3] = [
            (0, &MKFS),
            (FEATURE, b"\x28\x39\0\0"),
            (S_ENCODING, b"\x01\0"),
        ];
        for (offset, bytes) in mkfs.iter().chain(changes) {
            img[1024..][*offset..][..bytes.len()].copy_from_slice(bytes);
        }
        MemSource(img)
    }

    fn details(changes: &[(usize, &[u8])]) -> Value {
        probe(&image(changes)).expect("an F2FS").details.build()
    }

    fn label(units: &[u16]) -> Option<String> {
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        probe(&image(&[(VOLUME_NAME, &bytes)]))
            .expect("an F2FS")
            .label
    }

    /// The values are what dump.f2fs -d 1 and blkid -p say of the image.
    #[test]
    fn reports_what_mkfs_made() {
        // autorewritten
        let c = probe(&image(&[])).expect("an F2FS");
        assert!(c.extra.is_none());
        let expected = parse(
            r#"{
                "type": "f2fs",
                "usage": "filesystem",
                "uuid": "12345678-9abc-def0-0123-456789abcdef",
                "label": "Zoë 𝄞 disk",
                "version": "1.16",
                "block_size": 4096,
                "blocks": 153600,
                "size_bytes": 629145600,
                "sector_size": 512,
                "blocks_per_segment": 512,
                "segments_per_section": 3,
                "sections_per_zone": 2,
                "segment_count": 294,
                "features": ["extra_attr", "inode_checksum", "inode_crtime",
                             "sb_checksum", "casefold", "compression"],
                "encoding": "utf8"
            }"#,
        );
        // Their order counts too.
        assert_eq!(Ok(c.to_json()), expected);
        assert_eq!(checkpoints(&image(&[])), Some((3072 * 4096, 1024 * 4096)));
    }

    /// The wide numbers only: mkfs.f2fs's are small and leave most of their
    /// bytes at 0.
    #[test]
    fn wide_numbers_have_their_full_width() {
        // autorewritten
        let c = probe(&image(&[
            (MAJOR_VER, b"\x01\x02\x03\x04"),                    // and minor_ver
            (SEGS_PER_SEC, b"\x11\x12\x13\x14\x15\x16\x17\x18"), // and secs_per_zone
            (BLOCK_COUNT, b"\x21\x22\x23\x24\x25\x26\x07\x00"),
            (SEGMENT_COUNT, b"\x31\x32\x33\x34"),
        ]))
        .expect("an F2FS");
        assert_eq!(c.version.as_deref(), Some("513.1027"));
        let d = c.details.build();
        for (key, value) in [
            ("blocks", 0x0007_2625_2423_2221),
            ("size_bytes", 0x7262_5242_3222_1000),
            ("segments_per_section", 0x1413_1211),
            ("sections_per_zone", 0x1817_1615),
            ("segment_count", 0x3433_3231),
        ] {
            assert_eq!(d.get_u64(key), Some(value), "{key}");
        }
        let areas = image(&[
            (CP_BLKADDR, b"\x41\x42\x43\x44"),
            (SIT_BLKADDR, b"\x51\x52\x53\x54"),
        ]);
        assert_eq!(
            checkpoints(&areas),
            Some((0x0444_3424_1000, 0x0101_0101_0000))
        );
    }

    #[test]
    fn no_blocks_or_segments_is_an_f2fs_all_the_same() {
        let d = details(&[(BLOCK_COUNT, &[0; 8]), (SEGMENT_COUNT, &[0; 4])]);
        for key in ["blocks", "size_bytes", "segment_count"] {
            assert_eq!(d.get_u64(key), Some(0), "{key}");
        }
    }

    #[test]
    fn needs_each_byte_of_the_magic() {
        for (i, byte) in MKFS[..4].iter().enumerate() {
            let other = image(&[(i, &[byte ^ 0x80])]);
            assert!(probe(&other).is_none(), "probe, byte {i}");
            assert_eq!(checkpoints(&other), None, "checkpoints, byte {i}");
        }
    }

    /// Notes the reads.  What is past the end comes back short, and
    /// `read_exact_at` makes None of it.
    struct Device(MemSource, RefCell<Vec<(u64, usize)>>);

    impl ByteSource for Device {
        fn size(&self) -> u64 {
            self.0.size()
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.1.borrow_mut().push((offset, len));
            self.0.read_at(offset, len)
        }
    }

    #[test]
    fn reads_once_and_no_more_than_it_needs() {
        // autorewritten
        for (len, probed, found) in [
            (4096, true, true),
            (4095, false, true),
            (1108, false, true),
            (1107, false, false),
            (0, false, false),
        ] {
            let mut start = image(&[]);
            start.0.truncate(len);
            let device = Device(start, RefCell::default());
            assert_eq!(probe(&device).is_some(), probed, "probe, {len} bytes");
            assert_eq!(
                checkpoints(&device).is_some(),
                found,
                "checkpoints, {len} bytes"
            );
            assert_eq!(device.1.take(), [(1024, 3072), (1024, 84)], "{len} bytes");
        }
    }

    #[test]
    fn blocks_are_512_bytes_to_64_kib() {
        // autorewritten
        for log in (0..=70).chain([0x0001_000c, 0x0100_000c, u32::MAX]) {
            let c = probe(&image(&[(LOG_BLOCKSIZE, &log.to_le_bytes())]));
            let block = c.and_then(|c| c.details.build().get_u64("block_size"));
            let expected = match log {
                9 => Some(512),
                10 => Some(1024),
                11 => Some(2048),
                12 => Some(4096),
                13 => Some(8192),
                14 => Some(16384),
                15 => Some(32768),
                16 => Some(65536),
                _ => None,
            };
            assert_eq!(block, expected, "log_blocksize {log}");
        }
    }

    #[test]
    fn caps_the_other_sizes_at_2_to_the_16() {
        // autorewritten
        for (offset, key, other) in [
            (LOG_SECTORSIZE, "sector_size", "blocks_per_segment"),
            (LOG_BLOCKS_PER_SEG, "blocks_per_segment", "sector_size"),
        ] {
            for (log, size) in [
                (0, 1),
                (15, 32768),
                (16, 65536),
                (17, 65536),
                (64, 65536),
                (0x0001_0003, 65536),
                (0x0100_0003, 65536),
                (u32::MAX, 65536),
            ] {
                let d = details(&[(offset, &log.to_le_bytes())]);
                assert_eq!(d.get_u64(key), Some(size), "{key}, log {log}");
                assert_eq!(d.get_u64(other), Some(512), "{other}, by {key}'s log {log}");
            }
        }
    }

    /// Past the u64 a build with overflow checks panics and one without them
    /// wraps, so a size that is told at all is the wrapped one.  The panic's
    /// message in the output is expected.
    #[test]
    fn size_in_bytes_up_to_the_u64_and_past_it() {
        // autorewritten
        let size = |log: u32, blocks: u64| {
            let c = probe(&image(&[
                (LOG_BLOCKSIZE, &log.to_le_bytes()),
                (BLOCK_COUNT, &blocks.to_le_bytes()),
            ]))?;
            c.details.build().get_u64("size_bytes")
        };
        // The most blocks of a size that fit.
        assert_eq!(size(9, (1 << 55) - 1), Some(0xffff_ffff_ffff_fe00));
        assert_eq!(size(12, (1 << 52) - 1), Some(0xffff_ffff_ffff_f000));
        assert_eq!(size(16, (1 << 48) - 1), Some(0xffff_ffff_ffff_0000));
        if let Ok(told) = std::panic::catch_unwind(|| size(12, (1 << 52) + 5)) {
            assert_eq!(told, Some(5 * 4096));
        }
    }

    #[test]
    fn checkpoints_that_fit_in_the_u64() {
        // autorewritten
        const MAX: u32 = u32::MAX;
        for (log, cp, sit, expected) in [
            // Any block size will do here, not only one that probe takes.
            (0, 7, 9, Some((7, 2))),
            (17, 1, 3, Some((1 << 17, 2 << 17))),
            // An area that ends where it starts, or before.
            (12, 5, 5, Some((5 << 12, 0))),
            (12, 5, 4, Some((5 << 12, 0))),
            (12, MAX, 0, Some((0x0fff_ffff_f000, 0))),
            // The start fits, or just doesn't.
            (32, MAX, MAX, Some((0xffff_ffff_0000_0000, 0))),
            (33, MAX, MAX, None),
            (63, 1, 1, Some((1 << 63, 0))),
            (63, 2, 2, None),
            // The length fits, or just doesn't.
            (32, 0, MAX, Some((0, 0xffff_ffff_0000_0000))),
            (33, 0, MAX, None),
            (63, 0, 1, Some((0, 1 << 63))),
            (63, 0, 2, None),
            // The block itself doesn't, even with nothing to multiply.
            (63, 0, 0, Some((0, 0))),
            (64, 0, 0, None),
            (0x0001_000c, 0, 0, None),
            (0x0100_000c, 0, 0, None),
            (MAX, 0, 0, None),
        ] {
            let found = checkpoints(&image(&[
                (LOG_BLOCKSIZE, &u32::to_le_bytes(log)),
                (CP_BLKADDR, &u32::to_le_bytes(cp)),
                (SIT_BLKADDR, &u32::to_le_bytes(sit)),
            ]));
            assert_eq!(found, expected, "log_blocksize {log}, blocks {cp} to {sit}");
        }
    }

    #[test]
    fn names_every_feature_bit() {
        // autorewritten
        // The kernel's F2FS_FEATURE_* of bits 0 to 14.  Newer kernels have
        // more, which go by their number here.
        let known = [
            "encrypt",
            "blkzoned",
            "atomic_write",
            "extra_attr",
            "project_quota",
            "inode_checksum",
            "flexible_inline_xattr",
            "quota",
            "inode_crtime",
            "lost_found",
            "verity",
            "sb_checksum",
            "casefold",
            "compression",
            "ro",
        ];
        let table: Vec<_> = (0..).map(|bit| 1 << bit).zip(known).collect();
        assert_eq!(FEATURES, table);

        let names: Vec<String> = known
            .map(String::from)
            .into_iter()
            .chain((15..32).map(|bit| format!("feature_bit{bit}")))
            .collect();
        let features = |bits: u32| {
            details(&[(FEATURE, &bits.to_le_bytes())])
                .get("features")
                .cloned()
        };
        for (bit, name) in names.iter().enumerate() {
            assert_eq!(
                features(1 << bit),
                Some(vec![name.as_str()].into()),
                "bit {bit}"
            );
        }
        assert_eq!(features(0), Some(Value::Arr(vec![])), "no bit");
        assert_eq!(features(u32::MAX), Some(names.into()), "all bits");
    }

    #[test]
    fn encoding_only_with_casefold() {
        // autorewritten
        for (feature, encoding, expected) in [
            (0x1000u32, *b"\x01\x00\xff\xff", Some("utf8")),
            (0x1000, *b"\x00\x00\x00\x00", Some("unknown")),
            (0x1000, *b"\x02\x00\x00\x00", Some("unknown")),
            (0x1000, *b"\x01\x01\x00\x00", Some("unknown")),
            (!0x1000, *b"\x01\x00\x00\x00", None),
        ] {
            let d = details(&[(FEATURE, &feature.to_le_bytes()), (S_ENCODING, &encoding)]);
            let context = format!("feature {feature:#x}, s_encoding and its flags {encoding:x?}");
            assert_eq!(d.get("encoding").is_some(), expected.is_some(), "{context}");
            assert_eq!(d.get_str("encoding"), expected, "{context}");
        }
    }

    #[test]
    fn label_ends_at_a_zero_unit_or_after_512() {
        // autorewritten
        for (units, expected, what) in [
            (&[0, 0x41][..], None, "empty"),
            (&[0x41, 0, 0x42], Some("A"), "old text after the zero"),
            (&[0x100, 0x4100, 0], Some("Ā䄀"), "units with a zero byte"),
            (&[0x20, 0x41, 0x20, 0], Some(" A "), "spaces"),
            (
                &[0x41, 0xd834, 0x42, 0],
                Some("A\u{fffd}B"),
                "a lone surrogate",
            ),
        ] {
            assert_eq!(label(units).as_deref(), expected, "{what}");
        }
        // 513 units: the last is in extension_count, the field after the name.
        let units: Vec<u16> = (0x4e00..=0x5000).collect();
        let full = String::from_utf16(&units[..512]).ok();
        assert_eq!(label(&units), full, "no zero after the name");
    }

    #[test]
    fn sample_has_these_bytes() {
        // autorewritten
        let mut img = sample::image("Zë𝄞!", 0x0102_0304);
        assert_eq!(img.len(), 65536);
        assert_eq!(
            hex(&img[1024..1160]),
            concat!(
                "1020f5f201001000",                 // magic, major_ver, minor_ver
                "0900000003000000",                 // log_sectorsize, log_sectors_per_block
                "0c00000009000000",                 // log_blocksize, log_blocks_per_seg
                "0100000001000000",                 // segs_per_sec, secs_per_zone
                "000000000000340000000000",         // checksum_offset, block_count
                "00000000ff190000",                 // section_count, segment_count
                "000000000000000000000000",         // segment_count_ckpt, _sit, _nat
                "000000000000000000020000",         // _ssa, _main, segment0_blkaddr
                "0002000000060000",                 // cp_blkaddr, sit_blkaddr
                "000000000000000000000000",         // nat_blkaddr, ssa_blkaddr, main_blkaddr
                "000000000000000000000000",         // root_ino, node_ino, meta_ino
                "808182838485868788898a8b8c8d8e8f", // uuid
                "5a00eb0034d81edd21000000",         // volume_name
            )
        );
        assert_eq!(hex(&img[3204..3208]), "04030201", "feature");
        img[1024..1160].fill(0);
        img[3204..3208].fill(0);
        assert!(img.iter().all(|&byte| byte == 0), "the rest is zero");
    }

    /// 1474 units reach the superblock's end.  The features are written over
    /// them.
    #[test]
    fn sample_with_the_longest_label() {
        let img = sample::image(&"a".repeat(1474), 0x0102_0304);
        assert_eq!(hex(&img[3200..3212]), "610061000403020161006100");
        assert_eq!(hex(&img[4092..4098]), "610061000000");
    }

    #[test]
    #[should_panic(expected = "range end index 3074 out of range")]
    fn sample_takes_no_label_past_the_superblock() {
        sample::image(&"a".repeat(1475), 0);
    }
}
