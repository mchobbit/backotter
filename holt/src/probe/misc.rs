//! Swap areas (and hibernation images in them), ISO9660, JFS, erofs and
//! dm-verity's hash devices.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, be32, is_zero, label, le16, le32, le64, sub, u8_at, uuid};
use crate::json::Obj;

/// Page sizes a Linux swap header may be built for.
const PAGE_SIZES: [u64; 4] = [4096, 8192, 16384, 65536];

/// What a hibernation image puts in place of the magic of the swap area it
/// is in, whose header stays.
const HIBERNATED: [&str; 4] = ["S1SUSPEND", "S2SUSPEND", "ULSUSPEND", "LINHIB0001"];

/// How to read the numbers of the swap header H: a version 1 in the other
/// byte order (a big-endian machine's `mkswap`) makes it one in that order,
/// as for the kernel.
fn header_reader(h: &[u8]) -> fn(&[u8], usize) -> u32 {
    if be32(h, 0) == 1 { be32 } else { le32 }
}

pub fn swap(src: &dyn ByteSource) -> Option<Content> {
    PAGE_SIZES.into_iter().find_map(|page_size| {
        let magic = src.read_exact_at(page_size - 10, 10)?;
        swap_with(src, page_size, &magic)
    })
}

/// The swap area on SRC, if MAGIC, the end of its first page of `PAGE_SIZE`
/// bytes, is that of one.
fn swap_with(src: &dyn ByteSource, page_size: u64, magic: &[u8]) -> Option<Content> {
    // autorewritten
    let hibernated = HIBERNATED
        .into_iter()
        .find(|signature| magic.starts_with(signature.as_bytes()));
    // The ancient v0 has no header, so no UUID and label either.
    let v0 = magic == b"SWAP-SPACE";
    if !v0 && magic != b"SWAPSPACE2" && hibernated.is_none() {
        return None;
    }

    let h = src.read_at(1024, 512);
    let number = if v0 { le32 } else { header_reader(&h) };
    let last_page = u64::from(number(&h, 4));
    let id = sub(&h, 12, 16);
    Some(Content {
        kind: "swap".into(),
        usage: "other",
        uuid: (!v0 && !is_zero(id)).then(|| uuid(id)),
        label: if v0 { None } else { label(sub(&h, 28, 16)) },
        // blkid's VERSION is the header's own version field (1), not the
        // "2" in the magic.
        version: Some(if v0 { 0 } else { number(&h, 0) }.to_string()),
        details: Obj::new()
            .set("page_size", page_size)
            .set("last_page", last_page)
            .set("size_bytes", (last_page + 1) * page_size)
            .set("bad_pages", number(&h, 8))
            .set_some("hibernation_image", hibernated),
        extra: None,
    })
}

/// Whether the swap area C, which `swap` found on SRC, a disk or array as a
/// whole, can be one still: its header is version 1, in either byte order,
/// and counts no more pages than SRC has, or the kernel refuses it
/// (mm/swapfile.c, `read_swap_header`).  A GPT written over one made for
/// 64 KiB pages leaves its magic, and has entries where its header was.
pub fn swap_fits(src: &dyn ByteSource, c: &Content) -> bool {
    // autorewritten
    let Some(page_size) = c.to_json().get_u64("page_size") else {
        return false;
    };
    // The ancient v0 has no header to check.
    if src.read_at(page_size.saturating_sub(10), 10) == b"SWAP-SPACE" {
        return true;
    }
    let h = src.read_at(1024, 8);
    let number = header_reader(&h);
    let (version, last_page) = (number(&h, 0), u64::from(number(&h, 4)));
    let pages = src.size().checked_div(page_size).unwrap_or(0);
    version == 1 && last_page > 0 && last_page < pages
}

