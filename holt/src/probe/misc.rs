//! Swap areas (and hibernation images in them), ISO9660 and JFS.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, be32, le32, le64, sub, uuid};
use crate::json::{Obj, Value};

/// Page sizes a Linux swap header may be built for.
const PAGE_SIZES: &[u64] = &[4096, 8192, 16384, 65536];

/// How to read the numbers of the swap header H: a version 1 in the other
/// byte order (a big-endian machine's `mkswap`) makes it one in that order,
/// as for the kernel.
fn header_reader(h: &[u8]) -> fn(&[u8], usize) -> u32 {
    if le32(h, 0) != 1 && be32(h, 0) == 1 {
        be32
    } else {
        le32
    }
}

pub fn swap(src: &dyn ByteSource) -> Option<Content> {
    for &ps in PAGE_SIZES {
        let Some(magic) = src.read_exact_at(ps - 10, 10) else {
            continue;
        };
        // v1 headers ("SWAPSPACE2", or a hibernation image's signature in
        // its place) have a UUID and label; the ancient v0 has neither.
        let (v1, hibernation) = match &magic[..] {
            b"SWAPSPACE2" => (true, None),
            b"SWAP-SPACE" => (false, None),
            m if m.starts_with(b"S1SUSPEND") => (true, Some("S1SUSPEND")),
            m if m.starts_with(b"S2SUSPEND") => (true, Some("S2SUSPEND")),
            m if m.starts_with(b"ULSUSPEND") => (true, Some("ULSUSPEND")),
            m if m.starts_with(b"LINHIB0001") => (true, Some("LINHIB0001")),
            _ => continue,
        };
        let h = src.read_at(1024, 512);
        // (The ancient v0 has no header.)
        let read = if v1 { header_reader(&h) } else { le32 };
        // blkid's VERSION is the header's own version field (1), not the
        // "2" in the magic.
        let version = if v1 {
            read(&h, 0).to_string()
        } else {
            "0".to_string()
        };
        let last_page = u64::from(read(&h, 4));
        let mut d = Obj::new()
            .set("page_size", ps)
            .set("last_page", last_page)
            .set("size_bytes", (last_page + 1) * ps);
        d.put("bad_pages", read(&h, 8));
        d.put_some("hibernation_image", hibernation);
        let uuid_bytes = sub(&h, 12, 16);
        return Some(Content {
            kind: "swap".into(),
            usage: "other",
            uuid: (v1 && uuid_bytes.iter().any(|&b| b != 0)).then(|| uuid(uuid_bytes)),
            label: if v1 {
                crate::bytes::label(sub(&h, 28, 16))
            } else {
                None
            },
            version: Some(version),
            details: d,
            extra: None,
        });
    }
    None
}

/// Whether the swap area C, which `swap` found on SRC, a disk or array as a
/// whole, can be one still: its header is version 1, in either byte order,
/// and counts no more pages than SRC has, or the kernel refuses it
/// (mm/swapfile.c, `read_swap_header`).  A GPT written over one made for
/// 64 KiB pages leaves its magic, and has entries where its header was.
pub fn swap_fits(src: &dyn ByteSource, c: &Content) -> bool {
    let v = c.to_json();
    let Some(page) = v.get("page_size").and_then(Value::as_u64) else {
        return false;
    };
    // (The ancient v0 has no header.)
    if src.read_at(page.saturating_sub(10), 10) == b"SWAP-SPACE" {
        return true;
    }
    let h = src.read_at(1024, 8);
    let read = header_reader(&h);
    let last = u64::from(read(&h, 4));
    let pages = src.size().checked_div(page).unwrap_or(0);
    read(&h, 0) == 1 && last > 0 && last < pages
}

