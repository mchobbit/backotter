//! gzip's own reader (RFC 1951 and 1952): a backup has tens of thousands of
//! compressed files, too many for a process each.  The CRC and the length
//! are checked; what a stream says of its file (name, time) is passed over.

use crate::codec::{Tail, Unpack};
use std::io::{self, ErrorKind, Read};

/// How far back a match can reach.
const WINDOW: usize = 32 << 10;
/// The window, and room for what is unpacked in one go.  Under malloc's
/// mmap limit, since one of these is made for every file.
const OUT: usize = WINDOW + (64 << 10);
const IN: usize = 24 << 10;
/// The longest match.
const MATCH_MAX: usize = 258;

/// One gzip stream out of R.  Memory: the 32 KiB window, the input buffer
/// and the code tables, whatever the stream says.
pub struct Gunzip<R: Read> {
    limit: u64,
    bits: Bits<R>,
    /// The last `WINDOW` bytes before `given` stay here for matches.
    out: Vec<u8>,
    made: usize,
    given: usize,
    state: State,
    /// Why it can't go on.  Said only when everything before it is given.
    failed: Option<Fail>,
    crc: Crc,
    total: u64,
    codes: Box<Codes>,
    tail: Tail,
}

type Fail = (ErrorKind, String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Head,
    Block,
    Stored { left: usize, last: bool },
    Coded { last: bool },
    Sums,
    Done,
}

fn bad(what: &str) -> Fail {
    (
        ErrorKind::InvalidData,
        format!("damaged gzip data ({what})"),
    )
}

impl<R: Read> Gunzip<R> {
    /// INPUT, of which at most LIMIT bytes unpacked are given.
    pub fn new(input: R, limit: u64) -> Self {
        Self {
            limit,
            bits: Bits {
                input,
                buf: vec![0; IN],
                at: 0,
                end: 0,
                eof: false,
                hold: 0,
                held: 0,
            },
            out: vec![0; OUT],
            made: 0,
            given: 0,
            state: State::Head,
            failed: None,
            crc: Crc::default(),
            total: 0,
            codes: Box::default(),
            tail: Tail::default(),
        }
    }

    /// Unpacks until the buffer is full or the stream ends.
    fn fill(&mut self) -> Result<(), Fail> {
        if self.made + MATCH_MAX > OUT {
            let keep = self.made - WINDOW;
            self.out.copy_within(keep..self.made, 0);
            self.made = WINDOW;
            self.given = WINDOW;
        }
        while self.made + MATCH_MAX <= OUT && self.state != State::Done {
            let from = self.made;
            let r = self.go_on();
            // What came before an error counts, and is given first.
            let new = (self.made - from) as u64;
            let room = self.limit - self.total;
            if new > room {
                self.made = from + usize::try_from(room).unwrap_or(0);
            }
            self.crc.update(&self.out[from..self.made]);
            self.total += (self.made - from) as u64;
            r?;
            if new > room {
                return Err((
                    ErrorKind::InvalidData,
                    format!("it unpacks to over {} bytes", self.limit),
                ));
            }
        }
        Ok(())
    }

    fn go_on(&mut self) -> Result<(), Fail> {
        match self.state {
            State::Head => {
                self.head()?;
                self.state = State::Block;
            }
            State::Block => self.block()?,
            State::Stored { left, last } => {
                let room = left.min(OUT - self.made);
                let n = self.bits.bytes(&mut self.out[self.made..][..room])?;
                self.made += n;
                self.state = match left - n {
                    0 => after(last),
                    left => State::Stored { left, last },
                };
            }
            State::Coded { last } => {
                if self.coded()? {
                    self.state = after(last);
                }
            }
            State::Sums => {
                self.sums()?;
                self.state = State::Done;
            }
            State::Done => {}
        }
        Ok(())
    }

    fn head(&mut self) -> Result<(), Fail> {
        let mut h = [0; 10];
        for b in &mut h {
            *b = self.bits.byte()?;
        }
        let flags = h[3];
        if h[..3] != [0x1f, 0x8b, 8] || flags & 0xe0 != 0 {
            return Err(bad("not a gzip header"));
        }
        if flags & 4 != 0 {
            let n = self.bits.take(16)?;
            for _ in 0..n {
                self.bits.byte()?;
            }
        }
        // The file's name and a comment, each up to a NUL.
        for flag in [8, 16] {
            while flags & flag != 0 && self.bits.byte()? != 0 {}
        }
        if flags & 2 != 0 {
            self.bits.take(16)?;
        }
        Ok(())
    }

