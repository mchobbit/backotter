//! BFS (Haiku): the superblock, 512 bytes into the volume, after the boot
//! sector.  It is the packed struct `disk_super_block`
//! (`src/add-ons/kernel/file_systems/bfs/bfs.h`), here little-endian, as on a
//! PC: each field read here has the struct's name beside its offset.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, label, le32, le64, sub};
use crate::json::Obj;

/// `SUPER_BLOCK_MAGIC1`: 'BFS1', which the disk has as "1SFB".
const MAGIC1: u32 = 0x4246_5331;
/// `SUPER_BLOCK_MAGIC2`.
const MAGIC2: u32 = 0xdd12_1031;

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let b = src.read_exact_at(512, 512)?;
    if le32(&b, 32) != MAGIC1 || le32(&b, 68) != MAGIC2 {
        return None;
    }
    let name = sub(&b, 0, 32);
    let block = u64::from(le32(&b, 40)); // block_size
    let inode_size = le32(&b, 64);
    // Blocks of the bitmap: each stands for 8 * block_size blocks.
    let blocks_per_ag = le32(&b, 72);
    let num_ags = le32(&b, 80);

    Some(Content {
        // blkid's name for it.
        kind: "befs".into(),
        usage: "filesystem",
        uuid: None, // the superblock has none
        label: label(name),
        version: None,
        details: Obj::new()
            .set("block_size", block)
            .set("blocks", le64(&b, 48)) // num_blocks
            // Nothing has checked these two: a damaged superblock's may
            // overflow (d9.rs's KNOWN has this line).
            .set("size_bytes", le64(&b, 48) * block)
            .set("inode_size", inode_size)
            .set("blocks_per_ag", blocks_per_ag)
            .set("allocation_groups", num_ags),
        extra: None,
    })
}

#[cfg(test)]
pub mod sample {
    /// A BFS superblock at 512 bytes in a 64 KiB image: 2 KiB blocks, 16 GiB
    /// less 1 MiB.
    pub fn image(name: &str) -> Vec<u8> {
        // autorewritten
        let mut img = vec![0u8; 65536];
        let sb = &mut img[512..1024];
        let mut put = |offset: usize, bytes: &[u8]| {
            sb[offset..][..bytes.len()].copy_from_slice(bytes);
        };
        // The fields after a name that is too long are written over it.
        put(0, name.as_bytes());
        put(32, &0x4246_5331u32.to_le_bytes()); // magic1
        put(40, &2048u32.to_le_bytes()); // block_size
        put(48, &8_388_096u64.to_le_bytes()); // num_blocks
        put(64, &2048u32.to_le_bytes()); // inode_size
        put(68, &0xdd12_1031u32.to_le_bytes()); // magic2
        put(72, &4u32.to_le_bytes()); // blocks_per_ag
        put(80, &128u32.to_le_bytes()); // num_ags
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{MemSource, hex};
    use crate::json::parse;
    use std::cell::RefCell;

    // Where the superblock has the fields that the tests change.
    const NAME: usize = 0;
    const MAGIC1_AT: usize = 32;
    const BLOCK_SIZE: usize = 40;
    const NUM_BLOCKS: usize = 48;
    const MAGIC2_AT: usize = 68;

    /// The start of a real Haiku volume's superblock.
    const REAL: [u8; 88] = *b"\
        \x48\x61\x69\x6b\x75\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\
        \x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\
        \x31\x53\x46\x42\x45\x47\x49\x42\x00\x08\x00\x00\x0b\x00\x00\x00\
        \x00\xfe\x7f\x00\x00\x00\x00\x00\x39\x96\x14\x00\x00\x00\x00\x00\
        \x00\x08\x00\x00\x31\x10\x12\xdd\x04\x00\x00\x00\x10\x00\x00\x00\
        \x80\x00\x00\x00\x4e\x45\x4c\x43";

    /// The least that probe takes: REAL at 512 bytes, zeros after it, and then
    /// other bytes at some offsets of the superblock.
    fn image(changes: &[(usize, &[u8])]) -> MemSource {
        let mut img = vec![0; 1024];
        img[512..][..REAL.len()].copy_from_slice(&REAL);
        for (offset, bytes) in changes {
            img[512..][*offset..][..bytes.len()].copy_from_slice(bytes);
        }
        MemSource(img)
    }

    #[test]
    fn reports_a_real_filesystem() {
        // autorewritten
        let c = probe(&image(&[])).expect("a BFS");
        assert!(c.extra.is_none());
        let expected = parse(
            r#"{
                "type": "befs",
                "usage": "filesystem",
                "uuid": null,
                "label": "Haiku",
                "version": null,
                "block_size": 2048,
                "blocks": 8388096,
                "size_bytes": 17178820608,
                "inode_size": 2048,
                "blocks_per_ag": 4,
                "allocation_groups": 128
            }"#,
        );
        // Their order counts too.
        assert_eq!(Ok(c.to_json()), expected);
    }

