//! `bko-holt ufs-id [--may-fail] DEV ID`: gives the UFS on DEV (unmounted)
//! the ID, 16 hexadecimal digits, that GEOM names it by: /dev/ufsid/ID, which
//! an fstab line may mount it from (pfSense's and older installers' do, a
//! user's own may).  newfs(8) makes a new one each time, and no `FreeBSD` tool
//! sets it.  With --may-fail, one that can't be set is only a warning.
//!
//! The ID is `fs_id` in the superblock, first word first as
//! `g_label_ufs.c` prints it.  Each cylinder group has a copy of the
//! superblock, for `fsck_ffs(8)` -b: they get it too.  From `FreeBSD` 13 on a
//! superblock has a check hash, over its own bytes: it is made anew, and only
//! where the one there was right.  So a layout this doesn't know is left
//! alone: an error for the main superblock, while such a copy is passed over.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use crate::bytes::le32;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;

const UFS1_MAGIC: u32 = 0x0001_1954;
const UFS2_MAGIC: u32 = 0x1954_0119;
/// `SBLOCKSIZE`: the room of a superblock, and the most `fs_sbsize` says.
const ROOM: usize = 8192;
// Where struct fs (sys/ufs/ffs/fs.h) keeps what is read or set here: words of
// 32 bits, little-endian.
const SBLKNO: usize = 8;
const OLD_CGOFFSET: usize = 24;
const OLD_CGMASK: usize = 28;
const NCG: usize = 44;
const FSIZE: usize = 52;
const SBSIZE: usize = 104;
/// `fs_id`, two words.
const ID: usize = 144;
const FPG: usize = 188;
const CKHASH: usize = 1304;
const METACKHASH: usize = 1308;
const MAGIC: usize = 1372;
/// `CK_SUPERBLOCK` of `fs_metackhash`: the superblock has a check hash.
const CK_SUPERBLOCK: u32 = 1;

/// CRC-32C of BYTES as the kernel's `calculate_crc32c(~0, ...)` has it: not
/// inverted at the end.
fn crc32c(bytes: impl Iterator<Item = u8>) -> u32 {
    bytes.fold(!0, |mut crc, byte| {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0x82f6_3b78 & (crc & 1).wrapping_neg());
        }
        crc
    })
}

/// The check hash of superblock B (`ffs_calc_sbhash`): over its `fs_sbsize`
/// bytes, the hash itself taken as zero.  None: no superblock has that size,
/// or B is shorter.
fn hash(b: &[u8]) -> Option<u32> {
    let size = usize::try_from(le32(b, SBSIZE)).ok()?;
    if size <= MAGIC || size > ROOM {
        return None;
    }
    let before = b.get(..CKHASH)?;
    let after = b.get(METACKHASH..size)?;
    Some(crc32c(before.iter().chain(&[0; 4]).chain(after).copied()))
}

/// Sets the word at AT of B to V, or as much of it as B has room for.
fn put(b: &mut [u8], at: usize, v: u32) {
    for (to, from) in b.iter_mut().skip(at).zip(v.to_le_bytes()) {
        *to = from;
    }
}

/// Gives superblock B the ID, and its hash anew if it has one.  Err, and B as
/// it was: the hash it has isn't that of its bytes.
fn with_id(b: &mut [u8], id: (u32, u32)) -> Result<(), String> {
    // autoreviewed: original kept
    let hashed = le32(b, METACKHASH) & CK_SUPERBLOCK != 0;
    if hashed && hash(b) != Some(le32(b, CKHASH)) {
        return Err("its superblock's check hash isn't that of its bytes".into());
    }
    put(b, ID, id.0);
    put(b, ID + 4, id.1);
    if hashed && let Some(new) = hash(b) {
        put(b, CKHASH, new);
    }
    Ok(())
}

/// Where the copy of superblock B in cylinder group CG is, in bytes
/// (`cgsblock`): an old UFS1's groups each start somewhat further on.  None:
/// further than 64 bits go, so B is damaged.
fn copy_at(b: &[u8], cg: u32) -> Option<u64> {
    // autorewritten
    let field = |at| u64::from(le32(b, at));
    let mut start = field(FPG).checked_mul(u64::from(cg))?;
    if le32(b, MAGIC) == UFS1_MAGIC {
        let steps = u64::from(cg & !le32(b, OLD_CGMASK));
        let shift = field(OLD_CGOFFSET).checked_mul(steps)?;
        start = start.checked_add(shift)?;
    }
    // In fragments, up to the last step.
    start.checked_add(field(SBLKNO))?.checked_mul(field(FSIZE))
}

