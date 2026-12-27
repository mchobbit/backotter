//! ext2/3/4 superblocks, with feature names exactly as dumpe2fs prints them.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, le16, le32, sub, u8_at, uuid};
use crate::json::Obj;

const SB: u64 = 1024;
const MAGIC: u16 = 0xef53;

// (bit, name) in e2fsprogs' lib/e2p/feature.c spelling.
const COMPAT: &[(u32, &str)] = &[
    (0x0001, "dir_prealloc"),
    (0x0002, "imagic_inodes"),
    (0x0004, "has_journal"),
    (0x0008, "ext_attr"),
    (0x0010, "resize_inode"),
    (0x0020, "dir_index"),
    (0x0040, "lazy_bg"),
    (0x0100, "snapshot_bitmap"),
    (0x0200, "sparse_super2"),
    (0x0400, "fast_commit"),
    (0x0800, "stable_inodes"),
    (0x1000, "orphan_file"),
];
const INCOMPAT: &[(u32, &str)] = &[
    (0x0001, "compression"),
    (0x0002, "filetype"),
    (0x0004, "needs_recovery"),
    (0x0008, "journal_dev"),
    (0x0010, "meta_bg"),
    (0x0040, "extent"),
    (0x0080, "64bit"),
    (0x0100, "mmp"),
    (0x0200, "flex_bg"),
    (0x0400, "ea_inode"),
    (0x1000, "dirdata"),
    (0x2000, "metadata_csum_seed"),
    (0x4000, "large_dir"),
    (0x8000, "inline_data"),
    (0x10000, "encrypt"),
    (0x20000, "casefold"),
];
const RO_COMPAT: &[(u32, &str)] = &[
    (0x0001, "sparse_super"),
    (0x0002, "large_file"),
    (0x0008, "huge_file"),
    (0x0010, "uninit_bg"),
    (0x0020, "dir_nlink"),
    (0x0040, "extra_isize"),
    (0x0080, "snapshot"),
    (0x0100, "quota"),
    (0x0200, "bigalloc"),
    (0x0400, "metadata_csum"),
    (0x0800, "replica"),
    (0x1000, "read-only"),
    (0x2000, "project"),
    (0x4000, "shared_blocks"),
    (0x8000, "verity"),
    (0x10000, "orphan_present"),
];

fn names(mask: u32, table: &[(u32, &str)], unknown_prefix: char, out: &mut Vec<String>) {
    for bit in 0..32 {
        let b = 1u32 << bit;
        if mask & b == 0 {
            continue;
        }
        match table.iter().find(|(v, _)| *v == b) {
            Some((_, n)) => out.push(n.to_string()),
            None => out.push(format!("FEATURE_{unknown_prefix}{bit}")),
        }
    }
}

/// The features in dumpe2fs's order: compat, incompat, `ro_compat`.
pub fn feature_names(compat: u32, incompat: u32, ro_compat: u32) -> Vec<String> {
    let mut v = Vec::new();
    names(compat, COMPAT, 'C', &mut v);
    names(incompat, INCOMPAT, 'I', &mut v);
    names(ro_compat, RO_COMPAT, 'R', &mut v);
    v
}

/// ext2, ext3 or ext4 the way blkid decides it.
fn version(compat: u32, incompat: u32, ro_compat: u32) -> &'static str {
    const EXT3_INCOMPAT_SUPP: u32 = 0x0002 | 0x0004 | 0x0010; // filetype, recover, meta_bg
    const EXT3_RO_SUPP: u32 = 0x0001 | 0x0002 | 0x0004; // sparse_super, large_file, btree_dir
    if incompat & 0x0008 != 0 {
        return "jbd";
    }
    if incompat & !EXT3_INCOMPAT_SUPP != 0 || ro_compat & !EXT3_RO_SUPP != 0 {
        return "ext4";
    }
    if compat & 0x0004 != 0 { "ext3" } else { "ext2" }
}

