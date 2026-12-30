//! `RedoxFS` (Redox): its header block, at the start of the volume.  It is
//! the packed, little-endian struct `Header` of redoxfs's `src/header.rs`: each
//! field read here has the struct's name beside its offset.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, le64, sub, uuid};
use crate::json::Obj;

const SIGNATURE: &[u8] = b"RedoxFS\0";

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let header = src.read_exact_at(0, 512)?;
    if !header.starts_with(SIGNATURE) {
        return None;
    }
    let version = le64(&header, 8);
    let disk_uuid = sub(&header, 16, 16); // uuid
    // In bytes: redoxfs's comment says blocks, but its code writes bytes.
    let size = le64(&header, 32);

    Some(Content {
        kind: "redoxfs".into(),
        usage: "filesystem",
        uuid: Some(uuid(disk_uuid)),
        label: None, // the header has no name
        version: Some(version.to_string()),
        details: Obj::new().set("size_bytes", size),
        extra: None,
    })
}

#[cfg(test)]
pub mod sample {
    /// A `RedoxFS` header at the start of a 64 KiB image: version 8, 1 GiB.
    pub fn image() -> Vec<u8> {
        // autorewritten
        let mut img = vec![0u8; 65536];
        let mut put = |offset: usize, bytes: &[u8]| {
            img[offset..][..bytes.len()].copy_from_slice(bytes);
        };
        put(0, b"RedoxFS\0"); // signature
        put(8, &8u64.to_le_bytes()); // version
        let uuid = b"\x10\x11\x12\x13\x14\x15\x16\x17\x18\x19\x1a\x1b\x1c\x1d\x1e\x1f";
        put(16, uuid);
        put(32, &(1u64 << 30).to_le_bytes()); // size
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{MemSource, hex};
    use crate::json::parse;
    use std::cell::RefCell;

    /// The start of a real `RedoxFS`'s header, a Redox guest's.
    const REAL: [u8; 40] = *b"\
        RedoxFS\0\x08\x00\x00\x00\x00\x00\x00\x00\
        \x99\xfb\x85\xb2\xfe\x23\x4e\x0e\x85\x95\x9a\x95\xc7\x38\xb9\x7d\
        \x00\x00\xd0\x7f\x03\x00\x00\x00";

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

    /// The size is 14 GiB less 3 MiB.
    #[test]
    fn reports_a_real_filesystem() {
        // autorewritten
        let c = probe(&image(&[])).expect("a RedoxFS");
        assert!(c.extra.is_none());
        let expected = parse(
            r#"{
                "type": "redoxfs",
                "usage": "filesystem",
                "uuid": "99fb85b2-fe23-4e0e-8595-9a95c738b97d",
                "label": null,
                "version": "8",
                "size_bytes": 15029239808
            }"#,
        );
        // Their order counts too.
        assert_eq!(Ok(c.to_json()), expected);
    }

    #[test]
    fn numbers_have_their_full_width_and_no_sign() {
        let c = probe(&image(&[
            (8, b"\x01\x02\x03\x04\x05\x06\x07\xf8"),  // version
            (32, b"\x11\x12\x13\x14\x15\x16\x17\xf8"), // size
        ]))
        .expect("a RedoxFS");
        assert_eq!(c.version.as_deref(), Some("17872260264855011841")); // 0xf807060504030201
        let size = c.details.build().get_u64("size_bytes");
        assert_eq!(size, Some(0xf817_1615_1413_1211));
    }

    #[test]
    fn needs_each_byte_of_the_magic() {
        for (i, byte) in REAL[..8].iter().enumerate() {
            // The other case, for a letter.
            let other = image(&[(i, &[byte ^ 0x20])]);
            assert!(probe(&other).is_none(), "byte {i}");
        }
        let further_on = image(&[(0, b"\0\0\0\0\0\0\0\0RedoxFS\0")]);
        assert!(probe(&further_on).is_none(), "at byte 8");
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
            hex(&img[..40]),
            concat!(
                "5265646f78465300",                 // signature
                "0800000000000000",                 // version
                "101112131415161718191a1b1c1d1e1f", // uuid
                "0000004000000000",                 // size
            )
        );
        assert!(img[40..].iter().all(|&byte| byte == 0), "the rest is zero");
    }
}
