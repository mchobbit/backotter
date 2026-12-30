//! bcachefs, which NixOS can be installed on, and bcache, the block-layer
//! cache it grew out of: the superblock of either, at 4 KiB (sector 8).

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, label, le16, le32, le64, sub, u8_at, uuid};
use crate::json::Obj;

/// bcache's magic, which bcachefs's first versions kept.
const BCACHE_MAGIC: [u8; 16] = 0xc68573f6_4e1a_45ca_8265_f57f48ba6d81_u128.to_be_bytes();
/// bcachefs's own.
const BCHFS_MAGIC: [u8; 16] = 0xc68573f6_66ce_90a9_d96a_60cf803df7ef_u128.to_be_bytes();

/// The checksums: the names `bcachefs format` takes, each at the number that
/// the superblock has for it.
pub const CSUM: &[&str] = &["none", "crc32c", "crc64", "xxhash"];
/// The compressions, likewise.
pub const COMPRESSION: &[&str] = &["none", "lz4", "gzip", "zstd"];
/// The hashes for the names in directories, likewise.
pub const STR_HASH: &[&str] = &["crc32c", "crc64", "siphash"];

/// The name TABLE has for VALUE, or the number itself past its end.
fn name(table: &[&str], value: u64) -> String {
    usize::try_from(value)
        .ok()
        .and_then(|i| table.get(i))
        .map_or_else(|| value.to_string(), ToString::to_string)
}

/// The bit field of WORD from bit LO up to, not including, bit HI: the two
/// numbers that `bcachefs_format.h` gives in the field's `LE64_BITMASK`.  HI
/// must be below 64.
fn bits(word: u64, lo: u32, hi: u32) -> u64 {
    (word & !(u64::MAX << hi)) >> lo
}

/// The size in bytes of so many SECTORS.
fn in_bytes(sectors: u64) -> u64 {
    sectors.saturating_mul(512)
}

/// "1.13" from `BCH_VERSION(major, minor)`, which is major << 10 | minor.
pub fn version_name(v: u16) -> String {
    format!("{}.{}", v >> 10, v & 0x3ff)
}

/// Whether SB is bcache's superblock (`struct cache_sb_disk`, linux/bcache.h).
/// Its magic alone doesn't say so, as bcachefs's first versions kept that;
/// but bcache has at byte 8 `offset`, the sector it was written at, which is
/// 8.  In bcachefs's (`struct bch_sb`) byte 8 is in the 16-byte checksum
/// `csum`, whose upper half is 0 for crc32c and crc64; its own `offset` is at
/// byte 104.
fn is_bcache(sb: &[u8]) -> bool {
    sub(sb, 24, 16) == BCACHE_MAGIC && le64(sb, 8) == 8
}

fn is_bcachefs(sb: &[u8]) -> bool {
    let magic = sub(sb, 24, 16);
    magic == BCHFS_MAGIC || (magic == BCACHE_MAGIC && !is_bcache(sb))
}

/// bcache, the block-layer cache (not bcachefs): a backing device (the
/// data, `bcache0` on top) or a cache device (an SSD caching backing
/// devices), as blkid calls it (TYPE bcache, USAGE other).  load can't make
/// it (audit r2stacks-4): the dump warns, and load refuses the layout.
pub fn bcache(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let sb = src.read_exact_at(4096, 512)?;
    if !is_bcache(&sb) {
        return None;
    }
    let version = le64(&sb, 16);
    let role = match version {
        // BCACHE_SB_VERSION_CDEV, CDEV_WITH_UUID and CDEV_WITH_FEATURES.
        0 | 3 | 5 => "cache",
        // BCACHE_SB_VERSION_BDEV, BDEV_WITH_OFFSET and BDEV_WITH_FEATURES.
        1 | 4 | 6 => "backing",
        _ => "unknown",
    };
    let details = Obj::new()
        .set("sb_version", version)
        .set("role", role)
        .set("set_uuid", uuid(sub(&sb, 56, 16)));
    Some(Content {
        kind: "bcache".into(),
        usage: "other",
        uuid: Some(uuid(sub(&sb, 40, 16))),
        label: label(sub(&sb, 72, 32)),
        version: Some(version.to_string()),
        details,
        extra: None,
    })
}

