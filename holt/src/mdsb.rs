//! Rewriting one field of an md v1.x superblock, for `bko-holt load`'s
//! close stage: Linux 6.18 and later write the array's logical block size
//! at byte 224, which older kernels read as padding that must be zero, and
//! then refuse the member ("does not have a valid v1.2 superblock").  An
//! array made by a newer rescue system's kernel gets the source's value back.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use crate::bytes::{ByteSource, FileSource, le16, le32};
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

/// The superblock's first word; the format's major version, 1, is the second.
const MAGIC: u32 = 0xa92b_4efc;
// Byte offsets of the superblock's fields used here, each 32 bits, little-endian.
const LBS: usize = 224;
pub(crate) const CSUM: usize = 216;
const MAX_DEV: usize = 220;

/// The kernel's `calc_sb_1_csum`: 32-bit words over 256 + 2 * `max_dev` bytes,
/// the checksum field as zero, the carry folded in.  None when `sb` is
/// shorter than that (a `max_dev` too big for the superblock read).
pub(crate) fn csum(sb: &[u8]) -> Option<u32> {
    // autorewritten
    let size = (le32(sb, MAX_DEV) as usize)
        .checked_mul(2)?
        .checked_add(256)?;
    let (words, tail) = sb.get(..size)?.as_chunks::<4>();
    let mut sum: u64 = words
        .iter()
        .map(|&w| u64::from(u32::from_le_bytes(w)))
        .sum();
    sum -= u64::from(le32(sb, CSUM));
    // An odd max_dev leaves 16 bits over; le16 of an empty tail is 0.
    sum += u64::from(le16(tail, 0));
    Some(((sum & 0xffff_ffff) + (sum >> 32)) as u32)
}

/// Sets the field in the superblock at byte `offset` of `dev`.  Ok(true)
/// when it changed, Ok(false) when it already held `value`.  The superblock
/// is read past `dev`'s page cache (`FileSource::open_direct`): md writes it
/// past that cache, where a copy read while the array ran can outlive its
/// stop (a udev worker still holding the member), and writing that one back
/// would give the member an old event count.
///
/// # Errors
///
/// When `dev` can't be opened, read or written, when no md v1 superblock is
/// at `offset`, when its `max_dev` runs past the 4 KiB read, and when its
/// checksum doesn't match (the superblock is then left alone).
pub fn set_logical_block_size(dev: &str, offset: u64, value: u32) -> Result<bool, String> {
    // autorewritten
    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dev)
        .map_err(|e| format!("{dev}: {e}"))?;
    let mut sb = FileSource::open_direct(Path::new(dev))
        .map_err(|e| format!("{dev}: {e}"))?
        .read_exact_at(offset, 4096)
        .ok_or_else(|| format!("{dev}: the superblock at byte {offset} can't be read"))?;
    if le32(&sb, 0) != MAGIC || le32(&sb, 4) != 1 {
        return Err(format!("{dev}: no md v1 superblock at byte {offset}"));
    }
    let checksum = |sb: &[u8]| {
        csum(sb).ok_or_else(|| format!("{dev}: max_dev {} is too big", le32(sb, MAX_DEV)))
    };
    if checksum(&sb)? != le32(&sb, CSUM) {
        return Err(format!(
            "{dev}: the superblock's checksum doesn't match; left alone"
        ));
    }
    if le32(&sb, LBS) == value {
        return Ok(false);
    }
    sb[LBS..LBS + 4].copy_from_slice(&value.to_le_bytes());
    // max_dev is unchanged, so this can't fail where the check above didn't.
    let sum = checksum(&sb)?;
    sb[CSUM..CSUM + 4].copy_from_slice(&sum.to_le_bytes());
    f.seek(SeekFrom::Start(offset))
        .and_then(|_| f.write_all(&sb))
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("{dev}: writing the superblock: {e}"))?;
    Ok(true)
}

