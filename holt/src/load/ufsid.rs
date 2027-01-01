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
    use crate::testutil::TempDir;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::Duration;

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

    /// Where a UFS2 has its main superblock, and a UFS1.
    const UFS2_AT: u64 = 65536;
    const UFS1_AT: u64 = 8192;
    /// Where REAL's first copies are: cylinder groups of 6408 fragments of
    /// 4 KiB, the copy 24 into each.
    const COPIES: [u64; 3] = [24 * 4096, (6408 + 24) * 4096, (2 * 6408 + 24) * 4096];

    /// The ID the tests set: in words, as an argument, on the disk.
    const NEW: (u32, u32) = (0x6a1b_2c3d, 0x0102_0304);
    const NEW_ARG: &str = "6a1b2c3d01020304";
    const NEW_BYTES: [u8; 8] = [0x3d, 0x2c, 0x1b, 0x6a, 4, 3, 2, 1];

    fn real() -> Vec<u8> {
        let mut b = vec![0; ROOM];
        for (at, hex) in REAL {
            for (to, digits) in b.iter_mut().skip(at).zip(hex.as_bytes().chunks(2)) {
                *to = u8::from_str_radix(std::str::from_utf8(digits).unwrap(), 16).unwrap();
            }
        }
        b
    }

    /// REAL with these words instead, its check hash as it was.
    fn altered(words: &[(usize, u32)]) -> Vec<u8> {
        let mut b = real();
        for &(at, v) in words {
            put(&mut b, at, v);
        }
        b
    }

    /// REAL with these words instead, its check hash right.
    fn superblock(words: &[(usize, u32)]) -> Vec<u8> {
        let mut b = altered(words);
        let h = hash(&b).unwrap();
        put(&mut b, CKHASH, h);
        b
    }

    /// The same as a UFS1's, which has no check hash.
    fn ufs1(words: &[(usize, u32)]) -> Vec<u8> {
        let own = [(MAGIC, UFS1_MAGIC), (METACKHASH, 0), (CKHASH, 0)];
        altered(&[&own, words].concat())
    }

    /// B as it has to be with the new ID.
    fn renamed(b: &[u8]) -> Vec<u8> {
        let mut b = b.to_vec();
        with_id(&mut b, NEW).unwrap();
        b
    }

    /// A device: an image file that ends where its last block does.
    struct Disk {
        path: PathBuf,
        _dir: TempDir,
    }

    impl Disk {
        fn new(blocks: &[(u64, &[u8])]) -> Self {
            let dir = TempDir::new("ufsid");
            let path = dir.path().join("ufs.img");
            let f = File::create(&path).unwrap();
            for (at, b) in blocks {
                f.write_all_at(b, *at).unwrap();
            }
            Self { path, _dir: dir }
        }

        fn at(&self, at: u64) -> Vec<u8> {
            let mut b = vec![0; ROOM];
            let f = File::open(&self.path).unwrap();
            f.read_exact_at(&mut b, at).unwrap();
            b
        }

        fn set(&self) -> Result<u32, String> {
            let f = OpenOptions::new().read(true).write(true).open(&self.path);
            set(&f.unwrap(), NEW)
        }

        /// The command's exit code, with DEV this disk.
        fn run(&self, before: &[&str], after: &[&str]) -> u8 {
            run(&[before, &[self.path.to_str().unwrap()], after].concat())
        }
    }

    fn run(args: &[&str]) -> u8 {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        main(&args)
    }

    #[test]
    fn the_crc_is_crc32c_not_inverted_at_the_end() {
        // The check value in the catalogues of CRCs is e3069283.
        assert_eq!(crc32c(b"123456789".iter().copied()), !0xe306_9283);
        assert_eq!(crc32c(std::iter::empty()), !0);
    }

    #[test]
    fn the_hash_is_over_the_superblocks_size_but_not_itself() {
        // autorewritten
        let real = real();
        let size = 4096;
        assert_eq!(le32(&real, SBSIZE), 4096);
        let as_newfs_wrote_it = Some(0x95bb_01ba);
        assert_eq!(hash(&real), as_newfs_wrote_it);
        assert_eq!(hash(&real[..size]), as_newfs_wrote_it);
        assert_eq!(hash(&real[..size - 1]), None);
        assert_eq!(hash(&[]), None);
        for (at, counts) in [
            (0, true),
            (CKHASH - 1, true),
            (CKHASH, false),
            (METACKHASH - 1, false),
            (METACKHASH, true),
            (size - 1, true),
            (size, false),
        ] {
            let mut b = real.clone();
            b[at] ^= 1;
            assert_eq!(hash(&b) != as_newfs_wrote_it, counts, "byte {at}");
        }
    }

    #[test]
    fn a_superblocks_size_has_bounds() {
        // autorewritten
        for (size, ok) in [
            (0, false),
            (1372, false),
            (1373, true),
            (8192, true),
            (8193, false),
            (u32::MAX, false),
        ] {
            let mut b = altered(&[(SBSIZE, size)]);
            // Longer than any superblock: B's own length isn't the bound.
            b.resize(2 * ROOM, 0);
            assert_eq!(hash(&b).is_some(), ok, "{size}");
        }
    }

    #[test]
    fn a_word_is_little_endian_and_stays_within_the_slice() {
        let mut b = [9; 6];
        put(&mut b, 1, 0x0403_0201);
        assert_eq!(b, [9, 1, 2, 3, 4, 9]);
        put(&mut b, 4, 0x0807_0605);
        assert_eq!(b, [9, 1, 2, 3, 5, 6]);
        put(&mut b, 6, 0);
        put(&mut b, usize::MAX, 0);
        assert_eq!(b, [9, 1, 2, 3, 5, 6]);
    }

    #[test]
    fn only_the_id_and_the_hash_change() {
        // autorewritten
        let mut want = real();
        want[144..152].copy_from_slice(&NEW_BYTES);
        // (A hash that another program made.)
        want[1304..1308].copy_from_slice(&[0xda, 0x11, 0xd0, 0xf0]);
        assert!(renamed(&real()) == want, "with a hash");
        let largest = renamed(&superblock(&[(SBSIZE, 8192)]));
        assert_eq!(Some(le32(&largest, CKHASH)), hash(&largest));

        // Without one (FreeBSD 12's, a UFS1's) there's none to make: other
        // bits of fs_metackhash are other hashes'.
        let old = altered(&[(METACKHASH, !1), (CKHASH, 7)]);
        let mut want = old.clone();
        want[144..152].copy_from_slice(&NEW_BYTES);
        assert!(renamed(&old) == want, "without a hash");
    }

    /// One that ends before the word that says it has a hash is taken for one
    /// without, and gets as much of the ID as it has room for.
    #[test]
    fn a_slice_too_short_gets_what_fits_of_the_id() {
        for (len, room) in [(0, 0), (ID, 0), (ID + 6, 6), (METACKHASH + 3, 8)] {
            let mut b = real()[..len].to_vec();
            let mut want = b.clone();
            want[len.min(ID)..][..room].copy_from_slice(&NEW_BYTES[..room]);
            assert_eq!(with_id(&mut b, NEW), Ok(()), "{len} bytes");
            assert!(b == want, "{len} bytes");
        }
    }

    #[test]
    fn a_superblock_with_another_hash_is_left_alone() {
        // autorewritten
        for (what, bad) in [
            ("another byte", altered(&[(60, 9), (METACKHASH, 1)])),
            ("another hash", altered(&[(CKHASH, 0)])),
            ("no size", altered(&[(SBSIZE, 0), (CKHASH, 0)])),
        ] {
            let mut b = bad.clone();
            let refused = with_id(&mut b, NEW).unwrap_err();
            assert_eq!(
                refused, "its superblock's check hash isn't that of its bytes",
                "{what}"
            );
            assert!(b == bad, "{what}");
            // As the main one, it keeps the copies from the ID too.
            let copy = real();
            let disk = Disk::new(&[(UFS2_AT, &bad), (COPIES[0], &copy)]);
            assert_eq!(disk.set(), Err(refused), "{what}");
            assert!(disk.at(UFS2_AT) == bad, "{what}: the main one");
            assert!(disk.at(COPIES[0]) == copy, "{what}: the copy");
        }
    }

    #[test]
    fn a_ufs2s_copies_are_one_to_a_group() {
        // The old_ fields are a UFS1's alone.
        for magic in [UFS2_MAGIC, 0] {
            let b = altered(&[(MAGIC, magic), (OLD_CGOFFSET, 16), (OLD_CGMASK, !3)]);
            let places = [0, 1, 2].map(|cg| copy_at(&b, cg));
            assert_eq!(places, COPIES.map(Some), "{magic:x}");
        }
        assert_eq!(copy_at(&[], 1), Some(0));
    }

    /// An old UFS1's groups start further on by turns (`cgstart`).
    #[test]
    fn an_old_ufs1s_copies_are_where_its_groups_start() {
        // (In numbers: the constants are tested too.)
        let b = altered(&[(1372, 0x0001_1954), (24, 16), (28, !3)]);
        for (cg, turn) in [(0, 0), (3, 3), (4, 0), (6, 2)] {
            let at = (u64::from(cg) * 6408 + turn * 16 + 24) * 4096;
            assert_eq!(copy_at(&b, cg), Some(at), "group {cg}");
        }
    }

    #[test]
    fn a_copy_past_64_bits_is_nowhere() {
        // autorewritten
        const MAX: u32 = u32::MAX;
        // With FSIZE 0 a sum too large would come to 0, were it let by.
        for (fpg, offset, sblkno, fsize, at) in [
            (0, MAX, 0, 1, Some(0xffff_fffe_0000_0001)),
            (MAX, 2, 0, 1, Some(u64::MAX)),
            (MAX, 2, 0, 0, Some(0)),
            (MAX, 2, 0, 2, None),
            (MAX, 2, 1, 0, None),
            (MAX, 3, 0, 0, None),
        ] {
            let b = ufs1(&[
                (FPG, fpg),
                (OLD_CGOFFSET, offset),
                (OLD_CGMASK, 0),
                (SBLKNO, sblkno),
                (FSIZE, fsize),
            ]);
            assert_eq!(copy_at(&b, MAX), at, "{fpg} {offset} {sblkno} {fsize}");
        }

        // Of these five groups the third and the fourth have theirs past 64
        // bits, the others at 0.  The search ends with the third: the fifth's
        // isn't set.
        let b = ufs1(&[
            (NCG, 5),
            (FPG, 0),
            (OLD_CGOFFSET, MAX),
            (OLD_CGMASK, !2),
            (SBLKNO, 0),
            (FSIZE, MAX),
        ]);
        let places = [0, 1, 2, 3, 4].map(|cg| copy_at(&b, cg));
        assert_eq!(places, [Some(0), Some(0), None, None, Some(0)]);
        assert_eq!(Disk::new(&[(0, &b), (UFS1_AT, &b)]).set(), Ok(1 + 2));
    }

    /// Bsd-night U, a06: the ID in the superblock and its copies in the
    /// cylinder groups, each with its check hash right, as the kernel's
    /// `ffs_sbget` wants it, and nothing else changed.  The probe, whose
    /// answer the dump has, reads it back.
    #[test]
    fn every_superblock_gets_the_id_and_its_hash() {
        // autorewritten
        // Each its own `fs_time`, which nothing here reads: a copy is written
        // as it was itself, not as the main one is.
        let [main, first, second] = [1, 2, 3].map(|time| superblock(&[(1072, time)]));
        let blocks = [(UFS2_AT, &main), (COPIES[0], &first), (COPIES[1], &second)];
        let disk = Disk::new(&blocks.map(|(at, b)| (at, &b[..])));
        assert_eq!(disk.run(&[], &[NEW_ARG]), 0);
        for (at, old) in blocks {
            assert!(disk.at(at) == renamed(old), "at {at}");
        }
        let start = [vec![0; 65536], disk.at(UFS2_AT)].concat();
        let content = crate::probe::ufs::probe(&crate::bytes::MemSource(start)).unwrap();
        assert_eq!(content.uuid.as_deref(), Some(NEW_ARG));
    }

    #[test]
    fn what_is_no_good_copy_is_passed_over() {
        // autorewritten
        let real = real();
        for (what, other) in [
            ("no superblock", vec![7; ROOM]),
            ("a wrong hash", altered(&[(60, 9)])),
            ("a UFS1's", ufs1(&[])),
            (
                "a UFS1's with a right hash",
                superblock(&[(MAGIC, UFS1_MAGIC)]),
            ),
        ] {
            let disk = Disk::new(&[(UFS2_AT, &real), (COPIES[0], &other), (COPIES[1], &real)]);
            assert_eq!(disk.set(), Ok(2), "{what}");
            assert!(disk.at(COPIES[0]) == other, "{what}");
            assert!(disk.at(COPIES[1]) == renamed(&real), "{what}: the next");
        }
    }

    #[test]
    fn every_group_is_looked_at_and_none_past_the_last() {
        // autorewritten
        for (groups, done) in [(0, 1), (2, 3)] {
            let b = superblock(&[(44, groups)]);
            let disk = Disk::new(&[
                (UFS2_AT, &b),
                (COPIES[0], &b),
                (COPIES[1], &b),
                (COPIES[2], &b),
            ]);
            assert_eq!(disk.set(), Ok(done), "{groups} groups");
            assert!(disk.at(UFS2_AT) == renamed(&b), "{groups} groups");
            assert!(disk.at(COPIES[2]) == b, "{groups} groups");
        }

        // More than 16 bits can count, all with their copies at one place.
        let b = altered(&[(METACKHASH, 0), (NCG, 70_000), (FPG, 0)]);
        let disk = Disk::new(&[(UFS2_AT, &b), (COPIES[0], &b)]);
        assert_eq!(disk.set(), Ok(70_001));
    }

    #[test]
    fn the_first_copy_past_the_devices_end_is_the_last_sought() {
        // autorewritten
        // One that the device ends within.
        let real = real();
        let disk = Disk::new(&[(UFS2_AT, &real), (COPIES[0], &real[..ROOM - 1])]);
        assert_eq!(disk.set(), Ok(1));
        assert!(disk.at(UFS2_AT) == renamed(&real));
        let image = std::fs::read(&disk.path).unwrap();
        assert!(image.ends_with(&real[..ROOM - 1]));
        assert_eq!(image.len(), 24 * 4096 + ROOM - 1);

        // Of an old UFS1's groups the odd ones start 1000 KiB further on: the
        // second one's copy is past the end, the third one's isn't.
        let b = ufs1(&[
            (FSIZE, 1024),
            (SBLKNO, 16),
            (FPG, 16),
            (OLD_CGOFFSET, 1000),
            (OLD_CGMASK, !1),
        ]);
        let [first, third] = [16 << 10, 48 << 10];
        let disk = Disk::new(&[(UFS1_AT, &b), (first, &b), (third, &b)]);
        assert_eq!(disk.set(), Ok(2));
        assert!(disk.at(first) == renamed(&b));
        assert!(disk.at(third) == b);
    }

    #[test]
    fn a_ufs2_is_at_64_kib_and_comes_before_a_ufs1_at_8() {
        // autorewritten
        let (two, one) = (real(), ufs1(&[]));
        let both = Disk::new(&[(UFS1_AT, &one), (UFS2_AT, &two)]);
        assert_eq!(both.set(), Ok(1));
        assert!(both.at(UFS1_AT) == one);
        assert!(both.at(UFS2_AT) == renamed(&two));

        // On a device too small for a UFS2 too.
        for size in [16384, 65536 + 8191] {
            let disk = Disk::new(&[(UFS1_AT, &one), (size - 1, &[0])]);
            assert_eq!(disk.set(), Ok(1), "{size} bytes");
            assert!(disk.at(UFS1_AT) == renamed(&one), "{size} bytes");
        }

        for (what, disk) in [
            ("empty", Disk::new(&[])),
            ("zeros", Disk::new(&[(UFS2_AT, &[0; ROOM])])),
            ("cut short", Disk::new(&[(UFS2_AT, &two[..ROOM - 1])])),
            (
                "each at the other's",
                Disk::new(&[(UFS1_AT, &two), (UFS2_AT, &one)]),
            ),
        ] {
            let before = std::fs::read(&disk.path).unwrap();
            assert_eq!(disk.set().unwrap_err(), "no UFS on it", "{what}");
            assert!(std::fs::read(&disk.path).unwrap() == before, "{what}");
        }
    }

    /// So a run that was stopped can be done again.  Here the copy's second
    /// half is the main superblock's first: were that written before, the
    /// copy's hash would be wrong.
    #[test]
    fn the_main_superblock_is_written_last() {
        let main = superblock(&[(SBSIZE, 8192), (NCG, 1), (SBLKNO, 15), (FPG, 0)]);
        let mut copy = [&main[..4096], &main[..4096]].concat();
        let h = hash(&copy).unwrap();
        put(&mut copy, CKHASH, h);
        let disk = Disk::new(&[(UFS2_AT - 4096, &copy), (UFS2_AT, &main)]);
        assert_eq!(disk.set(), Ok(2));
        assert!(disk.at(UFS2_AT) == renamed(&main));
    }

    /// Open for reading only, a device fails the first write: the main
    /// superblock's or, with groups, a copy's.  That one ends it too: were it
    /// passed over, so many groups, their copies all at one place, would take
    /// hours.
    #[test]
    fn a_write_that_fails_is_an_error() {
        // autorewritten
        for groups in [0, u32::MAX] {
            let b = superblock(&[(NCG, groups), (FPG, 0)]);
            let disk = Disk::new(&[(UFS2_AT, &b), (COPIES[0], &b)]);
            let read_only = File::open(&disk.path).unwrap();
            let why = read_only.write_all_at(&b, UFS2_AT).unwrap_err();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(set(&read_only, NEW)));
            let result = rx.recv_timeout(Duration::from_secs(20));
            assert_eq!(result, Ok(Err(why.to_string())), "{groups} groups");
        }
    }

    #[test]
    fn an_id_is_16_hexadecimal_digits_not_all_zero() {
        // autorewritten
        for (id, words) in [
            ("6b31b9f2a3e33a84", (0x6b31_b9f2, 0xa3e3_3a84)),
            ("6B31b9F2A3E33a84", (0x6b31_b9f2, 0xa3e3_3a84)),
            ("0000000000000001", (0, 1)),
            ("0000000100000000", (1, 0)),
            ("ffffffffffffffff", (u32::MAX, u32::MAX)),
        ] {
            assert_eq!(parse_id(id), Some(words), "{id}");
        }
        for bad in [
            "",
            "0000000000000000",
            "6b31b9f2a3e33a8",
            "6b31b9f2a3e33a840",
            "6b31b9f2a3e33a8g",
            "+b31b9f2a3e33a84",
            "6b31b9f2+3e33a84",
            " 6b31b9f2a3e33a8",
            // 16 bytes; in the second the é is where the words meet.
            "6b31b9f2a3e33aé",
            "6b31b9fé2a3e33a",
        ] {
            assert_eq!(parse_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn other_arguments_are_a_usage_error() {
        // autorewritten
        for bad in [
            &[][..],
            &["--may-fail"],
            &["-h"],
            &["-x", NEW_ARG],
            &["--may-fail", "--may-fail", NEW_ARG],
        ] {
            assert_eq!(run(bad), 2, "{bad:?}");
        }
        let real = real();
        let disk = Disk::new(&[(UFS2_AT, &real)]);
        for first in ["x", "--may-fail=1"] {
            assert_eq!(disk.run(&[first], &[NEW_ARG]), 2, "{first}");
        }
        for flags in [&[][..], &["--may-fail"]] {
            for bad in [&[][..], &["1"], &[NEW_ARG, "y"], &[NEW_ARG, "--may-fail"]] {
                assert_eq!(disk.run(flags, bad), 2, "{flags:?} DEV {bad:?}");
            }
        }
        assert!(disk.at(UFS2_AT) == real);
        // An empty DEV is only one that can't be opened.
        assert_eq!(run(&["", NEW_ARG]), 1);
    }

    /// One that can't be set stops load only where fstab needs it.
    #[test]
    fn may_fail_makes_a_failure_a_warning() {
        // autorewritten
        let bad = altered(&[(60, 9)]);
        let mut disk = Disk::new(&[(UFS2_AT, &bad)]);
        assert_eq!(disk.run(&[], &[NEW_ARG]), 1);
        assert_eq!(disk.run(&["--may-fail"], &[NEW_ARG]), 0);
        assert!(disk.at(UFS2_AT) == bad);

        disk.path.set_file_name("missing");
        assert_eq!(disk.run(&[], &[NEW_ARG]), 1);
        assert_eq!(disk.run(&["--may-fail"], &[NEW_ARG]), 0);
        assert!(!disk.path.exists());

        let good = Disk::new(&[(UFS2_AT, &real())]);
        assert_eq!(good.run(&["--may-fail"], &[NEW_ARG]), 0);
        assert!(good.at(UFS2_AT) == renamed(&real()));
    }

    /// The texts, each on its stream.  Started again with arguments in its
    /// environment, this test is the command.
    #[test]
    fn what_the_command_says_and_where() {
        // autorewritten
        const ARGS: &str = "BKO_UFSID_TEST_ARGS";
        const START: &str = "\nWhat main says:\n";
        if let Ok(args) = std::env::var(ARGS) {
            print!("{START}");
            std::process::exit(run(&args.lines().collect::<Vec<_>>()).into());
        }
        let (_crate, module) = module_path!().split_once("::").unwrap();
        let this = format!("{module}::what_the_command_says_and_where");
        let id = "0A1B2C3D01020304";
        let (ufs, none) = (Disk::new(&[(UFS2_AT, &real())]), Disk::new(&[]));
        let [ufs, none] = [&ufs, &none].map(|disk| disk.path.to_str().unwrap());
        let done = format!("ufs-id: {ufs}: 0a1b2c3d01020304 in 1 superblocks\n");
        let warning = format!(
            "warning: bko-holt ufs-id: {none}: no UFS on it: this UFS keeps the new ID newfs \
             gave it (no line of the source's fstab names the old one)\n"
        );
        let error = format!("bko-holt ufs-id: {none}: no UFS on it\n");
        let usage = "usage: bko-holt ufs-id [--may-fail] DEV ID (16 hexadecimal digits)\n";
        for (args, out, err) in [
            (&[ufs, id][..], &*done, ""),
            (&["--may-fail", none, id], "", &warning),
            (&[none, id], "", &error),
            (&[], "", usage),
        ] {
            let said = Command::new(std::env::current_exe().unwrap())
                .args([&this, "--exact", "--nocapture", "--test-threads=1"])
                .env(ARGS, args.join("\n"))
                .output()
                .unwrap();
            // Before START is what the test harness says.
            let stdout = String::from_utf8(said.stdout).unwrap();
            assert_eq!(stdout.split_once(START).unwrap().1, out, "{args:?}");
            assert_eq!(String::from_utf8(said.stderr).unwrap(), err, "{args:?}");
        }
    }
}
