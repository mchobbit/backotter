//! A fuzz input as a disk, for the targets that read devices (`probe`,
//! `parttable`, `fatfs`, `luks`, `geli`).
//!
//! Two forms.  D9's sparse form (`BKOD9v1\n`, the device's size, then
//! (offset, length, bytes) pieces: holt/src/d9.rs `write_fixture`), read
//! leniently so a mutated one is still a disk: the size capped at
//! `MAX_SIZE`, a piece's length cut to the bytes there, its offset to the
//! device.  Anything else is the device's bytes themselves.  So D9's
//! samples are seeds as they are, devices of up to 160 MiB in 9 KiB.
//!
//! A device of up to `MEM_MAX` bytes is read through holt's `MemSource`;
//! a bigger one through `Sparse`, which reads as `MemSource` would (the
//! bytes at the offset, fewer at the end, zeros between pieces).  The
//! file side writes the same device to a sparse file for `FileSource`.

use bko_holt::bytes::{ByteSource, MemSource};
use std::cell::RefCell;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

pub const D9_MAGIC: &[u8; 8] = b"BKOD9v1\n";
/// The largest device a sparse input may claim (a FileSource over a file
/// of it is still sparse).
pub const MAX_SIZE: u64 = 1 << 40;
/// Devices up to this size are read through `MemSource`.
pub const MEM_MAX: u64 = 8 << 20;
/// At most this many pieces.
pub const MAX_PIECES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub size: u64,
    /// (offset, bytes), in order; a later piece wins where two overlap.
    pub pieces: Vec<(u64, Vec<u8>)>,
}

impl Device {
    /// DATA as a device (see the module's text).
    pub fn decode(data: &[u8]) -> Device {
        let Some(rest) = data.strip_prefix(D9_MAGIC.as_slice()) else {
            return Device { size: data.len() as u64, pieces: vec![(0, data.to_vec())] };
        };
        let le = crate::util::le;
        let size = le(rest, 0, 8).min(MAX_SIZE);
        let n = le(rest, 8, 4) as usize;
        let mut at = 12;
        let mut pieces = Vec::new();
        for _ in 0..n.min(MAX_PIECES) {
            if at + 12 > rest.len() || size == 0 {
                break;
            }
            let off = le(rest, at, 8) % size;
            let len = le(rest, at + 8, 4) as usize;
            at += 12;
            let len = len.min(rest.len() - at).min((size - off) as usize);
            pieces.push((off, rest[at..at + len].to_vec()));
            at += len;
        }
        Device { size, pieces }
    }

    /// D9's sparse form of this device (what `decode` reads back).
    pub fn encode(&self) -> Vec<u8> {
        let mut b = D9_MAGIC.to_vec();
        b.extend(self.size.to_le_bytes());
        b.extend((self.pieces.len() as u32).to_le_bytes());
        for (off, d) in &self.pieces {
            b.extend(off.to_le_bytes());
            b.extend((d.len() as u32).to_le_bytes());
            b.extend(d);
        }
        b
    }

    /// Bytes at OFFSET as `MemSource` reads them: up to LEN, fewer at the
    /// end, zeros where no piece is.
    pub fn read(&self, offset: u64, len: usize) -> Vec<u8> {
        if offset >= self.size {
            return Vec::new();
        }
        let end = offset.saturating_add(len as u64).min(self.size);
        let mut out = vec![0u8; (end - offset) as usize];
        for (o, d) in &self.pieces {
            let pe = o + d.len() as u64;
            if pe <= offset || *o >= end {
                continue;
            }
            let s = (*o).max(offset);
            let e = pe.min(end);
            out[(s - offset) as usize..(e - offset) as usize]
                .copy_from_slice(&d[(s - o) as usize..(e - o) as usize]);
        }
        out
    }

    /// Writes B at OFFSET, cut at the end: into the piece that shows there
    /// when it holds all of it, else as a new piece (it wins).  In place, a
    /// device edited over and over keeps its pieces.
    pub fn write(&mut self, offset: u64, b: &[u8]) {
        if offset >= self.size {
            return;
        }
        let len = (b.len() as u64).min(self.size - offset) as usize;
        let end = offset + len as u64;
        let top = self.pieces.iter_mut().rev().find(|(o, d)| *o < end && offset < *o + d.len() as u64);
        if let Some((o, d)) = top {
            if *o <= offset && end <= *o + d.len() as u64 {
                let at = (offset - *o) as usize;
                d[at..at + len].copy_from_slice(&b[..len]);
                return;
            }
        }
        self.pieces.push((offset, b[..len].to_vec()));
    }

    /// The device cut or grown to SIZE (at most `MAX_SIZE`), its pieces cut
    /// with it.
    pub fn resize(&mut self, size: u64) {
        self.size = size.min(MAX_SIZE);
        let size = self.size;
        self.pieces.retain_mut(|(o, d)| {
            d.truncate(usize::try_from(size.saturating_sub(*o)).unwrap_or(usize::MAX));
            *o < size
        });
    }

    /// The device as one buffer (only for a small one).
    pub fn bytes(&self) -> Vec<u8> {
        self.read(0, usize::try_from(self.size).unwrap_or(usize::MAX))
    }

