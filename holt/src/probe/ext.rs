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

/// Adds to OUT the names of the bits set in WORD, from bit 0 up.  One that
/// TABLE doesn't name is `FEATURE_C7`: the letter of its word, and its number.
fn names(word: u32, table: &[(u32, &str)], letter: char, out: &mut Vec<String>) {
    // autorewritten
    for n in 0..32 {
        let bit = 1 << n;
        if word & bit != 0 {
            out.push(match table.iter().find(|(b, _)| *b == bit) {
                Some((_, name)) => (*name).to_string(),
                None => format!("FEATURE_{letter}{n}"),
            });
        }
    }
}

/// The features in dumpe2fs's order: compat, incompat, `ro_compat`.
pub fn feature_names(compat: u32, incompat: u32, ro_compat: u32) -> Vec<String> {
    let mut all = Vec::new();
    names(compat, COMPAT, 'C', &mut all);
    names(incompat, INCOMPAT, 'I', &mut all);
    names(ro_compat, RO_COMPAT, 'R', &mut all);
    all
}

/// ext2, ext3 or ext4 the way blkid decides it; `jbd` is an external journal.
fn version(compat: u32, incompat: u32, ro_compat: u32) -> &'static str {
    // autorewritten
    const HAS_JOURNAL: u32 = 0x0004;
    const JOURNAL_DEV: u32 = 0x0008;
    // What ext3 knows; anything else makes an ext4.
    const EXT3_INCOMPAT: u32 = 0x0002 | 0x0004 | 0x0010; // filetype, recover, meta_bg
    const EXT3_RO_COMPAT: u32 = 0x0001 | 0x0002 | 0x0004; // sparse_super, large_file, btree_dir

    if incompat & JOURNAL_DEV != 0 {
        "jbd"
    } else if incompat & !EXT3_INCOMPAT != 0 || ro_compat & !EXT3_RO_COMPAT != 0 {
        "ext4"
    } else if compat & HAS_JOURNAL != 0 {
        "ext3"
    } else {
        "ext2"
    }
}

/// The most blocks an `orphan_file` may have for every kernel that checks
/// (fs/ext4/orphan.c `ext4_init_orphan_info`, "orphan file too big"; Linux
/// 6.19 to 7.3 and most stable lines).  Later ones take 2 MiB too, whatever
/// the block size.
pub const ORPHAN_BLOCKS_MOST: u64 = 512;
/// The most bytes: Linux 6.18's limit, past which mke2fs 1.47.4 makes a file
/// of 8 blocks instead.  Under 512 blocks only with blocks over 16 KiB.
pub const ORPHAN_BYTES_MOST: u64 = 8 << 20;

/// Whether some mke2fs, asked for `orphan_file` and no size, makes one that
/// `ORPHAN_BLOCKS_MOST` refuses, on an ext of BLOCKS blocks of `BLOCK_SIZE`
/// bytes, RATIO of them a cluster (1 without bigalloc).
///
/// Its own size, in blocks (lib/ext2fs/orphan.c
/// `ext2fs_default_orphan_file_blocks`), each rounded up to a whole cluster:
/// - under 2^17 blocks: 32;
/// - under 2^21: a 4096th of them, or in 1.47.4 their number over the block
///   size, which is past 512 with blocks of 1024 and 2048 bytes;
/// - from there on: 512, or in 1.47.4 2.
///
/// `ORPHAN_BYTES_MOST` isn't looked at: with blocks of 32 or 64 KiB and over
/// 32 GiB, mke2fs 1.47.0 to 1.47.3 makes more than that, which Linux 6.18
/// refuses, but later kernels don't, nor does the Linux image make it.
pub fn orphan_file_too_big(blocks: u64, block_size: u64, ratio: u64) -> bool {
    // autorewritten
    // The larger of the sizes the versions make.
    let own = if blocks < 1 << 17 {
        32
    } else if blocks < 1 << 21 {
        blocks / block_size.clamp(1, 4096)
    } else {
        512
    };
    // A damaged superblock can give a RATIO of 0: never too big.
    own.div_ceil(ratio.max(1)).saturating_mul(ratio) > ORPHAN_BLOCKS_MOST
}