pub fn iso9660(src: &dyn ByteSource) -> Option<Content> {
    let b = src.read_exact_at(0x8000, 2048)?;
    if sub(&b, 1, 5) != b"CD001" || b[0] != 1 {
        return None;
    }
    let blocks = u64::from(le32(&b, 80));
    let block_size = u64::from(crate::bytes::le16(&b, 128));
    let d = Obj::new()
        .set("system_id", crate::bytes::label(sub(&b, 8, 32)))
        .set("publisher", crate::bytes::label(sub(&b, 318, 128)))
        .set("size_bytes", blocks * block_size)
        .set("creation_time", crate::bytes::label(sub(&b, 813, 16)));
    // blkid's UUID for ISO9660 is the creation time, digits only.
    let created = String::from_utf8_lossy(sub(&b, 813, 16)).to_string();
    let uuid = (created.len() == 16
        && created.bytes().all(|c| c.is_ascii_digit())
        && created != "0000000000000000")
        .then(|| {
            format!(
                "{}-{}-{}-{}-{}-{}-{}",
                &created[0..4],
                &created[4..6],
                &created[6..8],
                &created[8..10],
                &created[10..12],
                &created[12..14],
                &created[14..16]
            )
        });
    Some(Content {
        kind: "iso9660".into(),
        usage: "filesystem",
        uuid,
        label: crate::bytes::label(sub(&b, 40, 32)),
        version: None,
        details: d,
        extra: None,
    })
}

pub fn jfs(src: &dyn ByteSource) -> Option<Content> {
    let b = src.read_exact_at(0x8000, 256)?;
    if sub(&b, 0, 4) != b"JFS1" {
        return None;
    }
    let version = le32(&b, 4);
    let bsize = u64::from(le32(&b, 16));
    let label = if version == 1 {
        crate::bytes::label(sub(&b, 101, 11))
    } else {
        crate::bytes::label(sub(&b, 152, 16))
    };
    let d = Obj::new()
        .set("block_size", bsize)
        .set("size_bytes", le64(&b, 8) * u64::from(le32(&b, 24)))
        .set(
            "external_log",
            le32(&b, 36) & 0x0000_0800 == 0 && le32(&b, 64) != 0,
        );
    Some(Content {
        kind: "jfs".into(),
        usage: "filesystem",
        uuid: Some(uuid(sub(&b, 136, 16))),
        label,
        version: Some(version.to_string()),
        details: d,
        extra: None,
    })
}

