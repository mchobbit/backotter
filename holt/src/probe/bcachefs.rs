//! bcachefs: its superblock, at 4 KiB (sector 8).  NixOS can be installed on
//! it.  The options that `bcachefs format` takes are bit fields in the
//! superblock's flags words (`bcachefs_format.h`'s `LE64_BITMASKs`).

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

/// `BCACHE_MAGIC` (bcache's, which bcachefs's first versions kept) and
/// `BCHFS_MAGIC`.
const MAGICS: [[u8; 16]; 2] = [
    [
        0xc6, 0x85, 0x73, 0xf6, 0x4e, 0x1a, 0x45, 0xca, 0x82, 0x65, 0xf5, 0x7f, 0x48, 0xba, 0x6d,
        0x81,
    ],
    [
        0xc6, 0x85, 0x73, 0xf6, 0x66, 0xce, 0x90, 0xa9, 0xd9, 0x6a, 0x60, 0xcf, 0x80, 0x3d, 0xf7,
        0xef,
    ],
];

pub const CSUM: &[&str] = &["none", "crc32c", "crc64", "xxhash"];
pub const COMPRESSION: &[&str] = &["none", "lz4", "gzip", "zstd"];
pub const STR_HASH: &[&str] = &["crc32c", "crc64", "siphash"];

fn bits(w: u64, lo: u32, hi: u32) -> u64 {
    (w >> lo) & ((1u64 << (hi - lo)) - 1)
}

fn name(table: &[&str], v: u64) -> String {
    table
        .get(v as usize)
        .map_or_else(|| v.to_string(), ToString::to_string)
}

/// "1.13" from `BCH_VERSION(major`, minor) = major << 10 | minor.
pub fn version_name(v: u16) -> String {
    format!("{}.{}", v >> 10, v & 0x3ff)
}

/// bcache's superblock (`struct cache_sb_disk`, linux/bcache.h, at sector
/// 8): `BCACHE_MAGIC` at byte 24, and at byte 8 `offset`, the sector it was
/// written at, which is 8.  bcachefs's first versions kept that magic, but
/// their byte 8 is in the 16-byte checksum (`struct bch_sb`'s `csum`), whose
/// upper half is 0 for crc32c and crc64; bcachefs keeps its own `offset` at
/// byte 104.
fn is_bcache(b: &[u8]) -> bool {
    sub(b, 24, 16) == MAGICS[0] && le64(b, 8) == 8
}

/// bcache, the block-layer cache (not bcachefs): a backing device (the
/// data, `bcache0` on top) or a cache device (an SSD caching backing
/// devices), as blkid calls it (TYPE bcache, USAGE other).  load can't make
/// it (audit r2stacks-4): the dump warns, and load refuses the layout.
pub fn bcache(src: &dyn ByteSource) -> Option<Content> {
    let b = src.read_exact_at(4096, 512)?;
    if !is_bcache(&b) {
        return None;
    }
    // BCACHE_SB_VERSION_*: CDEV 0, BDEV 1, CDEV_WITH_UUID 3,
    // BDEV_WITH_OFFSET 4, CDEV_WITH_FEATURES 5, BDEV_WITH_FEATURES 6.
    let version = le64(&b, 16);
    let role = match version {
        1 | 4 | 6 => "backing",
        0 | 3 | 5 => "cache",
        _ => "unknown",
    };
    let d = Obj::new()
        .set("sb_version", version)
        .set("role", role)
        .set("set_uuid", uuid(sub(&b, 56, 16)));
    Some(Content {
        kind: "bcache".into(),
        usage: "other",
        uuid: Some(uuid(sub(&b, 40, 16))),
        label: label(sub(&b, 72, 32)),
        version: Some(version.to_string()),
        details: d,
        extra: None,
    })
}

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    let b = src.read_exact_at(4096, 512)?;
    if !MAGICS.iter().any(|m| sub(&b, 24, 16) == m) || is_bcache(&b) {
        return None;
    }
    let f0 = le64(&b, 144);
    let f1 = le64(&b, 152);
    let block = u64::from(le16(&b, 120)) * 512;
    let d = Obj::new()
        .set("version_min", version_name(le16(&b, 18)))
        .set("internal_uuid", uuid(sub(&b, 40, 16)))
        .set("block_size", block)
        .set("btree_node_size", bits(f0, 12, 28) * 512)
        .set("nr_devices", u64::from(u8_at(&b, 123)))
        .set("dev_idx", u64::from(u8_at(&b, 122)))
        .set("u64s", le32(&b, 124))
        .set("metadata_checksum", name(CSUM, bits(f0, 40, 44)))
        .set("data_checksum", name(CSUM, bits(f0, 44, 48)))
        .set("metadata_replicas", bits(f0, 48, 52))
        .set("data_replicas", bits(f0, 52, 56))
        .set("acl", bits(f0, 56, 57) == 1)
        .set("str_hash", name(STR_HASH, bits(f1, 0, 4)))
        .set("compression", name(COMPRESSION, bits(f1, 4, 8)))
        .set("encrypted", bits(f1, 10, 14) != 0);
    Some(Content {
        kind: "bcachefs".into(),
        usage: "filesystem",
        uuid: Some(uuid(sub(&b, 56, 16))),
        label: label(sub(&b, 72, 32)),
        version: Some(version_name(le16(&b, 16))),
        details: d,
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
        old[4096 + 24..4096 + 40].copy_from_slice(&MAGICS[0]);
        assert!(bcache(&MemSource(old.clone())).is_none());
        assert_eq!(probe(&MemSource(old)).unwrap().kind, "bcachefs");
        // bcache's magic with another offset isn't bcache.
        let mut odd = sample::bcache(1);
        odd[4096 + 8..4096 + 16].copy_from_slice(&16u64.to_le_bytes());
        assert!(bcache(&MemSource(odd)).is_none());
        assert!(bcache(&MemSource(vec![0u8; 65536])).is_none());
    }
}