/// bcachefs.  The offsets are those of `struct bch_sb` (`bcachefs_format.h`).
/// Most of the options that `bcachefs format` takes are bit fields
/// (`BCH_SB_...`) in its `flags`, 64-bit words from byte 144 on.
pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let sb = src.read_exact_at(4096, 512)?;
    if !is_bcachefs(&sb) {
        return None;
    }
    let flags0 = le64(&sb, 144);
    let flags1 = le64(&sb, 152);
    let details = Obj::new()
        .set("version_min", version_name(le16(&sb, 18)))
        // `uuid`, which never changes.  `user_uuid`, below, is what users see
        // and can change.
        .set("internal_uuid", uuid(sub(&sb, 40, 16)))
        .set("block_size", in_bytes(le16(&sb, 120).into()))
        .set("btree_node_size", in_bytes(bits(flags0, 12, 28)))
        .set("nr_devices", u8_at(&sb, 123))
        .set("dev_idx", u8_at(&sb, 122))
        // How much follows the superblock's fixed part, in 64-bit words.
        .set("u64s", le32(&sb, 124))
        .set("metadata_checksum", name(CSUM, bits(flags0, 40, 44)))
        .set("data_checksum", name(CSUM, bits(flags0, 44, 48)))
        .set("metadata_replicas", bits(flags0, 48, 52))
        .set("data_replicas", bits(flags0, 52, 56))
        .set("acl", bits(flags0, 56, 57) != 0)
        .set("str_hash", name(STR_HASH, bits(flags1, 0, 4)))
        // Without its level (zstd:3), which is in `flags[4]`.
        .set("compression", name(COMPRESSION, bits(flags1, 4, 8)))
        // The type of encryption, 0 for none.
        .set("encrypted", bits(flags1, 10, 14) != 0);
    Some(Content {
        kind: "bcachefs".into(),
        usage: "filesystem",
        uuid: Some(uuid(sub(&sb, 56, 16))),
        label: label(sub(&sb, 72, 32)),
        version: Some(version_name(le16(&sb, 16))),
        details,
        extra: None,
    })
}

#[cfg(test)]
pub mod sample {
    /// A 64 KiB image that is zero but for the superblock at 4 KiB, which is
    /// zero but for FIELDS: where each starts in it, and its bytes.
    fn with_superblock(fields: &[(usize, &[u8])]) -> Vec<u8> {
        let mut img = vec![0; 65536];
        let sb = &mut img[4096..4608];
        for &(at, bytes) in fields {
            sb[at..][..bytes.len()].copy_from_slice(bytes);
        }
        img
    }

    /// A bcachefs superblock (`struct bch_sb`) at 4 KiB in a 64 KiB image:
    /// version 1.13, 4 KiB blocks, 256 KiB btree nodes, crc32c, siphash, ACLs,
    /// one device, one replica.  COMPRESSION is the option's number (0
    /// none, 3 zstd).
    pub fn image(label: &str, compression: u64) -> Vec<u8> {
        // autorewritten
        let version = ((1_u16 << 10) + 13).to_le_bytes();
        let magic = b"\xc6\x85\x73\xf6\x66\xce\x90\xa9\xd9\x6a\x60\xcf\x80\x3d\xf7\xef";
        let uuid = 0x40414243_4445_4647_4849_4a4b4c4d4e4f_u128.to_be_bytes();
        let user_uuid = 0x80818283_8485_8687_8889_8a8b8c8d8e8f_u128.to_be_bytes();
        let flags0 = 1_u64 // initialized
            | (512 << 12) // btree node size, in sectors
            | (1 << 40) // metadata checksum
            | (1 << 44) // data checksum
            | (1 << 48) // metadata replicas
            | (1 << 52) // data replicas
            | (1 << 56); // ACLs
        let flags1 = 2 | (compression << 4); // 2: siphash
        with_superblock(&[
            (16, &version),
            (18, &version), // version_min
            (24, magic),
            (40, &uuid),
            (56, &user_uuid),
            (72, label.as_bytes()),
            (120, &8_u16.to_le_bytes()), // block size, in sectors
            (123, &[1]),                 // number of devices
            (144, &flags0.to_le_bytes()),
            (152, &flags1.to_le_bytes()),
        ])
    }