    fn block(&mut self) -> Result<(), Fail> {
        let last = self.bits.take(1)? == 1;
        match self.bits.take(2)? {
            0 => {
                self.bits.align();
                let n = self.bits.take(16)?;
                if n != self.bits.take(16)? ^ 0xffff {
                    return Err(bad("a stored block's length"));
                }
                self.state = match n {
                    0 => after(last),
                    n => State::Stored {
                        left: n as usize,
                        last,
                    },
                };
                return Ok(());
            }
            1 => self.codes.fixed(),
            2 => self.codes.dynamic(&mut self.bits)?,
            _ => return Err(bad("a block type")),
        }
        self.state = State::Coded { last };
        Ok(())
    }

    /// Codes until the block ends (true) or the buffer is full.
    fn coded(&mut self) -> Result<bool, Fail> {
        while self.made + MATCH_MAX <= OUT {
            // A length and its distance take 48 bits at most.
            if self.bits.held < 48 {
                self.bits.refill()?;
            }
            let sym = usize::from(self.codes.lit.next(&mut self.bits)?);
            if sym < 256 {
                self.out[self.made] = sym.to_le_bytes()[0];
                self.made += 1;
                continue;
            }
            if sym == 256 {
                return Ok(true);
            }
            let (Some(&base), Some(&extra)) = (LEN_BASE.get(sym - 257), LEN_EXTRA.get(sym - 257))
            else {
                return Err(bad("a match's length"));
            };
            let len = usize::from(base) + self.bits.take(extra.into())? as usize;
            let sym = usize::from(self.codes.dist.next(&mut self.bits)?);
            let (Some(&base), Some(&extra)) = (DIST_BASE.get(sym), DIST_EXTRA.get(sym)) else {
                return Err(bad("a match's distance"));
            };
            let dist = usize::from(base) + self.bits.take(extra.into())? as usize;
            let Some(from) = self.made.checked_sub(dist) else {
                return Err(bad("a match from before the start"));
            };
            if dist >= len {
                self.out.copy_within(from..from + len, self.made);
            } else {
                for i in 0..len {
                    self.out[self.made + i] = self.out[from + i];
                }
            }
            self.made += len;
        }
        Ok(false)
    }

    /// The CRC and the length, then what follows the stream.
    fn sums(&mut self) -> Result<(), Fail> {
        self.bits.align();
        let crc = self.bits.take(32)?;
        let len = self.bits.take(32)?;
        if crc != self.crc.value() {
            return Err(bad("its CRC is wrong"));
        }
        if u64::from(len) != self.total & 0xffff_ffff {
            return Err(bad("its length is wrong"));
        }
        let mut buf = [0; 4096];
        loop {
            let n = self.bits.bytes_or_end(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            if buf[..n].iter().any(|&b| b != 0) {
                return Err(bad("other data follow it"));
            }
            self.tail.zeros += n as u64;
        }
    }
}

fn after(last: bool) -> State {
    if last { State::Sums } else { State::Block }
}

impl<R: Read> Read for Gunzip<R> {
    /// Damage is `InvalidData`; an input that ends too soon,
    /// `UnexpectedEof`.  The sums are checked before the end is given, so
    /// who only reads learns of damage too.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.given == self.made {
            if let Some((kind, text)) = &self.failed {
                return Err(io::Error::new(*kind, text.clone()));
            }
            if self.state == State::Done {
                return Ok(0);
            }
            if let Err(e) = self.fill() {
                self.failed = Some(e);
            }
        }
        let n = buf.len().min(self.made - self.given);
        buf[..n].copy_from_slice(&self.out[self.given..][..n]);
        self.given += n;
        Ok(n)
    }
}

impl<R: Read> Unpack for Gunzip<R> {
    fn finish(self: Box<Self>) -> Result<Tail, String> {
        match self.failed {
            Some((_, text)) => Err(text),
            None if self.state != State::Done || self.given != self.made => {
                Err("not read to its end".into())
            }
            None => Ok(self.tail),
        }
    }
}

