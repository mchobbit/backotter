//! The rescue image's bytes put on a stick, and compared (`put_image`; image.rs
//! has the command).
//!
//! The first MiB (`HEAD`) holds the partition tables, the ISO 9660's start and
//! the boot code.  It is wiped first and written last, its boot sector and GPT
//! header last of all: a write that is cut off, at any point, leaves a stick
//! that nothing mounts or starts.  All else is compared before.

use bko_holt::bytes::{ByteSource as _, FileSource, Sha256};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::FileExt as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// Written last, wiped first: the partition tables, the ISO 9660's start, the
/// boot code.
pub const HEAD: usize = 1 << 20;
/// What is written between two syncs.
pub const PIECE: usize = 16 << 20;
/// The very last bytes written: the boot sector and the GPT header.
const BOOT: usize = 4096;

/// What an image is written to.
pub trait Raw {
    fn size(&self) -> u64;
    /// Writes B at AT.
    ///
    /// # Errors
    ///
    /// Not all of it was taken.
    fn write(&mut self, at: u64, b: &[u8]) -> std::io::Result<()>;
    /// What was written is on the device.
    ///
    /// # Errors
    ///
    /// Some of it may not be.
    fn sync(&mut self) -> std::io::Result<()>;
    /// LEN bytes at AT as the device holds them, past the cache.
    ///
    /// # Errors
    ///
    /// They can't be read, in words.
    fn read(&mut self, at: u64, len: usize) -> Result<Vec<u8>, String>;
    /// Whether another card put in its place is noticed: all of the above fail
    /// then.
    fn sees_a_swap(&self) -> bool;
}