pub fn iso9660(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let b = src.read_exact_at(0x8000, 2048)?;
    // Type 1: the primary volume descriptor.
    if sub(&b, 0, 6) != b"\x01CD001" {
        return None;
    }
    let blocks = u64::from(le32(&b, 80));
    let block_size = u64::from(le16(&b, 128));
    let created = sub(&b, 813, 16);
    Some(Content {
        kind: "iso9660".into(),
        usage: "filesystem",
        uuid: iso9660_uuid(created),
        label: label(sub(&b, 40, 32)),
        version: None,
        details: Obj::new()
            .set("system_id", label(sub(&b, 8, 32)))
            .set("publisher", label(sub(&b, 318, 128)))
            .set("size_bytes", blocks * block_size)
            .set("creation_time", label(created)),
        extra: None,
    })
}

/// blkid's UUID for ISO9660 is the creation time, year to hundredths of a
/// second, with dashes: digits only, and not all of them 0 (no time set).
fn iso9660_uuid(created: &[u8]) -> Option<String> {
    let digits = std::str::from_utf8(created).ok()?;
    if !digits.bytes().all(|c| c.is_ascii_digit()) || digits.bytes().all(|c| c == b'0') {
        return None;
    }
    let parts = [0..4, 4..6, 6..8, 8..10, 10..12, 12..14, 14..16];
    Some(parts.map(|part| &digits[part]).join("-"))
}

/// The superblock's flag for a log inside the filesystem.
const JFS_INLINE_LOG: u32 = 0x0000_0800;