/// The input as bits, the lowest of each byte first.
struct Bits<R: Read> {
    input: R,
    buf: Vec<u8>,
    at: usize,
    end: usize,
    eof: bool,
    /// Its lowest `held` bits are next.
    hold: u64,
    held: u32,
}

impl<R: Read> Bits<R> {
    /// More input, if there is any.
    fn more(&mut self) -> Result<bool, Fail> {
        while self.at == self.end && !self.eof {
            match self.input.read(&mut self.buf) {
                Ok(0) => self.eof = true,
                Ok(n) => (self.at, self.end) = (0, n),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err((e.kind(), format!("can't be read: {e}"))),
            }
        }
        Ok(self.at < self.end)
    }

    /// At least 56 bits held, or all there are.
    fn refill(&mut self) -> Result<(), Fail> {
        if let Some(b) = self.buf[self.at..self.end].first_chunk::<8>() {
            self.hold |= u64::from_le_bytes(*b) << self.held;
            let n = (63 - self.held) / 8;
            self.at += n as usize;
            self.held += n * 8;
            // Bits past `held` would be there twice after the next refill.
            self.hold &= u64::MAX >> (64 - self.held);
            return Ok(());
        }
        while self.held < 56 && self.more()? {
            self.hold |= u64::from(self.buf[self.at]) << self.held;
            self.at += 1;
            self.held += 8;
        }
        Ok(())
    }

    fn drop(&mut self, n: u32) -> Result<(), Fail> {
        if n > self.held {
            return Err((
                ErrorKind::UnexpectedEof,
                "the compressed data end too soon".into(),
            ));
        }
        self.hold >>= n;
        self.held -= n;
        Ok(())
    }

    /// N bits, up to 32.
    fn take(&mut self, n: u32) -> Result<u32, Fail> {
        if self.held < n {
            self.refill()?;
        }
        let v = self.hold & ((1 << n) - 1);
        self.drop(n)?;
        Ok(u32::try_from(v).unwrap_or(0))
    }

    fn byte(&mut self) -> Result<u8, Fail> {
        Ok(self.take(8)?.to_le_bytes()[0])
    }

    /// N bits, up to 8.
    fn byte_of(&mut self, n: u32) -> Result<u8, Fail> {
        Ok(self.take(n)?.to_le_bytes()[0])
    }

    /// To the next whole byte.
    fn align(&mut self) {
        self.hold >>= self.held % 8;
        self.held -= self.held % 8;
    }

    /// Some whole bytes, 0 at the end; call `align` before.
    fn bytes_or_end(&mut self, out: &mut [u8]) -> Result<usize, Fail> {
        let mut n = 0;
        while self.held > 0 && n < out.len() {
            out[n] = self.hold.to_le_bytes()[0];
            self.hold >>= 8;
            self.held -= 8;
            n += 1;
        }
        if n == 0 && self.more()? {
            n = out.len().min(self.end - self.at);
            out[..n].copy_from_slice(&self.buf[self.at..][..n]);
            self.at += n;
        }
        Ok(n)
    }

    fn bytes(&mut self, out: &mut [u8]) -> Result<usize, Fail> {
        match self.bytes_or_end(out)? {
            0 if !out.is_empty() => self.drop(u32::MAX).map(|()| 0),
            n => Ok(n),
        }
    }
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// The order the code lengths' own code is sent in.
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

#[derive(Default)]
struct Codes {
    lit: Huffman,
    dist: Huffman,
    is_fixed: bool,
}

impl Codes {
    fn fixed(&mut self) {
        if self.is_fixed {
            return;
        }
        let mut l = [8; 288];
        l[144..256].fill(9);
        l[256..280].fill(7);
        // Neither can fail: both are whole codes.
        let _ = self.lit.set(&l, false);
        let _ = self.dist.set(&[5; 32], false);
        self.is_fixed = true;
    }

