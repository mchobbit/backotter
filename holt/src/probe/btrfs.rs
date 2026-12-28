//! btrfs superblocks (the primary copy at 64 KiB).

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::boot::parse_grubenv;
use crate::bytes::{ByteSource, label, le16, le32, le64, sub, uuid};
use crate::json::Obj;

const SB: u64 = 0x10000;

/// The superblock flag of a seed (`btrfstune -S 1`): read-only, for another
/// btrfs to be built on.
pub(crate) const SEEDING: u64 = 1 << 32;

/// GRUB's environment block in btrfs's reserved first MiB: 1 sector at
/// sector 512 (256 KiB), where GRUB can write (it can't write a file on
/// btrfs).  openSUSE's GRUB and Ubuntu's keep it there, and the grubenv
/// file says so (`env_block=512+1`); mkfs.btrfs zeroes it.
pub const GRUB_ENV_BLOCK: u64 = 0x40000;
pub const GRUB_ENV_SIZE: usize = 512;
pub const GRUB_ENV_SIGNATURE: &[u8] = b"# GRUB Environment Block\n";

const INCOMPAT: &[(u64, &str)] = &[
    (0x1, "mixed_backref"),
    (0x2, "default_subvol"),
    (0x4, "mixed_groups"),
    (0x8, "compress_lzo"),
    (0x10, "compress_zstd"),
    (0x20, "big_metadata"),
    (0x40, "extended_iref"),
    (0x80, "raid56"),
    (0x100, "skinny_metadata"),
    (0x200, "no_holes"),
    (0x400, "metadata_uuid"),
    (0x800, "raid1c34"),
    (0x1000, "zoned"),
    (0x2000, "extent_tree_v2"),
    (0x4000, "raid_stripe_tree"),
    (0x10000, "simple_quota"),
];
const COMPAT_RO: &[(u64, &str)] = &[
    (0x1, "free_space_tree"),
    (0x2, "free_space_tree_valid"),
    (0x4, "verity"),
    (0x8, "block_group_tree"),
];

/// The names of the bits set in MASK, lowest bit first.  One that TABLE
/// lacks goes by its number: `incompat_bit40`.
fn names(mask: u64, table: &[(u64, &str)], prefix: &str) -> Vec<String> {
    (0..u64::BITS)
        .map(|n| (n, 1 << n))
        .filter(|(_, bit)| mask & bit != 0)
        .map(|(n, bit)| match table.iter().find(|(b, _)| *b == bit) {
            Some((_, name)) => (*name).to_string(),
            None => format!("{prefix}_bit{n}"),
        })
        .collect()
}

/// The incompat bit of a btrfs whose UUID was changed without rewriting its
/// metadata (`btrfstune -m`): that still bears the UUID in `metadata_uuid`.
const METADATA_UUID: u64 = 0x400;

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let sb = src.read_exact_at(SB, 4096)?;
    if sub(&sb, 0x40, 8) != b"_BHRfS_M" {
        return None;
    }
    let sector_size = le32(&sb, 0x90);
    let node_size = le32(&sb, 0x94);
    if sector_size < 512 || !sector_size.is_power_of_two() || !node_size.is_power_of_two() {
        return None;
    }
    let flags = le64(&sb, 0x38);
    let compat_ro = le64(&sb, 0xb4);
    let incompat = le64(&sb, 0xbc);
    // The device these bytes are on; a btrfs can have several.
    let device = Obj::new()
        .set("devid", le64(&sb, 0xc9))
        .set("uuid", uuid(sub(&sb, 0x10b, 16)))
        .set("total_bytes", le64(&sb, 0xd1))
        .set("bytes_used", le64(&sb, 0xd9));
    let mut details = Obj::new()
        .set("total_bytes", le64(&sb, 0x70))
        .set("bytes_used", le64(&sb, 0x78))
        .set("num_devices", le64(&sb, 0x88))
        .set("sector_size", sector_size)
        .set("node_size", node_size)
        .set("stripe_size", le32(&sb, 0x9c))
        .set("checksum", checksum_name(le16(&sb, 0xc4)))
        .set("generation", le64(&sb, 0x48))
        .set("features", names(incompat, INCOMPAT, "incompat"))
        .set(
            "compat_ro_features",
            names(compat_ro, COMPAT_RO, "compat_ro"),
        )
        .set("device", device);
    if incompat & METADATA_UUID != 0 {
        details.put("metadata_uuid", uuid(sub(&sb, 0x23b, 16)));
    }
    // Only ever true: the report asks whether the key is there.
    if flags & SEEDING != 0 {
        details.put("seeding", true);
    }
    details.put_some("grub_env_block", grub_env(src));
    Some(Content {
        kind: "btrfs".into(),
        usage: "filesystem",
        uuid: Some(uuid(sub(&sb, 0x20, 16))),
        label: label(sub(&sb, 0x12b, 256)),
        version: None,
        details,
        extra: None,
    })
}