/// The blocks of the `orphan_file` of the ext on SRC with the superblock B,
/// by its inode's size.  None where that can't be read, or isn't one: a dump
/// goes on without it.
fn orphan_file_blocks(src: &dyn ByteSource, b: &[u8], block_size: u64) -> Option<u64> {
    // autorewritten
    let ino = le32(b, 0x280).checked_sub(1)?; // the first inode is 1, 0 is none
    let inodes_per_group = le32(b, 40);
    let group = ino.checked_div(inodes_per_group)?;
    let index = ino.checked_rem(inodes_per_group)?;

    let table = inode_table(src, b, block_size, group)?;
    let inode_size = match le16(b, 88) {
        n if le32(b, 76) >= 1 && n >= 128 => n,
        _ => 128, // revision 0 has no other
    };
    let at = u64::from(index)
        .checked_mul(u64::from(inode_size))?
        .checked_add(table.checked_mul(block_size)?)?;
    let inode = src.read_exact_at(at, 128)?;

    let regular = le16(&inode, 0) & 0xf000 == 0x8000;
    let size = in_halves(&inode, 4, 108);
    let whole_blocks = size.checked_rem(block_size) == Some(0);
    if table == 0 || !regular || size == 0 || !whole_blocks {
        return None;
    }
    size.checked_div(block_size)
}

/// The block where the inode table of block group GROUP starts, by the
/// group's descriptor.  A damaged one may say 0, where no table can be.
fn inode_table(src: &dyn ByteSource, b: &[u8], block_size: u64, group: u32) -> Option<u64> {
    // autorewritten
    let group = u64::from(group);
    let incompat = le32(b, 96);
    let (meta_bg, is_64bit) = (incompat & 0x0010 != 0, incompat & 0x0080 != 0);
    let desc_size = match le16(b, 254) {
        n if is_64bit && n >= 64 => n,
        _ => 32,
    };
    // The descriptors are in the blocks after the superblock's; with
    // meta_bg those past its first metablock group are elsewhere.
    let descs_per_block = block_size.checked_div(u64::from(desc_size))?;
    let desc_block = group.checked_div(descs_per_block)?;
    let first_meta_bg = u64::from(le32(b, 260)).max(1);
    if meta_bg && desc_block >= first_meta_bg {
        return None;
    }
    let descs = block_size.max(2048); // the superblock ends at 2048
    let at = group
        .checked_mul(u64::from(desc_size))?
        .checked_add(descs)?;
    let desc = src.read_exact_at(at, usize::from(desc_size))?;
    // One of 32 bytes ends before the high half, which then reads as 0.
    Some(in_halves(&desc, 8, 0x28))
}

/// The 64-bit number whose low half is at LOW in B, its high half at HIGH.
fn in_halves(b: &[u8], low: usize, high: usize) -> u64 {
    (u64::from(le32(b, high)) << 32) | u64::from(le32(b, low))
}

/// The ext on SRC, or the external journal of one.  The offsets are those of
/// the kernel's `struct ext4_super_block`.
pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let b = src.read_exact_at(SB, 1024)?;
    if le16(&b, 56) != MAGIC {
        return None;
    }
    let log_block = le32(&b, 24);
    if log_block > 6 {
        return None; // block size beyond 64 KiB: not a real superblock
    }
    let block_size = 1024 << log_block;
    let blocks = block_count(&b, 4, 336);

    let mut d = details(&b, blocks, block_size);
    add_optional(&mut d, src, &b, blocks, block_size);
    let kind = version(le32(&b, 92), le32(&b, 96), le32(&b, 100));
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

/// A number of blocks that the superblock B keeps in two halves, at LO and
/// HI.  Without 64bit the high one means nothing.
fn block_count(b: &[u8], lo: usize, hi: usize) -> u64 {
    const INCOMPAT_64BIT: u32 = 0x0080;
    let high = if le32(b, 96) & INCOMPAT_64BIT != 0 {
        le32(b, hi)
    } else {
        0
    };
    (u64::from(high) << 32) | u64::from(le32(b, lo))
}