/// The most blocks an `orphan_file` may have for every kernel that checks
/// (fs/ext4/orphan.c `ext4_init_orphan_info`, "orphan file too big"; Linux
/// 6.19 to 7.3 and most stable lines).  Later ones take 2 MiB too, whatever
/// the block size.
pub const ORPHAN_BLOCKS_MOST: u64 = 512;
/// The most bytes: Linux 6.18's limit, past which mke2fs 1.47.4 makes a file
/// of 8 blocks instead.  Under 512 blocks only with blocks over 16 KiB.
pub const ORPHAN_BYTES_MOST: u64 = 8 << 20;
/// From how many blocks of a file system on every mke2fs makes an
/// `orphan_file` of 512 by itself, but 1.47.4, which makes 2: its macro for
/// 2 MiB, `2 << 20`, has no brackets, and it divides that by the block size.
pub const ORPHAN_FULL_FROM: u64 = 1 << 21;

/// The most blocks of `BLOCK_SIZE` bytes every kernel mounts an `orphan_file`
/// of, and every mke2fs makes when asked.
pub fn orphan_most(block_size: u64) -> u64 {
    ORPHAN_BLOCKS_MOST
        .min(ORPHAN_BYTES_MOST / block_size.max(1))
        .max(1)
}

/// Whether some mke2fs, asked for `orphan_file` and no size, makes one that
/// `ORPHAN_BLOCKS_MOST` refuses, on an ext of BLOCKS blocks of `BLOCK_SIZE`
/// bytes, RATIO of them a cluster (1 without bigalloc).  Its own size, in
/// blocks (lib/ext2fs/orphan.c `ext2fs_default_orphan_file_blocks`): 32 under
/// 2^17 blocks; under 2^21 a 4096th of them, or in 1.47.4 their number over
/// the block size, which is past 512 with blocks of 1024 and 2048 bytes;
/// from there on 512, or in 1.47.4 2; each rounded up to a whole cluster.
///
/// `ORPHAN_BYTES_MOST` isn't looked at: with blocks of 32 or 64 KiB and over
/// 32 GiB, mke2fs 1.47.0 to 1.47.3 makes more than that, which Linux 6.18
/// refuses, but later kernels don't, nor does the Linux image make it.
pub fn orphan_file_too_big(blocks: u64, block_size: u64, ratio: u64) -> bool {
    let own = match blocks {
        0..=0x1_ffff => 32,
        0x2_0000..=0x1f_ffff => blocks / block_size.clamp(1, 4096),
        _ => ORPHAN_BLOCKS_MOST,
    };
    own.div_ceil(ratio.max(1)).saturating_mul(ratio) > ORPHAN_BLOCKS_MOST
}