pub fn jfs(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let b = src.read_exact_at(0x8000, 256)?;
    if sub(&b, 0, 4) != b"JFS1" {
        return None;
    }
    let version = le32(&b, 4);
    // Version 1's label is in an older, shorter field.
    let name = if version == 1 {
        sub(&b, 101, 11)
    } else {
        sub(&b, 152, 16)
    };
    let inline_log = le32(&b, 36) & JFS_INLINE_LOG != 0;
    let log_device = le32(&b, 64);
    Some(Content {
        kind: "jfs".into(),
        usage: "filesystem",
        uuid: Some(uuid(sub(&b, 136, 16))),
        label: label(name),
        version: Some(version.to_string()),
        details: Obj::new()
            .set("block_size", le32(&b, 16))
            // A damaged count overflows here in a debug build (H2-03): d9.rs
            // and testvm/og2/known.tsv know the line by its text.
            .set("size_bytes", le64(&b, 8) * u64::from(le32(&b, 24)))
            .set("external_log", !inline_log && log_device != 0),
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
    // autorewritten
    let b = src.read_exact_at(1024, 128)?;
    let block_bits = u8_at(&b, 12);
    if le32(&b, 0) != 0xe0f5_e1e2 || !(9..=16).contains(&block_bits) {
        return None;
    }
    let block_size = 1u64 << block_bits;
    let blocks = u64::from(le32(&b, 36));
    let id = sub(&b, 48, 16);
    Some(Content {
        kind: "erofs".into(),
        usage: "filesystem",
        uuid: (!is_zero(id)).then(|| uuid(id)),
        label: label(sub(&b, 64, 16)),
        version: None,
        details: Obj::new()
            .set("block_size", block_size)
            .set("size_bytes", blocks.saturating_mul(block_size)),
        extra: None,
    })
}

/// A dm-verity hash device's superblock (veritysetup format, blkid's
/// `DM_verity_hash`, USAGE crypto): "verity\0\0" at 0, its version, the
/// UUID, the hash algorithm and the block sizes.  The root hash isn't in
/// it.  GNOME OS's usr-verity partitions hold one.
pub fn verity_hash(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let b = src.read_exact_at(0, 512)?;
    if sub(&b, 0, 8) != b"verity\0\0" {
        return None;
    }
    let id = sub(&b, 16, 16);
    Some(Content {
        kind: "DM_verity_hash".into(),
        usage: "crypto",
        uuid: (!is_zero(id)).then(|| uuid(id)),
        label: None,
        version: Some(le32(&b, 8).to_string()),
        details: Obj::new()
            .set("hash_type", le32(&b, 12))
            .set("algorithm", label(sub(&b, 32, 32)))
            .set("data_block_size", le32(&b, 64))
            .set("hash_block_size", le32(&b, 68))
            .set("data_blocks", le64(&b, 72)),
        extra: None,
    })
}

#[cfg(test)]
mod tests {
    use super::{Content, erofs, iso9660, jfs, sample, swap, swap_fits, verity_hash};
    use crate::bytes::{ByteSource, MemSource};
    use crate::json::Obj;
    use std::cell::RefCell;
    use std::ops::Range;

    type Probe = fn(&dyn ByteSource) -> Option<Content>;

    /// All that PROBE finds in IMG, as the dump has it.
    fn found(probe: Probe, img: &[u8]) -> Option<String> {
        let c = probe(&MemSource(img.to_vec()))?;
        assert!(c.extra.is_none());
        Some(c.to_json().compact())
    }

    #[track_caller]
    fn check(probe: Probe, img: &[u8], expected: &str) {
        assert_eq!(found(probe, img).as_deref(), Some(expected));
    }

    fn put(img: &mut [u8], at: usize, bytes: &[u8]) {
        img[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// IMG with BYTES at AT.
    fn with(mut img: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
        put(&mut img, at, bytes);
        img
    }

    /// A disk that notes what is asked of it.  A read ends where it comes to
    /// the bytes BAD, which can't be read.
    struct Disk {
        img: Vec<u8>,
        bad: Range<usize>,
        asked: RefCell<Vec<(u64, usize)>>,
    }

    /// What `Disk` notes when it is asked its size.
    const SIZE: (u64, usize) = (0, 0);

    impl Disk {
        fn new(img: Vec<u8>) -> Self {
            Self {
                bad: 0..0,
                img,
                asked: RefCell::default(),
            }
        }
    }

    impl ByteSource for Disk {
        fn size(&self) -> u64 {
            self.asked.borrow_mut().push(SIZE);
            self.img.len() as u64
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.asked.borrow_mut().push((offset, len));
            let start = self.img.len().min(usize::try_from(offset).unwrap());
            let mut end = self.img.len().min(start + len);
            if start < self.bad.end && end > self.bad.start {
                end = start.max(self.bad.start);
            }
            self.img[start..end].to_vec()
        }
    }

    /// A swap area for pages of `PAGE_SIZE` bytes, on a disk of 64 KiB, with
    /// MAGIC, the numbers VERSION, last page 7 and 3 bad pages, no UUID and
    /// the label "old".
    fn swap_area(page_size: usize, magic: &[u8], version: u32) -> Vec<u8> {
        let mut img = vec![0; 65536];
        put(&mut img, 1024, &version.to_le_bytes());
        put(&mut img, 1028, &7u32.to_le_bytes());
        put(&mut img, 1032, &3u32.to_le_bytes());
        put(&mut img, 1052, b"old");
        put(&mut img, page_size - 10, magic);
        img
    }

    /// The same area as a machine of the other byte order writes it.
    fn other_endian(mut img: Vec<u8>) -> Vec<u8> {
        for number in img[1024..1036].chunks_exact_mut(4) {
            number.reverse();
        }
        img
    }

    #[test]
    fn swap_from_mkswap() {
        // autorewritten
        check(
            swap,
            &sample::swap(256, "swap0"),
            r#"{"type":"swap","usage":"other","uuid":"c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf","label":"swap0","version":"1","page_size":4096,"last_page":255,"size_bytes":1048576,"bad_pages":0}"#,
        );
        // The label's field is 16 bytes.
        let c = swap(&MemSource(sample::swap(1, "0123456789abcdefg"))).unwrap();
        assert_eq!(c.label.as_deref(), Some("0123456789abcdef"));
        // The most pages a header can tell of.
        let img = with(sample::swap(1, ""), 1028, &[0xff; 4]);
        let c = swap(&MemSource(img)).unwrap().to_json();
        assert_eq!(c.get_u64("size_bytes"), Some(4096 << 32));
    }

    /// The first page ends with the magic, whatever the page size; a
    /// big-endian machine's numbers read as the same area's here do.
    #[test]
    fn swap_of_every_page_size_and_byte_order() {
        // autorewritten
        for page_size in [4096, 8192, 16384, 65536] {
            let img = swap_area(page_size, b"SWAPSPACE2", 1);
            let expected = format!(
                r#"{{"type":"swap","usage":"other","uuid":null,"label":"old","version":"1","page_size":{page_size},"last_page":7,"size_bytes":{},"bad_pages":3}}"#,
                8 * page_size
            );
            check(swap, &img, &expected);
            check(swap, &other_endian(img), &expected);
        }
        // Not a page size Linux has swap for.
        assert_eq!(found(swap, &swap_area(32768, b"SWAPSPACE2", 1)), None);
        // A version that is 1 in neither order reads as little-endian.
        let img = other_endian(swap_area(4096, b"SWAPSPACE2", 2));
        let c = swap(&MemSource(img)).unwrap();
        assert_eq!(c.version.as_deref(), Some("33554432"));
        // The version alone tells the order, not a last page of 1 << 24.
        let img = with(swap_area(4096, b"SWAPSPACE2", 1), 1028, &[0, 0, 0, 1]);
        let c = swap(&MemSource(img)).unwrap().to_json();
        assert_eq!(c.get_u64("last_page"), Some(1 << 24));
    }

    #[test]
    fn swap_with_a_hibernation_image() {
        // autorewritten
        for (magic, signature) in [
            (b"S1SUSPEND\0", "S1SUSPEND"),
            (b"S2SUSPEND\0", "S2SUSPEND"),
            (b"ULSUSPEND\0", "ULSUSPEND"),
            // Only the signature's own nine bytes count.
            (b"S1SUSPENDx", "S1SUSPEND"),
            (b"LINHIB0001", "LINHIB0001"),
        ] {
            check(
                swap,
                &with(sample::swap(2, "swap0"), 4086, magic),
                &format!(
                    r#"{{"type":"swap","usage":"other","uuid":"c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf","label":"swap0","version":"1","page_size":4096,"last_page":1,"size_bytes":8192,"bad_pages":0,"hibernation_image":"{signature}"}}"#
                ),
            );
        }
        for not_one in [
            b"S1SUSPENSE",
            b"S2SUSPENSE",
            b"ULSUSPENSE",
            b"S3SUSPEND\0",
            b"LINHIB0002",
            b"SWAPSPACE3",
            b"SWAP-SPACX",
        ] {
            let img = with(sample::swap(2, ""), 4086, not_one);
            assert_eq!(found(swap, &img), None, "{not_one:?}");
        }
    }

    /// The ancient v0 has no header: what lies there is no UUID, label or
    /// version, nor does it tell the byte order.
    #[test]
    fn swap_v0() {
        let mut img = sample::swap(2, "junk");
        put(&mut img, 1024, &1u32.to_be_bytes());
        put(&mut img, 4086, b"SWAP-SPACE");
        check(
            swap,
            &img,
            r#"{"type":"swap","usage":"other","uuid":null,"label":null,"version":"0","page_size":4096,"last_page":1,"size_bytes":8192,"bad_pages":0}"#,
        );
    }

    /// It reads no more than it needs, the smallest page size first, and a
    /// read that fails doesn't end the search.
    #[test]
    fn swap_reads() {
        // autorewritten
        let magic_reads = [(4086, 10), (8182, 10), (16374, 10), (65526, 10)];
        let disk = Disk::new(vec![0; 65536]);
        assert!(swap(&disk).is_none());
        assert_eq!(*disk.asked.borrow(), magic_reads);

        let disk = Disk::new(vec![0; 10]);
        assert!(swap(&disk).is_none());
        assert_eq!(*disk.asked.borrow(), magic_reads);

        for magic in [b"SWAPSPACE2", b"SWAP-SPACE"] {
            // An older area's magic for larger pages may be left behind it.
            let img = with(swap_area(8192, magic, 1), 65526, b"SWAPSPACE2");
            let disk = Disk::new(img);
            let c = swap(&disk).unwrap().to_json();
            assert_eq!(c.get_u64("page_size"), Some(8192));
            assert_eq!(*disk.asked.borrow(), [(4086, 10), (8182, 10), (1024, 512)]);
        }
    }

    /// A header cut short by a bad sector: what can't be read is 0 or none.
    #[test]
    fn swap_with_an_unreadable_header() {
        // autorewritten
        let area = |readable: usize| {
            let mut disk = Disk::new(sample::swap(8, "swap0"));
            disk.bad = 1024 + readable..1536;
            let c = swap(&disk).unwrap();
            let last_page = c.to_json().get_u64("last_page").unwrap();
            (c.version.unwrap(), last_page, c.uuid.is_some(), c.label)
        };
        assert_eq!(area(0), ("0".into(), 0, false, None));
        assert_eq!(area(7), ("1".into(), 0, false, None));
        assert_eq!(area(27), ("1".into(), 7, false, None));
        assert_eq!(area(43), ("1".into(), 7, true, None));
        assert_eq!(area(44), ("1".into(), 7, true, Some("swap0".into())));
    }

    /// What a disk that was swap has of it is none where the kernel would
    /// refuse it: a GPT's entries for a header, more pages than the disk has.
    #[test]
    fn swap_that_fits_its_disk() {
        // autorewritten
        let fits = |img: Vec<u8>| {
            let src = MemSource(img);
            swap_fits(&src, &swap(&src).unwrap())
        };
        let area = |version: [u8; 4], last: [u8; 4], size: usize| {
            let mut img = sample::swap(256, "");
            put(&mut img, 1024, &version);
            put(&mut img, 1028, &last);
            img.resize(size, 0);
            img
        };
        let (le, be) = (u32::to_le_bytes, u32::to_be_bytes);
        assert!(fits(sample::swap(256, "")));
        for (version, last, size, ok) in [
            (le(1), le(255), 256 * 4096, true),
            (le(1), le(255), 1000 * 4096, true),
            (le(1), le(255), 256 * 4096 - 1, false),
            (le(1), le(255), 255 * 4096, false),
            (le(1), le(1), 256 * 4096, true),
            (le(1), le(0), 256 * 4096, false),
            (le(0), le(255), 256 * 4096, false),
            (le(2), le(255), 256 * 4096, false),
            // A big-endian machine's.
            (be(1), be(255), 256 * 4096, true),
            (be(1), be(255), 255 * 4096, false),
            (be(1), be(0), 256 * 4096, false),
            (be(2), be(255), 256 * 4096, false),
            // Linux's type GUID, of a GPT's first partition.
            (
                *b"\xaf\x3d\xc6\x0f",
                *b"\x83\x84\x72\x47",
                256 * 4096,
                false,
            ),
        ] {
            let fit = fits(area(version, last, size));
            assert_eq!(fit, ok, "{version:?} {last:?} {size}");
        }
        // The disk is counted in the area's own pages: last page 7 is one
        // too many for 64 KiB in pages of 16 KiB.
        assert!(fits(swap_area(8192, b"SWAPSPACE2", 1)));
        assert!(!fits(swap_area(16384, b"SWAPSPACE2", 1)));
        for page_size in [4096, 65536] {
            let mut img = swap_area(page_size, b"SWAPSPACE2", 1);
            img.resize(8 * page_size, 0);
            assert!(fits(other_endian(img)));
        }
        // A hibernation image's signature stands in for the magic, and the
        // header stays; the ancient v0 has none, and fits any disk.
        for (magic, version, last, ok) in [
            (b"S1SUSPEND\0", 1, 255, true),
            (b"S1SUSPEND\0", 0, 0, false),
            (b"SWAP-SPACE", 0, 0, true),
            (b"SWAP-SPACE", 7, 1000, true),
        ] {
            let img = with(area(le(version), le(last), 256 * 4096), 4086, magic);
            assert_eq!(fits(img), ok, "{magic:?} {version}");
        }
    }

    /// The page size is the only thing taken from what was found, and may be
    /// anything; the rest is read again.
    #[test]
    fn swap_fits_reads_the_disk_again() {
        // autorewritten
        let found = |details| Content {
            kind: "swap".into(),
            usage: "other",
            uuid: None,
            label: None,
            version: Some("0".into()),
            details,
            extra: None,
        };
        let page_size = |n: u64| found(Obj::new().set("page_size", n));

        let disk = Disk::new(sample::swap(256, ""));
        assert!(swap_fits(&disk, &page_size(4096)));
        assert_eq!(*disk.asked.borrow(), [(4086, 10), (1024, 8), SIZE]);

        let disk = Disk::new(with(sample::swap(256, ""), 4086, b"SWAP-SPACE"));
        assert!(swap_fits(&disk, &page_size(4096)));
        assert_eq!(*disk.asked.borrow(), [(4086, 10)]);

        let disk = Disk::new(sample::swap(256, ""));
        assert!(!swap_fits(&disk, &found(Obj::new())));
        assert!(!swap_fits(
            &disk,
            &found(Obj::new().set("page_size", "4096"))
        ));
        assert!(disk.asked.borrow().is_empty());
        // No pages of no bytes.
        assert!(!swap_fits(&disk, &page_size(0)));
        assert!(swap_fits(&disk, &page_size(9)));

        // The area is gone from the disk since.
        let disk = Disk::new(vec![0; 256 * 4096]);
        assert!(!swap_fits(&disk, &page_size(4096)));
    }

    /// An image as short as one may be: it ends with its volume descriptor.
    fn iso_image() -> Vec<u8> {
        // autorewritten
        let mut img = vec![0; 0x8000 + 2048];
        let b = &mut img[0x8000..];
        put(b, 0, b"\x01CD001");
        put(b, 8, b"LINUX                          !");
        put(b, 40, b"BKO_RESCUE                     !not its label");
        put(b, 80, &1000u32.to_le_bytes());
        put(b, 128, &2048u16.to_le_bytes());
        put(b, 318, &[b'p'; 129]);
        // Its 17th byte is the time zone.
        put(b, 813, b"20261104123456784");
        img
    }

    #[test]
    fn iso() {
        // autorewritten
        let publisher = "p".repeat(128);
        check(
            iso9660,
            &iso_image(),
            &format!(
                r#"{{"type":"iso9660","usage":"filesystem","uuid":"2026-11-04-12-34-56-78","label":"BKO_RESCUE                     !","version":null,"system_id":"LINUX                          !","publisher":"{publisher}","size_bytes":2048000,"creation_time":"2026110412345678"}}"#
            ),
        );
        // Fields left empty, and the largest size there can be.
        let mut img = iso_image();
        put(&mut img, 0x8000 + 8, &[b' '; 64]);
        put(&mut img, 0x8000 + 40, b" BKO ");
        put(&mut img, 0x8000 + 80, &[0xff; 4]);
        put(&mut img, 0x8000 + 128, &[0xff; 2]);
        put(&mut img, 0x8000 + 318, &[0; 128]);
        put(&mut img, 0x8000 + 813, &[0; 16]);
        check(
            iso9660,
            &img,
            r#"{"type":"iso9660","usage":"filesystem","uuid":null,"label":" BKO","version":null,"system_id":null,"publisher":null,"size_bytes":281470681677825,"creation_time":null}"#,
        );
    }

    #[test]
    fn iso_uuid_is_a_creation_time_in_digits() {
        // autorewritten
        for (created, uuid) in [
            // blkid doesn't ask whether there is such a day.
            (b"2026991200000000", Some("2026-99-12-00-00-00-00")),
            (b"0000000000000001", Some("0000-00-00-00-00-00-01")),
            (b"0000000000000000", None),
            (b" 026110412000000", None),
            (b"202611041200000x", None),
            (b"20261104120000\xc3\xa9", None),
            (b"20261104120000\xff0", None),
        ] {
            let img = with(iso_image(), 0x8000 + 813, created);
            let c = iso9660(&MemSource(img)).unwrap();
            assert_eq!(c.uuid.as_deref(), uuid);
            let text = String::from_utf8_lossy(created);
            assert_eq!(c.to_json().get_str("creation_time"), Some(&*text));
        }
    }

    #[test]
    fn jfs_from_mkfs() {
        // autorewritten
        check(
            jfs,
            &sample::jfs(1, "root"),
            r#"{"type":"jfs","usage":"filesystem","uuid":"50515253-5455-5657-5859-5a5b5c5d5e5f","label":"root","version":"1","block_size":4096,"size_bytes":134217728,"external_log":false}"#,
        );
        // Without a UUID it has one of zeros.
        let img = with(sample::jfs(2, ""), 0x8000 + 136, &[0; 16]);
        check(
            jfs,
            &img,
            r#"{"type":"jfs","usage":"filesystem","uuid":"00000000-0000-0000-0000-000000000000","label":null,"version":"2","block_size":4096,"size_bytes":134217728,"external_log":false}"#,
        );
    }

    #[test]
    fn jfs_labels_by_version() {
        // autorewritten
        for (version, label) in [
            (0, "0123456789abcdef"),
            (1, "0123456789a"),
            (2, "0123456789abcdef"),
            (3, "0123456789abcdef"),
        ] {
            // Both fields full, and more bytes behind them.
            let mut img = sample::jfs(version, "");
            put(&mut img, 0x8000 + 101, b"0123456789abcdefg");
            put(&mut img, 0x8000 + 152, b"0123456789abcdefg");
            let c = jfs(&MemSource(img)).unwrap();
            assert_eq!(c.version, Some(version.to_string()));
            assert_eq!(c.label.as_deref(), Some(label), "version {version}");
        }
        for (version, label) in [(1, "old"), (2, "new")] {
            let mut img = sample::jfs(version, "");
            put(&mut img, 0x8000 + 101, b"old");
            put(&mut img, 0x8000 + 152, b"new");
            let c = jfs(&MemSource(img)).unwrap();
            assert_eq!(c.label.as_deref(), Some(label));
        }
    }

    /// The log is elsewhere when it isn't inline and its device is named.
    #[test]
    fn jfs_external_log() {
        // autorewritten
        for (flags, device, external) in [
            (0x0800u32, 0u32, false),
            (0x0800, 0x801, false),
            (0xffff_ffff, 0x801, false),
            (0, 0, false),
            (0, 1, true),
            (0, 1 << 24, true),
            (0xffff_f7ff, 0x801, true),
        ] {
            let mut img = sample::jfs(2, "");
            put(&mut img, 0x8000 + 36, &flags.to_le_bytes());
            put(&mut img, 0x8000 + 64, &device.to_le_bytes());
            let c = jfs(&MemSource(img)).unwrap().to_json();
            let got = c.get_bool("external_log");
            assert_eq!(got, Some(external), "{flags:#x} {device:#x}");
        }
    }

    /// GNOME OS 51.1-66's /usr, as blkid read it on gnomeos51 (GN2): UUID
    /// 693ad15f-..., FSSIZE 3476062208 at 4 KiB blocks.  (The sample takes
    /// its UUID as text.)
    #[test]
    fn erofs_image() {
        let mut img = sample::erofs(848_648, 12, "693ad15f06754e64 and more");
        put(&mut img, 1024 + 64, b"0123456789abcdefg");
        check(
            erofs,
            &img,
            r#"{"type":"erofs","usage":"filesystem","uuid":"36393361-6431-3566-3036-373534653634","label":"0123456789abcdef","version":null,"block_size":4096,"size_bytes":3476062208}"#,
        );
    }

    #[test]
    fn erofs_block_sizes() {
        // autorewritten
        for (bits, size) in [(9, 512), (16, 65536)] {
            check(
                erofs,
                &with(sample::erofs(u32::MAX, bits, ""), 1024 + 64, b"usr"),
                &format!(
                    r#"{{"type":"erofs","usage":"filesystem","uuid":null,"label":"usr","version":null,"block_size":{size},"size_bytes":{}}}"#,
                    u64::from(u32::MAX) * size
                ),
            );
        }
        // A block size the kernel doesn't take isn't one.
        for bits in [0, 8, 17, 30, 64, 255] {
            assert_eq!(found(erofs, &sample::erofs(1, bits, "x")), None, "{bits}");
        }
    }

    /// The hash partition of the /usr in `erofs_image`: `DM_verity_hash`,
    /// VERSION 1.
    #[test]
    fn verity_hash_device() {
        // autorewritten
        check(
            verity_hash,
            &sample::verity_hash(),
            r#"{"type":"DM_verity_hash","usage":"crypto","uuid":"292a2b2c-2d2e-2f30-3132-333435363738","label":null,"version":"1","hash_type":1,"algorithm":"sha256","data_block_size":4096,"hash_block_size":4096,"data_blocks":848648}"#,
        );
        // Every field with a value of its own.
        let mut img = sample::verity_hash();
        put(&mut img, 8, &2u32.to_le_bytes());
        put(&mut img, 12, &0u32.to_le_bytes());
        put(&mut img, 16, &[0; 16]);
        put(&mut img, 32, &[b'a'; 33]);
        put(&mut img, 64, &3u32.to_le_bytes());
        put(&mut img, 68, &5u32.to_le_bytes());
        put(&mut img, 72, &(1u64 << 40).to_le_bytes());
        check(
            verity_hash,
            &img,
            r#"{"type":"DM_verity_hash","usage":"crypto","uuid":null,"label":null,"version":"2","hash_type":0,"algorithm":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","data_block_size":3,"hash_block_size":5,"data_blocks":1099511627776}"#,
        );
        put(&mut img, 32, &[0; 32]);
        let c = verity_hash(&MemSource(img)).unwrap().to_json();
        assert!(c.get("algorithm").unwrap().is_null());
    }

    /// Each superblock is known by every byte of its magic, and has to be
    /// there whole, in one read.
    #[test]
    fn magic_and_length() {
        // autorewritten
        let probes: [(Probe, Vec<u8>, usize, usize, usize); 4] = [
            (iso9660, iso_image(), 0x8000, 6, 2048),
            (jfs, sample::jfs(1, ""), 0x8000, 4, 256),
            (erofs, sample::erofs(1, 12, ""), 1024, 4, 128),
            (verity_hash, sample::verity_hash(), 0, 8, 512),
        ];
        for (probe, img, at, magic_len, len) in probes {
            for i in at..at + magic_len {
                let mut damaged = img.clone();
                damaged[i] ^= 2;
                assert_eq!(found(probe, &damaged), None, "byte {i}");
            }
            assert_eq!(found(probe, &vec![0; img.len()]), None);

            let mut disk = Disk::new(img);
            disk.bad = at + len..usize::MAX;
            assert!(probe(&disk).is_some());
            disk.bad.start -= 1;
            assert!(probe(&disk).is_none());
            assert_eq!(*disk.asked.borrow(), [(at as u64, len); 2]);
        }
    }
}
