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

    #[test]
    fn trixie_defaults() {
        // autoreviewed: original kept
        // mkfs.btrfs 6.14 defaults: mixed_backref, big_metadata,
        // extended_iref, skinny_metadata, no_holes; free-space-tree.
        let c = probe(&MemSource(image(
            "debian",
            0x1 | 0x20 | 0x40 | 0x100 | 0x200,
        )))
        .unwrap();
        assert_eq!(c.kind, "btrfs");
        assert_eq!(c.label.as_deref(), Some("debian"));
        assert_eq!(
            c.uuid.as_deref(),
            Some("b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf")
        );
        let d = c.details.build();
        assert_eq!(
            d.get("features"),
            Some(&Value::from(vec![
                "mixed_backref",
                "big_metadata",
                "extended_iref",
                "skinny_metadata",
                "no_holes"
            ]))
        );
        assert_eq!(
            d.get("compat_ro_features"),
            Some(&Value::from(vec![
                "free_space_tree",
                "free_space_tree_valid"
            ]))
        );
        assert_eq!(d.get("checksum").and_then(Value::as_str), Some("crc32c"));
        assert_eq!(d.get("node_size").and_then(Value::as_u64), Some(16384));
        assert_eq!(d.at(&["device", "devid"]).and_then(Value::as_u64), Some(1));
        assert!(
            d.at(&["device", "uuid"])
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with("dd")
        );
        assert!(d.get("metadata_uuid").is_none());
    }

    #[test]
    fn metadata_uuid_and_unknown_bits() {
        // autoreviewed: original kept
        let mut img = image("", 0x400 | (1 << 40));
        img[0x10000 + 0x23b] = 0xee;
        img[0x10000 + 0xc4] = 1;
        let c = probe(&MemSource(img)).unwrap();
        assert_eq!(c.label, None);
        let d = c.details.build();
        assert!(
            d.get("metadata_uuid")
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with("ee")
        );
        assert_eq!(
            d.get("features"),
            Some(&Value::from(vec!["metadata_uuid", "incompat_bit40"]))
        );
        assert_eq!(d.get("checksum").and_then(Value::as_str), Some("xxhash64"));
    }

    /// A seed (`btrfstune -S 1`): its flag, as the kernel has it.
    #[test]
    fn a_seed_says_so() {
        // autoreviewed: original kept
        let mut img = image("", 0);
        let seeding = |img: &[u8]| {
            let d = probe(&MemSource(img.to_vec())).unwrap().details.build();
            d.get("seeding").and_then(Value::as_bool)
        };
        img[0x10038..0x10040].copy_from_slice(&1u64.to_le_bytes());
        assert_eq!(seeding(&img), None);
        img[0x10038..0x10040].copy_from_slice(&0x1_0000_0001u64.to_le_bytes());
        assert_eq!(seeding(&img), Some(true));
    }

    /// GRUB's environment block at 256 KiB: its variables, none, or no
    /// field when the sector isn't one.
    #[test]
    fn grub_env_block() {
        // autoreviewed: original kept
        let mut img = image("", 0);
        img.resize(0x41000, 0);
        assert!(
            probe(&MemSource(img.clone()))
                .unwrap()
                .details
                .build()
                .get("grub_env_block")
                .is_none()
        );
        let mut block = b"# GRUB Environment Block\nnext_entry=1\nhealth=a=b\n".to_vec();
        block.resize(GRUB_ENV_SIZE, b'#');
        img[0x40000..0x40200].copy_from_slice(&block);
        let d = probe(&MemSource(img.clone())).unwrap().details.build();
        assert_eq!(
            d.at(&["grub_env_block", "next_entry"])
                .and_then(Value::as_str),
            Some("1")
        );
        assert_eq!(
            d.at(&["grub_env_block", "health"]).and_then(Value::as_str),
            Some("a=b")
        );
        let mut empty = GRUB_ENV_SIGNATURE.to_vec();
        empty.resize(GRUB_ENV_SIZE, b'#');
        img[0x40000..0x40200].copy_from_slice(&empty);
        assert_eq!(
            probe(&MemSource(img))
                .unwrap()
                .details
                .build()
                .get("grub_env_block")
                .map(Value::compact),
            Some("{}".into())
        );
    }

    #[test]
    fn rejects() {
        assert!(probe(&MemSource(vec![0u8; 0x20000])).is_none());
        assert!(probe(&MemSource(vec![0u8; 100])).is_none());
        let mut img = image("", 0);
        img[0x10000 + 0x90..0x10000 + 0x94].copy_from_slice(&3000u32.to_le_bytes());
        assert!(probe(&MemSource(img)).is_none());
    }
}
