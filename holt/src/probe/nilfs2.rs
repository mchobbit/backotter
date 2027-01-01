//! NILFS2: its superblock, at 1 KiB (a second copy is in the last whole 4 KiB
//! of the device).  It is the kernel's little-endian struct
//! `nilfs_super_block` (`include/uapi/linux/nilfs2_ondisk.h`): each field read
//! here has the struct's name, without its `s_`, beside its offset.  Offsets
//! checked against Zorin OS 18's root, made by its installer's mkfs.nilfs2.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, cstr, le16, le32, le64, sub, uuid};
use crate::json::Obj;

const MAGIC: u16 = 0x3434;

/// Feature bits, by the names mkfs.nilfs2 -O takes: (word offset in the
/// superblock, bit, name).  Only `compat_ro`'s `block_count` exists so far.
pub const FEATURES: &[(usize, u64, &str)] = &[(264, 0x1, "block_count")];

/// The names of the feature bits set in the superblock SB, word by word and
/// the lowest bit first; a bit that has no name goes by its word and number.
fn feature_names(sb: &[u8]) -> Vec<String> {
    // autorewritten
    let mut names = Vec::new();
    for (offset, word_name) in [(256, "compat"), (264, "compat_ro"), (272, "incompat")] {
        let word = le64(sb, offset);
        for bit in (0..u64::BITS).filter(|bit| word & (1 << bit) != 0) {
            let known = FEATURES
                .iter()
                .find(|(at, flag, _)| *at == offset && *flag == 1 << bit);
            names.push(known.map_or_else(
                || format!("{word_name}_bit{bit}"),
                |(_, _, name)| name.to_string(),
            ));
        }
    }
    names
}

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let sb = src.read_exact_at(1024, 1024)?;
    if le16(&sb, 6) != MAGIC {
        return None;
    }
    let rev_level = le32(&sb, 0);
    let minor_rev_level = le16(&sb, 4);
    let log_block_size = le32(&sb, 20);
    let nsegments = le64(&sb, 24);
    let dev_size = le64(&sb, 32);
    let blocks_per_segment = le32(&sb, 48);
    let r_segments_percentage = le32(&sb, 52);
    let inode_size = le16(&sb, 144);
    let volume_uuid = sub(&sb, 152, 16); // uuid
    // A name that fills all 80 bytes has no zero after it.
    let volume_name = sub(&sb, 168, 80);

    // The logarithm counts from 1 KiB, and the largest block is 64 KiB.  The
    // magic is only two bytes: this also keeps out what has them by chance.
    if log_block_size > 6 {
        return None;
    }

    Some(Content {
        kind: "nilfs2".into(),
        usage: "filesystem",
        uuid: Some(uuid(volume_uuid)),
        // Not bytes::label, which drops the spaces at a name's end.
        label: Some(cstr(volume_name)).filter(|name| !name.is_empty()),
        version: Some(format!("{rev_level}.{minor_rev_level}")),
        details: Obj::new()
            .set("block_size", 1024u64 << log_block_size)
            .set("size_bytes", dev_size)
            .set("segments", nsegments)
            .set("blocks_per_segment", blocks_per_segment)
            .set("reserved_segments_percentage", r_segments_percentage)
            .set("inode_size", inode_size)
            .set("features", feature_names(&sb)),
        extra: None,
    })
}