/// Gives the UFS on F the ID; how many superblocks have it now.
fn set(f: &File, id: (u32, u32)) -> Result<u32, String> {
    // autorewritten
    // The search reads into it, and stops with the superblock there.
    let mut main = vec![0; ROOM];
    let (main_at, magic) = [(65536, UFS2_MAGIC), (8192, UFS1_MAGIC)]
        .into_iter()
        .find(|&(at, magic)| f.read_exact_at(&mut main, at).is_ok() && le32(&main, MAGIC) == magic)
        .ok_or("no UFS on it")?;
    with_id(&mut main, id)?;
    // The copies first: should this stop between, the main one is still the
    // old, and a second run does it all again.
    let mut done = 1u32;
    let mut copy = vec![0; ROOM];
    for cg in 0..le32(&main, NCG) {
        let Some(at) = copy_at(&main, cg) else { break };
        if f.read_exact_at(&mut copy, at).is_err() {
            // Past the device's end, most likely, and so would later ones be.
            break;
        }
        // What is no copy, or a damaged one, stays as it is.
        if le32(&copy, MAGIC) == magic && with_id(&mut copy, id).is_ok() {
            f.write_all_at(&copy, at).map_err(|e| e.to_string())?;
            done = done.saturating_add(1);
        }
    }
    f.write_all_at(&main, main_at).map_err(|e| e.to_string())?;
    match f.sync_all() {
        Err(e) if !super::writetable::sync_unsupported(&e) => Err(e.to_string()),
        _ => Ok(done),
    }
}

/// An ID as the dump has it (its content's `uuid`) and GEOM shows it; None
/// for no such one, and for a zero one, which GEOM makes no name of.
pub fn parse_id(s: &str) -> Option<(u32, u32)> {
    // from_str_radix alone would take a sign too.
    if s.len() != 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let word = |digits| u32::from_str_radix(s.get(digits)?, 16).ok();
    let id = (word(0..8)?, word(8..16)?);
    (id != (0, 0)).then_some(id)
}

pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let (may_fail, args) = match args {
        [flag, rest @ ..] if flag == "--may-fail" => (true, rest),
        _ => (false, args),
    };
    let dev_and_id = match args {
        [dev, id] if !dev.starts_with('-') => parse_id(id).map(|id| (dev, id)),
        _ => None,
    };
    let Some((dev, id)) = dev_and_id else {
        eprintln!("usage: bko-holt ufs-id [--may-fail] DEV ID (16 hexadecimal digits)");
        return 2;
    };
    let result = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dev)
        .map_err(|e| e.to_string())
        .and_then(|f| set(&f, id));
    match result {
        Ok(n) => {
            println!("ufs-id: {dev}: {:08x}{:08x} in {n} superblocks", id.0, id.1);
            0
        }
        Err(e) if may_fail => {
            eprintln!(
                "warning: bko-holt ufs-id: {dev}: {e}: this UFS keeps the new ID newfs gave it \
                 (no line of the source's fstab names the old one)"
            );
            0
        }
        Err(e) => {
            eprintln!("bko-holt ufs-id: {dev}: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words that aren't zero of a superblock FreeBSD 15.1's newfs made
    /// (8 KiB at 64 KiB; 2026-12-28), at their offsets.
    const REAL: [(usize, &str); 27] = [
        (8, "180000002000000028000000f8000000"),
        (
            36,
            "76e30b009d780b007a00000000800000001000000800000008000000",
        ),
        (
            72,
            "0080ffff00f0ffff0f0000000c0000002000000000100000030000000300000000100000",
        ),
        (116, "0010000080000000"),
        (144, "f2b9316b843ae3a3"),
        (156, "0010000000100000"),
        (184, "000d000008190000"),
        (208, "000100802f630000"),
        (724, "74000000"),
        (860, "00800000"),
        (872, "76e30b00"),
        (880, "00010000"),
        (992, "00000100"),
        (1000, "00000100"),
        (1008, "02000000"),
        (1024, "fb310600"),
        (1032, "1b000000"),
        (1072, "62bc316b"),
        (1080, "76e30b00"),
        (1088, "9d780b00"),
        (1096, "f8000000"),
        (1196, "0040000040000000"),
        (1208, "12ba316b"),
        (1304, "ba01bb9507000000020200001000000078000000"),
        (1328, "ffff050880000800ff7f0000"),
        (1344, "ff0f0000"),
        (1372, "19015419"),
    ];

    fn real() -> Vec<u8> {
        let mut b = vec![0u8; ROOM];
        for (at, hex) in REAL {
            for (i, h) in hex.as_bytes().chunks(2).enumerate() {
                b[at + i] = u8::from_str_radix(std::str::from_utf8(h).unwrap(), 16).unwrap();
            }
        }
        b
    }

    fn image(
        main: &[u8],
        copies: &[(u64, &[u8])],
    ) -> (crate::testutil::TempDir, std::path::PathBuf) {
        let t = crate::testutil::TempDir::new("ufsid");
        let p = t.path().join("ufs.img");
        let f = File::create(&p).unwrap();
        f.write_all_at(main, 65536).unwrap();
        for (at, c) in copies {
            f.write_all_at(c, *at).unwrap();
        }
        (t, p)
    }

    fn sb(p: &std::path::Path, at: u64) -> Vec<u8> {
        let mut b = vec![0u8; ROOM];
        File::open(p).unwrap().read_exact_at(&mut b, at).unwrap();
        b
    }

    /// Bsd-night U, a06: the ID in the superblock and its copies in the
    /// cylinder groups (0's at fragment 24, 1's 6408 on), each with its check
    /// hash right, as the kernel's `ffs_sbget` wants it, and nothing else
    /// changed; a block at a copy's place that is none stays.
    #[test]
    fn every_superblock_gets_the_id_and_its_hash() {
        let real = real();
        assert_eq!(
            hash(&real),
            Some(0x95bb_01ba),
            "the hash as FreeBSD wrote it"
        );
        let (c0, c1, c2) = (24 * 4096, (6408 + 24) * 4096, (2 * 6408 + 24) * 4096);
        let other = vec![7u8; ROOM];
        let (_t, p) = image(&real, &[(c0, &real), (c1, &real), (c2, &other)]);
        let args: Vec<String> = [p.to_str().unwrap(), "6a1b2c3d01020304"]
            .map(String::from)
            .into();
        assert_eq!(main(&args), 0);
        for at in [65536, c0, c1] {
            let mut b = sb(&p, at);
            let c = crate::probe::ufs::probe(&crate::bytes::MemSource(
                [vec![0; 65536], b.clone()].concat(),
            ))
            .unwrap();
            assert_eq!(c.uuid.as_deref(), Some("6a1b2c3d01020304"));
            assert_eq!(hash(&b), Some(le32(&b, CKHASH)), "{at}");
            b[ID..ID + 8].copy_from_slice(&real[ID..ID + 8]);
            b[CKHASH..METACKHASH].copy_from_slice(&real[CKHASH..METACKHASH]);
            assert_eq!(b, real, "{at}");
        }
        assert_eq!(sb(&p, c2), other);
    }

    /// One whose hash isn't what this makes of it is left as it was; one
    /// without a hash (FreeBSD 12's, a UFS1's) needs none.
    #[test]
    fn a_superblock_with_another_hash_is_left_alone() {
        let mut bad = real();
        bad[60] ^= 1;
        let (_t, p) = image(&bad, &[]);
        let f = OpenOptions::new().read(true).write(true).open(&p).unwrap();
        assert!(set(&f, (1, 2)).unwrap_err().contains("check hash"));
        assert_eq!(sb(&p, 65536), bad);
        let mut old = real();
        put(&mut old, METACKHASH, 0);
        put(&mut old, CKHASH, 0);
        let (_t, p) = image(&old, &[]);
        let f = OpenOptions::new().read(true).write(true).open(&p).unwrap();
        assert_eq!(set(&f, (1, 2)), Ok(1));
        let b = sb(&p, 65536);
        assert_eq!(
            (le32(&b, ID), le32(&b, ID + 4), le32(&b, CKHASH)),
            (1, 2, 0)
        );
        let (_t, p) = image(&[0; ROOM], &[]);
        let f = OpenOptions::new().read(true).write(true).open(&p).unwrap();
        assert_eq!(set(&f, (1, 2)).unwrap_err(), "no UFS on it");
    }

    /// An old UFS1's groups start further on by turns (`cgstart`).
    #[test]
    fn an_old_ufs1s_copies_are_where_its_groups_start() {
        let mut b = real();
        assert_eq!(copy_at(&b, 3), Some((3 * 6408 + 24) * 4096));
        put(&mut b, MAGIC, UFS1_MAGIC);
        put(&mut b, OLD_CGOFFSET, 16);
        put(&mut b, OLD_CGMASK, !3);
        assert_eq!(copy_at(&b, 6), Some((6 * 6408 + 2 * 16 + 24) * 4096));
    }

    #[test]
    fn ids_and_arguments() {
        assert_eq!(
            parse_id("6b31b9f2a3e33a84"),
            Some((0x6b31_b9f2, 0xa3e3_3a84))
        );
        for bad in [
            "",
            "0000000000000000",
            "6b31b9f2a3e33a8",
            "6b31b9f2a3e33a8g",
            "+b31b9f2a3e33a84",
            "6b31b9f2a3e33a8é",
        ] {
            assert_eq!(parse_id(bad), None, "{bad}");
        }
        for bad in [
            &[][..],
            &["/dev/x"],
            &["/dev/x", "1"],
            &["-h"],
            &["/dev/x", "6b31b9f2a3e33a84", "y"],
            &["--may-fail", "/dev/x"],
        ] {
            let a: Vec<String> = bad.iter().map(|s| (*s).to_string()).collect();
            assert_eq!(main(&a), 2, "{a:?}");
        }
        // One that can't be set stops load only where fstab needs it.
        let a = ["--may-fail", "/nonexistent/dev", "6b31b9f2a3e33a84"].map(String::from);
        assert_eq!((main(&a), main(&a[1..])), (0, 1));
    }
}