    #[test]
    fn numbers_have_their_full_width_and_no_sign() {
        // autorewritten
        let c = probe(&image(&[
            (BLOCK_SIZE, b"\x01\x02\x03\xf4"),
            (NUM_BLOCKS, b"\x02\0\0\0\0\0\0\0"),
            (64, b"\x11\x12\x13\xf4"), // inode_size
            (72, b"\x21\x22\x23\xf4"), // blocks_per_ag
            (80, b"\x31\x32\x33\xf4"), // num_ags
        ]))
        .expect("a BFS");
        let d = c.details.build();
        for (key, value) in [
            ("block_size", 0xf403_0201),
            ("blocks", 2),
            ("size_bytes", 0x0001_e806_0402),
            ("inode_size", 0xf413_1211),
            ("blocks_per_ag", 0xf423_2221),
            ("allocation_groups", 0xf433_3231),
        ] {
            assert_eq!(d.get_u64(key), Some(value), "{key}");
        }
    }

    /// (Past the u64 a build with overflow checks panics, and one without them
    /// wraps.)
    #[test]
    fn size_in_bytes_up_to_the_u64() {
        // autorewritten
        for (block, blocks, size) in [
            (0u32, u64::MAX, 0),
            (1, u64::MAX, u64::MAX),
            (2048, (1 << 53) - 1, 0xffff_ffff_ffff_f800),
        ] {
            let c = probe(&image(&[
                (BLOCK_SIZE, &block.to_le_bytes()),
                (NUM_BLOCKS, &blocks.to_le_bytes()),
            ]));
            let d = c.expect("a BFS").details.build();
            assert_eq!(d.get_u64("blocks"), Some(blocks));
            assert_eq!(d.get_u64("size_bytes"), Some(size), "{blocks} of {block}");
        }
    }

    #[test]
    fn needs_each_byte_of_both_magics() {
        for i in (MAGIC1_AT..MAGIC1_AT + 4).chain(MAGIC2_AT..MAGIC2_AT + 4) {
            let other = image(&[(i, &[REAL[i] ^ 0x80])]);
            assert!(probe(&other).is_none(), "byte {i}");
        }
    }

    #[test]
    fn label_ends_at_a_zero_or_after_32_bytes() {
        // autorewritten
        for (name, expected, what) in [
            (&b"\0old"[..], None, "empty"),
            (b"   \0", None, "only spaces"),
            (b"new\0old", Some("new"), "old text after the zero"),
            (b" \x01\t  \0", Some(" \x01\t"), "only spaces are dropped"),
            (b"a\xffb\0", Some("a\u{fffd}b"), "not UTF-8"),
            (
                b"0123456789abcdef0123456789abcdef",
                Some("0123456789abcdef0123456789abcdef"),
                "no zero after the name",
            ),
        ] {
            let c = probe(&image(&[(NAME, name)])).expect("a BFS");
            assert_eq!(c.label.as_deref(), expected, "{what}");
        }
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
        for (len, found) in [(1024, true), (1023, false)] {
            let mut device = Device(image(&[]), RefCell::default());
            device.0.0.truncate(len);
            assert_eq!(probe(&device).is_some(), found, "{len} bytes");
            assert_eq!(device.1.take(), [(512, 512)], "{len} bytes");
        }
    }

    #[test]
    fn sample_has_these_bytes() {
        // autorewritten
        let mut img = sample::image("Zoë");
        assert_eq!(img.len(), 65536);
        assert_eq!(hex(&img[512..517]), "5a6fc3ab00", "name");
        assert_eq!(
            hex(&img[544..596]),
            concat!(
                "3153464200000000", // magic1, fs_byte_order
                "0008000000000000", // block_size, block_shift
                "00fe7f0000000000", // num_blocks
                "0000000000000000", // used_blocks
                "00080000311012dd", // inode_size, magic2
                "0400000000000000", // blocks_per_ag, ag_shift
                "80000000",         // num_ags
            )
        );
        img[512..517].fill(0);
        img[544..596].fill(0);
        assert!(img.iter().all(|&byte| byte == 0), "the rest is zero");
    }
}