impl<R: Raw + ?Sized> Raw for &mut R {
    fn size(&self) -> u64 {
        (**self).size()
    }
    fn write(&mut self, at: u64, b: &[u8]) -> std::io::Result<()> {
        (**self).write(at, b)
    }
    fn sync(&mut self) -> std::io::Result<()> {
        (**self).sync()
    }
    fn read(&mut self, at: u64, len: usize) -> Result<Vec<u8>, String> {
        (**self).read(at, len)
    }
    fn sees_a_swap(&self) -> bool {
        (**self).sees_a_swap()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Bad {
    Stopped,
    /// The image's file isn't what was signed any more, or can't be read.
    Image(String),
    /// A write or a sync failed, near this byte.
    Write(u64, String),
    /// The stick doesn't give back what was written.
    Compare(String),
}

/// EMPTY: the first `HEAD` bytes were read back from the stick as zeros, so
/// nothing on it starts.
#[derive(Debug, PartialEq, Eq)]
pub struct Failed {
    pub bad: Bad,
    pub empty: bool,
}

/// Puts IMAGE, of BYTES bytes with the sum SHA256, on OUT, and compares it.
/// SAY gets a line at each tenth.  STOP is looked at before each piece.
///
/// # Errors
///
/// It isn't whole on OUT: `Failed` says why, and what OUT is now.
pub fn put_image(
    out: &mut dyn Raw,
    image: &mut dyn Read,
    bytes: u64,
    sha256: &str,
    stop: Option<&AtomicBool>,
    say: &mut dyn FnMut(&str),
) -> Result<(), Failed> {
    // Worn flash may take writes and drop them: read back before anything else.
    wipe(out).map_err(|bad| Failed { bad, empty: false })?;
    let head = match all_but_head(out, image, bytes, sha256, stop, say) {
        Ok(head) => head,
        Err(bad) => {
            // A stick smaller than it says may have put some of it over the zeros.
            let empty = out.read(0, HEAD).map_or(true, |b| zeros(&b)) || wipe_again(out);
            return Err(Failed { bad, empty });
        }
    };
    put_head(out, &head).map_err(|bad| Failed {
        bad,
        empty: wipe_again(out),
    })
}

fn zeros(b: &[u8]) -> bool {
    b.iter().all(|&x| x == 0)
}

/// B written at AT, and synced.
fn put(out: &mut dyn Raw, at: u64, b: &[u8]) -> Result<(), Bad> {
    out.write(at, b)
        .and_then(|()| out.sync())
        .map_err(|e| Bad::Write(at, e.to_string()))
}

/// Zeros over the first `HEAD` bytes, read back.
fn wipe(out: &mut dyn Raw) -> Result<(), Bad> {
    put(out, 0, &vec![0; HEAD])?;
    if zeros(&out.read(0, HEAD).map_err(Bad::Compare)?) {
        Ok(())
    } else {
        Err(Bad::Compare("it doesn't keep what is written".into()))
    }
}

/// `wipe` after an error: whether it worked.  Not where a swap isn't noticed: the
/// error may come from another card, which this would wipe.
fn wipe_again(out: &mut dyn Raw) -> bool {
    out.sees_a_swap() && wipe(out).is_ok()
}

/// The image but for its first `HEAD` bytes, which it gives, written and
/// compared.
fn all_but_head(
    out: &mut dyn Raw,
    image: &mut dyn Read,
    bytes: u64,
    sha256: &str,
    stop: Option<&AtomicBool>,
    say: &mut dyn FnMut(&str),
) -> Result<Vec<u8>, Bad> {
    // An old backup GPT (some firmware mends a missing first one from it), and old md, ZFS and
    // similar labels.
    let size = out.size();
    let last = bytes.max(size.saturating_sub(HEAD as u64));
    put(out, last, &vec![0; len(size.saturating_sub(last), HEAD)])?;

    let mut head = vec![0; HEAD];
    fill(image, &mut head)?;
    let mut sum = Sha256::new();
    sum.update(&head);
    let mut piece = vec![0; PIECE];
    in_pieces("writing", bytes, stop, say, &mut |at, n| {
        fill(image, &mut piece[..n])?;
        sum.update(&piece[..n]);
        put(out, at, &piece[..n])
    })?;
    if !matches!(read_some(image, &mut [0])?, 0) {
        return Err(Bad::Image("it is longer than when it was checked".into()));
    }
    if sum.hex() != sha256 {
        return Err(Bad::Image("it isn't the released file any more".into()));
    }

    let mut sum = Sha256::new();
    sum.update(&head);
    in_pieces("comparing", bytes, stop, say, &mut |at, n| {
        sum.update(&out.read(at, n).map_err(Bad::Compare)?);
        Ok(())
    })?;
    if sum.hex() != sha256 {
        return Err(Bad::Compare("other bytes came back".into()));
    }
    // A stick smaller than it says starts over at its real end: the image's end is then where its
    // first MiB goes, and each reads right until the other is written.
    if !zeros(&out.read(0, HEAD).map_err(Bad::Compare)?) {
        return Err(Bad::Compare("its end lies over its start".into()));
    }
    Ok(head)
}

/// The image's first MiB, its first 4 KiB last, compared.
fn put_head(out: &mut dyn Raw, head: &[u8]) -> Result<(), Bad> {
    put(out, BOOT as u64, &head[BOOT..])?;
    put(out, 0, &head[..BOOT])?;
    if out.read(0, HEAD).map_err(Bad::Compare)? == head {
        Ok(())
    } else {
        Err(Bad::Compare("its first bytes came back as others".into()))
    }
}

/// N, at most MOST.
fn len(n: u64, most: usize) -> usize {
    usize::try_from(n).map_or(most, |n| n.min(most))
}

/// ACT on each piece from `HEAD` to BYTES: where it is, and its length.
fn in_pieces(
    what: &str,
    bytes: u64,
    stop: Option<&AtomicBool>,
    say: &mut dyn FnMut(&str),
    act: &mut dyn FnMut(u64, usize) -> Result<(), Bad>,
) -> Result<(), Bad> {
    let (mut at, mut told) = (HEAD as u64, 0);
    while at < bytes {
        if stop.is_some_and(|f| f.load(Ordering::SeqCst)) {
            return Err(Bad::Stopped);
        }
        let n = len(bytes - at, PIECE);
        act(at, n)?;
        at += n as u64;
        let tenth = at * 10 / bytes;
        if tenth > told {
            told = tenth;
            say(&format!("{what}: {tenth}0%"));
        }
    }
    Ok(())
}

/// B filled from IMAGE.
fn fill(image: &mut dyn Read, b: &mut [u8]) -> Result<(), Bad> {
    let mut have = 0;
    while have < b.len() {
        match read_some(image, &mut b[have..])? {
            0 => return Err(Bad::Image("it is shorter than when it was checked".into())),
            n => have += n,
        }
    }
    Ok(())
}

/// As `Read::read`, but an interrupted read is tried again.
fn read_some(image: &mut dyn Read, b: &mut [u8]) -> Result<usize, Bad> {
    loop {
        match image.read(b) {
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            done => return done.map_err(|e| Bad::Image(e.to_string())),
        }
    }
}

/// Linux's `O_DIRECT`, which differs by architecture; None for one not listed.
const O_DIRECT: Option<i32> = if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
    Some(0o200_000)
} else if cfg!(any(
    target_arch = "x86",
    target_arch = "x86_64",
    target_arch = "riscv64"
)) {
    Some(0o40_000)
} else {
    None
};

/// B written to F at AT from memory that is aligned, as `O_DIRECT` wants it.
fn write_aligned(f: &File, at: u64, b: &[u8]) -> std::io::Result<()> {
    const ALIGN: usize = 4096;
    let mut room = vec![0; b.len() + ALIGN];
    let pad = room.as_ptr().align_offset(ALIGN).min(ALIGN);
    let aligned = &mut room[pad..pad + b.len()];
    aligned.copy_from_slice(b);
    f.write_all_at(aligned, at)
}

/// A disk while this program has it: the lock for as long as this lives, and
/// the exclusive file until `written`.  In a card reader these hold the reader,
/// not the card: another card in it changes the kernel's number in SEQ.
pub struct Taken {
    /// Held for its lock, which keeps udev, and so the desktop, away.
    _lock: File,
    io: Option<File>,
    /// What is written goes through this, past the cache (`by_sectors`).
    sectors: Option<File>,
    dev: PathBuf,
    bytes: u64,
    seq: PathBuf,
    /// What was in SEQ; None: an old kernel has no such number.
    was: Option<String>,
}

impl Taken {
    /// LOCK: DEV open and locked.  IO: DEV open for this program alone.  SEQ:
    /// its `diskseq` in sysfs.
    pub fn new(lock: File, io: File, dev: PathBuf, bytes: u64, seq: PathBuf) -> Self {
        Taken {
            _lock: lock,
            io: Some(io),
            sectors: None,
            dev,
            bytes,
            was: std::fs::read_to_string(&seq).ok(),
            seq,
        }
    }