/// The blocks of the `orphan_file` of the ext on SRC with the superblock B,
/// by its inode's size.  None where that can't be read, or isn't one: a dump
/// goes on without it.
fn orphan_file_blocks(src: &dyn ByteSource, b: &[u8], block_size: u64) -> Option<u64> {
    let ino = le32(b, 0x280).checked_sub(1)?;
    let group = ino.checked_div(le32(b, 40))?;
    let index = ino.checked_rem(le32(b, 40))?;
    let incompat = le32(b, 96);
    let desc = match le16(b, 254) {
        n if incompat & 0x0080 != 0 && n >= 64 => n,
        _ => 32,
    };
    // The descriptors are in the blocks after the superblock's; with
    // meta_bg those past its first metablock group are elsewhere.
    let per_block = block_size.checked_div(u64::from(desc))?;
    let gdt_block = u64::from(group).checked_div(per_block)?;
    if incompat & 0x0010 != 0 && gdt_block >= u64::from(le32(b, 260)).max(1) {
        return None;
    }
    let gdt = (SB / block_size).checked_add(1)?.checked_mul(block_size)?;
    let at = u64::from(group)
        .checked_mul(u64::from(desc))?
        .checked_add(gdt)?;
    let d = src.read_exact_at(at, usize::from(desc))?;
    let hi = if desc >= 64 { le32(&d, 0x28) } else { 0 };
    let table = u64::from(hi) << 32 | u64::from(le32(&d, 8));
    let inode_size = match le16(b, 88) {
        n if le32(b, 76) >= 1 && n >= 128 => n,
        _ => 128,
    };
    let at = u64::from(index)
        .checked_mul(u64::from(inode_size))?
        .checked_add(table.checked_mul(block_size)?)?;
    let i = src.read_exact_at(at, 128)?;
    let size = u64::from(le32(&i, 108)) << 32 | u64::from(le32(&i, 4));
    let regular = le16(&i, 0) & 0xf000 == 0x8000;
    let whole = size.checked_rem(block_size) == Some(0);
    (table != 0 && regular && size > 0 && whole)
        .then(|| size.checked_div(block_size))
        .flatten()
}

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    let b = src.read_exact_at(SB, 1024)?;
    if le16(&b, 56) != MAGIC {
        return None;
    }
    let log_block = le32(&b, 24);
    if log_block > 6 {
        return None; // block size beyond 64 KiB: not a real superblock
    }
    let block_size = 1024u64 << log_block;
    let (compat, incompat, ro) = (le32(&b, 92), le32(&b, 96), le32(&b, 100));
    let is64 = incompat & 0x0080 != 0;
    let hi = |o: usize| {
        if is64 {
            u64::from(le32(&b, o)) << 32
        } else {
            0
        }
    };
    let blocks = u64::from(le32(&b, 4)) | hi(336);
    let reserved = u64::from(le32(&b, 8)) | hi(340);
    let free = u64::from(le32(&b, 12)) | hi(344);
    let kind = version(compat, incompat, ro);
    let state = le16(&b, 58);
    let errors = match le16(&b, 60) {
        1 => "continue",
        2 => "remount-ro",
        3 => "panic",
        _ => "unknown",
    };
    let creator = match le32(&b, 72) {
        0 => "Linux",
        1 => "Hurd",
        2 => "Masix",
        3 => "FreeBSD",
        4 => "Lites",
        _ => "unknown",
    };
    let hash_version = match u8_at(&b, 252) {
        0 => "legacy",
        1 => "half_md4",
        2 => "tea",
        3 => "legacy_unsigned",
        4 => "half_md4_unsigned",
        5 => "tea_unsigned",
        6 => "siphash",
        _ => "unknown",
    };
    let journal_uuid = sub(&b, 208, 16);
    let mut d = Obj::new()
        .set("block_size", block_size)
        .set("blocks", blocks)
        .set("size_bytes", blocks * block_size)
        .set("free_blocks", free)
        .set("reserved_blocks", reserved)
        .set("inodes", le32(&b, 0))
        .set("free_inodes", le32(&b, 16))
        .set("inode_size", le16(&b, 88))
        .set("inodes_per_group", le32(&b, 40))
        .set("blocks_per_group", le32(&b, 32))
        .set("first_data_block", le32(&b, 20))
        .set("revision", le32(&b, 76))
        .set("features", feature_names(compat, incompat, ro))
        .set("state", if state & 1 != 0 { "clean" } else { "not clean" })
        .set("has_errors", state & 2 != 0)
        .set("errors_behavior", errors)
        .set("creator_os", creator)
        .set("reserved_gdt_blocks", le16(&b, 206))
        .set("default_hash", hash_version)
        .set("hash_seed", uuid(sub(&b, 236, 16)))
        .set("mkfs_time", le32(&b, 264))
        .set("last_mounted_on", crate::bytes::label(sub(&b, 136, 64)));
    if incompat & 0x0200 != 0 {
        d.put("flex_bg_size", 1u64 << u8_at(&b, 372).min(31));
    }
    if is64 {
        d.put("descriptor_size", le16(&b, 254));
    }
    // RAID hints for the allocator (mke2fs -E stride=,stripe_width=), in
    // blocks; 0 when not set.
    let (stride, stripe) = (le16(&b, 0x164), le32(&b, 0x170));
    if stride != 0 {
        d.put("raid_stride", stride);
    }
    if stripe != 0 {
        d.put("raid_stripe_width", stripe);
    }
    if ro & 0x0200 != 0 {
        d.put("cluster_size", 1024u64 << le32(&b, 28).min(30));
    }
    // Load makes it as big again (commands.rs `ext_orphan_blocks`).
    if compat & 0x1000 != 0 {
        if let Some(n) = orphan_file_blocks(src, &b, block_size) {
            d.put("orphan_file_blocks", n);
        }
    }
    if ro & 0x0040 != 0 {
        d.put("min_extra_isize", le16(&b, 348));
        d.put("want_extra_isize", le16(&b, 350));
    }
    if incompat & 0x20000 != 0 {
        d.put(
            "encoding",
            if le16(&b, 0x27c) == 1 {
                "utf8"
            } else {
                "unknown"
            },
        );
    }
    if journal_uuid.iter().any(|&x| x != 0) {
        d.put("journal_uuid", uuid(journal_uuid));
    }
    if compat & 0x0004 != 0 {
        d.put("journal_inode", le32(&b, 224));
    }
    let journal_dev = le32(&b, 228);
    if journal_dev != 0 {
        d.put(
            "journal_device",
            format!("{}:{}", (journal_dev >> 8) & 0xfff, journal_dev & 0xff),
        );
    }
    Some(Content {
        kind: kind.to_string(),
        usage: if kind == "jbd" { "other" } else { "filesystem" },
        uuid: Some(uuid(sub(&b, 104, 16))),
        label: crate::bytes::label(sub(&b, 120, 16)),
        version: Some(format!("1.{}", le16(&b, 62))).filter(|_| le32(&b, 76) >= 1),
        details: d,
        extra: None,
    })
}

