//! Reading raw bytes: block devices and images through `ByteSource`, and the
//! little helpers that pull integers, GUIDs and strings out of on-disk
//! structures.  Every getter returns 0 / empty past the end of its slice
//! instead of panicking: on-disk data is never trusted.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use std::cell::OnceCell;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::FileExt;
use std::path::Path;

/// Reads at most `max` bytes from `path`, failing if the file is larger.
///
/// # Errors
///
/// When `path` can't be opened or read, and `InvalidData` when it holds
/// more than `max` bytes.
pub fn read_bounded(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    let f = File::open(path)?;
    let mut buf = Vec::new();
    f.take(max.saturating_add(1)).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{} exceeds {max} byte limit", path.display()),
        ));
    }
    Ok(buf)
}

/// The last `max` bytes of the file at `path` (all of it when it's no
/// bigger): for a log, whose end is what's wanted.
///
/// # Errors
///
/// When `path` can't be opened, its size read, or it can't be sought or
/// read.
pub fn read_tail(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    if len > max {
        f.seek(SeekFrom::Start(len - max))?;
    }
    let mut buf = Vec::new();
    f.take(max).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Reads at most `max` bytes of UTF-8 text from `path`, failing if larger or invalid UTF-8.
///
/// # Errors
///
/// As [`read_bounded`], and `InvalidData` when the bytes aren't UTF-8.
pub fn read_to_string_bounded(path: &Path, max: u64) -> std::io::Result<String> {
    let b = read_bounded(path, max)?;
    String::from_utf8(b).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Something that can be read at an offset: a block device, an image, or a
/// buffer in a test.
pub trait ByteSource {
    fn size(&self) -> u64;
    /// Up to `len` bytes at `offset`; fewer at the end or on a read error.
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8>;

    /// Exactly `len` bytes at `offset`, or None.
    fn read_exact_at(&self, offset: u64, len: usize) -> Option<Vec<u8>> {
        let b = self.read_at(offset, len);
        (b.len() == len).then_some(b)
    }
}

pub struct MemSource(pub Vec<u8>);

impl ByteSource for MemSource {
    fn size(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        let Ok(start) = usize::try_from(offset) else {
            return Vec::new();
        };
        if start >= self.0.len() {
            return Vec::new();
        }
        let end = start.saturating_add(len).min(self.0.len());
        self.0[start..end].to_vec()
    }
}

/// How much of a device's start `FileSource` keeps after the first read
/// there: every signature this tool looks for at the start of a device lies
/// within it (a ZFS label is the largest, 256 KiB).
pub const HEAD: usize = 1 << 20;

pub struct FileSource {
    file: File,
    size: u64,
    head: OnceCell<Vec<u8>>,
    /// Opened with `O_DIRECT` (`open_direct`); `head` is then unused.
    direct: bool,
    /// The same device opened without it, for what can't be read with it
    /// (`open_now`).
    cached: Option<File>,
    /// The first read that failed (`read_error`).
    failed: OnceCell<(u64, String)>,
    /// A byte whose block can't be read, for tests (`fail_read`).
    #[cfg(test)]
    bad: Option<u64>,
}

#[cfg(test)]
thread_local! {
    static BAD: std::cell::RefCell<Vec<(std::path::PathBuf, u64)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// From now on in this thread, a `FileSource` of the file at PATH fails to
/// read the 4 KiB block with byte AT in it, as a disk with a bad sector does.
#[cfg(test)]
pub(crate) fn fail_read(path: &Path, at: u64) {
    BAD.with(|b| b.borrow_mut().push((path.to_path_buf(), at)));
}

#[cfg(test)]
fn bad_of(path: &Path) -> Option<u64> {
    BAD.with(|b| b.borrow().iter().find(|(p, _)| p == path).map(|x| x.1))
}

/// What `FileSource` reads in: a multiple of it at a multiple of it (into
/// memory at one, with `O_DIRECT`), whatever the sector size.
const BLOCK: u64 = 4096;

/// Linux's `O_DIRECT`, from its fcntl.h (holt has no libc crate): it differs
/// by architecture.  None for one not listed.
#[cfg(target_os = "linux")]
const fn o_direct() -> Option<i32> {
    if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
        Some(0o200_000)
    } else if cfg!(any(target_arch = "powerpc", target_arch = "powerpc64")) {
        Some(0o400_000)
    } else if cfg!(any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "riscv64",
        target_arch = "s390x",
        target_arch = "loongarch64"
    )) {
        Some(0o40_000)
    } else {
        None
    }
}

impl FileSource {
    /// Opens a block device or image read-only.  Its size is where a seek to
    /// the end lands, which works for block devices as well as files.
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let mut file = File::open(path)?;
        let size = file.seek(SeekFrom::End(0))?;
        Ok(Self {
            file,
            size,
            head: OnceCell::new(),
            direct: false,
            cached: None,
            failed: OnceCell::new(),
            #[cfg(test)]
            bad: bad_of(path),
        })
    }

    /// `open`, but a Linux block device is read past its page cache
    /// (`O_DIRECT`): what the disk holds.  The kernel keeps one cache for a
    /// disk and one for each of its partitions, so a read through one node
    /// can give bytes older than a write through another (md's own writes
    /// pass them all).  Such a write must have been synced first.  An image
    /// file has one cache, always right, and is read as by `open`; so is any
    /// device elsewhere.  A block device that can't be opened so is an
    /// error, never read through the cache instead.
    ///
    /// # Errors
    ///
    /// When `path` can't be opened (so), or sought to its end.
    pub fn open_direct(path: &Path) -> std::io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::FileTypeExt;
            if std::fs::metadata(path)?.file_type().is_block_device() {
                return Self::open_o_direct(path);
            }
        }
        Self::open(path)
    }

    #[cfg(target_os = "linux")]
    fn open_o_direct(path: &Path) -> std::io::Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let flag = o_direct().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "no O_DIRECT known for this architecture",
            )
        })?;
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(flag)
            .open(path)?;
        let size = file.seek(SeekFrom::End(0))?;
        Ok(Self {
            file,
            size,
            head: OnceCell::new(),
            direct: true,
            cached: None,
            failed: OnceCell::new(),
            #[cfg(test)]
            bad: bad_of(path),
        })
    }

    /// `open_direct`, but what can't be read so is read through the page
    /// cache: where a bad sector is anywhere in the read, which then gives
    /// nothing, and all of a disk whose logical blocks are larger than
    /// `BLOCK`.  That too is what the disk holds, once the node's cache was
    /// emptied (`Sys::flush`).
    ///
    /// # Errors
    ///
    /// When `path` can't be opened, or sought to its end.
    pub fn open_now(path: &Path) -> std::io::Result<Self> {
        let through = Self::open(path)?;
        Ok(match Self::open_direct(path) {
            Ok(past) if past.direct => Self {
                cached: Some(through.file),
                ..past
            },
            _ => through,
        })
    }

    /// Opens a disk device whose size the caller knows: a BSD's or illumos'
    /// character device may not seek to its end.
    pub fn open_sized(path: &Path, size: u64) -> std::io::Result<Self> {
        Ok(Self {
            file: File::open(path)?,
            size,
            head: OnceCell::new(),
            direct: false,
            cached: None,
            failed: OnceCell::new(),
            #[cfg(test)]
            bad: bad_of(path),
        })
    }

    /// The same open file, with the size the caller knows.  Not a second
    /// open: NetBSD refuses to open a block device that is open already
    /// (EBUSY; its rescue image's /dev/ld1a, `HoltTest2`'s netbsd11+img).
    pub fn with_size(self, size: u64) -> Self {
        Self {
            file: self.file,
            size,
            head: OnceCell::new(),
            direct: self.direct,
            cached: self.cached,
            failed: OnceCell::new(),
            #[cfg(test)]
            bad: self.bad,
        }
    }

    /// The first read that failed so far, in words: "can't be read at byte
    /// 4096 (Input/output error (os error 5))".  (Not one past the page
    /// cache that then went through it, `open_now`.)  `read_at` ends a failed
    /// read as it ends one at the device's end, so what must tell an empty
    /// disk from one it can't read asks here once it has read.  Only an
    /// error the system gives, at a byte inside `size`: a read that just
    /// ends early (a tool gave too large a size) isn't a bad sector.
    pub fn read_error(&self) -> Option<String> {
        self.failed
            .get()
            .map(|(at, why)| format!("can't be read at byte {at} ({why})"))
    }

    /// Reads whole 4 KiB blocks: a BSD's or illumos' raw disk device takes
    /// only reads that start and end on a sector boundary.
    /// An offset from disk data can be anything: one whose end doesn't fit
    /// in a u64 reads nothing (unchecked, it wrapped, and `end - start`
    /// asked for a buffer the size of the device).
    fn raw_read(&self, offset: u64, len: usize) -> Vec<u8> {
        const A: u64 = BLOCK;
        let Some(stop) = offset.checked_add(len as u64) else {
            return Vec::new();
        };
        // O_DIRECT takes no read that ends off a sector, as one past the end may.
        let stop = if self.direct {
            stop.min(self.size)
        } else {
            stop
        };
        if stop < offset {
            return Vec::new();
        }
        let start = offset - offset % A;
        let end = stop.div_ceil(A).saturating_mul(A).min(self.size.max(stop));
        let skip = (offset - start) as usize;
        let mut b = self.raw_read_exact(start, (end - start) as usize);
        if skip >= b.len() {
            return Vec::new();
        }
        b.drain(..skip);
        b.truncate(len);
        b
    }

    fn raw_read_exact(&self, offset: u64, len: usize) -> Vec<u8> {
        // O_DIRECT also wants the memory it reads into aligned.
        let spare = if self.direct { BLOCK as usize } else { 0 };
        let mut buf = vec![0u8; len.saturating_add(spare)];
        let pad = if self.direct {
            buf.as_ptr().align_offset(BLOCK as usize).min(spare)
        } else {
            0
        };
        // tmpfs, where the tests run, takes a direct read that a disk refuses.
        debug_assert!(
            !self.direct
                || (offset % BLOCK == 0
                    && (len as u64 % BLOCK == 0 || offset + len as u64 == self.size)
                    && buf[pad..].as_ptr().align_offset(BLOCK as usize) == 0),
            "unaligned O_DIRECT read: {offset}+{len}"
        );
        let mut file = &self.file;
        let mut got = 0;
        while got < len {
            let at = offset + got as u64;
            match self.read_some(file, &mut buf[pad + got..pad + len], at) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => match &self.cached {
                    Some(c) if !std::ptr::eq(file, c) => file = c,
                    _ => {
                        if at < self.size {
                            self.failed.get_or_init(|| (at, e.to_string()));
                        }
                        break;
                    }
                },
            }
        }
        buf.truncate(pad + got);
        buf.drain(..pad);
        buf
    }

    /// One read of FILE (`file`, or `cached`) at byte AT.
    fn read_some(&self, file: &File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
        #[cfg(test)]
        if let Some(block) = self.bad.map(|b| b - b % BLOCK) {
            if at >= block && at < block + BLOCK {
                return Err(std::io::Error::from_raw_os_error(5));
            }
            if at < block && at + buf.len() as u64 > block {
                return file.read_at(&mut buf[..(block - at) as usize], at);
            }
        }
        file.read_at(buf, at)
    }
}