    /// Lets the exclusive file go, and keeps the lock.
    pub fn written(&mut self) {
        self.sectors = None;
        self.io = None;
    }

    /// From now on a write goes past the cache, and touches the sectors it
    /// names and no other.  Through the cache the kernel writes whole pages: a
    /// write beside partition 4 would write some of that again.
    ///
    /// # Errors
    ///
    /// The device can't be opened so.
    pub fn by_sectors(&mut self) -> Result<(), String> {
        use std::os::unix::fs::{FileTypeExt as _, OpenOptionsExt as _};
        let mut how = File::options();
        how.read(true).write(true);
        let md = std::fs::metadata(&self.dev).map_err(|e| e.to_string())?;
        // (An ordinary file, a test's, has no sectors.)
        if md.file_type().is_block_device() {
            how.custom_flags(O_DIRECT.ok_or("this architecture isn't supported")?);
        }
        let file = how.open(&self.dev).map_err(|e| e.to_string())?;
        self.unchanged()?;
        self.sectors = Some(file);
        Ok(())
    }

    /// Whether `by_sectors` was called, and it isn't `written` yet.
    pub fn is_by_sectors(&self) -> bool {
        self.sectors.is_some()
    }

    /// Still the card or stick that was taken.
    ///
    /// # Errors
    ///
    /// It isn't.
    pub fn unchanged(&self) -> Result<(), String> {
        if self.was.is_none() || std::fs::read_to_string(&self.seq).ok() == self.was {
            Ok(())
        } else {
            Err("it was taken out, or another is in its place".into())
        }
    }

    fn io(&self) -> std::io::Result<&File> {
        self.unchanged().map_err(std::io::Error::other)?;
        let gone = || std::io::Error::other("it isn't held any more");
        self.io.as_ref().ok_or_else(gone)
    }
}

impl Raw for Taken {
    fn size(&self) -> u64 {
        self.bytes
    }

    fn write(&mut self, at: u64, b: &[u8]) -> std::io::Result<()> {
        let io = self.io()?;
        match &self.sectors {
            Some(sectors) => write_aligned(sectors, at, b),
            None => io.write_all_at(b, at),
        }
    }