    fn dynamic<R: Read>(&mut self, bits: &mut Bits<R>) -> Result<(), Fail> {
        self.is_fixed = false;
        let lits = bits.take(5)? as usize + 257;
        let dists = bits.take(5)? as usize + 1;
        let n = bits.take(4)? as usize + 4;
        if lits > 286 || dists > 30 {
            return Err(bad("too many codes"));
        }
        let mut lens = [0; 19];
        for &i in &ORDER[..n] {
            lens[i] = bits.byte_of(3)?;
        }
        // Its table is only needed here, so the literals' own holds it.
        self.lit.set(&lens, false)?;
        let mut l = [0u8; 286 + 30];
        let mut at = 0;
        while at < lits + dists {
            bits.refill()?;
            let (value, times) = match self.lit.next(bits)? {
                16 => {
                    let Some(&before) = at.checked_sub(1).and_then(|i| l.get(i)) else {
                        return Err(bad("a repeat of nothing"));
                    };
                    (before, 3 + bits.take(2)?)
                }
                17 => (0, 3 + bits.take(3)?),
                18 => (0, 11 + bits.take(7)?),
                len => (len.to_le_bytes()[0], 1),
            };
            let end = at + times as usize;
            if end > lits + dists {
                return Err(bad("too many code lengths"));
            }
            l[at..end].fill(value);
            at = end;
        }
        if l[256] == 0 {
            return Err(bad("a block without an end"));
        }
        self.lit.set(&l[..lits], true)?;
        self.dist.set(&l[lits..lits + dists], true)
    }
}

/// Codes up to this long are looked up in one step.
const FAST: u32 = 10;

struct Huffman {
    /// By the next `FAST` bits: symbol << 4 | length, or 0 for a longer
    /// code (or none).
    fast: [u16; 1 << FAST],
    /// How many codes of each length, and the symbols in the codes' order.
    count: [u16; 16],
    symbols: [u16; 288],
}

impl Default for Huffman {
    fn default() -> Self {
        Self {
            fast: [0; 1 << FAST],
            count: [0; 16],
            symbols: [0; 288],
        }
    }
}

impl Huffman {
    /// The code with these LENGTHS.  LONE: a single code of one bit is
    /// taken though it leaves codes unused, as zlib does: compressors send
    /// that for one distance.
    fn set(&mut self, lengths: &[u8], lone: bool) -> Result<(), Fail> {
        self.fast.fill(0);
        self.count = [0; 16];
        for &l in lengths {
            self.count[usize::from(l)] += 1;
        }
        self.count[0] = 0;
        let mut left = 1i32;
        for &n in &self.count[1..] {
            left = left * 2 - i32::from(n);
            if left < 0 {
                return Err(bad("more codes than fit"));
            }
        }
        let used: u16 = self.count.iter().sum();
        // With no code at all, using one is the error.
        if left > 0 && used > 0 && !(lone && used == 1 && self.count[1] == 1) {
            return Err(bad("codes are missing"));
        }
        let mut code = [0u16; 16];
        let mut first = [0u16; 16];
        for l in 1..16 {
            code[l] = (code[l - 1] + self.count[l - 1]) << 1;
            first[l] = first[l - 1] + self.count[l - 1];
        }
        for (sym, &l) in (0u16..).zip(lengths) {
            let len = usize::from(l);
            if len == 0 {
                continue;
            }
            self.symbols[usize::from(first[len])] = sym;
            first[len] += 1;
            let c = code[len];
            code[len] += 1;
            if u32::from(l) <= FAST {
                let start = usize::from(c.reverse_bits() >> (16 - l));
                for slot in self.fast[start..].iter_mut().step_by(1 << l) {
                    *slot = sym << 4 | u16::from(l);
                }
            }
        }
        Ok(())
    }