#[cfg(test)]
pub mod sample {
    fn put(img: &mut [u8], at: usize, bytes: &[u8]) {
        img[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// The bytes of TEXT, cut to a field of LEN.
    fn cut(text: &str, len: usize) -> &[u8] {
        &text.as_bytes()[..text.len().min(len)]
    }

    /// A UUID whose bytes count up from FIRST.
    fn uuid_from(first: u8) -> [u8; 16] {
        std::array::from_fn(|i| first + i as u8)
    }

    /// An erofs superblock (at 1024) of BLOCKS blocks of `1 << BITS` bytes,
    /// UUID bytes from ID (padded with zeros).
    pub fn erofs(blocks: u32, bits: u8, id: &str) -> Vec<u8> {
        let mut img = vec![0; 8192];
        let b = &mut img[1024..];
        put(b, 0, &0xe0f5_e1e2_u32.to_le_bytes());
        b[12] = bits;
        put(b, 36, &blocks.to_le_bytes());
        put(b, 48, cut(id, 16));
        img
    }

    /// A dm-verity hash device's superblock as `veritysetup format` writes
    /// it (version 1, sha256, 4 KiB blocks).
    pub fn verity_hash() -> Vec<u8> {
        // autorewritten
        let mut img = vec![0; 8192];
        put(&mut img, 0, b"verity\0\0");
        put(&mut img, 8, &1u32.to_le_bytes()); // version
        put(&mut img, 12, &1u32.to_le_bytes()); // hash type
        put(&mut img, 16, &uuid_from(0x29));
        put(&mut img, 32, b"sha256");
        put(&mut img, 64, &4096u32.to_le_bytes()); // data block size
        put(&mut img, 68, &4096u32.to_le_bytes()); // hash block size
        put(&mut img, 72, &848_648_u64.to_le_bytes()); // data blocks
        img
    }

    /// A swap area of PAGES 4 KiB pages (at least 1), as mkswap -L LABEL
    /// leaves it.
    pub fn swap(pages: u32, label: &str) -> Vec<u8> {
        let mut img = vec![0; pages as usize * 4096];
        put(&mut img, 1024, &1u32.to_le_bytes()); // version
        put(&mut img, 1028, &(pages - 1).to_le_bytes()); // last page
        put(&mut img, 1036, &uuid_from(0xc0));
        put(&mut img, 1052, label.as_bytes());
        put(&mut img, 4086, b"SWAPSPACE2");
        img
    }

    /// A JFS superblock at 32 KiB, as mkfs.jfs -L LABEL leaves it (4 KiB
    /// blocks, inline log) and, for version 2, `jfs_tune` -U after it.
    pub fn jfs(version: u32, label: &str) -> Vec<u8> {
        // autorewritten
        let mut img = vec![0; 0x10000];
        let b = &mut img[0x8000..];
        put(b, 0, b"JFS1");
        put(b, 4, &version.to_le_bytes());
        put(b, 8, &262_144_u64.to_le_bytes()); // size, in hardware blocks
        put(b, 16, &4096u32.to_le_bytes()); // block size
        put(b, 24, &512u32.to_le_bytes()); // hardware block size
        put(b, 36, &0x0000_0800u32.to_le_bytes()); // inline log
        put(b, 101, cut(label, 11)); // version 1's label
        put(b, 136, &uuid_from(0x50));
        put(b, 152, cut(label, 16));
        img
    }
}

/// erofs (blkid's `erofs`): its superblock at 1024, magic 0xE0F5E1E2.
/// Read-only images, never made by load: GNOME OS's /usr slots, KDE Linux's
/// image files (docs/design/gnome-os.md, "dump" 3).  The block size is
/// `1 << blkszbits` (9..=16 here, as the kernel takes), the size `blocks`
/// of it.
pub fn erofs(src: &dyn ByteSource) -> Option<Content> {
    let b = src.read_exact_at(1024, 128)?;
    if le32(&b, 0) != 0xe0f5_e1e2 {
        return None;
    }
    let bits = crate::bytes::u8_at(&b, 12);
    if !(9..=16).contains(&bits) {
        return None;
    }
    let bs = 1u64 << bits;
    let d = Obj::new()
        .set("block_size", bs)
        .set("size_bytes", u64::from(le32(&b, 36)).saturating_mul(bs));
    let u = sub(&b, 48, 16);
    Some(Content {
        kind: "erofs".into(),
        usage: "filesystem",
        uuid: u.iter().any(|&x| x != 0).then(|| uuid(u)),
        label: crate::bytes::label(sub(&b, 64, 16)),
        version: None,
        details: d,
        extra: None,
    })
}

/// A dm-verity hash device's superblock (veritysetup format, blkid's
/// `DM_verity_hash`, USAGE crypto): "verity\0\0" at 0, its version, the
/// UUID, the hash algorithm and the block sizes.  The root hash isn't in
/// it.  GNOME OS's usr-verity partitions hold one.
pub fn verity_hash(src: &dyn ByteSource) -> Option<Content> {
    let b = src.read_exact_at(0, 512)?;
    if sub(&b, 0, 8) != b"verity\0\0" {
        return None;
    }
    let version = le32(&b, 8);
    let d = Obj::new()
        .set("hash_type", le32(&b, 12))
        .set("algorithm", crate::bytes::label(sub(&b, 32, 32)))
        .set("data_block_size", le32(&b, 64))
        .set("hash_block_size", le32(&b, 68))
        .set("data_blocks", le64(&b, 72));
    let u = sub(&b, 16, 16);
    Some(Content {
        kind: "DM_verity_hash".into(),
        usage: "crypto",
        uuid: u.iter().any(|&x| x != 0).then(|| uuid(u)),
        label: None,
        version: Some(version.to_string()),
        details: d,
        extra: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::MemSource;

    /// GNOME OS 51.1-66's /usr and its hash partition, as blkid read them
    /// on gnomeos51 (GN2): erofs, UUID 693ad15f-..., FSSIZE 3476062208 at
    /// 4 KiB blocks; DM_verity_hash, UUID 29793894-..., VERSION 1.
    #[test]
    fn erofs_and_verity_hash() {
        let e = erofs(&MemSource(sample::erofs(848_648, 12, "693ad15f06754e64"))).unwrap();
        assert_eq!(e.kind, "erofs");
        assert_eq!(e.usage, "filesystem");
        let j = e.to_json();
        assert_eq!(
            j.get("size_bytes").and_then(Value::as_u64),
            Some(3_476_062_208)
        );
        assert_eq!(j.get("block_size").and_then(Value::as_u64), Some(4096));
        assert!(erofs(&MemSource(vec![0u8; 4096])).is_none());
        // A block size the kernel doesn't take isn't one.
        assert!(erofs(&MemSource(sample::erofs(1, 30, "x"))).is_none());
        let v = verity_hash(&MemSource(sample::verity_hash())).unwrap();
        assert_eq!(
            (v.kind.as_str(), v.usage, v.version.as_deref()),
            ("DM_verity_hash", "crypto", Some("1"))
        );
        assert_eq!(
            v.to_json().get("algorithm").and_then(Value::as_str),
            Some("sha256")
        );
        assert!(verity_hash(&MemSource(vec![0u8; 4096])).is_none());
    }
    use crate::json::Value;

    #[test]
    fn swap_v2() {
        let c = swap(&MemSource(sample::swap(256, "swap0"))).unwrap();
        assert_eq!(c.kind, "swap");
        assert_eq!(c.version.as_deref(), Some("1"));
        assert_eq!(
            c.uuid.as_deref(),
            Some("c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf")
        );
        assert_eq!(c.label.as_deref(), Some("swap0"));
        let d = c.details.build();
        assert_eq!(
            d.get("size_bytes").and_then(Value::as_u64),
            Some(256 * 4096)
        );
        assert!(d.get("hibernation_image").is_none());
    }

    #[test]
    fn swap_hibernated_and_big_pages() {
        let mut img = sample::swap(256, "");
        img[4086..4096].copy_from_slice(b"S1SUSPEND\0");
        let c = swap(&MemSource(img)).unwrap();
        assert_eq!(
            c.details
                .build()
                .get("hibernation_image")
                .and_then(Value::as_str),
            Some("S1SUSPEND")
        );
        let mut img = vec![0u8; 65536 * 4];
        img[65536 - 10..65536].copy_from_slice(b"SWAPSPACE2");
        img[1028..1032].copy_from_slice(&3u32.to_le_bytes());
        let c = swap(&MemSource(img)).unwrap();
        let d = c.details.build();
        assert_eq!(d.get("page_size").and_then(Value::as_u64), Some(65536));
        assert_eq!(c.uuid, None);
        assert_eq!(c.label, None);
    }

    /// A big-endian machine's swap area, whose header the kernel takes too:
    /// its fields read as the same area's here.
    #[test]
    fn swap_big_endian() {
        for ps in [4096, 65536] {
            let mut img = vec![0u8; 256 * ps];
            img[1024..1052].copy_from_slice(&sample::swap(2, "")[1024..1052]);
            img[1052..1057].copy_from_slice(b"swap0");
            img[1028..1032].copy_from_slice(&255u32.to_le_bytes());
            img[1032..1036].copy_from_slice(&3u32.to_le_bytes());
            img[ps - 10..ps].copy_from_slice(b"SWAPSPACE2");
            let here = swap(&MemSource(img.clone())).unwrap().to_json();
            for field in img[1024..1036].chunks_exact_mut(4) {
                field.reverse();
            }
            let src = MemSource(img);
            let c = swap(&src).unwrap();
            assert!(swap_fits(&src, &c));
            let v = c.to_json();
            assert_eq!(v, here);
            let n = |k: &str| v.get(k).and_then(Value::as_u64);
            assert_eq!(c.version.as_deref(), Some("1"));
            assert_eq!(n("last_page"), Some(255));
            assert_eq!(n("size_bytes"), Some(256 * ps as u64));
            assert_eq!(n("bad_pages"), Some(3));
        }
        // A version that is 1 in neither order reads as before.
        let mut img = sample::swap(256, "");
        img[1024..1028].copy_from_slice(&2u32.to_be_bytes());
        let c = swap(&MemSource(img)).unwrap();
        assert_eq!(c.version.as_deref(), Some("33554432"));
    }

    /// What a disk that was swap has of it is none where the kernel would
    /// refuse it: a GPT's entries for a header, more pages than the disk has.
    #[test]
    fn swap_that_fits_its_disk() {
        let fits = |img: &[u8]| {
            let src = MemSource(img.to_vec());
            swap_fits(&src, &swap(&src).unwrap())
        };
        let with = |version: [u8; 4], last: [u8; 4], pages: usize| {
            let mut img = sample::swap(256, "");
            img[1024..1028].copy_from_slice(&version);
            img[1028..1032].copy_from_slice(&last);
            img.resize(pages * 4096, 0);
            img
        };
        let (le, be) = (u32::to_le_bytes, u32::to_be_bytes);
        assert!(fits(&sample::swap(256, "")));
        for (version, last, pages, ok) in [
            (le(1), le(255), 256, true),
            (le(1), le(255), 1000, true),
            (le(1), le(255), 255, false),
            (le(1), le(0), 256, false),
            (le(0), le(255), 256, false),
            (le(2), le(255), 256, false),
            // A big-endian machine's.
            (be(1), be(255), 256, true),
            (be(1), be(255), 255, false),
            (be(1), be(0), 256, false),
            (be(2), be(255), 256, false),
            // Linux's type GUID, of a GPT's first partition.
            (*b"\xaf\x3d\xc6\x0f", *b"\x83\x84\x72\x47", 256, false),
        ] {
            assert_eq!(
                fits(&with(version, last, pages)),
                ok,
                "{version:?} {last:?} {pages}"
            );
        }
        // A hibernation image's signature stands in for the magic, and the
        // header stays; the ancient v0 has none.
        for (magic, version, ok) in [
            (b"S1SUSPEND\0", 1, true),
            (b"S1SUSPEND\0", 0, false),
            (b"SWAP-SPACE", 0, true),
        ] {
            let mut img = with(le(version), le(255 * version), 256);
            img[4086..4096].copy_from_slice(magic);
            assert_eq!(fits(&img), ok, "{magic:?} {version}");
        }
    }

    #[test]
    fn swap_v1_and_none() {
        let mut img = vec![0u8; 8192];
        img[4086..4096].copy_from_slice(b"SWAP-SPACE");
        img[1052..1056].copy_from_slice(b"junk");
        let c = swap(&MemSource(img)).unwrap();
        assert_eq!(c.version.as_deref(), Some("0"));
        assert_eq!(c.label, None);
        assert!(swap(&MemSource(vec![0u8; 8192])).is_none());
        assert!(swap(&MemSource(vec![0u8; 10])).is_none());
    }

    #[test]
    fn iso() {
        let mut img = vec![0u8; 0x9000];
        let b = &mut img[0x8000..0x8800];
        b[0] = 1;
        b[1..6].copy_from_slice(b"CD001");
        b[8..13].copy_from_slice(b"LINUX");
        b[40..40 + 11].copy_from_slice(b"BKO_RESCUE ");
        b[80..84].copy_from_slice(&1000u32.to_le_bytes());
        b[128..130].copy_from_slice(&2048u16.to_le_bytes());
        b[813..829].copy_from_slice(b"2026110412000000");
        let c = iso9660(&MemSource(img.clone())).unwrap();
        assert_eq!(c.label.as_deref(), Some("BKO_RESCUE"));
        assert_eq!(c.uuid.as_deref(), Some("2026-11-04-12-00-00-00"));
        assert_eq!(
            c.details.build().get("size_bytes").and_then(Value::as_u64),
            Some(2_048_000)
        );
        img[0x8000 + 813] = b' ';
        assert_eq!(iso9660(&MemSource(img.clone())).unwrap().uuid, None);
        img[0x8000] = 2;
        assert!(iso9660(&MemSource(img)).is_none());
    }

    #[test]
    fn jfs_labels_by_version() {
        let mut img = vec![0u8; 0x9000];
        let b = &mut img[0x8000..0x8100];
        b[0..4].copy_from_slice(b"JFS1");
        b[4..8].copy_from_slice(&2u32.to_le_bytes());
        b[8..16].copy_from_slice(&1000u64.to_le_bytes());
        b[16..20].copy_from_slice(&4096u32.to_le_bytes());
        b[24..28].copy_from_slice(&512u32.to_le_bytes());
        b[101..104].copy_from_slice(b"old");
        b[136] = 0x42;
        b[152..155].copy_from_slice(b"new");
        let c = jfs(&MemSource(img.clone())).unwrap();
        assert_eq!(c.label.as_deref(), Some("new"));
        assert!(c.uuid.unwrap().starts_with("42"));
        assert_eq!(
            c.details.build().get("size_bytes").and_then(Value::as_u64),
            Some(512_000)
        );
        img[0x8004] = 1;
        assert_eq!(jfs(&MemSource(img)).unwrap().label.as_deref(), Some("old"));
        assert!(jfs(&MemSource(vec![0u8; 0x9000])).is_none());
    }
}