impl ByteSource for FileSource {
    fn size(&self) -> u64 {
        self.size
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        // A direct read with a bad sector anywhere in it gives nothing, so
        // a direct source reads only the blocks asked for, not the head.
        if !self.direct && offset.saturating_add(len as u64) <= HEAD as u64 {
            let head = self.head.get_or_init(|| self.raw_read(0, HEAD));
            let got = MemSource::slice(head, offset as usize, len);
            // The head cut short by a bad sector: what is after that is
            // read by itself, unless nothing at all could be read.
            if got.len() == len || head.is_empty() || self.failed.get().is_none() {
                return got;
            }
        }
        self.raw_read(offset, len)
    }
}

/// A window onto part of another source: a partition of a disk read
/// through the whole disk's device (BSDs name no device for an MBR slice's
/// disklabel partitions on another system's disk, and need none here).
/// Linux may have an old copy of it there: `Sys::open_part`.
pub struct OffsetSource<'a> {
    pub inner: &'a dyn ByteSource,
    pub start: u64,
    pub len: u64,
}

impl ByteSource for OffsetSource<'_> {
    fn size(&self) -> u64 {
        self.len
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        if offset >= self.len {
            return Vec::new();
        }
        let len = (len as u64).min(self.len - offset) as usize;
        // `start` can come from disk data (a disklabel64's offset).
        let Some(at) = self.start.checked_add(offset) else {
            return Vec::new();
        };
        self.inner.read_at(at, len)
    }
}