#[cfg(test)]
pub mod sample {
    /// A minimal ext superblock at 1024 in a 64 KiB buffer.
    pub fn image(compat: u32, incompat: u32, ro: u32, label: &str) -> Vec<u8> {
        let mut img = vec![0u8; 65536];
        let s = &mut img[1024..2048];
        s[0..4].copy_from_slice(&8192u32.to_le_bytes()); // inodes
        s[4..8].copy_from_slice(&16384u32.to_le_bytes()); // blocks lo
        s[24..28].copy_from_slice(&2u32.to_le_bytes()); // 4 KiB blocks
        s[32..36].copy_from_slice(&32768u32.to_le_bytes());
        s[40..44].copy_from_slice(&8192u32.to_le_bytes());
        s[56..58].copy_from_slice(&0xef53u16.to_le_bytes());
        s[58..60].copy_from_slice(&1u16.to_le_bytes());
        s[60..62].copy_from_slice(&1u16.to_le_bytes());
        s[76..80].copy_from_slice(&1u32.to_le_bytes());
        s[88..90].copy_from_slice(&256u16.to_le_bytes());
        s[92..96].copy_from_slice(&compat.to_le_bytes());
        s[96..100].copy_from_slice(&incompat.to_le_bytes());
        s[100..104].copy_from_slice(&ro.to_le_bytes());
        for (i, b) in s[104..120].iter_mut().enumerate() {
            *b = 0x10 + i as u8;
        }
        s[120..120 + label.len()].copy_from_slice(label.as_bytes());
        s[136..137].copy_from_slice(b"/");
        img
    }
}

#[cfg(test)]
mod tests {
    use super::sample::image;
    use super::*;
    use crate::bytes::MemSource;
    use crate::json::Value;

    // What Debian 13's mke2fs.conf gives ext4.
    const T_COMPAT: u32 = 0x0004 | 0x0008 | 0x0010 | 0x0020 | 0x1000;
    const T_INCOMPAT: u32 = 0x0002 | 0x0040 | 0x0080 | 0x0200 | 0x2000;
    const T_RO: u32 = 0x0001 | 0x0002 | 0x0008 | 0x0020 | 0x0040 | 0x0400;