fn checksum_name(csum_type: u16) -> &'static str {
    match csum_type {
        0 => "crc32c",
        1 => "xxhash64",
        2 => "sha256",
        3 => "blake2b",
        _ => "unknown",
    }
}

/// The variables in GRUB's environment block, if there is one (none, often:
/// GRUB writes `next_entry` there and clears it).
fn grub_env(src: &dyn ByteSource) -> Option<Obj> {
    let block = src
        .read_exact_at(GRUB_ENV_BLOCK, GRUB_ENV_SIZE)
        .filter(|b| b.starts_with(GRUB_ENV_SIGNATURE))?;
    let mut vars = Obj::new();
    for (name, value) in parse_grubenv(&String::from_utf8_lossy(&block)) {
        vars.put(&name, value);
    }
    Some(vars)
}

#[cfg(test)]
pub mod sample {
    /// The first 128 KiB of a 1 GiB btrfs on one device, its superblock all
    /// that is there (GRUB's block would come after the end).
    pub fn image(label: &str, incompat: u64) -> Vec<u8> {
        // autorewritten
        let mut img = vec![0u8; 0x20000];
        let sb = &mut img[0x10000..0x11000];
        let mut put = |at: usize, field: &[u8]| sb[at..at + field.len()].copy_from_slice(field);
        let fsid = 0xb0b1_b2b3_b4b5_b6b7_b8b9_babb_bcbd_bebf_u128;
        put(0x20, &fsid.to_be_bytes());
        put(0x40, b"_BHRfS_M");
        put(0x48, &9u64.to_le_bytes()); // generation
        put(0x70, &(1u64 << 30).to_le_bytes()); // total_bytes
        put(0x78, &(5u64 << 20).to_le_bytes()); // bytes_used
        put(0x88, &1u64.to_le_bytes()); // num_devices
        put(0x90, &4096u32.to_le_bytes()); // sector size
        put(0x94, &16384u32.to_le_bytes()); // node size
        put(0x9c, &4096u32.to_le_bytes()); // stripe size
        put(0xb4, &3u64.to_le_bytes()); // compat_ro: the free space tree's two bits
        put(0xbc, &incompat.to_le_bytes());
        put(0xc9, &1u64.to_le_bytes()); // the device's devid
        put(0x10b, &[0xdd]); // its UUID, the other bytes zero
        put(0x12b, label.as_bytes());
        img
    }
}

#[cfg(test)]
mod tests {
    use super::sample::image;
    use super::*;
    use crate::bytes::MemSource;
    use crate::json::Value;
    use std::cell::RefCell;
    use std::ops::Range;

    /// IMG with each of FIELDS written at its offset in the superblock.
    fn with(mut img: Vec<u8>, fields: &[(usize, &[u8])]) -> Vec<u8> {
        for (at, field) in fields {
            img[0x10000..][*at..][..field.len()].copy_from_slice(field);
        }
        img
    }

    /// A btrfs with TEXT, padded with '#', where GRUB's block goes.
    fn with_grub_block(text: &[u8]) -> Vec<u8> {
        let mut img = image("", 0);
        img.resize(0x40000, 0);
        img.extend(text);
        img.resize(0x40200, b'#');
        img
    }

    fn is_btrfs(img: Vec<u8>) -> bool {
        probe(&MemSource(img)).is_some()
    }

    /// What the dump says of IMG, a btrfs.
    fn dumped(img: Vec<u8>) -> Value {
        probe(&MemSource(img)).unwrap().to_json()
    }

    /// The array KEY of V, its strings joined by spaces.
    fn words(v: &Value, key: &str) -> String {
        let all = v.get_arr(key).unwrap().iter();
        let all: Vec<_> = all.map(|w| w.as_str().unwrap()).collect();
        all.join(" ")
    }

