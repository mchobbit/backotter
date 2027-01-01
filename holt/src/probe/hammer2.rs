//! HAMMER2 (`DragonFly`): the volume header at the start of the volume (up to
//! three more copies follow, 2 GiB apart).  It is the struct
//! `hammer2_volume_data` (`sys/vfs/hammer2/hammer2_disk.h`), in the byte order
//! of the machine that wrote it, here little-endian: each field read here has
//! the struct's name beside its offset.  Its PFS names (ROOT, LOCAL) come from
//! hammer2 pfs-list (other/).

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, guid, le32, le64, sub, u8_at};
use crate::json::Obj;

/// `HAMMER2_VOLUME_ID_HBO`: "HAM2" and 05172011.
const MAGIC: u64 = 0x4841_4d32_0517_2011;

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let header = src.read_exact_at(0, 512)?;
    if le64(&header, 0) != MAGIC {
        return None;
    }
    let volu_size = le64(&header, 0x28); // in bytes, of this volume alone
    let version = le32(&header, 0x30);
    let nvolumes = u8_at(&header, 0x3c);
    // A BSD uuid_t: its first three fields are little-endian, as a GUID's.
    let fsid = sub(&header, 0x40, 16);

    Some(Content {
        kind: "hammer2".into(),
        usage: "filesystem",
        uuid: Some(guid(fsid)),
        label: None, // it has PFS names instead
        version: Some(version.to_string()),
        details: Obj::new()
            .set("volume_size", volu_size)
            .set("volumes", nvolumes),
        extra: None,
    })
}

#[cfg(test)]
pub mod sample {
    /// A HAMMER2 volume header at the start of a 64 KiB image: version 2, one
    /// volume of 13 GiB.
    pub fn image() -> Vec<u8> {
        // autorewritten
        let mut img = vec![0u8; 65536];
        let mut put = |offset: usize, bytes: &[u8]| {
            img[offset..][..bytes.len()].copy_from_slice(bytes);
        };
        put(0, &0x4841_4d32_0517_2011u64.to_le_bytes()); // magic
        put(0x28, &(13u64 << 30).to_le_bytes()); // volu_size
        put(0x30, &2u32.to_le_bytes()); // version
        put(0x3c, &[1]); // nvolumes
        let fsid = b"\x1d\x27\x1a\x42\x87\xd6\xf1\x11\xa4\x93\x01\x00\x00\x00\x00\x00";
        put(0x40, fsid);
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{MemSource, hex};
    use crate::json::parse;
    use std::cell::RefCell;

    /// The start of a real HAMMER2's volume header, by `DragonFly` 6's
    /// installer.
    const REAL: [u8; 80] = *b"\
        \x11\x20\x17\x05\x32\x4d\x41\x48\x00\x00\x40\x00\x00\x00\x00\x00\
        \x00\x00\x40\x04\x00\x00\x00\x00\x00\x00\x40\x04\x00\x00\x00\x00\
        \x00\x00\x40\x14\x00\x00\x00\x00\x00\x00\x80\x3f\x03\x00\x00\x00\
        \x02\x00\x00\x00\x00\x00\x00\x00\x00\x00\x03\x00\x01\x00\x00\x00\
        \x1d\x27\x1a\x42\x87\xd6\xf1\x11\xa4\x93\x01\x00\x00\x00\x00\x00";

    /// The least that probe takes: REAL, zeros after it, and then other bytes
    /// at some offsets.
    fn image(changes: &[(usize, &[u8])]) -> MemSource {
        let mut img = REAL.to_vec();
        img.resize(512, 0);
        for (offset, bytes) in changes {
            img[*offset..][..bytes.len()].copy_from_slice(bytes);
        }
        MemSource(img)
    }

    #[test]
    fn reports_a_real_filesystem() {
        // autorewritten
        let c = probe(&image(&[])).expect("a HAMMER2");
        assert!(c.extra.is_none());
        let expected = parse(
            r#"{
                "type": "hammer2",
                "usage": "filesystem",
                "uuid": "421a271d-d687-11f1-a493-010000000000",
                "label": null,
                "version": "2",
                "volume_size": 13950255104,
                "volumes": 1
            }"#,
        );
        // Their order counts too.
        assert_eq!(Ok(c.to_json()), expected);
    }

    #[test]
    fn numbers_have_their_full_width_and_no_sign() {
        // autorewritten
        let c = probe(&image(&[
            (0x28, b"\x11\x12\x13\x14\x15\x16\x17\xf8"), // volu_size
            (0x30, b"\x21\x22\x23\xf4\x25\x26\x27\xf8"), // version, flags
            (0x3b, b"\x31\xf2\x33"),                     // volu_id, nvolumes, a reserved byte
        ]))
        .expect("a HAMMER2");
        assert_eq!(c.version.as_deref(), Some("4095943201")); // 0xf4232221
        let d = c.details.build();
        assert_eq!(d.get_u64("volume_size"), Some(0xf817_1615_1413_1211));
        assert_eq!(d.get_u64("volumes"), Some(0xf2));
    }

    #[test]
    fn zeros_after_the_magic_are_a_hammer2_all_the_same() {
        let c = probe(&image(&[(8, &[0; 72])])).expect("a HAMMER2");
        let fsid = "00000000-0000-0000-0000-000000000000";
        assert_eq!(c.uuid.as_deref(), Some(fsid));
    }

    #[test]
    fn needs_each_byte_of_the_magic() {
        for (i, byte) in REAL[..8].iter().enumerate() {
            let other = image(&[(i, &[byte ^ 0x80])]);
            assert!(probe(&other).is_none(), "byte {i}");
        }
        // HAMMER2_VOLUME_ID_ABO: a big-endian machine's.
        assert!(probe(&image(&[(0, b"HAM2\x05\x17\x20\x11")])).is_none());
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

    #[test]
    fn reads_once_and_needs_all_of_it() {
        for (len, found) in [(512, true), (511, false)] {
            let mut device = Device(image(&[]), RefCell::default());
            device.0.0.truncate(len);
            assert_eq!(probe(&device).is_some(), found, "{len} bytes");
            assert_eq!(device.1.take(), [(0, 512)], "{len} bytes");
        }
    }

    #[test]
    fn sample_has_these_bytes() {
        // autorewritten
        let img = sample::image();
        assert_eq!(img.len(), 65536);
        assert_eq!(
            hex(&img[..80]),
            concat!(
                "11201705324d4148",                 // magic
                "00000000000000000000000000000000", // boot_beg, boot_end
                "00000000000000000000000000000000", // aux_beg, aux_end
                "0000004003000000",                 // volu_size
                "0200000000000000",                 // version, flags
                "0000000001000000",                 // copyid to volu_id, nvolumes
                "1d271a4287d6f111a493010000000000", // fsid
            )
        );
        assert!(img[80..].iter().all(|&byte| byte == 0), "the rest is zero");
    }
}