impl MemSource {
    fn slice(b: &[u8], start: usize, len: usize) -> Vec<u8> {
        if start >= b.len() {
            return Vec::new();
        }
        b[start..(start + len).min(b.len())].to_vec()
    }
}

fn arr<const N: usize>(b: &[u8], o: usize) -> Option<[u8; N]> {
    b.get(o..o.checked_add(N)?).and_then(|s| s.try_into().ok())
}

pub fn le16(b: &[u8], o: usize) -> u16 {
    arr(b, o).map_or(0, u16::from_le_bytes)
}
pub fn le32(b: &[u8], o: usize) -> u32 {
    arr(b, o).map_or(0, u32::from_le_bytes)
}
pub fn le64(b: &[u8], o: usize) -> u64 {
    arr(b, o).map_or(0, u64::from_le_bytes)
}
pub fn be16(b: &[u8], o: usize) -> u16 {
    arr(b, o).map_or(0, u16::from_be_bytes)
}
pub fn be32(b: &[u8], o: usize) -> u32 {
    arr(b, o).map_or(0, u32::from_be_bytes)
}
pub fn be64(b: &[u8], o: usize) -> u64 {
    arr(b, o).map_or(0, u64::from_be_bytes)
}
pub fn u8_at(b: &[u8], o: usize) -> u8 {
    b.get(o).copied().unwrap_or(0)
}

/// `b[o..o+n]`, or an empty slice when out of range.
pub fn sub(b: &[u8], o: usize, n: usize) -> &[u8] {
    b.get(o..o.saturating_add(n)).unwrap_or(&[])
}

pub fn is_zero(b: &[u8]) -> bool {
    b.iter().all(|&x| x == 0)
}

/// A GUID as EFI stores it (first three fields little-endian), in the
/// lower-case form /dev/disk/by-partuuid uses.
pub fn guid(b: &[u8]) -> String {
    let b = sub(b, 0, 16);
    if b.len() < 16 {
        return String::new();
    }
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        le32(b, 0),
        le16(b, 4),
        le16(b, 6),
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    )
}

/// Sixteen bytes in on-disk order as a UUID (ext4, XFS, btrfs, md).
pub fn uuid(b: &[u8]) -> String {
    let b = sub(b, 0, 16);
    if b.len() < 16 {
        return String::new();
    }
    let h = hex(b);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push_str(&format!("{x:02x}"));
    }
    s
}

/// Bytes up to the first NUL, as text (invalid UTF-8 replaced).
pub fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// A fixed-size label field: up to the first NUL, trailing spaces dropped;
/// None when that leaves nothing.
pub fn label(b: &[u8]) -> Option<String> {
    let s = cstr(b);
    let s = s.trim_end_matches(' ');
    (!s.is_empty()).then(|| s.to_string())
}

/// UTF-16LE up to the first NUL code unit.
pub fn utf16le(b: &[u8]) -> String {
    let units: Vec<u16> = b
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Whether `needle` occurs in `hay`.
pub fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// CRC-32 (IEEE 802.3, reflected), as GPT and zlib use it.
pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(0, data)
}

