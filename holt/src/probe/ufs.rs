//! UFS (FreeBSD, `DragonFly`'s /boot) and FFS (NetBSD, OpenBSD): the
//! superblock, at 64 KiB (UFS2), 8 KiB (UFS1), or 0 / 256 KiB, the places
//! where blkid too looks for it.  It is struct `fs` (`sys/ufs/ffs/fs.h`), of
//! which only a little-endian one is recognised: each field read here has the
//! struct's name, without its `fs_`, beside its offset.  newfs's parameters
//! come from the system's own dumpfs (`other`); where NetBSD or OpenBSD has
//! none, `other` makes them of what this tells.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, cstr, label, le32, sub};
use crate::json::Obj;

const UFS1_MAGIC: u32 = 0x0001_1954;
const UFS2_MAGIC: u32 = 0x1954_0119;
/// NetBSD's `FFSv2` with extended attributes (`FS_UFS2EA_MAGIC`).
const UFS2EA_MAGIC: u32 = 0x1901_2038;

/// Where a superblock may be, in the order that FreeBSD looks for it
/// (`SBLOCKSEARCH`), and the version that belongs there.
const PLACES: [(u64, &str); 4] = [(65536, "2"), (8192, "1"), (0, "1"), (262_144, "2")];

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    PLACES
        .into_iter()
        .find_map(|(offset, version)| superblock(src, offset, version))
}

/// What the superblock at OFFSET says; None if there is none of VERSION.
fn superblock(src: &dyn ByteSource, offset: u64, version: &str) -> Option<Content> {
    // autorewritten
    let sb = src.read_exact_at(offset, 1536)?;
    let magic = le32(&sb, 1372);
    let magic_version = match magic {
        UFS1_MAGIC => "1",
        UFS2_MAGIC | UFS2EA_MAGIC => "2",
        _ => return None,
    };
    // UFS2 lives at 64 KiB; a UFS1 magic there is a backup, the first of a
    // UFS1 with 64 KiB blocks.
    if magic_version != version {
        return None;
    }
    let ncg = le32(&sb, 44);
    let bsize = le32(&sb, 48);
    let fsize = le32(&sb, 52);
    let minfree = le32(&sb, 60); // in percent
    let optim = le32(&sb, 128);
    let id = (le32(&sb, 144), le32(&sb, 148));
    let ipg = le32(&sb, 184);
    let fpg = le32(&sb, 188);
    let fsmnt = sub(&sb, 212, 468);
    let volname = sub(&sb, 680, 32);
    let snapinum = sub(&sb, 1116, 80);

    // A block is 4 to 64 KiB, in whole fragments.  This refuses fragments of
    // 0 bytes too: only 0 is a multiple of 0.
    if !(4096..=65536).contains(&bsize) || !bsize.is_multiple_of(fsize) {
        return None;
    }

    // FreeBSD's snapshots, by their inodes (0 after the last).  NetBSD keeps
    // its own there too.  They are told of a UFS2 only.
    let snapshots = snapinum
        .chunks_exact(4)
        .take_while(|inode| le32(inode, 0) != 0)
        .count();
    let has_snapshots = version == "2" && snapshots > 0;

    Some(Content {
        kind: "ufs".into(),
        usage: "filesystem",
        // blkid's UUID for UFS: fs_id, as two 32-bit words in hex.
        uuid: Some(format!("{:08x}{:08x}", id.0, id.1)),
        // (UFS1's too: FreeBSD's newfs and tunefs -L write it there, and
        // GEOM makes /dev/ufs/LABEL of it.)
        label: label(volname),
        version: Some(version.into()),
        details: Obj::new()
            .set("superblock_offset", offset)
            .set("block_size", bsize)
            .set("fragment_size", fsize)
            .set("cylinder_groups", ncg)
            .set("inodes_per_group", ipg)
            // (For DragonFly's newfs, whose dumpfs -m doesn't print -c.)
            .set_some("fragments_per_group", (version == "1").then_some(fpg))
            .set("minfree", minfree)
            // FS_OPTSPACE is 1, FS_OPTTIME 0.
            .set("optimization", if optim == 1 { "space" } else { "time" })
            .set("extended_attributes", magic == UFS2EA_MAGIC)
            .set("last_mounted_on", cstr(fsmnt))
            .set_some("snapshots", has_snapshots.then_some(snapshots)),
        extra: None,
    })
}