#[cfg(test)]
pub mod sample {
    /// A NILFS2 superblock at 1 KiB in a 64 KiB image, as Zorin's.
    pub fn image(label: &str, compat_ro: u64) -> Vec<u8> {
        // autorewritten
        let mut img = vec![0u8; 65536];
        let sb = &mut img[1024..2048];
        let mut put = |offset: usize, bytes: &[u8]| {
            sb[offset..][..bytes.len()].copy_from_slice(bytes);
        };
        put(0, &2u32.to_le_bytes()); // rev_level
        put(6, &0x3434u16.to_le_bytes()); // magic
        put(20, &2u32.to_le_bytes()); // log_block_size
        put(24, &1663u64.to_le_bytes()); // nsegments
        put(32, &13_957_595_136u64.to_le_bytes()); // dev_size
        put(48, &2048u32.to_le_bytes()); // blocks_per_segment
        put(52, &5u32.to_le_bytes()); // r_segments_percentage
        put(144, &128u16.to_le_bytes()); // inode_size
        let uuid = b"\x90\x91\x92\x93\x94\x95\x96\x97\x98\x99\x9a\x9b\x9c\x9d\x9e\x9f";
        put(152, uuid);
        // volume_name: one that is too long runs on into the fields after it.
        put(168, label.as_bytes());
        put(264, &compat_ro.to_le_bytes()); // feature_compat_ro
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
    const MAGIC_AT: usize = 6;
    const LOG_BLOCK_SIZE: usize = 20;
    const VOLUME_NAME: usize = 168;
    const FEATURE_COMPAT: usize = 256;

    /// The start of a real NILFS2's superblock: mkfs.nilfs2 -L d9-nilfs made
    /// it in a file of 160 MiB.
    const REAL: [u8; 176] = *b"\
        \x02\x00\x00\x00\x00\x00\x34\x34\x18\x01\x00\x00\x03\xe8\x1e\x02\
        \x04\x79\x6a\x2b\x02\x00\x00\x00\x13\x00\x00\x00\x00\x00\x00\x00\
        \x00\x00\x00\x0a\x00\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\
        \x00\x08\x00\x00\x05\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\
        \x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\
        \x00\x90\x00\x00\x00\x00\x00\x00\x63\x6d\x12\x6b\x00\x00\x00\x00\
        \x00\x00\x00\x00\x00\x00\x00\x00\x63\x6d\x12\x6b\x00\x00\x00\x00\
        \x00\x00\x32\x00\x01\x00\x01\x00\x63\x6d\x12\x6b\x00\x00\x00\x00\
        \x00\x4e\xed\x00\x00\x00\x00\x00\x00\x00\x00\x00\x0b\x00\x00\x00\
        \x80\x00\x20\x00\xc0\x00\x10\x00\x58\x68\xe0\x43\xa5\xc2\x4b\xa1\
        \xb7\x47\x43\x00\x20\x46\xd8\x53\x64\x39\x2d\x6e\x69\x6c\x66\x73";

    /// The least that probe takes: REAL at 1 KiB, zeros after it, and then
    /// other bytes at some offsets of the superblock.
    fn image(changes: &[(usize, &[u8])]) -> MemSource {
        let mut img = vec![0; 2048];
        img[1024..][..REAL.len()].copy_from_slice(&REAL);
        for (offset, bytes) in changes {
            img[1024..][*offset..][..bytes.len()].copy_from_slice(bytes);
        }
        MemSource(img)
    }

    #[test]
    fn reports_a_real_filesystem() {
        // autorewritten
        let c = probe(&image(&[])).expect("a NILFS2");
        assert!(c.extra.is_none());
        let expected = parse(
            r#"{
                "type": "nilfs2",
                "usage": "filesystem",
                "uuid": "5868e043-a5c2-4ba1-b747-43002046d853",
                "label": "d9-nilfs",
                "version": "2.0",
                "block_size": 4096,
                "size_bytes": 167772160,
                "segments": 19,
                "blocks_per_segment": 2048,
                "reserved_segments_percentage": 5,
                "inode_size": 128,
                "features": []
            }"#,
        );
        // Their order counts too.
        assert_eq!(Ok(c.to_json()), expected);
    }

    #[test]
    fn numbers_have_their_full_width_and_no_sign() {
        // autorewritten
        let c = probe(&image(&[
            (0, b"\x01\x02\x03\xf4\x05\xf6"), // rev_level, minor_rev_level
            (24, b"\x11\x12\x13\x14\x15\x16\x17\xf8"), // nsegments
            (32, b"\x21\x22\x23\x24\x25\x26\x27\xf8"), // dev_size
            (48, b"\x31\x32\x33\xf4\x41\x42\x43\xf4"), // blocks_per_segment and the percentage
            (144, b"\x51\xf2"),               // inode_size
        ]))
        .expect("a NILFS2");
        assert_eq!(c.version.as_deref(), Some("4093837825.62981")); // 0xf4030201, 0xf605
        let d = c.details.build();
        for (key, value) in [
            ("segments", 0xf817_1615_1413_1211),
            ("size_bytes", 0xf827_2625_2423_2221),
            ("blocks_per_segment", 0xf433_3231),
            ("reserved_segments_percentage", 0xf443_4241),
            ("inode_size", 0xf251),
        ] {
            assert_eq!(d.get_u64(key), Some(value), "{key}");
        }
    }