    /// The next symbol.  At least 15 bits are held, or all there are.
    fn next<R: Read>(&self, bits: &mut Bits<R>) -> Result<u16, Fail> {
        let hold = bits.hold;
        let hit = self.fast[usize::try_from(hold & ((1 << FAST) - 1)).unwrap_or(0)];
        if hit != 0 {
            bits.drop(u32::from(hit & 15))?;
            return Ok(hit >> 4);
        }
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        for len in 1..16u32 {
            code |= u32::from(hold >> (len - 1) & 1 == 1);
            let count = u32::from(self.count[len as usize]);
            if code < first + count {
                bits.drop(len)?;
                return Ok(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        // Too few bits look like an unknown code.
        bits.drop(15)?;
        Err(bad("an unknown code"))
    }
}

/// zlib's CRC-32, eight bytes at a step.
struct Crc(u32);

const CRC: [[u32; 256]; 8] = {
    let mut t = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        #[allow(clippy::cast_possible_truncation)]
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 {
                c >> 1 ^ 0xedb8_8320
            } else {
                c >> 1
            };
            k += 1;
        }
        t[0][i] = c;
        i += 1;
    }
    let mut n = 1;
    while n < 8 {
        let mut i = 0;
        while i < 256 {
            let c = t[n - 1][i];
            t[n][i] = c >> 8 ^ t[0][(c & 0xff) as usize];
            i += 1;
        }
        n += 1;
    }
    t
};

impl Default for Crc {
    fn default() -> Self {
        Self(u32::MAX)
    }
}

impl Crc {
    fn update(&mut self, data: &[u8]) {
        let mut c = self.0;
        let mut eights = data.chunks_exact(8);
        for b in &mut eights {
            let x = c.to_le_bytes();
            c = CRC[7][usize::from(b[0] ^ x[0])]
                ^ CRC[6][usize::from(b[1] ^ x[1])]
                ^ CRC[5][usize::from(b[2] ^ x[2])]
                ^ CRC[4][usize::from(b[3] ^ x[3])]
                ^ CRC[3][usize::from(b[4])]
                ^ CRC[2][usize::from(b[5])]
                ^ CRC[1][usize::from(b[6])]
                ^ CRC[0][usize::from(b[7])];
        }
        for &b in eights.remainder() {
            c = c >> 8 ^ CRC[0][usize::from(c.to_le_bytes()[0] ^ b)];
        }
        self.0 = c;
    }