    #[test]
    fn trixie_defaults() {
        // autorewritten
        // mkfs.btrfs 6.14 defaults: mixed_backref, big_metadata,
        // extended_iref, skinny_metadata, no_holes; free-space-tree.
        let img = image("debian", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
        assert_eq!(
            dumped(img).compact(),
            concat!(
                r#"{"type":"btrfs","usage":"filesystem","#,
                r#""uuid":"b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf","label":"debian","version":null,"#,
                r#""total_bytes":1073741824,"bytes_used":5242880,"num_devices":1,"#,
                r#""sector_size":4096,"node_size":16384,"stripe_size":4096,"#,
                r#""checksum":"crc32c","generation":9,"#,
                r#""features":["mixed_backref","big_metadata","extended_iref","skinny_metadata","no_holes"],"#,
                r#""compat_ro_features":["free_space_tree","free_space_tree_valid"],"#,
                r#""device":{"devid":1,"uuid":"dd000000-0000-0000-0000-000000000000","#,
                r#""total_bytes":0,"bytes_used":0}}"#,
            )
        );
    }

    /// No two fields alike, and each number too big for a narrower type: one
    /// read from the wrong place, or too short, shows.
    #[test]
    fn every_field_from_its_own_place() {
        // autorewritten
        let img = with(
            with_grub_block(b"# GRUB Environment Block\nnext_entry=1\n"),
            &[
                (0x20, &[0x20; 16]),
                (0x38, &u64::MAX.to_le_bytes()),
                (0x48, &(u64::MAX - 1).to_le_bytes()),
                (0x70, &(u64::MAX - 2).to_le_bytes()),
                (0x78, &(u64::MAX - 3).to_le_bytes()),
                (0x88, &(u64::MAX - 4).to_le_bytes()),
                (0x90, &(1u32 << 31).to_le_bytes()),
                (0x94, &(1u32 << 30).to_le_bytes()),
                (0x9c, &(u32::MAX - 5).to_le_bytes()),
                (0xb4, &0x4u64.to_le_bytes()),
                (0xbc, &0x400u64.to_le_bytes()),
                (0xc4, &2u16.to_le_bytes()),
                (0xc9, &(u64::MAX - 6).to_le_bytes()),
                (0xd1, &(u64::MAX - 7).to_le_bytes()),
                (0xd9, &(u64::MAX - 8).to_le_bytes()),
                (0x10b, &[0x10; 16]),
                (0x12b, b"a label"),
                (0x23b, &[0x23; 16]),
            ],
        );
        assert_eq!(
            dumped(img).compact(),
            concat!(
                r#"{"type":"btrfs","usage":"filesystem","#,
                r#""uuid":"20202020-2020-2020-2020-202020202020","label":"a label","version":null,"#,
                r#""total_bytes":18446744073709551613,"bytes_used":18446744073709551612,"#,
                r#""num_devices":18446744073709551611,"#,
                r#""sector_size":2147483648,"node_size":1073741824,"stripe_size":4294967290,"#,
                r#""checksum":"sha256","generation":18446744073709551614,"#,
                r#""features":["metadata_uuid"],"compat_ro_features":["verity"],"#,
                r#""device":{"devid":18446744073709551609,"#,
                r#""uuid":"10101010-1010-1010-1010-101010101010","#,
                r#""total_bytes":18446744073709551608,"bytes_used":18446744073709551607},"#,
                r#""metadata_uuid":"23232323-2323-2323-2323-232323232323","#,
                r#""seeding":true,"grub_env_block":{"next_entry":"1"}}"#,
            )
        );
    }

    /// All 64 bits of both words, in their order: a name where there is one,
    /// else the bit's number.
    #[test]
    fn feature_names() {
        // autorewritten
        let img = with(image("", u64::MAX), &[(0xb4, &u64::MAX.to_le_bytes())]);
        let d = dumped(img);
        let unnamed = |word: &str, bits: Range<u32>| {
            let all: Vec<_> = bits.map(|n| format!("{word}_bit{n}")).collect();
            all.join(" ")
        };
        assert_eq!(
            words(&d, "features"),
            format!(
                "mixed_backref default_subvol mixed_groups compress_lzo compress_zstd big_metadata \
                 extended_iref raid56 skinny_metadata no_holes metadata_uuid raid1c34 zoned \
                 extent_tree_v2 raid_stripe_tree incompat_bit15 simple_quota {}",
                unnamed("incompat", 17..64)
            )
        );
        assert_eq!(
            words(&d, "compat_ro_features"),
            format!(
                "free_space_tree free_space_tree_valid verity block_group_tree {}",
                unnamed("compat_ro", 4..64)
            )
        );
    }

    /// `metadata_uuid` hangs on its feature bit, not on the bytes there.
    #[test]
    fn metadata_uuid_and_unknown_bits() {
        // autorewritten
        let of = |incompat, first: u8| dumped(with(image("", incompat), &[(0x23b, &[first])]));
        let d = of(0x400 | (1 << 40), 0xee);
        assert_eq!(
            d.get_str("metadata_uuid"),
            Some("ee000000-0000-0000-0000-000000000000")
        );
        assert_eq!(words(&d, "features"), "metadata_uuid incompat_bit40");
        assert_eq!(
            of(0x400, 0).get_str("metadata_uuid"),
            Some("00000000-0000-0000-0000-000000000000")
        );
        assert_eq!(of(!0x400, 0xee).get("metadata_uuid"), None);
    }

    #[test]
    fn checksums() {
        // autorewritten
        for (csum_type, name) in [
            (0u16, "crc32c"),
            (1, "xxhash64"),
            (2, "sha256"),
            (3, "blake2b"),
            (4, "unknown"),
            // Two bytes: not crc32c.
            (0x100, "unknown"),
        ] {
            let d = dumped(with(image("", 0), &[(0xc4, &csum_type.to_le_bytes())]));
            assert_eq!(d.get_str("checksum"), Some(name), "{csum_type}");
        }
    }

    /// The field is 256 bytes, with no NUL when the label fills it.
    #[test]
    fn labels() {
        let label = |text: &str| probe(&MemSource(image(text, 0))).unwrap().label;
        assert_eq!(label(""), None);
        assert_eq!(label("my data  ").as_deref(), Some("my data"));
        let full = "x".repeat(255) + "y";
        assert_eq!(label(&(full.clone() + "z")), Some(full));
    }

    /// A seed (`btrfstune -S 1`): its flag, as the kernel has it.  Any other
    /// btrfs lacks the key, whatever its other flags.
    #[test]
    fn a_seed_says_so() {
        let seeding = |flags: u64| {
            let d = dumped(with(image("", 0), &[(0x38, &flags.to_le_bytes())]));
            d.get("seeding").cloned()
        };
        assert_eq!(seeding(1), None);
        assert_eq!(seeding(!(1 << 32)), None);
        assert_eq!(seeding(0x1_0000_0001), Some(Value::Bool(true)));
    }

    /// GRUB's environment block at 256 KiB: its variables, none, or no
    /// field when the sector isn't one.
    #[test]
    fn grub_env_block() {
        // autorewritten
        let block = |img| dumped(img).get("grub_env_block").map(Value::compact);
        let img = with_grub_block(b"# GRUB Environment Block\nnext_entry=1\nhealth=a=b\n");
        assert_eq!(
            block(img.clone()).as_deref(),
            Some(r#"{"next_entry":"1","health":"a=b"}"#)
        );
        // A disk that ends inside the block.
        assert_eq!(block(img[..0x401ff].to_vec()), None);
        assert_eq!(
            block(with_grub_block(GRUB_ENV_SIGNATURE)).as_deref(),
            Some("{}")
        );
        for not_one in [&b""[..], b"# GRUB Environment Blocks\na=b\n", b"a=b\n"] {
            assert_eq!(block(with_grub_block(not_one)), None);
        }

        // Variables up to the block's last byte.
        let mut full = with_grub_block(b"# GRUB Environment Block\n");
        full[0x401f8..].copy_from_slice(b"\nlast=ab");
        assert_eq!(block(full).as_deref(), Some(r#"{"last":"ab"}"#));
    }

    #[test]
    fn rejects() {
        // autorewritten
        assert!(!is_btrfs(vec![0u8; 0x20000]));
        assert!(!is_btrfs(vec![0u8; 100]));
        assert!(is_btrfs(image("", 0)[..0x11000].to_vec()));
        assert!(!is_btrfs(image("", 0)[..0x10fff].to_vec()));
        assert!(!is_btrfs(with(image("", 0), &[(0x40, b"_BHRfS_N")])));

        let sizes = |sector: u32, node: u32| {
            is_btrfs(with(
                image("", 0),
                &[(0x90, &sector.to_le_bytes()), (0x94, &node.to_le_bytes())],
            ))
        };
        assert!(sizes(512, 1));
        for sector in [0, 256, 3000] {
            assert!(!sizes(sector, 16384), "{sector}");
        }
        for node in [0, 3000] {
            assert!(!sizes(4096, node), "{node}");
        }
    }

    /// A `FileSource` keeps its first failed read as the disk's error, so
    /// nothing is read beyond the superblock and, once that is a btrfs's,
    /// GRUB's block.
    #[test]
    fn reads_no_more_than_it_needs() {
        // autorewritten
        struct Recorder(MemSource, RefCell<Vec<(u64, usize)>>);
        impl ByteSource for Recorder {
            fn size(&self) -> u64 {
                self.0.size()
            }
            fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
                self.1.borrow_mut().push((offset, len));
                self.0.read_at(offset, len)
            }
        }
        let reads = |img| {
            let src = Recorder(MemSource(img), RefCell::default());
            probe(&src);
            src.1.into_inner()
        };
        assert_eq!(reads(image("", 0)), [(0x10000, 4096), (0x40000, 512)]);
        assert_eq!(reads(vec![0u8; 0x41000]), [(0x10000, 4096)]);
    }
}