    /// A bcache superblock (`struct cache_sb_disk`) at 4 KiB in a 64 KiB
    /// image: VERSION 1 a backing device's, 3 a cache device's.  No
    /// checksum: the probe doesn't read it.
    pub fn bcache(version: u64) -> Vec<u8> {
        // autorewritten
        let magic = b"\xc6\x85\x73\xf6\x4e\x1a\x45\xca\x82\x65\xf5\x7f\x48\xba\x6d\x81";
        with_superblock(&[
            (8, &8_u64.to_le_bytes()), // offset: the sector it is at
            (16, &version.to_le_bytes()),
            (24, magic),
            (40, &[0xb1; 16]),           // uuid
            (56, &[0x5e; 16]),           // set_uuid
            (192, &8_u16.to_le_bytes()), // block size, in sectors
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::MemSource;
    use crate::json::Value;

    #[test]
    fn reads_a_superblock() {
        let c = probe(&MemSource(sample::image("nixroot", 3))).unwrap();
        assert_eq!(c.kind, "bcachefs");
        assert_eq!(
            c.uuid.as_deref(),
            Some("80818283-8485-8687-8889-8a8b8c8d8e8f")
        );
        assert_eq!(c.label.as_deref(), Some("nixroot"));
        assert_eq!(c.version.as_deref(), Some("1.13"));
        let d = c.details.build();
        assert_eq!(d.get("block_size").and_then(Value::as_u64), Some(4096));
        assert_eq!(
            d.get("btree_node_size").and_then(Value::as_u64),
            Some(262_144)
        );
        assert_eq!(
            d.get("data_checksum").and_then(Value::as_str),
            Some("crc32c")
        );
        assert_eq!(d.get("str_hash").and_then(Value::as_str), Some("siphash"));
        assert_eq!(d.get("compression").and_then(Value::as_str), Some("zstd"));
        assert_eq!(d.get("acl").and_then(Value::as_bool), Some(true));
        assert!(
            probe(&MemSource(sample::image("", 0)))
                .unwrap()
                .label
                .is_none()
        );
        assert!(probe(&MemSource(vec![0u8; 65536])).is_none());
    }

    /// r2stacks-4: a bcache superblock is bcache's, not bcachefs's; a
    /// bcachefs with bcache's magic (its first versions), whose byte 8 is
    /// in its checksum, is still bcachefs.
    #[test]
    fn bcache_is_not_bcachefs() {
        for (version, role) in [(1, "backing"), (3, "cache"), (4, "backing"), (5, "cache")] {
            let img = sample::bcache(version);
            assert!(probe(&MemSource(img.clone())).is_none(), "{version}");
            let c = bcache(&MemSource(img)).unwrap();
            assert_eq!((c.kind.as_str(), c.usage), ("bcache", "other"));
            assert_eq!(
                c.uuid.as_deref(),
                Some("b1b1b1b1-b1b1-b1b1-b1b1-b1b1b1b1b1b1")
            );
            let d = c.details.build();
            assert_eq!(d.get("role").and_then(Value::as_str), Some(role));
            assert_eq!(
                d.get("set_uuid").and_then(Value::as_str),
                Some("5e5e5e5e-5e5e-5e5e-5e5e-5e5e5e5e5e5e")
            );
        }
        // Real bcachefs: never bcache.
        assert!(bcache(&MemSource(sample::image("nixroot", 0))).is_none());
        // bcachefs under BCACHE_MAGIC (a crc32c checksum: byte 8 is 0).
        let mut old = sample::image("old", 0);
        old[4096 + 24..4096 + 40].copy_from_slice(&BCACHE_MAGIC);
        assert!(bcache(&MemSource(old.clone())).is_none());
        assert_eq!(probe(&MemSource(old)).unwrap().kind, "bcachefs");
        // bcache's magic with another offset isn't bcache.
        let mut odd = sample::bcache(1);
        odd[4096 + 8..4096 + 16].copy_from_slice(&16u64.to_le_bytes());
        assert!(bcache(&MemSource(odd)).is_none());
        assert!(bcache(&MemSource(vec![0u8; 65536])).is_none());
    }
}