    #[test]
    fn needs_each_byte_of_the_magic() {
        for (i, byte) in (MAGIC_AT..).zip(&REAL[MAGIC_AT..][..2]) {
            let other = image(&[(i, &[byte ^ 0x80])]);
            assert!(probe(&other).is_none(), "byte {i}");
        }
    }

    #[test]
    fn blocks_are_1_to_64_kib() {
        // autorewritten
        for (log, block) in [
            (0, Some(1024)),
            (1, Some(2048)),
            (2, Some(4096)),
            (3, Some(8192)),
            (4, Some(16384)),
            (5, Some(32768)),
            (6, Some(65536)),
            (7, None),
            (64, None),
            (0x0000_0102, None),
            (0x0001_0002, None),
            (0x0100_0002, None),
            (u32::MAX, None),
        ] {
            let c = probe(&image(&[(LOG_BLOCK_SIZE, &u32::to_le_bytes(log))]));
            let found = c.and_then(|c| c.details.build().get_u64("block_size"));
            assert_eq!(found, block, "log_block_size {log}");
        }
    }

    #[test]
    fn label_ends_at_a_zero_or_after_80_bytes() {
        // autorewritten
        let full = "0123456789".repeat(8);
        let too_long = format!("{full}next");
        for (name, expected, what) in [
            (&b"\0old"[..], None, "empty"),
            (b"new\0old", Some("new"), "old text after the zero"),
            (b" a  \0", Some(" a  "), "spaces"),
            (b"a\xffb\0", Some("a\u{fffd}b"), "not UTF-8"),
            (too_long.as_bytes(), Some(&full), "no zero after the name"),
        ] {
            let c = probe(&image(&[(VOLUME_NAME, name)])).expect("a NILFS2");
            assert_eq!(c.label.as_deref(), expected, "{what}");
        }
    }

    #[test]
    fn names_every_feature_bit() {
        // autorewritten
        assert_eq!(FEATURES, [(264, 1, "block_count")]);

        let features = |words: &[u8]| {
            let c = probe(&image(&[(FEATURE_COMPAT, words)])).expect("a NILFS2");
            c.details.build().get("features").cloned()
        };
        // Each bit of the three words by itself, then all of them.
        let mut names = Vec::new();
        for word in ["compat", "compat_ro", "incompat"] {
            names.extend((0..64).map(|bit| format!("{word}_bit{bit}")));
        }
        names[64] = "block_count".into();
        for (i, name) in names.iter().enumerate() {
            let mut words = [0; 24];
            words[i / 8] = 1 << (i % 8);
            assert_eq!(features(&words), Some(vec![name.as_str()].into()), "{name}");
        }
        assert_eq!(features(&[0xff; 24]), Some(names.into()), "all bits");
        assert_eq!(features(&[0; 24]), Some(Value::Arr(vec![])), "no bit");
    }

    /// Notes the reads.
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
    fn reads_once_and_needs_all_of_it() {
        for (len, found) in [(2048, true), (2047, false)] {
            let mut device = Device(image(&[]), RefCell::default());
            device.0.0.truncate(len);
            assert_eq!(probe(&device).is_some(), found, "{len} bytes");
            assert_eq!(device.1.take(), [(1024, 1024)], "{len} bytes");
        }
    }

    #[test]
    fn sample_has_these_bytes() {
        // autorewritten
        let mut img = sample::image("Zoë", 0x0807_0605_0403_0201);
        assert_eq!(img.len(), 65536);
        assert_eq!(
            hex(&img[1024..1080]),
            concat!(
                "0200000000003434",         // rev_level, minor_rev_level, magic
                "000000000000000000000000", // bytes, flags, crc_seed, sum
                "02000000",                 // log_block_size
                "7f06000000000000",         // nsegments
                "0000f03f03000000",         // dev_size
                "0000000000000000",         // first_data_block
                "0008000005000000",         // blocks_per_segment, r_segments_percentage
            )
        );
        assert_eq!(hex(&img[1168..1170]), "8000", "inode_size");
        assert_eq!(
            hex(&img[1176..1196]),
            "909192939495969798999a9b9c9d9e9f5a6fc3ab",
            "uuid, volume_name"
        );
        assert_eq!(
            hex(&img[1288..1296]),
            "0102030405060708",
            "feature_compat_ro"
        );
        for written in [1024..1080, 1168..1170, 1176..1196, 1288..1296] {
            img[written].fill(0);
        }
        assert!(img.iter().all(|&byte| byte == 0), "the rest is zero");
    }
}