    /// A `MemSource` for a small device, else a `Sparse`.
    pub fn source(&self) -> Box<dyn ByteSource + '_> {
        if self.size <= MEM_MAX {
            Box::new(MemSource(self.bytes()))
        } else {
            Box::new(Sparse(self))
        }
    }

    /// Writes the device to this thread's scratch file (sparse): the
    /// file side of the Mem/File differential.
    pub fn to_file(&self) -> std::io::Result<PathBuf> {
        SCRATCH.with(|s| {
            let s = s.borrow();
            let f = std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(&s.0)?;
            f.set_len(self.size)?;
            for (o, d) in &self.pieces {
                f.write_all_at(d, *o)?;
            }
            Ok(s.0.clone())
        })
    }

    /// Makes the GPT checksums right, for ss 512 and 4096, where a header
    /// is: the entries' CRC, then the header's, primary and backup.  A
    /// target asks for it with its mode byte, so a mutated table gets past
    /// the CRC checks to what is behind them.
    pub fn fix_gpt_crcs(&mut self) {
        for ss in [512u64, 4096] {
            if self.size < 3 * ss {
                continue;
            }
            let total = self.size / ss;
            let primary = self.read(ss, ss as usize);
            let mut lbas = vec![1u64];
            if primary.starts_with(b"EFI PART") {
                let alt = crate::util::le(&primary, 32, 8);
                if alt > 1 && alt < total {
                    lbas.push(alt);
                }
            }
            lbas.push(total - 1);
            lbas.dedup();
            for lba in lbas {
                let at = lba * ss;
                let mut h = self.read(at, ss as usize);
                if !h.starts_with(b"EFI PART") {
                    continue;
                }
                let le = crate::util::le;
                let hs = le(&h, 12, 4) as usize;
                let (elba, count, esize) = (le(&h, 72, 8), le(&h, 80, 4), le(&h, 84, 4));
                let len = count.saturating_mul(esize);
                if count > 0 && len <= 1 << 20 {
                    if let Some(eat) = elba.checked_mul(ss).filter(|e| e.saturating_add(len) <= self.size) {
                        let e = self.read(eat, len as usize);
                        h[88..92].copy_from_slice(&crate::util::crc32(&e).to_le_bytes());
                    }
                }
                if (92..=ss as usize).contains(&hs) {
                    h[16..20].fill(0);
                    let c = crate::util::crc32(&h[..hs]);
                    h[16..20].copy_from_slice(&c.to_le_bytes());
                }
                self.write(at, &h[..92.max(hs.min(ss as usize))]);
            }
        }
    }
}

/// A big device read from its pieces, as `MemSource` would read it whole.
pub struct Sparse<'a>(pub &'a Device);

impl ByteSource for Sparse<'_> {
    fn size(&self) -> u64 {
        self.0.size
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        self.0.read(offset, len)
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::new(Scratch(scratch_path()));
}

/// `$OG2_TMP` (or the temp dir) / og2-dev-PID-N.img, one per thread.
fn scratch_path() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::var_os("OG2_TMP").map_or_else(std::env::temp_dir, PathBuf::from);
    dir.join(format!("og2-dev-{}-{}.img", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_and_sparse_forms() {
        let d = Device::decode(b"abc");
        assert_eq!((d.size, d.bytes()), (3, b"abc".to_vec()));
        let s = Device { size: 1 << 30, pieces: vec![(10, b"xy".to_vec()), (1 << 29, b"z".to_vec())] };
        let back = Device::decode(&s.encode());
        assert_eq!(back, s);
        assert_eq!(back.read(9, 4), b"\0xy\0");
        assert_eq!(back.read((1 << 30) - 2, 10).len(), 2);
        assert!(back.read(1 << 31, 4).is_empty());
        // Lenient: a cut piece, a piece past the end, a huge size.
        let mut b = s.encode();
        b.truncate(b.len() - 1);
        assert_eq!(Device::decode(&b).pieces[1].1, b"");
        let mut big = s.clone();
        big.size = u64::MAX;
        assert_eq!(Device::decode(&big.encode()).size, MAX_SIZE);
    }

    #[test]
    fn a_write_shows_and_goes_in_place_where_it_can() {
        let mut d = Device { size: 100, pieces: vec![(0, vec![1; 50]), (40, vec![2; 20])] };
        d.write(10, b"ab"); // in the first piece, nothing over it
        assert_eq!((d.pieces.len(), d.read(9, 4)), (2, vec![1, b'a', b'b', 1]));
        d.write(41, b"cd"); // in the second, which wins there
        assert_eq!((d.pieces.len(), d.read(40, 4)), (2, vec![2, b'c', b'd', 2]));
        d.write(38, b"efgh"); // half under the second: a new piece
        assert_eq!((d.pieces.len(), d.read(38, 5)), (3, b"efghd".to_vec()));
        d.write(98, b"xyz"); // cut at the end
        assert_eq!(d.read(97, 9), [0, b'x', b'y']);
        d.write(100, b"x");
        assert_eq!(d.pieces.len(), 4);
        d.resize(45);
        assert_eq!((d.pieces.len(), d.read(38, 9)), (3, b"efghd\x02\x02".to_vec()));
        assert_eq!(Device::decode(&d.encode()), d);
    }

    #[test]
    fn the_file_reads_as_the_device() {
        let s = Device { size: 1 << 24, pieces: vec![(4095, b"hello".to_vec()), ((1 << 24) - 3, b"end".to_vec())] };
        let p = s.to_file().unwrap();
        let f = bko_holt::bytes::FileSource::open(&p).unwrap();
        assert_eq!(f.size(), 1 << 24);
        assert_eq!(f.read_at(4095, 5), b"hello");
        assert_eq!(f.read_at((1 << 24) - 3, 10), b"end");
        assert_eq!(s.source().read_at((1 << 24) - 3, 10), b"end");
    }
}
