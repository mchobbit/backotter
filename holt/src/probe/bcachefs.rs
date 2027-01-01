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
    use super::{COMPRESSION, CSUM, STR_HASH, bcache, probe, sample, version_name};
    use crate::bytes::{ByteSource, MemSource};
    use crate::json::Value;
    use std::cell::RefCell;

    /// The superblock's place in an image.
    const SB: usize = 4096;
    /// Where the superblock's two words of bit fields are in it.
    const FLAGS: [usize; 2] = [144, 152];
    const BCACHE_MAGIC: &[u8; 16] =
        b"\xc6\x85\x73\xf6\x4e\x1a\x45\xca\x82\x65\xf5\x7f\x48\xba\x6d\x81";

    /// IMG with BYTES at AT in its superblock.
    fn with(mut img: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
        img[SB..][at..][..bytes.len()].copy_from_slice(bytes);
        img
    }

    /// An image whose superblock is ROWS, 16 bytes each and written as `od`
    /// shows them, each at its offset in it; the rest is zero.
    fn dumped(rows: &[(usize, u128)]) -> Vec<u8> {
        rows.iter().fold(vec![0; 65536], |img, &(at, row)| {
            with(img, at, &row.to_be_bytes())
        })
    }

    /// All that `probe` says of IMG as bcachefs, and `bcache` nothing.
    fn bcachefs_json(img: Vec<u8>) -> Value {
        let src = MemSource(img);
        assert!(bcache(&src).is_none());
        let found = probe(&src).unwrap();
        assert!(found.extra.is_none());
        found.to_json()
    }

    /// All that `bcache` says of IMG as bcache, and `probe` nothing.
    fn bcache_json(img: Vec<u8>) -> Value {
        let src = MemSource(img);
        assert!(probe(&src).is_none());
        let found = bcache(&src).unwrap();
        assert!(found.extra.is_none());
        found.to_json()
    }

    /// The bcachefs sample with FLAGS as its two words of bit fields.
    fn flagged(flags: [u64; 2]) -> Value {
        let img = with(sample::image("", 0), FLAGS[0], &flags[0].to_le_bytes());
        bcachefs_json(with(img, FLAGS[1], &flags[1].to_le_bytes()))
    }

    #[test]
    fn reads_the_sample() {
        // autorewritten
        assert_eq!(
            bcachefs_json(sample::image("nixroot", 3)).compact(),
            concat!(
                r#"{"type":"bcachefs","usage":"filesystem","#,
                r#""uuid":"80818283-8485-8687-8889-8a8b8c8d8e8f","#,
                r#""label":"nixroot","version":"1.13","version_min":"1.13","#,
                r#""internal_uuid":"40414243-4445-4647-4849-4a4b4c4d4e4f","#,
                r#""block_size":4096,"btree_node_size":262144,"#,
                r#""nr_devices":1,"dev_idx":0,"u64s":0,"#,
                r#""metadata_checksum":"crc32c","data_checksum":"crc32c","#,
                r#""metadata_replicas":1,"data_replicas":1,"acl":true,"#,
                r#""str_hash":"siphash","compression":"zstd","encrypted":false}"#
            )
        );
    }

    /// One that bcachefs-tools 1.40.2 formatted: metadata checksum xxhash,
    /// data's crc64, names hashed with crc64, compression zstd:3.  What follows
    /// these rows, which `probe` doesn't read, is left out.
    #[test]
    fn reads_a_real_bcachefs() {
        // autorewritten
        let img = dumped(&[
            (16, 0x2804_2804_0000_0000_c685_73f6_66ce_90a9),
            (32, 0xd96a_60cf_803d_f7ef_babb_b00b_f94b_4629),
            (48, 0xa421_fb0e_7e08_ace4_0bfa_4616_dc26_4327),
            (64, 0xba54_19a8_5021_89ec_0000_0000_0000_0000),
            (96, 0x0000_0000_0000_0000_0800_0000_0000_0000),
            (112, 0x0000_0000_0000_0000_0100_0001_4200_0000),
            (128, 0xedd8_9a21_7cf3_f518_0000_0000_0100_0000),
            (144, 0x0001_0880_0023_1181_3140_1201_0000_0000),
            (160, 0x0000_0000_0000_0000_0000_0000_fa00_0000),
            (176, 0x6400_0000_0100_0003_0000_1e00_0000_2804),
        ]);
        assert_eq!(
            bcachefs_json(img).compact(),
            concat!(
                r#"{"type":"bcachefs","usage":"filesystem","#,
                r#""uuid":"0bfa4616-dc26-4327-ba54-19a8502189ec","#,
                r#""label":null,"version":"1.40","version_min":"1.40","#,
                r#""internal_uuid":"babbb00b-f94b-4629-a421-fb0e7e08ace4","#,
                r#""block_size":512,"btree_node_size":65536,"#,
                r#""nr_devices":1,"dev_idx":0,"u64s":66,"#,
                r#""metadata_checksum":"xxhash","data_checksum":"crc64","#,
                r#""metadata_replicas":1,"data_replicas":1,"acl":true,"#,
                r#""str_hash":"crc64","compression":"zstd","encrypted":false}"#
            )
        );
    }

    /// Two that make-bcache formatted: a cache device, and a backing device
    /// with its data further in (`--data-offset`).
    #[test]
    fn reads_a_real_bcache() {
        // autorewritten
        let cache = dumped(&[
            (0, 0x71b3_b1ee_4b87_5d90_0800_0000_0000_0000),
            (16, 0x0000_0000_0000_0000_c685_73f6_4e1a_45ca),
            (32, 0x8265_f57f_48ba_6d81_0eba_030f_e4ec_45e8),
            (48, 0x8cc6_ca66_113f_808f_2d59_8b0c_0e22_4483),
            (64, 0x86c1_fb96_5b96_3909_0000_0000_0000_0000),
            (176, 0x0000_0000_0000_0000_8000_0000_0000_0000),
            (192, 0x0800_0004_0100_0000_0000_0000_0100_0000),
        ]);
        assert_eq!(
            bcache_json(cache).compact(),
            concat!(
                r#"{"type":"bcache","usage":"other","#,
                r#""uuid":"0eba030f-e4ec-45e8-8cc6-ca66113f808f","#,
                r#""label":null,"version":"0","sb_version":0,"role":"cache","#,
                r#""set_uuid":"2d598b0c-0e22-4483-86c1-fb965b963909"}"#
            )
        );
        let backing = dumped(&[
            (0, 0x7ab5_9ee2_d7cb_f601_0800_0000_0000_0000),
            (16, 0x0400_0000_0000_0000_c685_73f6_4e1a_45ca),
            (32, 0x8265_f57f_48ba_6d81_9286_f38e_6315_47f1),
            (48, 0x8893_de1a_5039_14e2_41c4_0b7e_572c_4ca7),
            (64, 0x9535_a121_21c1_7efa_0000_0000_0000_0000),
            (176, 0x0000_0000_0000_0000_0004_0000_0000_0000),
            (192, 0x0800_0004_0000_0000_0000_0000_0000_0000),
        ]);
        assert_eq!(
            bcache_json(backing).compact(),
            concat!(
                r#"{"type":"bcache","usage":"other","#,
                r#""uuid":"9286f38e-6315-47f1-8893-de1a503914e2","#,
                r#""label":null,"version":"4","sb_version":4,"role":"backing","#,
                r#""set_uuid":"41c40b7e-572c-4ca7-9535-a12121c17efa"}"#
            )
        );
    }

    /// Whole fields that the samples leave 0 or give the same value as another.
    #[test]
    fn each_plain_field_is_read_whole_from_its_place() {
        // autorewritten
        let fields: [(usize, &[u8], &str, Value); 6] = [
            (16, &[0x02, 0x81], "version", "32.258".into()),
            (18, &[0x02, 0x81], "version_min", "32.258".into()),
            (120, &[0x02, 0x81], "block_size", (0x8102_u64 * 512).into()),
            (122, &[0x82], "dev_idx", 0x82_u64.into()),
            (123, &[0x83], "nr_devices", 0x83_u64.into()),
            (124, &[1, 2, 3, 0x84], "u64s", 0x8403_0201_u64.into()),
        ];
        let plain = bcachefs_json(sample::image("", 0));
        for (at, bytes, key, value) in fields {
            let mut want = plain.clone();
            want.put(key, value);
            let got = bcachefs_json(with(sample::image("", 0), at, bytes));
            assert_eq!(got, want, "{key}");
        }
    }

    /// Each field of the flags has the value given here when all bits are set,
    /// and each of its own bits alone changes it, and nothing else.
    #[test]
    fn each_bit_field_has_its_own_bits() {
        // autorewritten
        let fields: [(usize, std::ops::Range<u32>, &str, Value); 9] = [
            (0, 12..28, "btree_node_size", (0xffff * 512).into()),
            (0, 40..44, "metadata_checksum", "15".into()),
            (0, 44..48, "data_checksum", "15".into()),
            (0, 48..52, "metadata_replicas", 15.into()),
            (0, 52..56, "data_replicas", 15.into()),
            (0, 56..57, "acl", true.into()),
            (1, 0..4, "str_hash", "15".into()),
            (1, 4..8, "compression", "15".into()),
            (1, 10..14, "encrypted", true.into()),
        ];
        let none = flagged([0, 0]);
        let mut all = none.clone();
        for (_, _, key, full) in &fields {
            all.put(key, full.clone());
        }
        assert_eq!(flagged([u64::MAX; 2]), all);
        for word in 0..2 {
            for bit in 0..64 {
                let mut flags = [0, 0];
                flags[word] = 1 << bit;
                let mut got = flagged(flags);
                if let Some((_, _, key, _)) =
                    fields.iter().find(|f| f.0 == word && f.1.contains(&bit))
                {
                    let unset = none.get(key).unwrap();
                    assert_ne!(got.get(key), Some(unset), "{key}, bit {bit}");
                    got.put(key, unset.clone());
                }
                assert_eq!(got, none, "flags[{word}], bit {bit}");
            }
        }
    }

    /// The options' names by their numbers, and past a table's end the number.
    #[test]
    fn names_the_options() {
        // autorewritten
        assert_eq!(CSUM, ["none", "crc32c", "crc64", "xxhash"]);
        assert_eq!(COMPRESSION, ["none", "lz4", "gzip", "zstd"]);
        assert_eq!(STR_HASH, ["crc32c", "crc64", "siphash"]);
        for (key, word, shift, table) in [
            ("metadata_checksum", 0, 40, CSUM),
            ("data_checksum", 0, 44, CSUM),
            ("str_hash", 1, 0, STR_HASH),
            ("compression", 1, 4, COMPRESSION),
        ] {
            for n in 0..16_u8 {
                let mut flags = [0, 0];
                flags[word] = u64::from(n) << shift;
                let number = n.to_string();
                let want = table.get(usize::from(n)).copied().unwrap_or(&number);
                assert_eq!(flagged(flags).get_str(key), Some(want), "{key} {n}");
            }
        }
    }

    #[test]
    fn names_versions() {
        // autorewritten
        for (v, name) in [
            (0, "0.0"),
            (0x03ff, "0.1023"),
            (0x0400, "1.0"),
            (0x040d, "1.13"),
            (0xffff, "63.1023"),
        ] {
            assert_eq!(version_name(v), name);
        }
    }

    /// The label is 32 bytes, all of which it may fill, or None.
    #[test]
    fn reads_the_label() {
        // autorewritten
        let around = [b'x'; 34]; // from the byte before the label to the one after
        for (label, want) in [
            (&b"\0"[..], None),
            (b"data\0junk", Some("data")),
            (&[b'l'; 32], Some("llllllllllllllllllllllllllllllll")),
        ] {
            let labelled = |img| with(with(img, 71, &around), 72, label);
            let fs = bcachefs_json(labelled(sample::image("", 0)));
            assert_eq!(fs.get_str("label"), want);
            let cache = bcache_json(labelled(sample::bcache(1)));
            assert_eq!(cache.get_str("label"), want);
        }
    }

    #[test]
    fn each_bcache_version_has_its_role() {
        // autorewritten
        for (version, role) in [
            (0, "cache"),
            (1, "backing"),
            (2, "unknown"),
            (3, "cache"),
            (4, "backing"),
            (5, "cache"),
            (6, "backing"),
            (7, "unknown"),
            (1 << 32 | 1, "unknown"),
            (u64::MAX, "unknown"),
        ] {
            assert_eq!(
                bcache_json(sample::bcache(version)).compact(),
                format!(
                    concat!(
                        r#"{{"type":"bcache","usage":"other","#,
                        r#""uuid":"b1b1b1b1-b1b1-b1b1-b1b1-b1b1b1b1b1b1","#,
                        r#""label":null,"version":"{0}","sb_version":{0},"role":"{1}","#,
                        r#""set_uuid":"5e5e5e5e-5e5e-5e5e-5e5e-5e5e5e5e5e5e"}}"#
                    ),
                    version, role
                )
            );
        }
    }

    /// r2stacks-4: a superblock with bcache's magic is bcache's only if it
    /// was written at sector 8.  Else it is one of bcachefs's first versions,
    /// whose byte 8 is in its checksum.
    #[test]
    fn tells_an_early_bcachefs_from_bcache() {
        // autorewritten
        let early = with(sample::image("old", 0), 24, BCACHE_MAGIC);
        assert_eq!(
            bcachefs_json(early.clone()),
            bcachefs_json(sample::image("old", 0))
        );
        for not_8 in [0, 9, 16, 8 << 8, 1 << 63 | 8] {
            let at = u64::to_le_bytes(not_8);
            bcachefs_json(with(early.clone(), 8, &at));
            bcachefs_json(with(sample::bcache(1), 8, &at));
        }
        bcache_json(with(early, 8, &8_u64.to_le_bytes()));
        // bcachefs's own magic is always bcachefs's.
        bcachefs_json(with(sample::image("", 0), 8, &8_u64.to_le_bytes()));
    }

    #[test]
    fn wants_the_whole_magic() {
        // autorewritten
        let images = [
            sample::image("", 0),
            with(sample::image("", 0), 24, BCACHE_MAGIC),
            sample::bcache(1),
        ];
        for img in images {
            for at in SB + 24..SB + 40 {
                let mut other = img.clone();
                other[at] ^= 1;
                let src = MemSource(other);
                assert!(probe(&src).is_none() && bcache(&src).is_none(), "{at}");
            }
        }
        let zeros = MemSource(vec![0; 65536]);
        assert!(probe(&zeros).is_none() && bcache(&zeros).is_none());
    }

    /// A source that notes what is read of it.
    struct Noted(MemSource, RefCell<Vec<(u64, usize)>>);

    impl ByteSource for Noted {
        fn size(&self) -> u64 {
            self.0.size()
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.1.borrow_mut().push((offset, len));
            self.0.read_at(offset, len)
        }
    }

    /// Each prober reads the superblock's 512 bytes, once, and has nothing to
    /// say of a device that ends before their end.
    #[test]
    fn reads_512_bytes_or_nothing() {
        // autorewritten
        for (size, whole) in [(0, false), (SB, false), (SB + 511, false), (SB + 512, true)] {
            let start = |img: Vec<u8>| Noted(MemSource(img[..size].to_vec()), RefCell::default());
            let fs = start(sample::image("", 0));
            assert_eq!(probe(&fs).is_some(), whole, "{size}");
            assert_eq!(fs.1.into_inner(), [(4096, 512)]);
            let cache = start(sample::bcache(1));
            assert_eq!(bcache(&cache).is_some(), whole, "{size}");
            assert_eq!(cache.1.into_inner(), [(4096, 512)]);
        }
    }
}