pub fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    let mut c = !crc;
    for &b in data {
        c = CRC_TABLE[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

#[cfg(test)]
mod tests {
    use super::*;

    /// `read_bounded` refuses a file over its limit; `read_tail` keeps its end.
    #[test]
    fn bounded_and_tail_reads() {
        let t = crate::testutil::TempDir::new("bytes-bounded");
        let p = t.path().join("f");
        std::fs::write(&p, b"0123456789").unwrap();
        assert_eq!(read_bounded(&p, 10).unwrap(), b"0123456789");
        assert_eq!(
            read_bounded(&p, 9).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert_eq!(read_tail(&p, 4).unwrap(), b"6789");
        assert_eq!(read_tail(&p, 10).unwrap(), b"0123456789");
        assert_eq!(read_tail(&p, 99).unwrap(), b"0123456789");
        assert!(read_tail(&t.path().join("missing"), 4).is_err());
    }

    #[test]
    fn crc32_check_values() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(
            crc32(b"The quick brown fox jumps over the lazy dog"),
            0x414f_a339
        );
        let split = crc32_update(crc32(b"12345"), b"6789");
        assert_eq!(split, 0xcbf4_3926);
    }

    #[test]
    fn integers() {
        let b = [1u8, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(le16(&b, 0), 0x0201);
        assert_eq!(be16(&b, 0), 0x0102);
        assert_eq!(le32(&b, 0), 0x0403_0201);
        assert_eq!(be32(&b, 4), 0x0506_0708);
        assert_eq!(le64(&b, 0), 0x0807_0605_0403_0201);
        assert_eq!(be64(&b, 0), 0x0102_0304_0506_0708);
        assert_eq!(u8_at(&b, 7), 8);
        // Out of range reads are 0, never a panic.
        assert_eq!(le16(&b, 7), 0);
        assert_eq!(le32(&b, 6), 0);
        assert_eq!(le64(&b, 1), 0);
        assert_eq!(be64(&b, usize::MAX - 2), 0);
        assert_eq!(le16(&b, usize::MAX), 0);
        assert_eq!(le32(&b, usize::MAX - 1), 0);
        assert_eq!(u8_at(&b, 8), 0);
        assert_eq!(sub(&b, 6, 4), &[] as &[u8]);
        assert_eq!(sub(&b, usize::MAX, 4), &[] as &[u8]);
        assert_eq!(sub(&b, 6, 2), &[7, 8]);
    }

    #[test]
    fn guid_and_uuid_formats() {
        // The ESP type GUID as it sits in a GPT entry.
        let esp = [
            0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e,
            0xc9, 0x3b,
        ];
        assert_eq!(guid(&esp), "c12a7328-f81f-11d2-ba4b-00a0c93ec93b");
        let raw: Vec<u8> = (0u8..16).collect();
        assert_eq!(uuid(&raw), "00010203-0405-0607-0809-0a0b0c0d0e0f");
        assert_eq!(guid(&raw[..15]), "");
        assert_eq!(uuid(&raw[..3]), "");
    }

    #[test]
    fn strings() {
        assert_eq!(cstr(b"abc\0def"), "abc");
        assert_eq!(cstr(b"abc"), "abc");
        assert_eq!(cstr(b"\xffa\0"), "\u{fffd}a");
        assert_eq!(label(b"EFI        "), Some("EFI".into()));
        assert_eq!(label(b"\0\0\0"), None);
        assert_eq!(label(b"   "), None);
        assert_eq!(label(b"a b \0junk"), Some("a b".into()));
        let w: Vec<u8> = "Linux ☃"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .chain([0, 0, 0x41, 0])
            .collect();
        assert_eq!(utf16le(&w), "Linux ☃");
        assert_eq!(utf16le(&[0x41]), "");
        assert_eq!(hex(&[0, 0xab, 0x10]), "00ab10");
        assert!(contains(b"xxGRUB yy", b"GRUB "));
        assert!(!contains(b"GRU", b"GRUB"));
        assert!(!contains(b"abc", b""));
        assert!(is_zero(&[0, 0]));
        assert!(is_zero(&[]));
        assert!(!is_zero(&[0, 1]));
    }

    #[test]
    fn mem_source_reads() {
        let m = MemSource((0u8..10).collect());
        assert_eq!(m.size(), 10);
        assert_eq!(m.read_at(8, 4), vec![8, 9]);
        assert_eq!(m.read_at(10, 4), Vec::<u8>::new());
        assert_eq!(m.read_at(u64::MAX, 4), Vec::<u8>::new());
        assert_eq!(m.read_exact_at(2, 3), Some(vec![2, 3, 4]));
        assert_eq!(m.read_exact_at(8, 3), None);
    }

    #[test]
    fn file_source_reads_head_and_tail() {
        let dir = crate::testutil::TempDir::new("bytes");
        let path = dir.path().join("img");
        let mut data = vec![0u8; HEAD + 4096];
        for (i, b) in data.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        std::fs::write(&path, &data).unwrap();
        let f = FileSource::open(&path).unwrap();
        assert_eq!(f.size(), data.len() as u64);
        assert_eq!(f.read_at(0, 16), data[0..16].to_vec());
        // Straddling the cached head goes to the file.
        assert_eq!(
            f.read_at(HEAD as u64 - 8, 16),
            data[HEAD - 8..HEAD + 8].to_vec()
        );
        assert_eq!(
            f.read_at(HEAD as u64 + 4000, 200),
            data[HEAD + 4000..].to_vec()
        );
        assert_eq!(f.read_at(data.len() as u64, 10), Vec::<u8>::new());
        assert!(FileSource::open(&dir.path().join("missing")).is_err());
        // with_size keeps the open file and takes the size it's given.
        let s = FileSource::open(&path).unwrap().with_size(HEAD as u64);
        assert_eq!(s.size(), HEAD as u64);
        assert_eq!(s.read_at(0, 16), data[0..16].to_vec());
    }

    /// A block that can't be read: what is before it is given, the first
    /// such read is told by its byte, and neither the device's end nor a
    /// size past it counts as one.
    #[test]
    fn file_source_says_which_read_failed() {
        let dir = crate::testutil::TempDir::new("bytes-bad");
        let path = dir.path().join("img");
        std::fs::write(&path, vec![7u8; HEAD + 8192]).unwrap();
        let good = FileSource::open(&path).unwrap();
        good.read_at(0, 16);
        good.read_at(good.size() - 4, 64);
        good.read_at(good.size() + 4096, 64);
        assert_eq!(good.read_error(), None);
        // A tool's size, larger than the device: its end isn't a bad sector.
        let long = FileSource::open_sized(&path, good.size() + 4096).unwrap();
        assert_eq!(long.read_exact_at(good.size(), 512), None);
        assert_eq!(long.read_error(), None);
        fail_read(&path, 5000);
        let bad = FileSource::open(&path).unwrap();
        assert_eq!(bad.read_error(), None, "nothing was read yet");
        assert_eq!(bad.read_at(0, 4096).len(), 4096);
        assert_eq!(bad.read_at(4096, 512), Vec::<u8>::new());
        let first = bad.read_error().unwrap();
        assert!(
            first.starts_with("can't be read at byte 4096 (") && first.contains("os error 5"),
            "{first}"
        );
        // What is after it is still read, in the head too.
        assert_eq!(bad.read_at(8192, 512), vec![7u8; 512]);
        assert_eq!(bad.read_at(HEAD as u64, 512), vec![7u8; 512]);
        assert_eq!(bad.read_error(), Some(first));
        // The same file by an open that is given its size.
        let sized = FileSource::open(&path).unwrap().with_size(8192);
        assert_eq!(sized.read_exact_at(4096, 512), None);
        assert!(sized.read_error().unwrap().contains(" byte 4096 "));
    }

    /// `O_DIRECT` reads (forced here on a file: a test has no block device)
    /// give what buffered ones do, at any offset and length, past the end
    /// too.  Nothing to test where the file system refuses `O_DIRECT`.
    #[cfg(target_os = "linux")]
    #[test]
    fn file_source_direct_reads_as_buffered() {
        let dir = crate::testutil::TempDir::new("bytes-direct");
        let path = dir.path().join("img");
        let data: Vec<u8> = (0..HEAD + 3 * 4096).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        File::open(&path).unwrap().sync_all().unwrap();
        let d = match FileSource::open_o_direct(&path) {
            Ok(d) => d,
            Err(e) => {
                crate::skip::skip(&format!("no O_DIRECT here: {e}"));
                return;
            }
        };
        let b = FileSource::open(&path).unwrap();
        assert!(d.direct && !b.direct);
        assert_eq!(d.size(), b.size());
        let (head, end) = (HEAD as u64, data.len() as u64);
        for (off, len) in [
            (0, 16),
            (513, 4096),
            (head - 8, 16),
            (head, 4096),
            (head + 1, 4095),
            (head + 4095, 4098),
            (5, HEAD + 4096),
            (end - 3, 3),
            (end - 3, 512),
            (end - 4096, 1 << 20),
            (end, 10),
            (end + 5000, 10),
            (u64::MAX - 512, 16384),
        ] {
            assert_eq!(d.read_at(off, len), b.read_at(off, len), "{off}+{len}");
        }
        assert_eq!(d.read_exact_at(0, data.len()), Some(data));
    }

    /// The same where the size is whole sectors but not whole 4 KiB blocks.
    #[cfg(target_os = "linux")]
    #[test]
    fn file_source_direct_reads_the_last_part_block() {
        let dir = crate::testutil::TempDir::new("bytes-direct-end");
        let path = dir.path().join("img");
        let data: Vec<u8> = (0..HEAD + 4096 + 512).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        File::open(&path).unwrap().sync_all().unwrap();
        let end = data.len() as u64;
        let d = match FileSource::open_o_direct(&path) {
            Ok(d) if !d.raw_read_exact(end - 512, 512).is_empty() => d,
            _ => {
                crate::skip::skip("no O_DIRECT read of 512 bytes here");
                return;
            }
        };
        let b = FileSource::open(&path).unwrap();
        for (off, len) in [(end - 3, 3), (end - 600, 600), (end - 5000, 1 << 20)] {
            assert_eq!(d.read_at(off, len), b.read_at(off, len), "{off}+{len}");
        }
    }

    /// A direct source reads only the blocks asked for, each time: it keeps
    /// no head, which one bad sector in the first MiB would empty.
    #[cfg(target_os = "linux")]
    #[test]
    fn file_source_direct_keeps_no_head() {
        use std::os::unix::fs::FileExt;
        let dir = crate::testutil::TempDir::new("bytes-direct-head");
        let path = dir.path().join("img");
        std::fs::write(&path, vec![1u8; 2 * HEAD]).unwrap();
        let Ok(d) = FileSource::open_o_direct(&path) else {
            crate::skip::skip("no O_DIRECT here");
            return;
        };
        assert_eq!(d.read_at(0, 512), vec![1u8; 512]);
        assert!(d.head.get().is_none());
        let w = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        w.write_all_at(&[2u8; 4096], 4096).unwrap();
        w.sync_all().unwrap();
        assert_eq!(d.read_at(4096, 4096), vec![2u8; 4096]);
    }

    /// What can't be read past the page cache is read through it.  An image
    /// file has the one cache.
    #[test]
    fn open_now_reads_through_the_cache_what_it_cant_past_it() {
        let dir = crate::testutil::TempDir::new("bytes-now");
        let path = dir.path().join("img");
        std::fs::write(&path, b"hello").unwrap();
        let f = FileSource::open_now(&path).unwrap();
        assert!(!f.direct && f.cached.is_none());
        assert_eq!(f.read_at(1, 3), b"ell".to_vec());
        // A read of a directory fails, as a direct one with a bad sector in it.
        let bad = |cached| FileSource {
            file: File::open(dir.path()).unwrap(),
            size: 5,
            head: OnceCell::new(),
            direct: true,
            cached,
            failed: OnceCell::new(),
            bad: None,
        };
        let none = bad(None);
        assert_eq!(none.read_at(1, 3), Vec::<u8>::new());
        assert!(none.read_error().is_some());
        // Read after all, so nothing of it is missing.
        let both = bad(Some(File::open(&path).unwrap()));
        assert_eq!(both.read_at(1, 3), b"ell".to_vec());
        assert_eq!(both.read_error(), None);
        // A sector that neither reads is a read error.
        fail_read(&path, 2);
        let lost = FileSource::open_now(&path).unwrap();
        assert_eq!(lost.read_at(0, 5), Vec::<u8>::new());
        assert!(lost.read_error().unwrap().contains(" byte 0 "));
    }

    /// An image file, and a missing one, are to `open_direct` as to `open`.
    #[test]
    fn open_direct_of_an_image_file() {
        let dir = crate::testutil::TempDir::new("bytes-direct-img");
        let path = dir.path().join("img");
        std::fs::write(&path, b"hello").unwrap();
        let f = FileSource::open_direct(&path).unwrap();
        assert!(!f.direct);
        assert_eq!(f.read_at(3, 10), b"lo".to_vec());
        assert!(FileSource::open_direct(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn file_source_small_file() {
        let dir = crate::testutil::TempDir::new("bytes-small");
        let path = dir.path().join("img");
        std::fs::write(&path, b"hello").unwrap();
        let f = FileSource::open(&path).unwrap();
        assert_eq!(f.read_at(0, 512), b"hello".to_vec());
        assert_eq!(f.read_at(3, 2), b"lo".to_vec());
        assert_eq!(f.read_at(6, 2), Vec::<u8>::new());
    }

    /// `RustAudit1` H1-01/H2-01: an offset from a damaged or hostile header
    /// near `u64::MAX` reads nothing: no overflow panic (debug), and no
    /// device-sized buffer from a wrapped end (release).
    #[test]
    fn file_source_reads_near_u64_max() {
        let dir = crate::testutil::TempDir::new("bytes-max");
        let path = dir.path().join("img");
        std::fs::write(&path, vec![7u8; 8192]).unwrap();
        let f = FileSource::open(&path).unwrap();
        for (off, len) in [
            (u64::MAX, 512),
            (u64::MAX - 100, 16384),
            (u64::MAX - 512, 16384),
            (u64::MAX - 20000, 16384),
            (u64::MAX - 4095, 4096),
        ] {
            assert_eq!(
                f.read_at(off, len),
                Vec::<u8>::new(),
                "FileSource {off:#x}+{len}"
            );
            assert_eq!(f.read_exact_at(off, len), None);
        }
        let o = OffsetSource {
            inner: &f,
            start: u64::MAX - 512,
            len: u64::MAX,
        };
        assert_eq!(o.read_at(16384, 16384), Vec::<u8>::new());
        assert_eq!(o.read_at(0, 16384), Vec::<u8>::new());
        let m = MemSource(vec![1; 64]);
        let o = OffsetSource {
            inner: &m,
            start: u64::MAX - 512,
            len: 4096,
        };
        assert_eq!(o.read_at(1024, 512), Vec::<u8>::new());
        // An ordinary window still reads what it did.
        let o = OffsetSource {
            inner: &f,
            start: 4096,
            len: 4096,
        };
        assert_eq!(o.read_at(4090, 100), vec![7u8; 6]);
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64, with padding.
pub fn base64(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Standard base64 (RFC 4648, as `base64` writes it) back to bytes.  ASCII
/// white space anywhere is skipped; the padding is optional, but when there
/// is any it is one or two `=` that end the last group of four, with
/// nothing but white space after them.  None on a byte outside the
/// alphabet, data after a `=`, a last group of one character, padding that
/// doesn't end a group of four, or unused bits that aren't zero (ext-audit
/// 013): a truncated or damaged blob in a dump is an error, never shorter
/// bytes.
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len().saturating_mul(3).checked_div(4).unwrap_or(0));
    let (mut acc, mut bits) = (0u32, 0u32);
    // Characters of the alphabet, and `=`s, seen: their sum mod 4 is where
    // the last group stops.
    let (mut chars, mut pads) = (0usize, 0usize);
    for ch in s.bytes().filter(|c| !c.is_ascii_whitespace()) {
        if ch == b'=' {
            pads = pads.checked_add(1)?;
            if pads > 2 {
                return None;
            }
            continue;
        }
        if pads > 0 {
            return None;
        }
        let v = u32::try_from(B64.iter().position(|&x| x == ch)?).ok()?;
        chars = chars.wrapping_add(1);
        acc = acc.checked_shl(6)? | v;
        bits = bits.checked_add(6)?;
        if let Some(left) = bits.checked_sub(8) {
            bits = left;
            out.push(u8::try_from(acc.checked_shr(bits)?).ok()?);
            acc &= 1u32.checked_shl(bits)?.wrapping_sub(1);
        }
    }
    let last = chars % 4;
    let padded = last.wrapping_add(pads) % 4 == 0;
    if last == 1 || (pads > 0 && !padded) || acc != 0 {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod base64_tests {
    #[test]
    fn round_trip() {
        for t in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            b"foobar",
            &[0u8, 255, 1, 254, 7][..],
        ] {
            assert_eq!(super::unbase64(&super::base64(t)).unwrap(), t);
        }
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert!(super::unbase64("a!b").is_none());
    }

    /// What `base64` never writes is refused, not read as shorter bytes
    /// (ext-audit 013); white space and missing padding are still fine.
    #[test]
    fn strict() {
        let un = super::unbase64;
        assert_eq!(un("").unwrap(), b"");
        assert_eq!(un("Zm8").unwrap(), b"fo");
        assert_eq!(un("Zg").unwrap(), b"f");
        assert_eq!(un("Zm9v\nYmFy\n").unwrap(), b"foobar");
        assert_eq!(un(" Zm8= \n").unwrap(), b"fo");
        assert_eq!(un("Zg==").unwrap(), b"f");
        for bad in [
            "A",        // a last group of one character
            "Zm9vY",    // the same, after a whole group
            "Zm8=x",    // data after the padding
            "Zm8=Zm8=", // two blobs run together
            "Zm8===",   // three `=`
            "Zm8==",    // padding past the group of four
            "Zg=",      // padding short of it
            "=",
            "==",
            "Zh==", // unused bits not zero
            "Zm9=",
            "AB==",
            "Zm8=junk!",
        ] {
            assert!(un(bad).is_none(), "{bad}");
        }
    }
}

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// SHA-256 (FIPS 180-4), as `sha256sum` prints it: lower-case hex.  For a
/// small file's fingerprint (a MOK certificate's), not for bulk data.
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&sha256(data))
}

const SHA256_H0: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

/// SHA-256 (FIPS 180-4) of DATA, the 32 bytes.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = SHA256_H0;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend(((data.len() as u64).wrapping_mul(8)).to_be_bytes());
    let mut w = [0u32; 64];
    for block in msg.chunks_exact(64) {
        sha256_compress(&mut h, block, &mut w);
    }
    sha256_digest(h)
}

/// SHA-256 of DATA, at most 55 bytes (one block, checked at compile time),
/// without a copy on the heap: for secrets (the recovery key's checksum).
/// The padded block is built in BLOCK and the message schedule in W, which
/// then still hold DATA's bytes: the caller wipes both.
pub(crate) fn sha256_short<const N: usize>(
    data: &[u8; N],
    block: &mut [u8; 64],
    w: &mut [u32; 64],
) -> [u8; 32] {
    const { assert!(N <= 55, "sha256_short: more than one block") };
    block.fill(0);
    block[..N].copy_from_slice(data);
    block[N] = 0x80;
    block[56..].copy_from_slice(&((N as u64) * 8).to_be_bytes());
    let mut h = SHA256_H0;
    sha256_compress(&mut h, block, w);
    sha256_digest(h)
}

/// One SHA-256 compression of a 64-byte BLOCK into the state H, W the
/// message schedule (it is left holding the block's words).
fn sha256_compress(h: &mut [u32; 8], block: &[u8], w: &mut [u32; 64]) {
    for (i, c) in block.chunks_exact(4).enumerate() {
        w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = hh
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(SHA256_K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        hh = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
        *x = x.wrapping_add(y);
    }
}

/// SHA-256 of the file at PATH, as `sha256sum` prints it, read a MiB at a
/// time whatever its size (a 250 MB unified kernel image: `sha256_hex`
/// would hold it whole), a read `EINTR` broke off retried (ext-audit 010).
///
/// # Errors
///
/// The file's open or read error.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    sha256_read(&mut File::open(path)?)
}

/// `sha256_file`'s reading: R to its end, a MiB at a time (EINTR
/// retried).
pub(crate) fn sha256_read(r: &mut impl Read) -> std::io::Result<String> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(h.hex())
}

/// A streaming SHA-256: bytes given in pieces of any size, the digest at
/// the end (`bko-holt raw-write --sha256`, the raw partitions' dump and
/// staging, crate::rawpart).
#[derive(Clone)]
pub struct Sha256 {
    h: [u32; 8],
    w: [u32; 64],
    buf: [u8; 64],
    have: usize,
    total: u64,
}

/// A hasher's state is wiped when it goes (`crate::recovery::wipe`), as
/// `finish`'s padding is: an HMAC's keyed state stands for its key
/// (`load::luks1digest`, ext-audit 006).
impl Drop for Sha256 {
    fn drop(&mut self) {
        crate::recovery::wipe(&mut self.h);
        crate::recovery::wipe(&mut self.w);
        crate::recovery::wipe(&mut self.buf);
    }
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            h: SHA256_H0,
            w: [0; 64],
            buf: [0; 64],
            have: 0,
            total: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.have > 0 {
            let n = (64 - self.have).min(data.len());
            self.buf[self.have..self.have + n].copy_from_slice(&data[..n]);
            self.have += n;
            data = &data[n..];
            if self.have < 64 {
                return;
            }
            let block = self.buf;
            sha256_compress(&mut self.h, &block, &mut self.w);
            self.have = 0;
        }
        let whole = data.len() / 64 * 64;
        for block in data[..whole].chunks_exact(64) {
            sha256_compress(&mut self.h, block, &mut self.w);
        }
        let rest = &data[whole..];
        self.buf[..rest.len()].copy_from_slice(rest);
        self.have = rest.len();
    }

    /// The bytes given so far.
    pub fn len(&self) -> u64 {
        self.total
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// The digest.  The padding is built on the stack, nothing on the heap
    /// (PBKDF2 finishes two hashes an iteration: ext-audit 015): the bytes
    /// not yet compressed, 0x80, zeros, the length in bits; one block when
    /// fewer than 56 bytes wait, else two.
    pub fn finish(mut self) -> [u8; 32] {
        let mut tail = [0u8; 128];
        let have = self.have.min(63);
        if let (Some(to), Some(from)) = (tail.get_mut(..have), self.buf.get(..have)) {
            to.copy_from_slice(from);
        }
        if let Some(b) = tail.get_mut(have) {
            *b = 0x80;
        }
        let (blocks, bits) = if have < 56 {
            (1, 56..64)
        } else {
            (2, 120..128)
        };
        if let Some(to) = tail.get_mut(bits) {
            to.copy_from_slice(&self.total.wrapping_mul(8).to_be_bytes());
        }
        for block in tail.chunks_exact(64).take(blocks) {
            sha256_compress(&mut self.h, block, &mut self.w);
        }
        crate::recovery::zeroize_bytes(&mut tail);
        sha256_digest(self.h)
    }

    /// The digest as `sha256sum` prints it.
    pub fn hex(self) -> String {
        hex(&self.finish())
    }
}

fn sha256_digest(h: [u32; 8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (o, x) in out.chunks_exact_mut(4).zip(h) {
        o.copy_from_slice(&x.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod sha256_tests {
    use super::{hex, sha256, sha256_file, sha256_hex, sha256_read, sha256_short};

    /// A reader whose every other read is broken off by a signal (`EINTR`)
    /// and the rest give one byte at most.
    struct Interrupted<'a> {
        b: &'a [u8],
        stop: bool,
    }

    impl std::io::Read for Interrupted<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.stop = !self.stop;
            if self.stop {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let n = self.b.len().min(buf.len()).min(1);
            buf[..n].copy_from_slice(&self.b[..n]);
            self.b = &self.b[n..];
            Ok(n)
        }
    }

    /// `EINTR` is retried, not taken for the end or an error (ext-audit 010).
    #[test]
    fn sha256_read_retries_eintr() {
        let mut r = Interrupted {
            b: b"abc",
            stop: false,
        };
        assert_eq!(sha256_read(&mut r).unwrap(), sha256_hex(b"abc"));
        let mut r = Interrupted {
            b: b"",
            stop: false,
        };
        assert_eq!(sha256_read(&mut r).unwrap(), sha256_hex(b""));
    }

    /// The streaming hasher agrees with the one-shot one whatever the
    /// pieces it's given.
    #[test]
    fn streaming_matches() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i as u8).wrapping_mul(7)).collect();
        for step in [1usize, 3, 63, 64, 65, 1000, 5000] {
            let mut h = super::Sha256::new();
            for c in data.chunks(step) {
                h.update(c);
            }
            assert_eq!(h.len(), 5000);
            assert_eq!(h.hex(), sha256_hex(&data), "step {step}");
        }
        assert_eq!(
            super::Sha256::new().hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    /// `finish` pads every count of bytes left over, one block or two, as
    /// the one-shot hasher does (its stack buffer: ext-audit 015).
    #[test]
    fn finish_pads_every_tail() {
        let data: Vec<u8> = (0..200u8).map(|i| i.wrapping_mul(13)).collect();
        for n in 0..=data.len() {
            let mut h = super::Sha256::new();
            let (a, b) = data[..n].split_at(n / 3);
            h.update(a);
            h.update(b);
            assert_eq!(h.finish(), sha256(&data[..n]), "length {n}");
        }
    }

    /// The streaming file hash agrees with the in-memory one across block
    /// and buffer boundaries.
    #[test]
    fn file_matches() {
        let t = crate::testutil::Tree::new("sha256-file");
        for n in [
            0usize,
            1,
            55,
            56,
            63,
            64,
            65,
            (1 << 20) - 1,
            1 << 20,
            (1 << 20) + 77,
        ] {
            let data: Vec<u8> = (0..n).map(|i| (i as u8).wrapping_mul(31)).collect();
            t.file(&format!("/f{n}"), &data);
            assert_eq!(
                sha256_file(&t.p(&format!("/f{n}"))).unwrap(),
                sha256_hex(&data),
                "length {n}"
            );
        }
        assert!(sha256_file(&t.p("/missing")).is_err());
    }

    /// The one-block form agrees with the general one at every length it
    /// takes, and leaves its block padded as FIPS 180-4 pads it.
    #[test]
    fn short_matches() {
        fn check<const N: usize>() {
            let data: [u8; N] =
                std::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(N as u8));
            let (mut block, mut w) = ([0xaau8; 64], [7u32; 64]);
            assert_eq!(
                sha256_short(&data, &mut block, &mut w),
                sha256(&data),
                "length {N}"
            );
            assert_eq!(&block[..N], &data[..]);
            assert_eq!(block[N], 0x80);
            assert_eq!(
                u64::from_be_bytes(block[56..].try_into().unwrap()),
                N as u64 * 8
            );
        }
        check::<0>();
        check::<1>();
        check::<16>();
        check::<32>();
        check::<54>();
        check::<55>();
        let (mut block, mut w) = ([0u8; 64], [0u32; 64]);
        assert_eq!(
            hex(&sha256_short(b"abc", &mut block, &mut w)),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// FIPS 180-4's examples, and lengths around the padding's block edge.
    #[test]
    fn known_digests() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256_hex(b"The quick brown fox jumps over the lazy dog"),
            "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 1000]),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }
}