    #[test]
    fn trixie_ext4() {
        let c = probe(&MemSource(image(T_COMPAT, T_INCOMPAT, T_RO, "root"))).unwrap();
        assert_eq!(c.kind, "ext4");
        assert_eq!(c.usage, "filesystem");
        assert_eq!(c.label.as_deref(), Some("root"));
        assert_eq!(
            c.uuid.as_deref(),
            Some("10111213-1415-1617-1819-1a1b1c1d1e1f")
        );
        assert_eq!(c.version.as_deref(), Some("1.0"));
        let d = c.details.build();
        assert_eq!(
            d.get("features"),
            Some(&Value::from(vec![
                "has_journal",
                "ext_attr",
                "resize_inode",
                "dir_index",
                "orphan_file",
                "filetype",
                "extent",
                "64bit",
                "flex_bg",
                "metadata_csum_seed",
                "sparse_super",
                "large_file",
                "huge_file",
                "dir_nlink",
                "extra_isize",
                "metadata_csum"
            ]))
        );
        assert_eq!(d.get("block_size").and_then(Value::as_u64), Some(4096));
        assert_eq!(
            d.get("size_bytes").and_then(Value::as_u64),
            Some(16384 * 4096)
        );
        assert_eq!(d.get("inode_size").and_then(Value::as_u64), Some(256));
        assert_eq!(d.get("state").and_then(Value::as_str), Some("clean"));
        assert_eq!(
            d.get("errors_behavior").and_then(Value::as_str),
            Some("continue")
        );
        assert_eq!(d.get("last_mounted_on").and_then(Value::as_str), Some("/"));
        assert!(d.get("descriptor_size").is_some());
        assert!(d.get("flex_bg_size").is_some());
        assert!(d.get("journal_inode").is_some());
        assert!(d.get("journal_uuid").is_none());
        assert!(d.get("raid_stride").is_none());
        assert!(d.get("raid_stripe_width").is_none());
    }

    #[test]
    fn raid_hints() {
        let mut img = image(0x0004, 0x0002, 0, "");
        img[1024 + 0x164..1024 + 0x166].copy_from_slice(&16u16.to_le_bytes());
        img[1024 + 0x170..1024 + 0x174].copy_from_slice(&32u32.to_le_bytes());
        let d = probe(&MemSource(img)).unwrap().details.build();
        assert_eq!(d.get("raid_stride").and_then(Value::as_u64), Some(16));
        assert_eq!(d.get("raid_stripe_width").and_then(Value::as_u64), Some(32));
    }

    #[test]
    fn versions() {
        assert_eq!(
            probe(&MemSource(image(0x0004, 0x0002, 0x0001, "")))
                .unwrap()
                .kind,
            "ext3"
        );
        assert_eq!(
            probe(&MemSource(image(0, 0x0002, 0x0003, "")))
                .unwrap()
                .kind,
            "ext2"
        );
        // ext3 features plus one ext4-only one makes ext4.
        assert_eq!(
            probe(&MemSource(image(0x0004, 0x0002 | 0x0040, 0, "")))
                .unwrap()
                .kind,
            "ext4"
        );
        assert_eq!(
            probe(&MemSource(image(0x0004, 0x0002, 0x0008, "")))
                .unwrap()
                .kind,
            "ext4"
        );
        let j = probe(&MemSource(image(0, 0x0008, 0, ""))).unwrap();
        assert_eq!(j.kind, "jbd");
        assert_eq!(j.usage, "other");
        assert_eq!(j.label, None);
    }

    #[test]
    fn unknown_feature_bits_named_like_e2fsprogs() {
        let v = feature_names(1 << 13, 1 << 5, 1 << 20);
        assert_eq!(v, vec!["FEATURE_C13", "FEATURE_I5", "FEATURE_R20"]);
        // Every table entry is a single bit.
        for t in [COMPAT, INCOMPAT, RO_COMPAT] {
            for (b, _) in t {
                assert_eq!(b.count_ones(), 1);
            }
        }
    }

    #[test]
    fn optional_fields() {
        let mut img = image(0x0004, 0x0002 | 0x20000, 0x0200 | 0x0040, "x");
        img[1024 + 0x27c] = 1; // utf8
        img[1024 + 28] = 4; // cluster 16 KiB
        img[1024 + 208] = 0xaa; // external journal uuid
        img[1024 + 228..1024 + 232].copy_from_slice(&0x0811u32.to_le_bytes());
        img[1024 + 58] = 0; // not clean
        img[1024 + 60] = 2;
        let d = probe(&MemSource(img)).unwrap().details.build();
        assert_eq!(d.get("encoding").and_then(Value::as_str), Some("utf8"));
        assert_eq!(d.get("cluster_size").and_then(Value::as_u64), Some(16384));
        assert!(
            d.get("journal_uuid")
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with("aa00")
        );
        assert_eq!(
            d.get("journal_device").and_then(Value::as_str),
            Some("8:17")
        );
        assert_eq!(d.get("state").and_then(Value::as_str), Some("not clean"));
        assert_eq!(
            d.get("errors_behavior").and_then(Value::as_str),
            Some("remount-ro")
        );
        assert!(d.get("min_extra_isize").is_some());
        assert!(d.get("descriptor_size").is_none());
    }