    fn sync(&mut self) -> std::io::Result<()> {
        let io = self.io()?;
        self.sectors.as_ref().unwrap_or(io).sync_all()
    }

    fn read(&mut self, at: u64, len: usize) -> Result<Vec<u8>, String> {
        // Opened each time: of an ordinary file (a test's) it keeps the first MiB.
        let device = FileSource::open_direct(&self.dev).map_err(|e| e.to_string())?;
        // (Only now: by this opening the kernel notices another card, and takes it.)
        self.unchanged()?;
        device.read_exact_at(at, len).ok_or_else(|| {
            let ends = || format!("it ends before byte {}", at + len as u64);
            device.read_error().unwrap_or_else(ends)
        })
    }

    fn sees_a_swap(&self) -> bool {
        self.was.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::bytes::sha256_hex;
    use std::io::Error;

    const MIB: usize = 1 << 20;

    /// A stick in memory.
    struct Mem {
        disk: Vec<u8>,
        /// Each write, sync and read.
        log: Vec<String>,
        /// The writes and syncs asked for.
        asked: usize,
        /// The write or sync that fails, half of it done, counted from 1.
        fails: Option<usize>,
        /// From this one on, nothing works: the program ended, or the stick
        /// is out.
        gone: Option<usize>,
        /// From this one on, all is taken and nothing kept.
        drops: Option<usize>,
        /// It really has only this many bytes, and starts over after them.
        wraps: Option<usize>,
        /// The byte it gives back as another.
        wrong: Option<usize>,
        /// This stop is set at this write or sync.
        stops: Option<(usize, &'static AtomicBool)>,
        /// At this call another card is in its place, OTHER: a write or sync
        /// fails once.  SEES: it is noticed.
        swapped: Option<usize>,
        other: Vec<u8>,
        sees: bool,
    }

    impl Mem {
        fn new(size: usize) -> Self {
            Mem {
                disk: vec![0xee; size],
                log: Vec::new(),
                asked: 0,
                fails: None,
                gone: None,
                drops: None,
                wraps: None,
                wrong: None,
                stops: None,
                swapped: None,
                other: vec![0xdd; size],
                sees: true,
            }
        }

        /// A call, as LINE in the log: whether it is on the other card now.
        fn call(&mut self, line: String) -> Result<bool, String> {
            self.log.push(line);
            let now = self.log.len();
            let is_other = self.swapped.is_some_and(|at| now >= at);
            if is_other && self.sees {
                return Err("another is in its place".into());
            }
            if self.swapped == Some(now) && !self.log[now - 1].starts_with("read") {
                return Err("I/O error".into());
            }
            Ok(is_other)
        }

        /// The next write or sync: whether it is done; an error half-way.
        fn next(&mut self) -> std::io::Result<bool> {
            self.asked += 1;
            let n = self.asked;
            if let Some((_, stop)) = self.stops.filter(|(at, _)| *at == n) {
                stop.store(true, Ordering::SeqCst);
            }
            if self.gone.is_some_and(|at| n >= at) {
                return Err(Error::other("no such device"));
            }
            Ok(self.drops.is_none_or(|at| n < at))
        }

        fn at(&self, at: usize) -> usize {
            at % self.wraps.unwrap_or(usize::MAX)
        }
    }

    impl Raw for Mem {
        fn size(&self) -> u64 {
            self.disk.len() as u64
        }

        fn write(&mut self, at: u64, b: &[u8]) -> std::io::Result<()> {
            let start = usize::try_from(at).unwrap();
            assert!(start + b.len() <= self.disk.len(), "past the end");
            let what = if zeros(b) { "zeros" } else { "write" };
            let line = format!("{what} {at}+{}", b.len());
            if self.call(line).map_err(Error::other)? {
                self.other[start..start + b.len()].copy_from_slice(b);
                return Ok(());
            }
            let kept = self.next()?;
            let bad = self.fails == Some(self.asked);
            let b = if bad { &b[..b.len() / 2] } else { b };
            if kept {
                for (i, part) in b.chunks(MIB / 2).enumerate() {
                    let to = self.at(start + i * MIB / 2);
                    self.disk[to..to + part.len()].copy_from_slice(part);
                }
            }
            if bad {
                return Err(Error::other("I/O error"));
            }
            Ok(())
        }

        fn sync(&mut self) -> std::io::Result<()> {
            if self.call("sync".into()).map_err(Error::other)? {
                return Ok(());
            }
            self.next()?;
            if self.fails == Some(self.asked) {
                return Err(Error::other("I/O error"));
            }
            Ok(())
        }

        fn read(&mut self, at: u64, len: usize) -> Result<Vec<u8>, String> {
            if self.call(format!("read {at}+{len}"))? {
                let start = usize::try_from(at).unwrap();
                return Ok(self.other[start..start + len].to_vec());
            }
            if self.gone.is_some_and(|gone| self.asked >= gone) {
                return Err("no such device".into());
            }
            let start = usize::try_from(at).unwrap();
            let mut b: Vec<u8> = (start..start + len)
                .map(|i| self.disk[self.at(i)])
                .collect();
            if let Some(b) = self.wrong.and_then(|i| b.get_mut(i.checked_sub(start)?)) {
                *b ^= 1;
            }
            Ok(b)
        }

        fn sees_a_swap(&self) -> bool {
            self.sees
        }
    }

    /// N bytes, no two pieces of them alike.
    fn image(n: usize) -> Vec<u8> {
        let word = |i: u64| (i + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15).to_le_bytes();
        (0..).flat_map(word).take(n).collect()
    }

    /// IMAGE put on OUT, signed as SIGNED: what became of it, and what was said.
    fn put_on(
        out: &mut Mem,
        image: &[u8],
        signed: &[u8],
        stop: Option<&AtomicBool>,
    ) -> (Result<(), Failed>, Vec<String>) {
        let mut said = Vec::new();
        let done = put_image(
            out,
            &mut &image[..],
            signed.len() as u64,
            &sha256_hex(signed),
            stop,
            &mut |l| said.push(l.into()),
        );
        (done, said)
    }

    /// `empty` says what the stick is.
    fn told_right(out: &Mem, done: &Result<(), Failed>) {
        if let Err(f) = done {
            assert!(!f.empty || zeros(&out.disk[..HEAD]), "{f:?}");
        }
    }

    #[test]
    fn written_in_this_order_and_compared() {
        // Two pieces, the second not a multiple of 4096.
        let image = image(HEAD + PIECE + 5000);
        let size = 24 * MIB;
        let mut out = Mem::new(size);
        let (done, said) = put_on(&mut out, &image, &image, None);
        assert_eq!(done, Ok(()));
        let end = HEAD + PIECE;
        assert_eq!(
            out.log,
            [
                format!("zeros 0+{HEAD}"),
                "sync".into(),
                format!("read 0+{HEAD}"),
                format!("zeros {}+{HEAD}", size - HEAD),
                "sync".into(),
                format!("write {HEAD}+{PIECE}"),
                "sync".into(),
                format!("write {end}+5000"),
                "sync".into(),
                format!("read {HEAD}+{PIECE}"),
                format!("read {end}+5000"),
                format!("read 0+{HEAD}"),
                format!("write {BOOT}+{}", HEAD - BOOT),
                "sync".into(),
                format!("write 0+{BOOT}"),
                "sync".into(),
                format!("read 0+{HEAD}"),
            ]
        );
        assert_eq!(
            said,
            [
                "writing: 90%",
                "writing: 100%",
                "comparing: 90%",
                "comparing: 100%"
            ]
        );
        // What was between the image and the disk's last MiB stays.
        assert!(out.disk[..image.len()] == image);
        assert!(
            out.disk[image.len()..size - HEAD]
                .iter()
                .all(|&b| b == 0xee)
        );
        assert!(zeros(&out.disk[size - HEAD..]));
    }

    /// The disk's end is wiped only after the image.
    #[test]
    fn a_disk_hardly_bigger_than_the_image() {
        let image = image(2 * MIB + 700);
        for more in [0, 1, 4096, MIB, MIB + 1] {
            let mut out = Mem::new(image.len() + more);
            let (done, _) = put_on(&mut out, &image, &image, None);
            assert_eq!(done, Ok(()), "{more}");
            assert!(out.disk[..image.len()] == image, "{more}");
            let wiped = &out.disk[image.len() + more.saturating_sub(MIB)..];
            assert!(zeros(wiped), "{more}");
        }
    }

    /// A write that is cut, wherever: nothing was written yet, or the stick
    /// starts nothing, or it is whole.
    #[test]
    fn cut_or_failing_at_each_step() {
        let image = image(5 * MIB / 2);
        let size = 4 * MIB;
        let right = |disk: &[u8]| disk[..image.len()] == image;
        let steps = 10;
        for n in 1..=steps {
            let mut out = Mem::new(size);
            out.gone = Some(n);
            let (done, _) = put_on(&mut out, &image, &image, None);
            let f = done.unwrap_err();
            assert!(matches!(f.bad, Bad::Write(_, ref why) if why == "no such device"));
            // (Read as zeros once, and not written since.)
            assert_eq!(f.empty, (3..=6).contains(&n), "{n}");
            let untouched = out.disk.iter().all(|&b| b == 0xee);
            assert!(
                untouched || zeros(&out.disk[..BOOT]) || right(&out.disk),
                "{n}"
            );
            assert_eq!(untouched, n == 1);
            assert_eq!(right(&out.disk), n == steps);

            let mut out = Mem::new(size);
            out.fails = Some(n);
            let (done, _) = put_on(&mut out, &image, &image, None);
            let f = done.unwrap_err();
            let at = [0, 3 * MIB, HEAD, BOOT, 0][(n - 1) / 2] as u64;
            assert_eq!(f.bad, Bad::Write(at, "I/O error".into()), "{n}");
            assert_eq!(f.empty, n > 2, "{n}");
            assert!(!f.empty || zeros(&out.disk[..HEAD]), "{n}");
        }
        let mut out = Mem::new(size);
        out.fails = Some(steps + 1);
        assert_eq!(put_on(&mut out, &image, &image, None).0, Ok(()));
        assert_eq!(out.asked, steps);
    }

    #[test]
    fn a_stick_that_lies() {
        let image = image(5 * MIB / 2);
        let compare = |why: &str| Bad::Compare(why.into());
        // It drops what it is given, from the start or later.  (Syncs and the zeros at the
        // disk's end keep nothing that counts.)
        for n in 1..=10 {
            let mut out = Mem::new(4 * MIB);
            out.drops = Some(n);
            let (done, _) = put_on(&mut out, &image, &image, None);
            told_right(&out, &done);
            let want = match n {
                1 => Err((compare("it doesn't keep what is written"), false)),
                2..=5 => Err((compare("other bytes came back"), true)),
                6 | 7 => Err((compare("its first bytes came back as others"), true)),
                // (Its first MiB can't be wiped any more.)
                8 | 9 => Err((compare("its first bytes came back as others"), false)),
                _ => Ok(()),
            };
            assert_eq!(done.map_err(|f| (f.bad, f.empty)), want, "{n}");
        }
        // One byte comes back as another: in the first MiB, in the middle, the last one.
        for (at, why) in [
            (9, "it doesn't keep what is written"),
            (HEAD, "other bytes came back"),
            (2 * MIB, "other bytes came back"),
            (image.len() - 1, "other bytes came back"),
        ] {
            let mut out = Mem::new(4 * MIB);
            out.wrong = Some(at);
            let (done, _) = put_on(&mut out, &image, &image, None);
            told_right(&out, &done);
            assert_eq!(done.unwrap_err().bad, compare(why), "{at}");
        }
        // Half as big as it says: the image's end lies over its start, and is wiped.
        let mut out = Mem::new(4 * MIB);
        out.wraps = Some(2 * MIB);
        let (done, _) = put_on(&mut out, &image, &image, None);
        told_right(&out, &done);
        let want = Failed {
            bad: compare("its end lies over its start"),
            empty: true,
        };
        assert_eq!(done, Err(want));
    }

    /// Another card in the reader, at any call: not a byte of it is changed.
    #[test]
    fn a_card_swapped_for_another() {
        let image = image(5 * MIB / 2);
        let mut whole = Mem::new(4 * MIB);
        assert_eq!(put_on(&mut whole, &image, &image, None).0, Ok(()));
        for at in 1..=whole.log.len() {
            for sees in [true, false] {
                let mut out = Mem::new(4 * MIB);
                (out.swapped, out.sees) = (Some(at), sees);
                let (done, _) = put_on(&mut out, &image, &image, None);
                assert!(done.is_err(), "{at} {sees}");
                told_right(&out, &done);
                assert!(out.other.iter().all(|&b| b == 0xdd), "{at} {sees}");
            }
        }
    }

    #[test]
    fn an_image_that_changed() {
        let good = image(5 * MIB / 2);
        let changed = "it isn't the released file any more";
        let (short, long) = (
            "it is shorter than when it was checked",
            "it is longer than when it was checked",
        );
        let flipped = |at: usize| {
            let mut b = good.clone();
            b[at] ^= 1;
            b
        };
        for (bytes, why) in [
            (flipped(0), changed),
            (flipped(HEAD), changed),
            (flipped(good.len() - 1), changed),
            (good[..HEAD / 2].to_vec(), short),
            (good[..good.len() - 1].to_vec(), short),
            ([&good[..], b"x"].concat(), long),
        ] {
            let mut out = Mem::new(4 * MIB);
            let (done, _) = put_on(&mut out, &bytes, &good, None);
            told_right(&out, &done);
            let want = Failed {
                bad: Bad::Image(why.into()),
                empty: true,
            };
            assert_eq!(done, Err(want));
            // Its first MiB was never written.
            assert!(!out.log.iter().any(|l| l.starts_with("write 0+")));
        }
    }

    #[test]
    fn stopped_before_a_piece() {
        let image = image(HEAD + PIECE + 5000);
        // At the disk's end being wiped, in the first piece, and in the last (seen when
        // comparing).
        for (at, written) in [(3, 0), (5, 1), (8, 2)] {
            let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
            let mut out = Mem::new(20 * MIB);
            out.stops = Some((at, stop));
            let (done, _) = put_on(&mut out, &image, &image, Some(stop));
            let want = Failed {
                bad: Bad::Stopped,
                empty: true,
            };
            assert_eq!(done, Err(want), "{at}");
            told_right(&out, &done);
            let writes = out.log.iter().filter(|l| l.starts_with("write"));
            assert_eq!(writes.count(), written, "{at}");
        }
    }

    #[test]
    fn taken_reads_what_it_wrote_and_lets_go() {
        let tmp = bko_holt::testutil::TempDir::new("bko-backup-raw");
        let p = tmp.path().join("disk");
        std::fs::write(&p, vec![7; 3 * MIB]).unwrap();
        let open = || File::options().read(true).write(true).open(&p).unwrap();
        let seq = tmp.path().join("diskseq");
        let take = || Taken::new(open(), open(), p.clone(), 3 << 20, seq.clone());
        assert!(!take().sees_a_swap(), "an old kernel");
        assert_eq!(take().write(0, &[7]).ok(), Some(()));
        std::fs::write(&seq, "9\n").unwrap();
        let mut taken = take();
        assert!(taken.sees_a_swap());
        assert_eq!(taken.size(), 3 << 20);
        assert_eq!(taken.read(5, 2), Ok(vec![7, 7]));
        // In the first MiB too, which the reader of an ordinary file keeps.
        taken.write(5, b"ab").unwrap();
        taken.sync().unwrap();
        assert_eq!(taken.read(4, 4), Ok(b"\x07ab\x07".to_vec()));
        let past = taken.read((3 << 20) - 1, 2);
        assert_eq!(past, Err(format!("it ends before byte {}", 3 * MIB + 1)));
        // Another card, then none.
        let other = "it was taken out, or another is in its place";
        for change in [
            |p: &PathBuf| std::fs::write(p, "10\n"),
            |p: &PathBuf| std::fs::remove_file(p),
        ] {
            change(&seq).unwrap();
            assert_eq!(taken.write(0, b"x").unwrap_err().to_string(), other);
            assert_eq!(taken.sync().unwrap_err().to_string(), other);
            assert_eq!(taken.read(0, 1), Err(other.into()));
        }
        std::fs::write(&seq, "9\n").unwrap();
        assert_eq!(taken.read(0, 1), Ok(vec![7]));
        taken.written();
        let gone = taken.write(0, b"x").unwrap_err().to_string();
        assert_eq!(gone, "it isn't held any more");
        assert!(taken.sync().is_err());
        assert_eq!(taken.read(5, 1), Ok(b"a".to_vec()));
        std::fs::remove_file(&p).unwrap();
        assert!(taken.read(0, 1).is_err());
    }
}