#[cfg(test)]
pub mod sample {
    /// A UFS2 superblock at 64 KiB in a 128 KiB image: 32 KiB blocks, 4 KiB
    /// fragments.
    pub fn image(volname: &str) -> Vec<u8> {
        // autorewritten
        let mut img = vec![0u8; 131_072];
        let sb = &mut img[65536..67072];
        let mut put = |offset: usize, bytes: &[u8]| {
            sb[offset..][..bytes.len()].copy_from_slice(bytes);
        };
        put(44, &4u32.to_le_bytes()); // ncg
        put(48, &32768u32.to_le_bytes()); // bsize
        put(52, &4096u32.to_le_bytes()); // fsize
        put(144, &0x6a1b_2c3du32.to_le_bytes()); // id
        put(148, &0x0102_0304u32.to_le_bytes());
        put(184, &1024u32.to_le_bytes()); // ipg
        put(212, b"/"); // fsmnt
        // volname: one that is too long runs on into the fields after it.
        put(680, volname.as_bytes());
        put(1372, &0x1954_0119u32.to_le_bytes()); // magic
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{MemSource, hex};
    use crate::json::{Value, parse};
    use std::cell::RefCell;

    type Fields<'a> = &'a [(usize, &'a [u8])];

    // Where the superblock has the fields that the tests change.
    const BSIZE: usize = 48;
    const FSIZE: usize = 52;
    const OPTIM: usize = 128;
    const FSMNT: usize = 212;
    const VOLNAME: usize = 680;
    const SNAPINUM: usize = 1116;
    const MAGIC_AT: usize = 1372;

    // The magic numbers as the disk has them.
    const UFS1: &[u8] = b"\x54\x19\x01\x00";
    const UFS2: &[u8] = b"\x19\x01\x54\x19";
    const UFS2EA: &[u8] = b"\x38\x20\x01\x19";

    /// What a real UFS2's superblock has around the fields read here, by
    /// FreeBSD 15.1's newfs.
    const REAL_UFS2: Fields<'_> = &[
        (
            36,
            b"\x76\xe3\x0b\x00\x9d\x78\x0b\x00\x7a\x00\x00\x00\x00\x80\x00\x00\
              \x00\x10\x00\x00\x08\x00\x00\x00\x08\x00\x00\x00",
        ),
        (116, b"\x00\x10\x00\x00\x80\x00\x00\x00"),
        (144, b"\xf2\xb9\x31\x6b\x84\x3a\xe3\xa3"),
        (184, b"\x00\x0d\x00\x00\x08\x19\x00\x00"),
        (208, b"\x00\x01\x00\x80\x2f\x63\x00\x00"),
        (1196, b"\x00\x40\x00\x00\x40\x00\x00\x00"),
        (MAGIC_AT, UFS2),
    ];

    /// The same of a real UFS1's: `DragonFly` 6's /boot, by its installer.
    const REAL_UFS1: Fields<'_> = &[
        (
            36,
            b"\x00\x00\x08\x00\xe7\xdf\x07\x00\x06\x00\x00\x00\x00\x40\x00\x00\
              \x00\x08\x00\x00\x08\x00\x00\x00\x08\x00\x00\x00",
        ),
        (116, b"\x00\x10\x00\x00\x80\x00\x00\x00\x04\x00\x00\x00"),
        (136, b"\x01\x00\x00\x00\x00\x00\x00\x00"),
        (144, b"\xa0\x2e\xe8\x6a\x94\x4d\x62\x0d"),
        (184, b"\x80\x54\x00\x00\x00\x64\x01\x00"),
        (208, b"\x00\x01\x00\x00\x2f\x62\x6f\x6f\x74\x00\x00\x00"),
        (MAGIC_AT, UFS1),
    ];

    /// A good superblock at each place, in the order they are looked at.
    const EVERYWHERE: [(usize, Fields<'_>); 4] = [
        (65536, REAL_UFS2),
        (8192, REAL_UFS1),
        (0, REAL_UFS1),
        (262_144, REAL_UFS2),
    ];

    /// These superblocks, each at its offset, zeros elsewhere: up to where
    /// probe looks last.
    fn image(superblocks: &[(usize, Fields<'_>)]) -> MemSource {
        let mut img = vec![0; 262_144 + 1536];
        for (at, fields) in superblocks {
            for (offset, bytes) in *fields {
                img[*at..][*offset..][..bytes.len()].copy_from_slice(bytes);
            }
        }
        MemSource(img)
    }

    /// What probe says of the real UFS2 with these other FIELDS.
    fn changed(fields: Fields<'_>) -> Option<Content> {
        probe(&image(&[(65536, REAL_UFS2), (65536, fields)]))
    }

    fn details(fields: Fields<'_>) -> Value {
        changed(fields).expect("a UFS").details.build()
    }

    #[test]
    fn reports_a_real_filesystem() {
        // autorewritten
        let c = changed(&[]).expect("a UFS2");
        assert!(c.extra.is_none());
        let expected = parse(
            r#"{
                "type": "ufs",
                "usage": "filesystem",
                "uuid": "6b31b9f2a3e33a84",
                "label": null,
                "version": "2",
                "superblock_offset": 65536,
                "block_size": 32768,
                "fragment_size": 4096,
                "cylinder_groups": 122,
                "inodes_per_group": 3328,
                "minfree": 8,
                "optimization": "time",
                "extended_attributes": false,
                "last_mounted_on": "/c"
            }"#,
        );
        // Their order counts too.
        assert_eq!(Ok(c.to_json()), expected);
    }

    #[test]
    fn reports_a_real_ufs1() {
        // autorewritten
        let c = probe(&image(&[(8192, REAL_UFS1)])).expect("a UFS1");
        assert!(c.extra.is_none());
        let expected = parse(
            r#"{
                "type": "ufs",
                "usage": "filesystem",
                "uuid": "6ae82ea00d624d94",
                "label": null,
                "version": "1",
                "superblock_offset": 8192,
                "block_size": 16384,
                "fragment_size": 2048,
                "cylinder_groups": 6,
                "inodes_per_group": 21632,
                "fragments_per_group": 91136,
                "minfree": 8,
                "optimization": "time",
                "extended_attributes": false,
                "last_mounted_on": "/boot"
            }"#,
        );
        assert_eq!(Ok(c.to_json()), expected);
    }

    #[test]
    fn numbers_have_their_full_width_and_no_sign() {
        // autorewritten
        let c = changed(&[
            (44, b"\x11\x12\x13\xf4"),                      // ncg
            (60, b"\x21\x22\x23\xf4\x25"),                  // minfree, rotdelay
            (144, b"\x01\x02\x03\x00\x05\x06\x07\xf8\x09"), // id, sig
            (184, b"\x31\x32\x33\xf4"),                     // ipg
        ])
        .expect("a UFS");
        assert_eq!(c.uuid.as_deref(), Some("00030201f8070605"));
        let d = c.details.build();
        for (key, value) in [
            ("cylinder_groups", 0xf413_1211),
            ("minfree", 0xf423_2221),
            ("inodes_per_group", 0xf433_3231),
        ] {
            assert_eq!(d.get_u64(key), Some(value), "{key}");
        }
    }

    #[test]
    fn no_id_is_a_uuid_of_zeros() {
        let c = changed(&[(144, &[0; 8])]).expect("a UFS");
        assert_eq!(c.uuid.as_deref(), Some("0000000000000000"));
    }

    /// Each version has its own two places.
    #[test]
    fn finds_each_magic_only_where_it_belongs() {
        // autorewritten
        for (magic, version, places, extended_attributes) in [
            (UFS1, "1", [0, 8192], false),
            (UFS2, "2", [65536, 262_144], false),
            (UFS2EA, "2", [65536, 262_144], true),
        ] {
            for at in [0, 8192, 65536, 262_144] {
                let found = probe(&image(&[(at, REAL_UFS2), (at, &[(MAGIC_AT, magic)])]));
                let context = format!("{magic:x?} at {at}");
                assert_eq!(found.is_some(), places.contains(&at), "{context}");
                let Some(c) = found else { continue };
                assert_eq!(c.version.as_deref(), Some(version), "{context}");
                let d = c.details.build();
                assert_eq!(d.get_u64("superblock_offset"), Some(at as u64), "{context}");
                assert_eq!(
                    d.get_bool("extended_attributes"),
                    Some(extended_attributes),
                    "{context}"
                );
            }
        }
    }

    #[test]
    fn needs_each_byte_of_the_magic() {
        for (at, real, magic) in [
            (8192, REAL_UFS1, UFS1),
            (65536, REAL_UFS2, UFS2),
            (65536, REAL_UFS2, UFS2EA),
        ] {
            for i in 0..4 {
                let mut other = magic.to_vec();
                other[i] ^= 0x80;
                let c = probe(&image(&[(at, real), (at, &[(MAGIC_AT, &other)])]));
                assert!(c.is_none(), "{other:x?}");
            }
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

    /// The first good superblock counts, and nothing is read after it: the
    /// damaged ones before it are passed over.
    #[test]
    fn looks_at_64_8_0_and_256_kib_in_this_order() {
        // autorewritten
        let reads = EVERYWHERE.map(|(at, _)| (at as u64, 1536));
        let no_magic: Fields<'_> = &[(MAGIC_AT, &[0; 4])];
        let no_block_size: Fields<'_> = &[(BSIZE, &[0; 4])];
        for damage in [no_magic, no_block_size] {
            let damaged = EVERYWHERE.map(|(at, _)| (at, damage));
            for n in 0..=4 {
                let superblocks = [&EVERYWHERE, &damaged[..n]].concat();
                let device = Device(image(&superblocks), RefCell::default());
                let c = probe(&device);
                let found = c.and_then(|c| c.details.build().get_u64("superblock_offset"));
                assert_eq!(found, reads.get(n).map(|read| read.0));
                assert_eq!(device.1.take(), reads[..4.min(n + 1)]);
            }
        }
    }

    #[test]
    fn passes_over_a_ufs1s_backup_at_64_kib() {
        let backup: Fields<'_> = &[(BSIZE, b"\x00\x00\x01\x00")];
        let c = probe(&image(&[
            (65536, REAL_UFS1),
            (65536, backup),
            (8192, REAL_UFS1),
            (8192, backup),
        ]));
        let d = c.expect("a UFS1").details.build();
        assert_eq!(d.get_u64("superblock_offset"), Some(8192));
    }

    /// A place past the end is passed over, not the end of the search.
    #[test]
    fn needs_a_superblocks_first_1536_bytes() {
        for (at, real) in EVERYWHERE {
            let mut img = image(&[(at, real)]);
            img.0.truncate(at + 1536);
            assert!(probe(&img).is_some(), "at {at}");
            img.0.pop();
            assert!(probe(&img).is_none(), "at {at}, a byte short");
        }
    }

    #[test]
    fn a_block_is_4_to_64_kib_of_whole_fragments() {
        // autorewritten
        for (bsize, fsize, good) in [
            (4096, 4096, true),
            (4096, 512, true),
            (65536, 8192, true),
            (65536, 1, true),
            // Not a power of two: nothing asks for one.
            (4098, 3, true),
            (4095, 4095, false),
            (0, 0, false),
            (0, 512, false),
            (65537, 1, false),
            (0x0100_1000, 4096, false),
            (u32::MAX, 1, false),
            (4096, 0, false),
            (4096, 3, false),
            (4096, 8192, false),
            (4096, 0x0100_0200, false),
            (4096, u32::MAX, false),
        ] {
            let sizes: Fields<'_> = &[
                (BSIZE, &u32::to_le_bytes(bsize)),
                (FSIZE, &u32::to_le_bytes(fsize)),
            ];
            let found = changed(sizes).map(|c| {
                let d = c.details.build();
                (d.get_u64("block_size"), d.get_u64("fragment_size"))
            });
            let expected = good.then_some((Some(bsize.into()), Some(fsize.into())));
            assert_eq!(found, expected, "blocks of {bsize}, fragments of {fsize}");
        }
    }

    #[test]
    fn optimization_is_for_space_only_if_1() {
        for (optim, expected) in [
            (&b"\0\0\0\0"[..], "time"),
            (b"\x01\0\0\0\x01", "space"),
            (b"\x02\0\0\0", "time"),
            (b"\x01\0\0\x01", "time"),
        ] {
            let d = details(&[(OPTIM, optim)]);
            assert_eq!(d.get_str("optimization"), Some(expected), "{optim:x?}");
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
                b"0123456789abcdef0123456789abcdefnext",
                Some("0123456789abcdef0123456789abcdef"),
                "no zero after the name",
            ),
        ] {
            let c = changed(&[(VOLNAME, name)]).expect("a UFS2");
            assert_eq!(c.label.as_deref(), expected, "UFS2, {what}");
            let c = probe(&image(&[(8192, REAL_UFS1), (8192, &[(VOLNAME, name)])]));
            let label = c.expect("a UFS1").label;
            assert_eq!(label.as_deref(), expected, "UFS1, {what}");
        }
    }

    #[test]
    fn mount_point_ends_at_a_zero_or_after_468_bytes() {
        // autorewritten
        let full = "/123456789ab".repeat(39);
        let too_long = format!("{full}next");
        for (path, expected, what) in [
            (&b"\0old"[..], "", "never mounted"),
            (b"/new\0old", "/new", "old text after the zero"),
            (b"/a  \0", "/a  ", "spaces"),
            (b"/\xff\0", "/\u{fffd}", "not UTF-8"),
            (too_long.as_bytes(), &full, "no zero after the path"),
        ] {
            let d = details(&[(FSMNT, path)]);
            assert_eq!(d.get_str("last_mounted_on"), Some(expected), "{what}");
        }
    }

    #[test]
    fn counts_the_snapshots_of_a_ufs2() {
        // autorewritten
        // 20 at most: the 21st word is avgfilesize.
        for (inodes, count) in [
            (&[0, 5][..], None),
            (&[5], Some(1)),
            (&[0x0100_0000, 0x0001_0000, 0x0100, 0, 9], Some(3)),
            (&[u32::MAX; 19], Some(19)),
            (&[u32::MAX; 21], Some(20)),
        ] {
            let bytes: Vec<u8> = inodes.iter().flat_map(|n| n.to_le_bytes()).collect();
            let fields: Fields<'_> = &[(SNAPINUM, &bytes)];
            let c = changed(fields).expect("a UFS2").details;
            // The last key, or none.
            let last =
                c.0.last()
                    .map(|(key, value)| (key.as_str(), value.as_u64()));
            let expected = count.map_or(("last_mounted_on", None), |n| ("snapshots", Some(n)));
            assert_eq!(last, Some(expected), "{inodes:?}");

            let c = probe(&image(&[(8192, REAL_UFS1), (8192, fields)]));
            let d = c.expect("a UFS1").details.build();
            assert!(d.get("snapshots").is_none(), "UFS1, {inodes:?}");
        }
    }

    #[test]
    fn sample_has_these_bytes() {
        // autorewritten
        let mut img = sample::image("Zoë");
        assert_eq!(img.len(), 131_072);
        for (at, bytes, what) in [
            (44, "040000000080000000100000", "ncg, bsize, fsize"),
            (144, "3d2c1b6a04030201", "id"),
            (184, "00040000", "ipg"),
            (212, "2f", "fsmnt"),
            (680, "5a6fc3ab", "volname"),
            (1372, "19015419", "magic"),
        ] {
            let field = &mut img[65536..][at..][..bytes.len() / 2];
            assert_eq!(hex(field), bytes, "{what}");
            field.fill(0);
        }
        assert!(img.iter().all(|&byte| byte == 0), "the rest is zero");
    }
}