    #[test]
    fn sixty_four_bit_counts() {
        let mut img = image(0, 0x0080, 0, "");
        img[1024 + 336..1024 + 340].copy_from_slice(&1u32.to_le_bytes());
        let d = probe(&MemSource(img)).unwrap().details.build();
        assert_eq!(
            d.get("blocks").and_then(Value::as_u64),
            Some((1u64 << 32) + 16384)
        );
        // Without 64bit the high word is ignored.
        let mut img = image(0, 0, 0, "");
        img[1024 + 336..1024 + 340].copy_from_slice(&1u32.to_le_bytes());
        let d = probe(&MemSource(img)).unwrap().details.build();
        assert_eq!(d.get("blocks").and_then(Value::as_u64), Some(16384));
    }

    #[test]
    fn where_mke2fs_makes_too_big_an_orphan_file() {
        // Each tried with mke2fs 1.47.4 on Linux 7.3 (2026-12-27).
        for (bs, most) in [
            (1024, 512),
            (4096, 512),
            (16384, 512),
            (32768, 256),
            (65536, 128),
            (0, 512),
            (u64::MAX, 1),
        ] {
            assert_eq!(orphan_most(bs), most, "{bs}");
        }
        for (bs, ratio, n, big) in [
            (1024, 1, 131_071, false),
            (1024, 1, 525_311, false),
            (1024, 1, 525_312, true),
            (1024, 1, 1_024_000, true),
            (1024, 1, 2_097_151, true),
            (1024, 1, 2_097_152, false),
            (2048, 1, 1_050_623, false),
            (2048, 1, 1_050_624, true),
            (2048, 1, 2_097_151, true),
            (2048, 1, 2_097_152, false),
            (4096, 1, 1_048_576, false),
            (4096, 1, 2_097_151, false),
            (4096, 1, 2_097_152, false),
            (4096, 1, 17 << 28, false),
            (65536, 1, 131_072, false),
            (65536, 1, 2_097_151, false),
            (65536, 1, 3 << 24, false),
            // bigalloc: rounded up to a whole cluster.
            (1024, 16, 524_288, false),
            (1024, 16, 525_312, true),
            (1024, 512, 4_000_000, false),
            (1024, 1024, 4_000_000, true),
            (4096, 512, 1_024_000, false),
            (4096, 1024, 1_024_000, true),
            (4096, 1024, 0, true),
            // Not tried on 7.3: over 8 MiB with mke2fs 1.47.2, but no more
            // than 512 blocks, so load leaves the size to mke2fs.
            (32768, 1, 1_310_720, false),
            (32768, 1, 2_293_760, false),
            (65536, 1, 655_360, false),
            (65536, 1, 2_129_920, false),
        ] {
            assert_eq!(orphan_file_too_big(n, bs, ratio), big, "{bs} {ratio} {n}");
        }
        assert!(!orphan_file_too_big(u64::MAX, 0, 0));
    }

    /// An ext4 of BLOCKS blocks of 1024 bytes with an orphan file of SIZE
    /// bytes at inode INO, whose group's inode table is at block 40.
    fn with_orphan_file(blocks: u32, ino: u32, size: u64) -> Vec<u8> {
        let mut img = image(T_COMPAT, T_INCOMPAT, T_RO, "boot");
        let mut put = |at: usize, b: &[u8]| img[at..at + b.len()].copy_from_slice(b);
        put(1024 + 4, &blocks.to_le_bytes());
        put(1024 + 24, &0u32.to_le_bytes());
        put(1024 + 40, &2048u32.to_le_bytes()); // inodes a group
        put(1024 + 254, &64u16.to_le_bytes());
        put(1024 + 0x280, &ino.to_le_bytes());
        let (group, index) = ((ino.max(1) - 1) / 2048, (ino.max(1) - 1) % 2048);
        put(2048 + 64 * group as usize + 8, &40u32.to_le_bytes());
        let i = 40 * 1024 + 256 * index as usize;
        put(i, &0x8180u16.to_le_bytes());
        put(i + 4, &(size as u32).to_le_bytes());
        put(i + 108, &((size >> 32) as u32).to_le_bytes());
        img
    }