/// `bko-holt md-lbs DEV OFFSET VALUE`, run by load's close stage.  Exit
/// status 0 when the field holds VALUE (a line on stdout says so only when it
/// had to be set), 1 when it couldn't be set, 2 for wrong arguments.
pub fn main(args: &[String]) -> u8 {
    // autoreviewed: original kept
    let [dev, off, val] = args else {
        eprintln!("usage: bko-holt md-lbs DEV SUPERBLOCK_OFFSET VALUE");
        return 2;
    };
    let (Ok(off), Ok(val)) = (off.parse::<u64>(), val.parse::<u32>()) else {
        eprintln!("bko-holt md-lbs: OFFSET and VALUE are numbers");
        return 2;
    };
    match set_logical_block_size(dev, off, val) {
        Ok(true) => {
            println!("{dev}: md superblock's logical block size set to {val}");
            0
        }
        Ok(false) => 0,
        Err(e) => {
            eprintln!("bko-holt md-lbs: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_and_rewrite() {
        // A superblock as Linux 7.0 left one (debian13-stack's restored md1):
        // max_dev 128, logical block size 512.
        let mut sb = vec![0u8; 4096];
        sb[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        sb[4..8].copy_from_slice(&1u32.to_le_bytes());
        sb[MAX_DEV..MAX_DEV + 4].copy_from_slice(&128u32.to_le_bytes());
        sb[LBS..LBS + 4].copy_from_slice(&512u32.to_le_bytes());
        sb[256..258].copy_from_slice(&0u16.to_le_bytes());
        sb[258..260].copy_from_slice(&1u16.to_le_bytes());
        let c = csum(&sb).unwrap();
        sb[CSUM..CSUM + 4].copy_from_slice(&c.to_le_bytes());
        let path = std::env::temp_dir().join(format!("bko-holt-mdsb-{}", std::process::id()));
        let mut img = vec![0u8; 4096];
        img.extend_from_slice(&sb);
        std::fs::write(&path, &img).unwrap();
        let p = path.to_str().unwrap();
        assert_eq!(set_logical_block_size(p, 4096, 0), Ok(true));
        let after = std::fs::read(&path).unwrap();
        let sb2 = &after[4096..];
        assert_eq!(le32(sb2, LBS), 0);
        assert_eq!(csum(sb2), Some(le32(sb2, CSUM)));
        assert_eq!(set_logical_block_size(p, 4096, 0), Ok(false));
        assert!(
            set_logical_block_size(p, 0, 0)
                .unwrap_err()
                .contains("no md v1 superblock")
        );
        std::fs::remove_file(&path).unwrap();
    }

    /// A superblock changed behind the member's page cache (md's own writes
    /// pass it) is the one md-lbs changes, not the cached one.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "root only: a loop device"]
    fn superblock_read_past_the_cache() {
        use std::os::unix::fs::FileExt;
        const EVENTS: usize = 200;
        let sb = |events: u32| {
            let mut sb = vec![0u8; 4096];
            sb[0..4].copy_from_slice(&MAGIC.to_le_bytes());
            sb[4..8].copy_from_slice(&1u32.to_le_bytes());
            sb[EVENTS..EVENTS + 4].copy_from_slice(&events.to_le_bytes());
            sb[MAX_DEV..MAX_DEV + 4].copy_from_slice(&128u32.to_le_bytes());
            sb[LBS..LBS + 4].copy_from_slice(&512u32.to_le_bytes());
            let c = csum(&sb).unwrap();
            sb[CSUM..CSUM + 4].copy_from_slice(&c.to_le_bytes());
            sb
        };
        let dir = crate::testutil::TempDir::new("mdsb-cache");
        let path = dir.path().join("img");
        let mut img = vec![0u8; 2 << 20];
        img[4096..8192].copy_from_slice(&sb(5));
        std::fs::write(&path, &img).unwrap();
        let l = crate::testutil::Loop::new(&path);
        // Held open, its cache is kept.
        let held = std::fs::File::open(&l.0).unwrap();
        let cached = || {
            let mut b = vec![0u8; 4096];
            held.read_exact_at(&mut b, 4096).unwrap();
            le32(&b, EVENTS)
        };
        assert_eq!(cached(), 5);
        // The image file is the disk: a write to it passes the loop's cache.
        let f = OpenOptions::new().write(true).open(&path).unwrap();
        f.write_all_at(&sb(9), 4096).unwrap();
        f.sync_all().unwrap();
        assert_eq!(cached(), 5, "the cache isn't stale: nothing tested");
        assert_eq!(set_logical_block_size(&l.0, 4096, 0), Ok(true));
        let after = std::fs::read(&path).unwrap();
        let after = &after[4096..8192];
        assert_eq!((le32(after, EVENTS), le32(after, LBS)), (9, 0));
    }

    #[test]
    fn checksum_out_of_bounds_is_none() {
        // RustAudit1 H2-04: a max_dev past the slice, or a short slice, is
        // None and not an index panic.
        let mut sb = vec![0u8; 4096];
        sb[MAX_DEV..MAX_DEV + 4].copy_from_slice(&1920u32.to_le_bytes());
        assert!(csum(&sb).is_some());
        sb[MAX_DEV..MAX_DEV + 4].copy_from_slice(&1921u32.to_le_bytes());
        assert_eq!(csum(&sb), None);
        sb[MAX_DEV..MAX_DEV + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(csum(&sb), None);
        assert_eq!(csum(&[]), None);
        assert_eq!(csum(&[0u8; 100]), None);
        // An odd word count ends on the 16-bit tail, as the kernel's does.
        let mut sb = vec![0u8; 258];
        sb[MAX_DEV..MAX_DEV + 4].copy_from_slice(&1u32.to_le_bytes());
        sb[256..258].copy_from_slice(&7u16.to_le_bytes());
        assert_eq!(csum(&sb), Some(1 + 7));
    }
}
