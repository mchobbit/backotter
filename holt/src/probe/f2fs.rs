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
        let mut img = vec![0u8; 65536];
        let s = &mut img[1024..4096];
        s[0..4].copy_from_slice(&super::MAGIC.to_le_bytes());
        s[4..6].copy_from_slice(&1u16.to_le_bytes());
        s[6..8].copy_from_slice(&16u16.to_le_bytes());
        s[8..12].copy_from_slice(&9u32.to_le_bytes());
        s[12..16].copy_from_slice(&3u32.to_le_bytes());
        s[16..20].copy_from_slice(&12u32.to_le_bytes());
        s[20..24].copy_from_slice(&9u32.to_le_bytes());
        s[24..28].copy_from_slice(&1u32.to_le_bytes());
        s[28..32].copy_from_slice(&1u32.to_le_bytes());
        s[36..44].copy_from_slice(&3_407_872_u64.to_le_bytes());
        s[48..52].copy_from_slice(&6655u32.to_le_bytes());
        s[72..76].copy_from_slice(&512u32.to_le_bytes());
        s[76..80].copy_from_slice(&512u32.to_le_bytes());
        s[80..84].copy_from_slice(&1536u32.to_le_bytes());
        for (i, b) in (0..16u8).enumerate() {
            s[108 + i] = 0x80 + b;
        }
        for (i, u) in label.encode_utf16().enumerate() {
            s[124 + 2 * i..126 + 2 * i].copy_from_slice(&u.to_le_bytes());
        }
        s[2180..2184].copy_from_slice(&feature.to_le_bytes());
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::MemSource;
    use crate::json::Value;

    #[test]
    fn reads_a_superblock() {
        let c = probe(&MemSource(sample::image(
            "mintroot",
            0x0008 | 0x0020 | 0x0800,
        )))
        .unwrap();
        assert_eq!(c.kind, "f2fs");
        assert_eq!(
            c.uuid.as_deref(),
            Some("80818283-8485-8687-8889-8a8b8c8d8e8f")
        );
        assert_eq!(c.label.as_deref(), Some("mintroot"));
        assert_eq!(c.version.as_deref(), Some("1.16"));
        let d = c.details.build();
        assert_eq!(d.get("block_size").and_then(Value::as_u64), Some(4096));
        assert_eq!(
            d.get("size_bytes").and_then(Value::as_u64),
            Some(3_407_872 * 4096)
        );
        assert_eq!(
            d.get("blocks_per_segment").and_then(Value::as_u64),
            Some(512)
        );
        assert_eq!(
            d.get("features"),
            Some(&Value::from(vec![
                "extra_attr",
                "inode_checksum",
                "sb_checksum"
            ]))
        );
        assert!(
            probe(&MemSource(sample::image("", 0)))
                .unwrap()
                .label
                .is_none()
        );
        assert!(probe(&MemSource(vec![0u8; 65536])).is_none());
    }
}