    #[test]
    fn orphan_file_size() {
        let of = |img: Vec<u8>| {
            probe(&MemSource(img))
                .unwrap()
                .details
                .build()
                .get("orphan_file_blocks")
                .and_then(Value::as_u64)
        };
        assert_eq!(of(with_orphan_file(999_424, 12, 249_856)), Some(244));
        // In the second group, as tune2fs may put it, and past 4 GiB.
        assert_eq!(of(with_orphan_file(999_424, 2048 + 12, 249_856)), Some(244));
        assert_eq!(of(with_orphan_file(999_424, 12, 5 << 30)), Some(5 << 20));
        // Whatever the file system's size: where mke2fs's own would do too,
        // and the 2 blocks that 1.47.4 makes from 2^21 blocks on.
        assert_eq!(of(with_orphan_file(65_536, 12, 32_768)), Some(32));
        assert_eq!(of(with_orphan_file(525_311, 12, 131_072)), Some(128));
        assert_eq!(of(with_orphan_file(525_312, 12, 131_072)), Some(128));
        assert_eq!(of(with_orphan_file(2_097_152, 12, 524_288)), Some(512));
        assert_eq!(of(with_orphan_file(2_097_152, 12, 2048)), Some(2));
        // Nothing to go by, and no harm: no inode, an empty file, a part of a
        // block, a directory, no inode table, one past the device's end, no
        // inodes a group.
        assert_eq!(of(with_orphan_file(999_424, 0, 249_856)), None);
        assert_eq!(of(with_orphan_file(999_424, 12, 0)), None);
        assert_eq!(of(with_orphan_file(999_424, 12, 249_857)), None);
        let changed = |at: usize, b: &[u8]| {
            let mut img = with_orphan_file(999_424, 12, 249_856);
            img[at..at + b.len()].copy_from_slice(b);
            of(img)
        };
        assert_eq!(
            changed(40 * 1024 + 256 * 11, &0x41c0u16.to_le_bytes()),
            None
        );
        assert_eq!(changed(2048 + 8, &0u32.to_le_bytes()), None);
        assert_eq!(changed(2048 + 8, &u32::MAX.to_le_bytes()), None);
        assert_eq!(changed(2048 + 0x28, &u32::MAX.to_le_bytes()), None);
        assert_eq!(changed(1024 + 40, &0u32.to_le_bytes()), None);
        assert_eq!(changed(1024 + 0x280, &u32::MAX.to_le_bytes()), None);
        // Without the feature, nothing is looked for.
        assert_eq!(
            changed(1024 + 92, &(T_COMPAT & !0x1000).to_le_bytes()),
            None
        );
        // meta_bg: the first metablock group's descriptors are where the
        // others' would be, and those past it aren't looked for.
        let incompat = (T_INCOMPAT | 0x0010).to_le_bytes();
        assert_eq!(changed(1024 + 96, &incompat), Some(244));
        let mut img = with_orphan_file(999_424, 16 * 2048 + 12, 249_856);
        assert_eq!(of(img.clone()), Some(244));
        img[1024 + 96..1024 + 100].copy_from_slice(&incompat);
        assert_eq!(of(img), None);
    }

    #[test]
    fn rejects() {
        assert!(probe(&MemSource(vec![0u8; 65536])).is_none());
        assert!(probe(&MemSource(vec![0u8; 1500])).is_none());
        let mut img = image(0, 0, 0, "");
        img[1024 + 24] = 9; // absurd block size
        assert!(probe(&MemSource(img)).is_none());
    }
}