/// What is reported of every ext, as the superblock B has it.
fn details(b: &[u8], blocks: u64, block_size: u64) -> Obj {
    // autorewritten
    let state = le16(b, 58);
    let errors = match le16(b, 60) {
        1 => "continue",
        2 => "remount-ro",
        3 => "panic",
        _ => "unknown",
    };
    let creator = match le32(b, 72) {
        0 => "Linux",
        1 => "Hurd",
        2 => "Masix",
        3 => "FreeBSD",
        4 => "Lites",
        _ => "unknown",
    };
    let hash = match u8_at(b, 252) {
        0 => "legacy",
        1 => "half_md4",
        2 => "tea",
        3 => "legacy_unsigned",
        4 => "half_md4_unsigned",
        5 => "tea_unsigned",
        6 => "siphash",
        _ => "unknown",
    };
    let features = feature_names(le32(b, 92), le32(b, 96), le32(b, 100));
    Obj::new()
        .set("block_size", block_size)
        .set("blocks", blocks)
        .set("size_bytes", blocks * block_size)
        .set("free_blocks", block_count(b, 12, 344))
        .set("reserved_blocks", block_count(b, 8, 340))
        .set("inodes", le32(b, 0))
        .set("free_inodes", le32(b, 16))
        .set("inode_size", le16(b, 88))
        .set("inodes_per_group", le32(b, 40))
        .set("blocks_per_group", le32(b, 32))
        .set("first_data_block", le32(b, 20))
        .set("revision", le32(b, 76))
        .set("features", features)
        .set("state", if state & 1 != 0 { "clean" } else { "not clean" })
        .set("has_errors", state & 2 != 0)
        .set("errors_behavior", errors)
        .set("creator_os", creator)
        .set("reserved_gdt_blocks", le16(b, 206))
        .set("default_hash", hash)
        .set("hash_seed", uuid(sub(b, 236, 16)))
        .set("mkfs_time", le32(b, 264))
        .set("last_mounted_on", crate::bytes::label(sub(b, 136, 64)))
}

/// Adds to D what only an ext with the feature, or with the field set, has.
fn add_optional(d: &mut Obj, src: &dyn ByteSource, b: &[u8], blocks: u64, block_size: u64) {
    // autorewritten
    const COMPAT_HAS_JOURNAL: u32 = 0x0004;
    const COMPAT_ORPHAN_FILE: u32 = 0x1000;
    const INCOMPAT_64BIT: u32 = 0x0080;
    const INCOMPAT_FLEX_BG: u32 = 0x0200;
    const INCOMPAT_CASEFOLD: u32 = 0x20000;
    const RO_EXTRA_ISIZE: u32 = 0x0040;
    const RO_BIGALLOC: u32 = 0x0200;
    let (compat, incompat, ro) = (le32(b, 92), le32(b, 96), le32(b, 100));

    if incompat & INCOMPAT_FLEX_BG != 0 {
        d.put("flex_bg_size", 1u64 << u8_at(b, 372).min(31));
    }
    if incompat & INCOMPAT_64BIT != 0 {
        d.put("descriptor_size", le16(b, 254));
    }
    // RAID hints for the allocator (mke2fs -E stride=,stripe_width=), in
    // blocks; 0 when not set.
    let (stride, stripe) = (le16(b, 0x164), le32(b, 0x170));
    if stride != 0 {
        d.put("raid_stride", stride);
    }
    if stripe != 0 {
        d.put("raid_stripe_width", stripe);
    }
    let blocks_per_cluster = if ro & RO_BIGALLOC != 0 {
        let cluster_size = 1024u64 << le32(b, 28).min(30);
        d.put("cluster_size", cluster_size);
        cluster_size / block_size
    } else {
        1
    };
    // Only where load gives mke2fs a size (`orphan_file_too_big`).
    if compat & COMPAT_ORPHAN_FILE != 0
        && orphan_file_too_big(blocks, block_size, blocks_per_cluster)
    {
        d.put_some("orphan_file_blocks", orphan_file_blocks(src, b, block_size));
    }
    if ro & RO_EXTRA_ISIZE != 0 {
        d.put("min_extra_isize", le16(b, 348));
        d.put("want_extra_isize", le16(b, 350));
    }
    if incompat & INCOMPAT_CASEFOLD != 0 {
        let utf8 = le16(b, 0x27c) == 1;
        d.put("encoding", if utf8 { "utf8" } else { "unknown" });
    }
    let journal_uuid = sub(b, 208, 16);
    if !crate::bytes::is_zero(journal_uuid) {
        d.put("journal_uuid", uuid(journal_uuid));
    }
    if compat & COMPAT_HAS_JOURNAL != 0 {
        d.put("journal_inode", le32(b, 224));
    }
    let journal_dev = le32(b, 228);
    if journal_dev != 0 {
        let (major, minor) = ((journal_dev >> 8) & 0xfff, journal_dev & 0xff);
        d.put("journal_device", format!("{major}:{minor}"));
    }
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
        // Only where mke2fs's own size may be too big.
        assert_eq!(of(with_orphan_file(525_311, 12, 131_072)), None);
        assert_eq!(of(with_orphan_file(525_312, 12, 131_072)), Some(128));
        assert_eq!(of(with_orphan_file(2_097_152, 12, 524_288)), None);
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
