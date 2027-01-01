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
    use crate::testutil::TempDir;
    use std::io::Error;
    use std::process::{Command, Output};
    use std::time::{Duration, SystemTime};

    // Numbers here are bare on purpose: a wrong constant above must not be
    // wrong in the same way here.

    fn put(b: &mut [u8], at: usize, value: u32) {
        b[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// A superblock as Linux 7.0 left one (debian13-stack's restored md1):
    /// `max_dev` 128, one member with role 1, logical block size 512.
    fn superblock() -> Vec<u8> {
        // autorewritten
        let mut sb = vec![0u8; 4096];
        put(&mut sb, 0, 0xa92b_4efc);
        put(&mut sb, 4, 1);
        put(&mut sb, 220, 128);
        put(&mut sb, 224, 512);
        put(&mut sb, 256, 0x0001_0000);
        // a92b4efc + 1 + 80 + 200 + 10000, added up by hand.
        put(&mut sb, 216, 0xa92c_517d);
        sb
    }

    /// A file with other data around `sb`, which is at byte 4608: on a
    /// sector's boundary but not a page's, as nothing asks for one.
    struct Image {
        dir: TempDir,
        bytes: Vec<u8>,
    }

    const AT: u64 = 4608;

    impl Image {
        fn new(sb: &[u8]) -> Self {
            // autorewritten
            let mut bytes = vec![0xa5u8; 12288];
            bytes[4608..8704].copy_from_slice(sb);
            let image = Self {
                dir: TempDir::new("mdsb"),
                bytes,
            };
            std::fs::write(image.dir.path().join("img"), &image.bytes).unwrap();
            let file = OpenOptions::new().write(true).open(image.dev()).unwrap();
            file.set_modified(Self::long_ago()).unwrap();
            image
        }

        /// The image's time of change until something writes to it.
        fn long_ago() -> SystemTime {
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
        }

        fn dev(&self) -> String {
            self.dir.path().join("img").to_str().unwrap().to_string()
        }

        #[track_caller]
        fn assert_holds(&self, want: &[u8]) {
            let now = std::fs::read(self.dev()).unwrap();
            assert_eq!(now.len(), want.len());
            let differs = (0..now.len()).find(|&i| now[i] != want[i]);
            assert_eq!(differs, None, "the first byte that differs");
        }

        #[track_caller]
        fn assert_untouched(&self) {
            self.assert_holds(&self.bytes);
            let modified = std::fs::metadata(self.dev()).unwrap().modified().unwrap();
            assert_eq!(modified, Self::long_ago(), "written to");
        }

        /// Only the field and the checksum differ from what was there.
        #[track_caller]
        fn assert_set(&self, value: u32, sum: u32) {
            let mut want = self.bytes.clone();
            put(&mut want, 4608 + 224, value);
            put(&mut want, 4608 + 216, sum);
            self.assert_holds(&want);
        }
    }

    #[test]
    fn checksum_of_a_real_superblock() {
        assert_eq!(csum(&superblock()), Some(0xa92c_517d));
        assert_eq!(CSUM, 216);
    }

    #[test]
    fn checksum_counts_each_byte_in_its_place() {
        // autorewritten
        // The bytes summed end on a whole word, or two bytes past one.
        for (max_dev, end) in [(128, 512), (129, 514)] {
            let mut sb = vec![0u8; 600];
            put(&mut sb, 220, max_dev);
            for at in (0..600).filter(|at| !(220..224).contains(at)) {
                sb[at] = 1;
                let counted = at < end && !(216..220).contains(&at);
                let byte = if counted { 1 << (at % 4 * 8) } else { 0 };
                assert_eq!(csum(&sb), Some(max_dev + byte), "byte {at} of {end}");
                sb[at] = 0;
            }
        }
    }

    #[test]
    fn checksum_folds_the_carry_in_once() {
        // autorewritten
        // max_dev 1: 258 bytes, a 16-bit tail.
        let mut sb = vec![0u8; 258];
        put(&mut sb, 220, 1);
        put(&mut sb, 0, 0xffff_ffff);
        put(&mut sb, 4, 0xffff_ffff);
        sb[256] = 7;
        // 2 * ffffffff + 1 + 7 = 2_00000006.
        assert_eq!(csum(&sb), Some(8));
        // 1_ffffffff: the carry overflows again, and that one is dropped.
        sb[256] = 0;
        assert_eq!(csum(&sb), Some(0));
    }

    #[test]
    fn checksum_out_of_bounds_is_none() {
        // autorewritten
        // RustAudit1 H2-04: a max_dev past the slice, or a short slice, is
        // None and not an index panic.
        let mut sb = vec![0u8; 4096];
        for (max_dev, sum) in [
            (1920, Some(1920)),
            (1921, None),
            (0x7fff_ffff, None),
            // Twice this is 0 in 32 bits.
            (0x8000_0000, None),
            (u32::MAX, None),
        ] {
            put(&mut sb, 220, max_dev);
            assert_eq!(csum(&sb), sum, "max_dev {max_dev}");
        }
        assert_eq!(csum(&[]), None);
        assert_eq!(csum(&[0u8; 100]), None);
        assert_eq!(csum(&[0u8; 255]), None);
        assert_eq!(csum(&[0u8; 256]), Some(0));
    }

    #[test]
    fn sets_the_field_and_nothing_else() {
        // autorewritten
        let mut sb = superblock();
        // Bytes to keep: right after the field, and the last, which isn't summed.
        put(&mut sb, 228, 1);
        put(&mut sb, 216, 0xa92c_517e);
        sb[4095] = 1;
        let image = Image::new(&sb);
        // The sums: a92c517e - 200, and that + 1020000.
        for (value, sum) in [(0, 0xa92c_4f7e), (0x0102_0000, 0xaa2e_4f7e)] {
            assert_eq!(set_logical_block_size(&image.dev(), AT, value), Ok(true));
            image.assert_set(value, sum);
            assert_eq!(set_logical_block_size(&image.dev(), AT, value), Ok(false));
            image.assert_set(value, sum);
        }
    }

    #[test]
    fn a_field_that_holds_the_value_is_not_written() {
        let image = Image::new(&superblock());
        assert_eq!(set_logical_block_size(&image.dev(), AT, 512), Ok(false));
        image.assert_untouched();
    }

    #[test]
    fn what_is_no_sound_superblock_is_left_alone() {
        // autorewritten
        const NONE: &str = "no md v1 superblock at byte 4608";
        const SUM: &str = "the superblock's checksum doesn't match; left alone";
        // Each with the words put into a sound one.  Where two faults meet,
        // the first one checked is told.
        let cases: [(&[(usize, u32)], &str); 8] = [
            (&[(0, 0xa92b_4efd)], NONE),
            (&[(4, 0)], NONE),
            (&[(4, 0x0001_0001)], NONE),
            (&[(0, 0), (220, 1921)], NONE),
            (&[(220, 1921)], "max_dev 1921 is too big"),
            (&[(220, u32::MAX)], "max_dev 4294967295 is too big"),
            // Right in the lower half only.
            (&[(216, 0xa92d_517d)], SUM),
            // It holds the value asked for, but the sum is the old one's.
            (&[(224, 0)], SUM),
        ];
        for (words, why) in cases {
            let mut sb = superblock();
            for &(at, value) in words {
                put(&mut sb, at, value);
            }
            let image = Image::new(&sb);
            let dev = image.dev();
            assert_eq!(
                set_logical_block_size(&dev, AT, 0),
                Err(format!("{dev}: {why}"))
            );
            image.assert_untouched();
        }
    }

    #[test]
    fn a_superblock_past_the_end_cant_be_read() {
        // autorewritten
        let image = Image::new(&superblock());
        let dev = image.dev();
        // The last 4 KiB are read, and hold none.
        assert_eq!(
            set_logical_block_size(&dev, 8192, 0),
            Err(format!("{dev}: no md v1 superblock at byte 8192"))
        );
        for offset in [8193, 12288, 1 << 40, u64::MAX] {
            assert_eq!(
                set_logical_block_size(&dev, offset, 0),
                Err(format!(
                    "{dev}: the superblock at byte {offset} can't be read"
                ))
            );
        }
        image.assert_untouched();
    }

    #[test]
    fn a_device_that_cant_be_opened_is_an_error() {
        // autorewritten
        const ENOENT: i32 = 2;
        const EISDIR: i32 = 21;
        const ESPIPE: i32 = 29;
        let dir = TempDir::new("mdsb");
        // A directory opens for reading, never for writing, root or not.
        let there = dir.path().to_str().unwrap().to_string();
        let missing = format!("{there}/missing");
        // A FIFO has no end to seek to; opened for writing alone it would hang.
        let fifo = format!("{there}/fifo");
        let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        for (dev, errno) in [(missing, ENOENT), (there, EISDIR), (fifo, ESPIPE)] {
            let why = Error::from_raw_os_error(errno);
            assert_eq!(
                set_logical_block_size(&dev, 4096, 0),
                Err(format!("{dev}: {why}"))
            );
        }
    }

    /// Runs `main` with `args` in a process of its own, for its exit status
    /// and what it prints: this program again, as the test `name` alone,
    /// which must call `main_in_child` first.  `setup` is shell code run
    /// before it.
    fn main_apart(name: &str, setup: &str, args: &[&str]) -> (Option<i32>, String, String) {
        // autorewritten
        let module = module_path!().split_once("::").unwrap().1;
        let Output {
            status,
            stdout,
            stderr,
        } = Command::new("/bin/sh")
            .args(["-c", &format!("{setup}\nexec \"$0\" \"$@\"")])
            .arg(std::env::current_exe().unwrap())
            .args([&format!("{module}::{name}"), "--exact", "--nocapture"])
            .env("BKO_MDSB_ARGS", args.join("\n"))
            .output()
            .unwrap();
        let stdout = String::from_utf8(stdout).unwrap();
        // What comes before is the test runner's.
        let (_, printed) = stdout.split_once("<main>\n").unwrap();
        (
            status.code(),
            printed.to_string(),
            String::from_utf8(stderr).unwrap(),
        )
    }

    /// In the process `main_apart` started: runs `main` and ends there.
    fn main_in_child() {
        if let Ok(args) = std::env::var("BKO_MDSB_ARGS") {
            let args: Vec<String> = args.lines().map(String::from).collect();
            println!("<main>");
            std::process::exit(main(&args).into());
        }
    }

    #[test]
    fn main_sets_the_field_and_says_so_once() {
        // autorewritten
        main_in_child();
        let run = |args: &[&str]| main_apart("main_sets_the_field_and_says_so_once", "", args);
        let image = Image::new(&superblock());
        let dev = image.dev();
        let said = format!("{dev}: md superblock's logical block size set to 4096\n");
        let args = [dev.as_str(), "4608", "4096"];
        assert_eq!(run(&args), (Some(0), said, String::new()));
        image.assert_set(4096, 0xa92c_5f7d);
        assert_eq!(run(&args), (Some(0), String::new(), String::new()));
    }

    #[test]
    fn main_refuses_wrong_arguments() {
        // autorewritten
        main_in_child();
        let refused = |args: &[&str], why: &str| {
            assert_eq!(
                main_apart("main_refuses_wrong_arguments", "", args),
                (Some(2), String::new(), format!("{why}\n")),
                "{args:?}"
            );
        };
        let image = Image::new(&superblock());
        let dev = image.dev();
        let usage = "usage: bko-holt md-lbs DEV SUPERBLOCK_OFFSET VALUE";
        refused(&[], usage);
        refused(&[&dev, "4608"], usage);
        refused(&[&dev, "4608", "0", "0"], usage);
        let numbers = "bko-holt md-lbs: OFFSET and VALUE are numbers";
        refused(&[&dev, " 4608", "0"], numbers);
        refused(&[&dev, "18446744073709551616", "0"], numbers);
        refused(&[&dev, "4608", "-1"], numbers);
        refused(&[&dev, "4608", "4294967296"], numbers);
        image.assert_untouched();
    }

    #[test]
    fn main_tells_a_failure() {
        // autorewritten
        main_in_child();
        let failed = |setup: &str, args: &[&str], why: &str| {
            assert_eq!(
                main_apart("main_tells_a_failure", setup, args),
                (Some(1), String::new(), format!("bko-holt md-lbs: {why}\n"))
            );
        };
        let image = Image::new(&superblock());
        let dev = image.dev();
        // The largest numbers there are.
        let end = u64::MAX.to_string();
        failed(
            "",
            &[&dev, &end, "4294967295"],
            &format!("{dev}: the superblock at byte {end} can't be read"),
        );
        image.assert_untouched();
        // A process that may write to files only up to 512 bytes into the
        // superblock (POSIX's sh counts in 512-byte blocks): a short write,
        // then EFBIG, once the signal that comes first is ignored.
        let why = Error::from_raw_os_error(27);
        failed(
            "trap '' XFSZ; ulimit -f 10",
            &[&dev, "4608", "0"],
            &format!("{dev}: writing the superblock: {why}"),
        );
        image.assert_set(0, 0xa92c_4f7d);
    }

    /// A superblock changed behind the member's page cache (md's own writes
    /// pass it) is the one md-lbs changes, not the cached one.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "root only: a loop device"]
    fn superblock_read_past_the_cache() {
        // autorewritten
        use std::os::unix::fs::FileExt;
        const EVENTS: usize = 200;
        let sb = |events: u32| {
            let mut sb = superblock();
            put(&mut sb, EVENTS, events);
            let c = csum(&sb).unwrap();
            put(&mut sb, 216, c);
            sb
        };
        let dir = TempDir::new("mdsb-cache");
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
        assert_eq!((le32(after, EVENTS), le32(after, 224)), (9, 0));
    }
}
