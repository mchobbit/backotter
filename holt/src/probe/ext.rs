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
    add_optional(&mut d, src, &b, block_size);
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
fn add_optional(d: &mut Obj, src: &dyn ByteSource, b: &[u8], block_size: u64) {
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
    if ro & RO_BIGALLOC != 0 {
        d.put("cluster_size", 1024u64 << le32(b, 28).min(30));
    }
    // Load makes it as big again (commands.rs `ext_orphan_blocks`).
    if compat & COMPAT_ORPHAN_FILE != 0 {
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
    /// A minimal ext superblock at 1024 in a 64 KiB buffer: 16384 blocks of
    /// 4 KiB, revision 1, clean, last mounted on `/`.
    pub fn image(compat: u32, incompat: u32, ro: u32, label: &str) -> Vec<u8> {
        // autorewritten
        const UUID: u128 = 0x1011_1213_1415_1617_1819_1a1b_1c1d_1e1f;
        let mut img = vec![0u8; 65536];
        let sb = &mut img[1024..2048];
        let mut put = |at: usize, bytes: &[u8]| sb[at..][..bytes.len()].copy_from_slice(bytes);
        put(0, &8192u32.to_le_bytes()); // inodes
        put(4, &16384u32.to_le_bytes()); // blocks, low half
        put(24, &2u32.to_le_bytes()); // 4 KiB blocks
        put(32, &32768u32.to_le_bytes()); // blocks a group
        put(40, &8192u32.to_le_bytes()); // inodes a group
        put(56, &0xef53u16.to_le_bytes()); // magic
        put(58, &1u16.to_le_bytes()); // clean
        put(60, &1u16.to_le_bytes()); // on errors: continue
        put(76, &1u32.to_le_bytes()); // revision
        put(88, &256u16.to_le_bytes()); // inode size
        put(92, &compat.to_le_bytes());
        put(96, &incompat.to_le_bytes());
        put(100, &ro.to_le_bytes());
        put(104, &UUID.to_be_bytes());
        put(120, label.as_bytes());
        put(136, b"/"); // last mounted on
        img
    }
}

#[cfg(test)]
mod tests {
    use super::sample::image;
    use super::{Content, feature_names, orphan_file_too_big, orphan_most, probe};
    use crate::bytes::{ByteSource, MemSource};
    use crate::json::{Value, parse};
    use std::cell::RefCell;

    // What Debian 13's mke2fs.conf gives ext4.
    const T_COMPAT: u32 = 0x0004 | 0x0008 | 0x0010 | 0x0020 | 0x1000;
    const T_INCOMPAT: u32 = 0x0002 | 0x0040 | 0x0080 | 0x0200 | 0x2000;
    const T_RO: u32 = 0x0001 | 0x0002 | 0x0008 | 0x0020 | 0x0040 | 0x0400;

    /// An image to change and probe.  `sb`, `sb16` and `sb32` write at an
    /// offset in the superblock, `put` at one in the image.
    #[derive(Clone)]
    struct Disk(Vec<u8>);

    impl Disk {
        fn new(compat: u32, incompat: u32, ro: u32) -> Self {
            Self(image(compat, incompat, ro, ""))
        }
        fn put(mut self, at: usize, bytes: &[u8]) -> Self {
            self.0[at..][..bytes.len()].copy_from_slice(bytes);
            self
        }
        fn sb(self, at: usize, bytes: &[u8]) -> Self {
            self.put(1024 + at, bytes)
        }
        fn sb16(self, at: usize, n: u16) -> Self {
            self.sb(at, &n.to_le_bytes())
        }
        fn sb32(self, at: usize, n: u32) -> Self {
            self.sb(at, &n.to_le_bytes())
        }
        fn cut(mut self, len: usize) -> Self {
            self.0.truncate(len);
            self
        }
        fn probe(self) -> Option<Content> {
            probe(&MemSource(self.0))
        }
        fn details(self) -> Value {
            self.probe().unwrap().details.build()
        }
        /// The detail KEY, which must be there.
        fn get(self, key: &str) -> Value {
            self.details().get(key).unwrap().clone()
        }
        /// Every read of a probe, as (offset, length).
        fn reads(self) -> Vec<(u64, usize)> {
            let src = Recorder {
                disk: MemSource(self.0),
                reads: RefCell::default(),
            };
            probe(&src).unwrap();
            src.reads.into_inner()
        }
    }

    struct Recorder {
        disk: MemSource,
        reads: RefCell<Vec<(u64, usize)>>,
    }

    impl ByteSource for Recorder {
        fn size(&self) -> u64 {
            panic!("the size isn't needed")
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.reads.borrow_mut().push((offset, len));
            self.disk.read_at(offset, len)
        }
    }

    /// The same keys in the same order, with the same values, of the same
    /// type (`==` takes a signed number for an unsigned one).
    fn assert_details(disk: Disk, json: &str) {
        let (got, want) = (disk.details(), parse(json).unwrap());
        assert_eq!(got.pretty(), want.pretty());
        assert_eq!(format!("{got:?}"), format!("{want:?}"));
    }

    #[test]
    fn trixie_ext4() {
        // autorewritten
        let disk = Disk(image(T_COMPAT, T_INCOMPAT, T_RO, "root"));
        let c = disk.clone().probe().unwrap();
        assert_eq!(c.kind, "ext4");
        assert_eq!(c.usage, "filesystem");
        assert_eq!(c.label.as_deref(), Some("root"));
        assert_eq!(
            c.uuid.as_deref(),
            Some("10111213-1415-1617-1819-1a1b1c1d1e1f")
        );
        assert_eq!(c.version.as_deref(), Some("1.0"));
        assert!(c.extra.is_none());
        assert_details(
            disk,
            r#"{
                "block_size": 4096, "blocks": 16384, "size_bytes": 67108864,
                "free_blocks": 0, "reserved_blocks": 0,
                "inodes": 8192, "free_inodes": 0, "inode_size": 256,
                "inodes_per_group": 8192, "blocks_per_group": 32768,
                "first_data_block": 0, "revision": 1,
                "features": [
                    "has_journal", "ext_attr", "resize_inode", "dir_index", "orphan_file",
                    "filetype", "extent", "64bit", "flex_bg", "metadata_csum_seed",
                    "sparse_super", "large_file", "huge_file", "dir_nlink", "extra_isize",
                    "metadata_csum"
                ],
                "state": "clean", "has_errors": false, "errors_behavior": "continue",
                "creator_os": "Linux", "reserved_gdt_blocks": 0, "default_hash": "legacy",
                "hash_seed": "00000000-0000-0000-0000-000000000000",
                "mkfs_time": 0, "last_mounted_on": "/",
                "flex_bg_size": 1, "descriptor_size": 0,
                "min_extra_isize": 0, "want_extra_isize": 0, "journal_inode": 0
            }"#,
        );
    }

    /// Every key there is, each field with a value of its own.
    #[test]
    fn every_field() {
        // autorewritten
        let disk = with_orphan_file(1_000_000, 12, 249_856)
            .sb32(0, 101)
            .sb32(8, 102)
            .sb32(12, 103)
            .sb32(16, 104)
            .sb32(20, 105)
            .sb32(28, 4) // clusters of 16 KiB
            .sb32(32, 106)
            .sb16(58, 2) // errors seen, not clean
            .sb16(60, 2)
            .sb16(62, 7)
            .sb32(72, 3)
            .sb32(92, 0x1004)
            .sb32(96, 0x20280)
            .sb32(100, 0x0240)
            .sb(136, b"/srv")
            .sb16(206, 107)
            .sb(208, &[0xaa; 16])
            .sb32(224, 8)
            .sb32(228, 0x123c5)
            .sb(236, &[0xbb; 16])
            .sb(252, &[1])
            .sb32(264, 108)
            .sb16(348, 28)
            .sb16(350, 32)
            .sb16(0x164, 109)
            .sb32(0x170, 110)
            .sb(372, &[4])
            .sb16(0x27c, 1);
        assert_eq!(
            disk.clone().probe().unwrap().version.as_deref(),
            Some("1.7")
        );
        assert_details(
            disk,
            r#"{
                "block_size": 1024, "blocks": 1000000, "size_bytes": 1024000000,
                "free_blocks": 103, "reserved_blocks": 102,
                "inodes": 101, "free_inodes": 104, "inode_size": 256,
                "inodes_per_group": 2048, "blocks_per_group": 106,
                "first_data_block": 105, "revision": 1,
                "features": [
                    "has_journal", "orphan_file", "64bit", "flex_bg", "casefold",
                    "extra_isize", "bigalloc"
                ],
                "state": "not clean", "has_errors": true, "errors_behavior": "remount-ro",
                "creator_os": "FreeBSD", "reserved_gdt_blocks": 107,
                "default_hash": "half_md4",
                "hash_seed": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
                "mkfs_time": 108, "last_mounted_on": "/srv",
                "flex_bg_size": 16, "descriptor_size": 64,
                "raid_stride": 109, "raid_stripe_width": 110,
                "cluster_size": 16384, "orphan_file_blocks": 244,
                "min_extra_isize": 28, "want_extra_isize": 32, "encoding": "utf8",
                "journal_uuid": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
                "journal_inode": 8, "journal_device": "291:197"
            }"#,
        );
    }

    #[test]
    fn fields_only_there_when_they_mean_something() {
        // autorewritten
        // Without its feature, a field isn't reported, whatever it holds.
        let plain = Disk::new(0, 0x0002, 0)
            .sb32(28, 4)
            .sb32(224, 8)
            .sb16(254, 64)
            .sb16(348, 28)
            .sb16(350, 32)
            .sb(372, &[4])
            .sb16(0x27c, 1);
        let last = |disk: Disk| disk.details().as_object().unwrap().last().unwrap().clone();
        assert_eq!(last(plain.clone()).0, "last_mounted_on");
        // These need no feature, only a value.
        for (disk, key, want) in [
            (plain.clone().sb16(0x164, 16), "raid_stride", 16.into()),
            (
                plain.clone().sb32(0x170, 32),
                "raid_stripe_width",
                32.into(),
            ),
            (
                plain.clone().sb32(228, 0x0811),
                "journal_device",
                "8:17".into(),
            ),
            (
                plain.clone().sb(208 + 15, &[1]),
                "journal_uuid",
                "00000000-0000-0000-0000-000000000001".into(),
            ),
        ] {
            assert_eq!(last(disk.clone()).0, key);
            assert_eq!(disk.get(key), want);
        }
        for (n, want) in [
            (0, "unknown"),
            (1, "utf8"),
            (2, "unknown"),
            (0x101, "unknown"),
        ] {
            let disk = Disk::new(0, 0x20000, 0).sb16(0x27c, n);
            assert_eq!(disk.get("encoding"), want.into(), "{n}");
        }
    }

    #[test]
    fn versions() {
        // autorewritten
        let kind = |compat, incompat, ro| Disk::new(compat, incompat, ro).probe().unwrap().kind;
        assert_eq!(kind(0x0004, 0x0002, 0x0001), "ext3");
        assert_eq!(kind(0, 0x0002, 0x0003), "ext2");
        // All that ext3 knows, and one more.
        assert_eq!(kind(0x0004, 0x0016, 0x0007), "ext3");
        assert_eq!(kind(0x0004, 0x0002 | 0x0040, 0), "ext4");
        assert_eq!(kind(0x0004, 0x0002, 0x0008), "ext4");
        // Each bit by itself; no compat one makes an ext4.
        for bit in (0..32).map(|n| 1u32 << n) {
            let compat = if bit == 0x0004 { "ext3" } else { "ext2" };
            let incompat = match bit {
                0x0008 => "jbd",
                0x0002 | 0x0004 | 0x0010 => "ext2",
                _ => "ext4",
            };
            let ro = if bit <= 0x0004 { "ext2" } else { "ext4" };
            assert_eq!(kind(bit, 0, 0), compat, "compat {bit:#x}");
            assert_eq!(kind(0, bit, 0), incompat, "incompat {bit:#x}");
            assert_eq!(kind(0, 0, bit), ro, "ro_compat {bit:#x}");
        }
        // An external journal is one whatever else is set.
        for disk in [Disk::new(0, 0x0008, 0), Disk::new(0x0004, 0x0048, 0x0008)] {
            let c = disk.probe().unwrap();
            assert_eq!(c.kind, "jbd");
            assert_eq!(c.usage, "other");
            assert_eq!(c.label, None);
        }
    }

    #[test]
    fn features_named_like_e2fsprogs() {
        // autorewritten
        let all = "dir_prealloc imagic_inodes has_journal ext_attr resize_inode dir_index \
            lazy_bg FEATURE_C7 snapshot_bitmap sparse_super2 fast_commit stable_inodes \
            orphan_file FEATURE_C13 FEATURE_C14 FEATURE_C15 FEATURE_C16 FEATURE_C17 \
            FEATURE_C18 FEATURE_C19 FEATURE_C20 FEATURE_C21 FEATURE_C22 FEATURE_C23 \
            FEATURE_C24 FEATURE_C25 FEATURE_C26 FEATURE_C27 FEATURE_C28 FEATURE_C29 \
            FEATURE_C30 FEATURE_C31 \
            compression filetype needs_recovery journal_dev meta_bg FEATURE_I5 extent 64bit \
            mmp flex_bg ea_inode FEATURE_I11 dirdata metadata_csum_seed large_dir \
            inline_data encrypt casefold FEATURE_I18 FEATURE_I19 FEATURE_I20 FEATURE_I21 \
            FEATURE_I22 FEATURE_I23 FEATURE_I24 FEATURE_I25 FEATURE_I26 FEATURE_I27 \
            FEATURE_I28 FEATURE_I29 FEATURE_I30 FEATURE_I31 \
            sparse_super large_file FEATURE_R2 huge_file uninit_bg dir_nlink extra_isize \
            snapshot quota bigalloc metadata_csum replica read-only project shared_blocks \
            verity orphan_present FEATURE_R17 FEATURE_R18 FEATURE_R19 FEATURE_R20 \
            FEATURE_R21 FEATURE_R22 FEATURE_R23 FEATURE_R24 FEATURE_R25 FEATURE_R26 \
            FEATURE_R27 FEATURE_R28 FEATURE_R29 FEATURE_R30 FEATURE_R31";
        let all: Vec<&str> = all.split_whitespace().collect();
        assert_eq!(feature_names(u32::MAX, u32::MAX, u32::MAX), all);
        // Each bit gives its own name and no other.
        for n in 0..32 {
            assert_eq!(feature_names(1 << n, 0, 0), [all[n]]);
            assert_eq!(feature_names(0, 1 << n, 0), [all[32 + n]]);
            assert_eq!(feature_names(0, 0, 1 << n), [all[64 + n]]);
        }
        assert!(feature_names(0, 0, 0).is_empty());
    }

    #[test]
    fn numbers_with_names() {
        // autorewritten
        let named = |at, n, key| Disk::new(0, 0, 0).sb16(at, n).get(key);
        for (n, state, errors) in [
            (0, "not clean", false),
            (1, "clean", false),
            (2, "not clean", true),
            (3, "clean", true),
            (4, "not clean", false),
        ] {
            assert_eq!(named(58, n, "state"), state.into(), "{n}");
            assert_eq!(named(58, n, "has_errors"), errors.into(), "{n}");
        }
        let errors = ["unknown", "continue", "remount-ro", "panic", "unknown"];
        for (n, want) in (0..).zip(errors) {
            assert_eq!(named(60, n, "errors_behavior"), want.into(), "{n}");
        }
        let creators = ["Linux", "Hurd", "Masix", "FreeBSD", "Lites", "unknown"];
        for (n, want) in (0..).zip(creators) {
            assert_eq!(named(72, n, "creator_os"), want.into(), "{n}");
        }
        let hashes = [
            "legacy",
            "half_md4",
            "tea",
            "legacy_unsigned",
            "half_md4_unsigned",
            "tea_unsigned",
            "siphash",
            "unknown",
        ];
        for (n, want) in (0..).zip(hashes) {
            assert_eq!(named(252, n, "default_hash"), want.into(), "{n}");
        }
    }

    #[test]
    fn revision_0() {
        let old = Disk::new(0, 0, 0).sb32(76, 0).sb16(62, 5).sb16(88, 0);
        assert_eq!(old.clone().probe().unwrap().version, None);
        // As it stands on the disk, not the 128 it means.
        assert_eq!(old.get("inode_size"), 0u32.into());
    }

    #[test]
    fn labels() {
        // autorewritten
        for (bytes, want) in [
            (b"sixteen bytes 16", Some("sixteen bytes 16")),
            (b"  a b  \0\0\0\0\0\0\0\0\0", Some("  a b")),
            (b"to the\0first nul", Some("to the")),
            (b"\xffbad utf-8\0\0\0\0\0\0", Some("\u{fffd}bad utf-8")),
            (b"                ", None),
            (b"\0after a nul....", None),
        ] {
            // Bytes after the field, so that one read too far shows.
            let label = Disk::new(0, 0, 0).sb(120, bytes);
            assert_eq!(label.probe().unwrap().label.as_deref(), want);
        }
        let mounted = |path: &[u8]| Disk::new(0, 0, 0).sb(136, path).get("last_mounted_on");
        assert_eq!(mounted(&[b'm'; 70]), "m".repeat(64).into());
        assert_eq!(mounted(b"/a \0"), "/a".into());
        // Never left out.
        assert_eq!(mounted(b"\0"), Value::Null);
    }

    #[test]
    fn sixty_four_bit_counts() {
        // autorewritten
        let counts = |incompat| {
            let d = Disk::new(0, incompat, 0)
                .sb32(8, 11)
                .sb32(12, 12)
                .sb32(336, 1)
                .sb32(340, 2)
                .sb32(344, 3)
                .details();
            ["blocks", "reserved_blocks", "free_blocks"].map(|key| d.get_u64(key).unwrap())
        };
        assert_eq!(
            counts(0x0080),
            [(1 << 32) + 16384, (2 << 32) + 11, (3 << 32) + 12]
        );
        // Without 64bit the high words are ignored.
        assert_eq!(counts(0), [16384, 11, 12]);
    }

    #[test]
    fn sizes_kept_as_powers_of_two() {
        // autorewritten
        for log in 0..=6 {
            let d = Disk::new(0, 0, 0).sb32(24, log).details();
            assert_eq!(d.get_u64("block_size"), Some(1024 << log));
            assert_eq!(d.get_u64("size_bytes"), Some(16384 * (1024 << log)));
        }
        // An absurd one is held to the last that fits.
        for (log, held) in [(0, 0), (30, 30), (31, 31), (32, 31), (255, 31)] {
            let disk = Disk::new(0, 0x0200, 0).sb(372, &[log]);
            assert_eq!(disk.get("flex_bg_size"), (1u64 << held).into(), "{log}");
        }
        for (log, held) in [(0, 0), (29, 29), (30, 30), (31, 30), (u32::MAX, 30)] {
            let disk = Disk::new(0, 0, 0x0200).sb32(28, log);
            assert_eq!(disk.get("cluster_size"), (1024u64 << held).into(), "{log}");
        }
    }

    #[test]
    fn where_mke2fs_makes_too_big_an_orphan_file() {
        // autorewritten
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
            // By the rule alone, with clusters no mke2fs makes: 32 rounds up
            // to 300, 300 stays, 301 and 390 go to 600, 512 to 513.
            (1024, 300, 131_071, false),
            (65536, 300, 1_228_800, false),
            (65536, 300, 1_232_896, true),
            (1024, 300, 400_000, true),
            (4096, 3, 2_097_152, true),
            (4096, 512, 0, false),
            (4096, 513, 0, true),
            // A damaged superblock's.
            (0, 1, 131_071, false),
            (0, 1, 131_072, true),
            (1024, 0, 1_024_000, false),
            (0, 0, u64::MAX, false),
            (u64::MAX, u64::MAX, u64::MAX, true),
        ] {
            assert_eq!(orphan_file_too_big(n, bs, ratio), big, "{bs} {ratio} {n}");
        }
    }

    /// Where `with_orphan_file` has its inode table.
    const TABLE: usize = 40 * 1024;

    /// An ext4 of BLOCKS blocks of 1024 bytes with an orphan file of SIZE
    /// bytes at inode INO, whose group's inode table is at block 40.
    fn with_orphan_file(blocks: u32, ino: u32, size: u64) -> Disk {
        // autorewritten
        let before = ino.saturating_sub(1) as usize;
        let (group, index) = (before / 2048, before % 2048);
        let inode = TABLE + 256 * index;
        let size = size.to_le_bytes();
        Disk(image(T_COMPAT, T_INCOMPAT, T_RO, "boot"))
            .sb32(4, blocks)
            .sb32(24, 0)
            .sb32(40, 2048) // inodes a group
            .sb16(254, 64)
            .sb32(0x280, ino)
            .put(2048 + 64 * group + 8, &40u32.to_le_bytes())
            .put(inode, &0x8180u16.to_le_bytes())
            .put(inode + 4, &size[..4])
            .put(inode + 108, &size[4..])
    }

    fn orphan_blocks(disk: Disk) -> Option<u64> {
        disk.details().get_u64("orphan_file_blocks")
    }

    #[test]
    fn orphan_file_size() {
        // autorewritten
        let of = |blocks, ino, size| orphan_blocks(with_orphan_file(blocks, ino, size));
        assert_eq!(of(999_424, 12, 249_856), Some(244));
        assert_eq!(of(999_424, 12, 1024), Some(1));
        // In the second group, as tune2fs may put it, and past 4 GiB.
        assert_eq!(of(999_424, 2048 + 12, 249_856), Some(244));
        assert_eq!(of(999_424, 12, 5 << 30), Some(5 << 20));
        // Whatever the file system's size: where mke2fs's own would do too,
        // and the 2 blocks that 1.47.4 makes from 2^21 blocks on.
        assert_eq!(of(65_536, 12, 32_768), Some(32));
        assert_eq!(of(525_311, 12, 131_072), Some(128));
        assert_eq!(of(525_312, 12, 131_072), Some(128));
        assert_eq!(of(2_097_152, 12, 524_288), Some(512));
        assert_eq!(of(2_097_152, 12, 2048), Some(2));
        // Nothing to go by, and no harm: no inode, an empty file, a part of a
        // block.
        assert_eq!(of(999_424, 0, 249_856), None);
        assert_eq!(of(999_424, 12, 0), None);
        assert_eq!(of(999_424, 12, 249_857), None);
    }

    #[test]
    fn orphan_file_not_found() {
        // autorewritten
        let disk = || with_orphan_file(999_424, 12, 249_856);
        for (why, disk) in [
            (
                "a directory",
                disk().put(TABLE + 256 * 11, &0x41c0u16.to_le_bytes()),
            ),
            (
                "a socket",
                disk().put(TABLE + 256 * 11, &0xc180u16.to_le_bytes()),
            ),
            ("no inode table", disk().put(2048 + 8, &[0; 4])),
            ("a table past the end", disk().put(2048 + 8, &[0xff; 4])),
            ("a table past 2^64", disk().put(2048 + 0x28, &[0xff; 4])),
            ("no inodes a group", disk().sb32(40, 0)),
            ("an inode in no group", disk().sb32(0x280, u32::MAX)),
            ("no such feature", disk().sb32(92, T_COMPAT & !0x1000)),
            ("an inode cut short", disk().cut(TABLE + 256 * 11 + 127)),
        ] {
            // The rest is reported all the same.
            let d = disk.details();
            assert_eq!(d.get("orphan_file_blocks"), None, "{why}");
            assert_eq!(d.get_u64("min_extra_isize"), Some(0), "{why}");
        }
        let whole = disk().cut(TABLE + 256 * 11 + 128);
        assert_eq!(orphan_blocks(whole), Some(244));
        // Table block 0 is none, even where a file would be found by it.
        let mut at_0 = disk().put(2048 + 8, &[0; 4]);
        at_0.0
            .copy_within(TABLE + 256 * 11..TABLE + 256 * 12, 256 * 11);
        assert_eq!(orphan_blocks(at_0.put(2048 + 64, &[0; 64])), None);
    }

    #[test]
    fn orphan_file_with_meta_bg() {
        // autorewritten
        // The first metablock group's descriptors are where the others' would
        // be, and those past it aren't looked for.  A block has 16.
        let in_group = |group: u32, first_meta_bg| {
            let disk = with_orphan_file(999_424, group * 2048 + 12, 249_856);
            assert_eq!(orphan_blocks(disk.clone()), Some(244));
            let disk = disk.sb32(96, T_INCOMPAT | 0x0010).sb32(260, first_meta_bg);
            let found = orphan_blocks(disk.clone());
            // Not looked for: only the superblock is read.
            assert_eq!(disk.reads().len(), if found.is_some() { 3 } else { 1 });
            found
        };
        assert_eq!(in_group(0, 0), Some(244));
        assert_eq!(in_group(15, 0), Some(244)); // 0 counts as 1
        assert_eq!(in_group(16, 0), None);
        assert_eq!(in_group(15, 1), Some(244));
        assert_eq!(in_group(16, 1), None);
        assert_eq!(in_group(31, 2), Some(244));
        assert_eq!(in_group(32, 2), None);
    }

    /// What is read, in order: `FileSource::read_error` tells the first that
    /// failed.
    #[test]
    fn reads() {
        // autorewritten
        const SUPERBLOCK: (u64, usize) = (1024, 1024);
        const INODE: (u64, usize) = (40 * 1024 + 256 * 11, 128);
        // In the second group, to see how far apart the descriptors are.
        let disk = || with_orphan_file(999_424, 2048 + 12, 249_856);
        assert_eq!(disk().reads(), [SUPERBLOCK, (2048 + 64, 64), INODE]);
        // The same whatever the file system's size, but not without the feature.
        for blocks in [16384, 2_097_152] {
            let disk = disk().sb32(4, blocks);
            assert_eq!(disk.reads(), [SUPERBLOCK, (2048 + 64, 64), INODE]);
        }
        let no_feature = T_COMPAT & !0x1000;
        assert_eq!(disk().sb32(92, no_feature).reads(), [SUPERBLOCK]);
        assert_eq!(disk().sb32(0x280, 0).reads(), [SUPERBLOCK]);
        assert_eq!(disk().sb32(40, 0).reads(), [SUPERBLOCK]);

        // Descriptors: 32 bytes, or with 64bit what it says from 64 up.
        let desc = |disk: Disk| disk.reads().get(1).copied();
        assert_eq!(desc(disk().sb16(254, 0)), Some((2048 + 32, 32)));
        assert_eq!(desc(disk().sb16(254, 63)), Some((2048 + 32, 32)));
        assert_eq!(desc(disk().sb16(254, 65)), Some((2048 + 65, 65)));
        assert_eq!(desc(disk().sb16(254, 1024)), Some((2048 + 1024, 1024)));
        assert_eq!(desc(disk().sb16(254, 1025)), None); // larger than a block
        let no_64bit = T_INCOMPAT & !0x0080;
        assert_eq!(desc(disk().sb32(96, no_64bit)), Some((2048 + 32, 32)));
        // They start a block after the superblock's.
        for (log, at) in [(0, 2048), (1, 2048), (2, 4096), (6, 65536)] {
            assert_eq!(desc(disk().sb32(24, log)), Some((at + 64, 64)), "{log}");
        }

        // The table's block has a high half in a descriptor of 64 bytes; at
        // the same place after one of 32 is the next group's.
        let high = |disk: Disk| disk.put(2048 + 64 + 0x28, &[1]).reads()[2];
        assert_eq!(high(disk()), ((1 << 42) + INODE.0, 128));
        let small = disk()
            .sb16(254, 32)
            .put(2048 + 32 + 8, &40u32.to_le_bytes())
            .put(2048 + 32 + 0x28, &[1]);
        assert_eq!(small.reads()[2], INODE);
        // Past 2^64 there is nothing to read.
        let past = disk().put(2048 + 64 + 0x28, &[0xff; 4]);
        assert_eq!(past.reads(), [SUPERBLOCK, (2048 + 64, 64)]);
        // A table at block 0 is only refused once the inode was read.
        let none = disk().put(2048 + 64 + 8, &[0; 4]);
        assert_eq!(none.reads()[2], (256 * 11, 128));

        // Inodes: 128 bytes apart, or from revision 1 what it says above that.
        let inode = |disk: Disk| disk.reads()[2];
        for (size, apart) in [(0, 128), (127, 128), (128, 128), (129, 129), (1024, 1024)] {
            let at = 40 * 1024 + apart * 11;
            assert_eq!(inode(disk().sb16(88, size)), (at, 128), "{size}");
        }
        assert_eq!(inode(disk().sb32(76, 0)), (40 * 1024 + 128 * 11, 128));
    }

    #[test]
    fn rejects() {
        // autorewritten
        assert!(probe(&MemSource(vec![0u8; 65536])).is_none());
        assert!(probe(&MemSource(vec![0u8; 1500])).is_none());
        let disk = || Disk::new(0, 0, 0);
        assert!(disk().cut(2048).probe().is_some());
        assert!(disk().cut(2047).probe().is_none());
        assert!(disk().sb16(56, 0xef52).probe().is_none());
        // Blocks past 64 KiB.
        for log in [7, 9, u32::MAX] {
            assert!(disk().sb32(24, log).probe().is_none(), "{log}");
        }
    }
}