    fn value(&self) -> u32 {
        !self.0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    /// DATA as a gzip stream of stored blocks, made here.
    pub(crate) fn pack(data: &[u8]) -> Vec<u8> {
        let mut out = b"\x1f\x8b\x08\0\0\0\0\0\0\x03".to_vec();
        let mut blocks = data.chunks(0xffff).peekable();
        if data.is_empty() {
            out.extend(b"\x01\0\0\xff\xff");
        }
        while let Some(b) = blocks.next() {
            let n = u16::try_from(b.len()).unwrap();
            out.push(u8::from(blocks.peek().is_none()));
            out.extend(n.to_le_bytes());
            out.extend((!n).to_le_bytes());
            out.extend(b);
        }
        let mut crc = Crc::default();
        crc.update(data);
        out.extend(crc.value().to_le_bytes());
        out.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
        out
    }

    /// Everything it gives, and how it ended.
    fn all(packed: &[u8], limit: u64) -> (Vec<u8>, Result<Tail, String>) {
        let mut g = Box::new(Gunzip::new(packed, limit));
        let mut out = Vec::new();
        let r = g.read_to_end(&mut out);
        let end = g.finish();
        assert_eq!(r.is_err(), end.is_err(), "{r:?} {end:?}");
        (out, end)
    }

    /// The system's own gzip, which every Debian has.
    fn gzip(level: &str, data: &[u8]) -> Vec<u8> {
        let mut p = Command::new("gzip")
            .args(["-c", level])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut to = p.stdin.take().unwrap();
        let data = data.to_vec();
        let feeder = std::thread::spawn(move || to.write_all(&data).unwrap());
        let out = p.wait_with_output().unwrap();
        feeder.join().unwrap();
        assert!(out.status.success());
        out.stdout
    }

    /// Bytes that repeat now and then, near and far.
    fn mixed(len: usize) -> Vec<u8> {
        let mut x = 1u32;
        let mut out: Vec<u8> = Vec::new();
        while out.len() < len {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let r = (x >> 16) as usize;
            if r % 3 == 0 && out.len() > 40_000 {
                let from = out.len() - 1 - r % 40_000;
                let n = (r / 7 % 300).min(out.len() - from);
                out.extend_from_within(from..from + n);
            } else {
                out.push((r % 61).to_le_bytes()[0] + b' ');
            }
        }
        out.truncate(len);
        out
    }

    #[test]
    fn what_gzip_packed_comes_back() {
        let samples = [
            Vec::new(),
            b"a".to_vec(),
            b"hello hello hello hello".to_vec(),
            vec![0; 1_000_000],
            mixed(700_000),
        ];
        for data in &samples {
            for level in ["-1", "-6", "-9"] {
                let (out, end) = all(&gzip(level, data), 1 << 30);
                assert_eq!(end, Ok(Tail::default()));
                assert!(out == *data, "{} bytes at {level}", data.len());
            }
            let (out, end) = all(&pack(data), 1 << 30);
            assert!(end.is_ok() && out == *data);
        }
    }

    #[test]
    fn the_pieces_it_is_read_in_change_nothing() {
        /// Gives one byte at a time.
        struct Slow<'a>(&'a [u8]);
        impl Read for Slow<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = buf.len().min(self.0.len()).min(1);
                buf[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        let data = mixed(120_000);
        let packed = gzip("-6", &data);
        let mut g = Gunzip::new(Slow(&packed), 1 << 30);
        let mut out: Vec<u8> = Vec::new();
        let mut buf = [0; 777];
        loop {
            match g.read(&mut buf).unwrap() {
                0 => break,
                n => out.extend(&buf[..n]),
            }
        }
        assert!(out == data);
        assert!(Box::new(g).finish().is_ok());
    }

    #[test]
    fn a_header_with_every_optional_part_is_passed_over() {
        let plain = pack(b"data");
        let mut p = b"\x1f\x8b\x08\x1f\0\0\0\0\0\x03\x03\0abcname\0comment\0\x12\x34".to_vec();
        p.extend(&plain[10..]);
        assert_eq!(all(&p, 100).0, b"data");
        p[3] |= 0x20;
        assert!(all(&p, 100).1.is_err());
    }

    #[test]
    fn a_stream_cut_anywhere_is_said_to_be_and_gives_what_it_had() {
        let data = mixed(3000);
        for packed in [gzip("-9", &data), pack(&data), gzip("-9", b"aaaaaaaab")] {
            for n in 0..packed.len() {
                let mut g = Gunzip::new(&packed[..n], 1 << 20);
                let mut out = Vec::new();
                let e = g.read_to_end(&mut out).unwrap_err();
                assert_eq!(e.kind(), ErrorKind::UnexpectedEof, "{n}");
                assert!(data.starts_with(&out) || b"aaaaaaaab".starts_with(&out[..]));
                // It says so as often as it's asked.
                assert!(g.read(&mut [0; 9]).is_err());
            }
        }
    }

    #[test]
    fn no_flipped_bit_gives_other_data_without_an_error() {
        let data = mixed(2000);
        for packed in [gzip("-9", &data), pack(&data), gzip("-9", b"aaaaaaaab")] {
            let good = all(&packed, 1 << 13).0;
            for i in 0..packed.len() * 8 {
                let mut p = packed.clone();
                p[i / 8] ^= 1 << (i % 8);
                let (out, end) = all(&p, 1 << 13);
                assert!(end.is_err() || out == good, "bit {i}");
            }
        }
    }

    #[test]
    fn wrong_sums_are_damage_after_all_the_data() {
        for (i, what) in [(8, "CRC"), (4, "length")] {
            let mut p = pack(b"some data");
            let at = p.len() - i;
            p[at] ^= 1;
            let (out, end) = all(&p, 100);
            assert_eq!(out, b"some data");
            assert!(end.unwrap_err().contains(what));
        }
    }

    #[test]
    fn zeros_after_the_stream_are_counted_and_anything_else_is_damage() {
        let mut p = pack(b"x");
        p.extend([0; 10_000]);
        let tail = Tail {
            zeros: 10_000,
            other: false,
        };
        assert_eq!(all(&p, 9), (b"x".to_vec(), Ok(tail)));
        p.push(1);
        assert!(all(&p, 9).1.unwrap_err().contains("follow"));
    }

    #[test]
    fn it_gives_its_limit_and_no_more() {
        let bomb = gzip("-9", &vec![0; 3_000_000]);
        assert!(all(&bomb, 3_000_000).1.is_ok());
        for limit in [0, 1, 65_536, 2_999_999] {
            let (out, end) = all(&bomb, limit);
            assert_eq!(out.len() as u64, limit);
            assert!(end.unwrap_err().contains("over"));
        }
    }

    #[test]
    fn a_stream_not_read_to_its_end_is_not_called_sound() {
        let p = pack(b"some data");
        let mut g = Box::new(Gunzip::new(&p[..], 100));
        assert_eq!(g.read(&mut [0; 4]).unwrap(), 4);
        assert!(g.finish().is_err());
    }
}
