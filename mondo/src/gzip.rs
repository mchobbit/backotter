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
/// The longest match.
const MATCH_MAX: usize = 258;

/// One gzip stream out of R.  Memory: the 32 KiB window, the input buffer
/// and the code tables, whatever the stream says.
pub struct Gunzip<R: Read> {
    /// The most bytes to give, and how many were unpacked so far.
    limit: u64,
    total: u64,
    crc: Crc,
    bits: Bits<R>,
    codes: Box<Codes>,
    /// Unpacked up to `made`, and read by the caller up to `given`.  The
    /// last `WINDOW` bytes before `made` stay here for matches.
    out: Vec<u8>,
    made: usize,
    given: usize,
    state: State,
    /// Why it can't go on.  Said only when everything before it is given.
    failed: Option<Fail>,
    tail: Tail,
}

/// What comes next in the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Head,
    Block,
    /// The rest of a stored block, never empty.
    Stored {
        left: usize,
        last: bool,
    },
    /// The rest of a block in Huffman codes.
    Coded {
        last: bool,
    },
    Sums,
    Done,
}

/// What follows a block.
fn after(last: bool) -> State {
    if last { State::Sums } else { State::Block }
}

type Fail = (ErrorKind, String);

fn bad(what: &str) -> Fail {
    (
        ErrorKind::InvalidData,
        format!("damaged gzip data ({what})"),
    )
}

impl<R: Read> Gunzip<R> {
    /// INPUT, of which at most LIMIT bytes unpacked are given.
    pub fn new(input: R, limit: u64) -> Self {
        // autorewritten
        Self {
            limit,
            total: 0,
            crc: Crc::default(),
            bits: Bits::new(input),
            codes: Box::default(),
            out: vec![0; OUT],
            made: 0,
            given: 0,
            state: State::Head,
            failed: None,
            tail: Tail::default(),
        }
    }

    /// Unpacks until the buffer is full or the stream ends.  Call it when
    /// all that was made is given.
    fn fill(&mut self) -> Result<(), Fail> {
        // autorewritten
        if self.is_full() {
            self.out.copy_within(self.made - WINDOW..self.made, 0);
            self.made = WINDOW;
            self.given = WINDOW;
        }
        while !self.is_full() && self.state != State::Done {
            let from = self.made;
            let step = self.go_on();
            // What came before an error counts, and is given first.
            let within_limit = self.count(from);
            step?;
            within_limit?;
        }
        Ok(())
    }

    /// Whether the longest match might not fit any more.
    fn is_full(&self) -> bool {
        self.made + MATCH_MAX > OUT
    }

    /// Adds what was made since FROM to the sums.  What is over the limit is
    /// taken back, and is an error.
    fn count(&mut self, from: usize) -> Result<(), Fail> {
        // autorewritten
        let new = self.made - from;
        let room = usize::try_from(self.limit - self.total).unwrap_or(usize::MAX);
        self.made = from + new.min(room);
        self.total += (self.made - from) as u64;
        self.crc.update(&self.out[from..self.made]);
        if new > room {
            return Err((
                ErrorKind::InvalidData,
                format!("it unpacks to over {} bytes", self.limit),
            ));
        }
        Ok(())
    }
}

impl<R: Read> Read for Gunzip<R> {
    /// Damage is `InvalidData`; an input that ends too soon,
    /// `UnexpectedEof`.  The sums are checked before the end is given, so
    /// who only reads learns of damage too.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // autorewritten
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
            self.failed = self.fill().err();
        }
        let n = buf.len().min(self.made - self.given);
        buf[..n].copy_from_slice(&self.out[self.given..][..n]);
        self.given += n;
        Ok(n)
    }
}

impl<R: Read> Unpack for Gunzip<R> {
    fn finish(self: Box<Self>) -> Result<Tail, String> {
        if let Some((_, text)) = self.failed {
            return Err(text);
        }
        if self.state != State::Done || self.given != self.made {
            return Err("not read to its end".into());
        }
        Ok(self.tail)
    }
}

/// The symbol that ends a block.  Those below it are bytes as they are,
/// those above it the lengths of matches.
const END: u16 = 256;

/// The header's flags for its optional parts.
const HEAD_CRC: u8 = 2;
const EXTRA: u8 = 4;
const NAME: u8 = 8;
const COMMENT: u8 = 16;

/// The numbers that a kind of symbol stands for: a base for each symbol,
/// and how many more bits follow it, to be added to the base.
struct Scale {
    what: &'static str,
    base: &'static [u16],
    extra: &'static [u8],
}

const LENGTHS: Scale = Scale {
    what: "a match's length",
    base: &[
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ],
    extra: &[
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ],
};

const DISTANCES: Scale = Scale {
    what: "a match's distance",
    base: &[
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ],
    extra: &[
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ],
};

impl Scale {
    /// The number of the symbol at INDEX, with its extra bits out of BITS.
    fn number<R: Read>(&self, index: u16, bits: &mut Bits<R>) -> Result<usize, Fail> {
        let index = usize::from(index);
        // The codes have room for a few symbols that mean nothing.
        let (Some(&base), Some(&extra)) = (self.base.get(index), self.extra.get(index)) else {
            return Err(bad(self.what));
        };
        Ok(usize::from(base) + bits.take(extra.into())? as usize)
    }
}

impl<R: Read> Gunzip<R> {
    /// One step: a whole part of the stream, or as much of a block as there
    /// is input or room for.
    fn go_on(&mut self) -> Result<(), Fail> {
        // autorewritten
        self.state = match self.state {
            State::Head => self.head()?,
            State::Block => self.block()?,
            State::Stored { left, last } => self.stored(left, last)?,
            State::Coded { last } => self.coded(last)?,
            State::Sums => self.sums()?,
            State::Done => State::Done,
        };
        Ok(())
    }

    /// The header: two magic bytes, the method (8 is deflate), the flags,
    /// six bytes on the file and its origin, and the optional parts.
    fn head(&mut self) -> Result<State, Fail> {
        // autorewritten
        let mut start = [0; 10];
        for b in &mut start {
            *b = self.bits.byte()?;
        }
        // The three highest flags are always 0.
        let [0x1f, 0x8b, 8, flags @ 0..0x20, ..] = start else {
            return Err(bad("not a gzip header"));
        };
        if flags & EXTRA != 0 {
            for _ in 0..self.bits.take(16)? {
                self.bits.byte()?;
            }
        }
        for text in [NAME, COMMENT] {
            if flags & text != 0 {
                // It goes up to a NUL.
                while self.bits.byte()? != 0 {}
            }
        }
        if flags & HEAD_CRC != 0 {
            self.bits.take(16)?;
        }
        Ok(State::Block)
    }

    /// A block's own header, up to its first data.
    fn block(&mut self) -> Result<State, Fail> {
        // autorewritten
        let last = self.bits.take(1)? == 1;
        match self.bits.take(2)? {
            0 => {
                self.bits.align();
                let len = self.bits.take(16)?;
                let inverse = self.bits.take(16)?;
                if len != inverse ^ 0xffff {
                    return Err(bad("a stored block's length"));
                }
                return Ok(match len as usize {
                    0 => after(last),
                    left => State::Stored { left, last },
                });
            }
            1 => self.codes.fixed(),
            2 => self.codes.dynamic(&mut self.bits)?,
            _ => return Err(bad("a block type")),
        }
        Ok(State::Coded { last })
    }

    /// Some of the LEFT bytes of a stored block.
    fn stored(&mut self, left: usize, last: bool) -> Result<State, Fail> {
        let room = left.min(OUT - self.made);
        let n = self.bits.bytes(&mut self.out[self.made..][..room])?;
        self.made += n;
        Ok(match left - n {
            0 => after(last),
            left => State::Stored { left, last },
        })
    }

    /// Codes until the block ends or the buffer is full.
    fn coded(&mut self, last: bool) -> Result<State, Fail> {
        // autorewritten
        while !self.is_full() {
            // A length and its distance take 48 bits at most.
            if self.bits.held < 48 {
                self.bits.refill()?;
            }
            let symbol = self.codes.lit.next(&mut self.bits)?;
            if let Ok(byte) = u8::try_from(symbol) {
                self.out[self.made] = byte;
                self.made += 1;
            } else if symbol == END {
                return Ok(after(last));
            } else {
                let len = LENGTHS.number(symbol - END - 1, &mut self.bits)?;
                let symbol = self.codes.dist.next(&mut self.bits)?;
                let dist = DISTANCES.number(symbol, &mut self.bits)?;
                self.repeat(len, dist)?;
            }
        }
        Ok(State::Coded { last })
    }

    /// A match: LEN bytes again, from DIST bytes back.
    fn repeat(&mut self, len: usize, dist: usize) -> Result<(), Fail> {
        // autorewritten
        let Some(from) = self.made.checked_sub(dist) else {
            return Err(bad("a match from before the start"));
        };
        if dist >= len {
            self.out.copy_within(from..from + len, self.made);
        } else {
            // It repeats bytes that it makes itself, so one by one.
            for i in 0..len {
                self.out[self.made + i] = self.out[from + i];
            }
        }
        self.made += len;
        Ok(())
    }

    /// The CRC and the length, then what follows the stream.
    fn sums(&mut self) -> Result<State, Fail> {
        // autorewritten
        self.bits.align();
        let crc = self.bits.take(32)?;
        let len = self.bits.take(32)?;
        if crc != self.crc.value() {
            return Err(bad("its CRC is wrong"));
        }
        // Only the lowest 32 bits of the length are sent.
        if u64::from(len) != self.total & 0xffff_ffff {
            return Err(bad("its length is wrong"));
        }
        let mut buf = [0; 4096];
        loop {
            let n = self.bits.bytes_or_end(&mut buf)?;
            if n == 0 {
                return Ok(State::Done);
            }
            if buf[..n].iter().any(|&b| b != 0) {
                return Err(bad("other data follow it"));
            }
            self.tail.zeros += n as u64;
        }
    }
}

/// The size of the input buffer, and of each read from the input.
const IN: usize = 24 << 10;

/// The input as bits, the lowest of each byte first.
struct Bits<R: Read> {
    input: R,
    /// Read from the input, but not taken yet: from `at` to `end`.
    buf: Vec<u8>,
    at: usize,
    end: usize,
    eof: bool,
    /// Its lowest `held` bits are next, and the others are 0.
    hold: u64,
    held: u32,
}

fn too_short() -> Fail {
    (
        ErrorKind::UnexpectedEof,
        "the compressed data end too soon".into(),
    )
}

impl<R: Read> Bits<R> {
    fn new(input: R) -> Self {
        // autorewritten
        Self {
            input,
            buf: vec![0; IN],
            at: 0,
            end: 0,
            eof: false,
            hold: 0,
            held: 0,
        }
    }

    /// Whether `buf` has more, which is read if need be.
    fn more(&mut self) -> Result<bool, Fail> {
        // autorewritten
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
        // autorewritten
        // Nearly always 8 bytes are there, and as many as fit go in at once.
        if let Some(eight) = self.buf[self.at..self.end].first_chunk() {
            let fit = (63 - self.held) / 8;
            let new = u64::from_le_bytes(*eight) & ((1 << (8 * fit)) - 1);
            self.hold |= new << self.held;
            self.held += 8 * fit;
            self.at += fit as usize;
            return Ok(());
        }
        while self.held < 56 && self.more()? {
            self.hold |= u64::from(self.buf[self.at]) << self.held;
            self.held += 8;
            self.at += 1;
        }
        Ok(())
    }

    /// The next N bits, up to 32, looked at but not taken.  Those that aren't
    /// held are 0.
    fn peek(&self, n: u32) -> u32 {
        u32::try_from(self.hold & ((1 << n) - 1)).unwrap_or(0)
    }

    /// Passes over N bits that were looked at in `hold`.
    fn drop(&mut self, n: u32) -> Result<(), Fail> {
        if n > self.held {
            return Err(too_short());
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
        let bits = self.hold & ((1 << n) - 1);
        self.drop(n)?;
        Ok(u32::try_from(bits).unwrap_or(0))
    }

    /// N bits, up to 8.
    fn byte_of(&mut self, n: u32) -> Result<u8, Fail> {
        Ok(self.take(n)?.to_le_bytes()[0])
    }

    fn byte(&mut self) -> Result<u8, Fail> {
        self.byte_of(8)
    }

    /// To the next whole byte.
    fn align(&mut self) {
        self.hold >>= self.held % 8;
        self.held -= self.held % 8;
    }

    /// Some whole bytes, 0 at the end; call `align` before.  Those held come
    /// alone, so that no input is waited for while there are any.
    fn bytes_or_end(&mut self, out: &mut [u8]) -> Result<usize, Fail> {
        // autorewritten
        if self.held > 0 {
            let n = out.len().min(self.held as usize / 8);
            for b in &mut out[..n] {
                *b = self.byte()?;
            }
            return Ok(n);
        }
        self.more()?;
        let n = out.len().min(self.end - self.at);
        out[..n].copy_from_slice(&self.buf[self.at..][..n]);
        self.at += n;
        Ok(n)
    }

    /// Some whole bytes, at least one; OUT has room for that.
    fn bytes(&mut self, out: &mut [u8]) -> Result<usize, Fail> {
        match self.bytes_or_end(out)? {
            0 => Err(too_short()),
            n => Ok(n),
        }
    }
}

/// The order the code lengths' own code is sent in.
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// The two codes of a block: one for bytes and the lengths of matches, one
/// for their distances.
#[derive(Default)]
struct Codes {
    lit: Huffman,
    dist: Huffman,
    is_fixed: bool,
}

impl Codes {
    /// The codes that every reader knows.
    fn fixed(&mut self) {
        // autorewritten
        if self.is_fixed {
            return;
        }
        let mut lens = [8; 288];
        lens[144..256].fill(9);
        lens[256..280].fill(7);
        // Neither can fail: both are whole codes.
        let _ = self.lit.set(&lens, false);
        let _ = self.dist.set(&[5; 32], false);
        self.is_fixed = true;
    }

    /// The codes that the block brings along: the length of each symbol's
    /// code, themselves in a code, whose own lengths come first.
    fn dynamic<R: Read>(&mut self, bits: &mut Bits<R>) -> Result<(), Fail> {
        // autorewritten
        self.is_fixed = false;
        let lits = bits.take(5)? as usize + 257;
        let dists = bits.take(5)? as usize + 1;
        let sent = bits.take(4)? as usize + 4;
        if lits > 286 || dists > 30 {
            return Err(bad("too many codes"));
        }
        let mut lens = [0; ORDER.len()];
        for &i in &ORDER[..sent] {
            lens[i] = bits.byte_of(3)?;
        }
        // Its table is only needed here, so the literals' own holds it.
        self.lit.set(&lens, false)?;

        // One list for both codes: a repeat may go from the first into the
        // second.
        let mut lens = [0; 286 + 30];
        let lens = &mut lens[..lits + dists];
        let mut at = 0;
        while at < lens.len() {
            bits.refill()?;
            let (len, times) = match self.lit.next(bits)? {
                16 if at == 0 => return Err(bad("a repeat of nothing")),
                16 => (lens[at - 1], 3 + bits.take(2)?),
                17 => (0, 3 + bits.take(3)?),
                18 => (0, 11 + bits.take(7)?),
                len => (len.to_le_bytes()[0], 1),
            };
            let Some(run) = lens[at..].get_mut(..times as usize) else {
                return Err(bad("too many code lengths"));
            };
            run.fill(len);
            at += run.len();
        }
        // Symbol 256 is what ends a block.
        if lens[256] == 0 {
            return Err(bad("a block without an end"));
        }
        self.lit.set(&lens[..lits], true)?;
        self.dist.set(&lens[lits..], true)
    }
}

/// The longest code.
const LONGEST: usize = 15;
/// Codes up to this long are looked up in one step.
const FAST: u16 = 10;

/// A Huffman code as deflate has them.  The lengths of the codes say it all:
/// the codes are numbers that count up, the shorter ones first, and those of
/// one length in the order of their symbols.
struct Huffman {
    /// By the next `FAST` bits: symbol << 4 | length, or 0 for a longer
    /// code (or none).
    fast: [u16; 1 << FAST],
    /// How many codes of each length, and the symbols in the codes' order.
    count: [u16; LONGEST + 1],
    symbols: [u16; 288],
}

impl Default for Huffman {
    fn default() -> Self {
        Self {
            fast: [0; 1 << FAST],
            count: [0; LONGEST + 1],
            symbols: [0; 288],
        }
    }
}

impl Huffman {
    /// The code with these LENGTHS, one for each symbol, 0 for one that
    /// isn't used.  LONE: a single code of one bit is taken though it leaves
    /// codes unused, as zlib does: compressors send that for one distance.
    fn set(&mut self, lengths: &[u8], lone: bool) -> Result<(), Fail> {
        // autorewritten
        self.count.fill(0);
        for &len in lengths {
            self.count[usize::from(len)] += 1;
        }
        self.count[0] = 0;
        self.check(lone)?;

        // Where the next symbol of each length goes.
        let mut place = [0; LONGEST + 1];
        for len in 1..=LONGEST {
            place[len] = place[len - 1] + usize::from(self.count[len - 1]);
        }
        for (symbol, &len) in (0..).zip(lengths) {
            if len > 0 {
                let place = &mut place[usize::from(len)];
                self.symbols[*place] = symbol;
                *place += 1;
            }
        }

        self.fast.fill(0);
        let mut symbols = self.symbols.iter();
        let mut code = 0u16;
        for len in 1..=FAST {
            code <<= 1;
            for symbol in symbols.by_ref().take(self.count[usize::from(len)].into()) {
                // A code comes highest bit first, so it's looked up turned
                // around, whatever the bits after it are.
                let turned = usize::from(code.reverse_bits() >> (16 - len));
                for slot in self.fast[turned..].iter_mut().step_by(1 << len) {
                    *slot = (symbol << 4) | len;
                }
                code += 1;
            }
        }
        Ok(())
    }

    /// Whether the codes counted use up all there are, each once.
    fn check(&self, lone: bool) -> Result<(), Fail> {
        // autorewritten
        // In codes of the longest kind: one that is a bit shorter takes the
        // place of two.
        const ALL: usize = 1 << LONGEST;
        const HALF: usize = ALL / 2;
        let taken: usize = (1..=LONGEST)
            .map(|len| usize::from(self.count[len]) << (LONGEST - len))
            .sum();
        match taken {
            // With no code at all, using one is the error.
            0 | ALL => Ok(()),
            HALF if lone && self.count[1] == 1 => Ok(()),
            1..ALL => Err(bad("codes are missing")),
            _ => Err(bad("more codes than fit")),
        }
    }

    /// The next symbol.  At least 15 bits are held, or all there are.
    fn next<R: Read>(&self, bits: &mut Bits<R>) -> Result<u16, Fail> {
        // autorewritten
        let hit = self.fast[bits.peek(FAST.into()) as usize];
        if hit != 0 {
            bits.drop(u32::from(hit & 15))?;
            return Ok(hit >> 4);
        }
        // Bit by bit.  NTH: which code of this length it is, if it's not a
        // longer one.
        let ahead = bits.peek(15) as usize;
        let mut nth = 0;
        let mut symbols = &self.symbols[..];
        for (len, &count) in (1..).zip(&self.count[1..]) {
            nth = (nth << 1) | ((ahead >> (len - 1)) & 1);
            let count = usize::from(count);
            if nth < count {
                bits.drop(len)?;
                return Ok(symbols[nth]);
            }
            nth -= count;
            symbols = &symbols[count..];
        }
        // Too few bits look like an unknown code.
        bits.drop(15)?;
        Err(bad("an unknown code"))
    }
}

/// zlib's CRC-32, eight bytes at a step.
struct Crc(u32);

/// `CRC[n][b]`: what byte B adds to the sum when N more bytes follow it in
/// the same step.
static CRC: [[u32; 256]; 8] = {
    let mut table = [[0; 256]; 8];
    let mut byte = 0;
    while byte < 256 {
        let mut c = byte;
        let mut after = 0;
        while after < 8 {
            let mut bit = 0;
            while bit < 8 {
                c = if c & 1 == 1 {
                    (c >> 1) ^ 0xedb8_8320
                } else {
                    c >> 1
                };
                bit += 1;
            }
            table[after][byte as usize] = c;
            after += 1;
        }
        byte += 1;
    }
    table
};

impl Default for Crc {
    fn default() -> Self {
        Self(u32::MAX)
    }
}

impl Crc {
    fn update(&mut self, mut data: &[u8]) {
        // autorewritten
        let mut c = self.0;
        while let Some((eight, rest)) = data.split_first_chunk() {
            // The sum so far goes into the first four.
            let mixed = u64::from_le_bytes(*eight) ^ u64::from(c);
            c = 0;
            for (table, b) in CRC.iter().rev().zip(mixed.to_le_bytes()) {
                c ^= table[usize::from(b)];
            }
            data = rest;
        }
        for &b in data {
            c = (c >> 8) ^ CRC[0][usize::from(c.to_le_bytes()[0] ^ b)];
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
    use std::cell::Cell;
    use std::io::Write;
    use std::process::{Command, Stdio};

    // How the streams are made: by `Packer` here, or by the system's gzip.

    /// Writes a gzip stream part by part, and any nonsense it's told to.
    struct Packer {
        packed: Vec<u8>,
        /// How many bits of the last byte are still free.
        free: u32,
        /// What the stream should unpack to.
        data: Vec<u8>,
        /// The lengths of the block's codes.
        lits: Vec<u8>,
        dists: Vec<u8>,
    }

    impl Packer {
        fn new() -> Self {
            Self {
                packed: b"\x1f\x8b\x08\0\0\0\0\0\0\x03".to_vec(),
                free: 0,
                data: Vec::new(),
                lits: Vec::new(),
                dists: Vec::new(),
            }
        }

        /// The lowest N bits of VALUE, the lowest first.
        fn bits(&mut self, n: usize, value: usize) {
            // autorewritten
            for i in 0..n {
                if self.free == 0 {
                    self.packed.push(0);
                    self.free = 8;
                }
                if (value >> i) & 1 == 1 {
                    *self.packed.last_mut().unwrap() |= 1 << (8 - self.free);
                }
                self.free -= 1;
            }
        }

        fn block(&mut self, last: bool, kind: usize) {
            self.bits(1, last.into());
            self.bits(2, kind);
        }

        fn stored(&mut self, last: bool, data: &[u8]) {
            let len = u16::try_from(data.len()).unwrap();
            self.block(last, 0);
            self.free = 0;
            self.packed.extend(len.to_le_bytes());
            self.packed.extend((!len).to_le_bytes());
            self.packed.extend(data);
            self.data.extend(data);
        }

        /// A block in the fixed codes, up to its first symbol.
        fn fixed(&mut self, last: bool) {
            self.block(last, 1);
            self.lits = [vec![8; 144], vec![9; 112], vec![7; 24], vec![8; 8]].concat();
            self.dists = vec![5; 32];
        }

        /// The same for a block in codes of its own.
        fn dynamic(&mut self, last: bool, lits: &[u8], dists: &[u8]) {
            self.lengths_code(last, lits.len(), dists.len());
            for &len in lits.iter().chain(dists) {
                self.symbol(&LENGTHS_CODE, len.into());
            }
            self.lits = lits.to_vec();
            self.dists = dists.to_vec();
        }

        /// The start of a dynamic block, up to the first code length.
        fn lengths_code(&mut self, last: bool, lits: usize, dists: usize) {
            // autorewritten
            self.block(last, 2);
            self.bits(5, lits - 257);
            self.bits(5, dists - 1);
            self.bits(4, 19 - 4);
            for symbol in [
                16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
            ] {
                self.bits(3, LENGTHS_CODE[symbol].into());
            }
        }

        /// SYMBOL in the code whose codes have these lengths: the number of
        /// codes of its length that would fit before it, highest bit first.
        fn symbol(&mut self, lens: &[u8], symbol: usize) {
            let len = lens[symbol];
            let code: usize = (0..lens.len())
                .filter(|&s| lens[s] > 0 && (lens[s], s) < (len, symbol))
                .map(|s| 1 << (len - lens[s]))
                .sum();
            for i in (0..len).rev() {
                self.bits(1, code >> i);
            }
        }

        fn lit(&mut self, symbol: usize) {
            let lens = self.lits.clone();
            self.symbol(&lens, symbol);
        }

        fn dist(&mut self, symbol: usize) {
            let lens = self.dists.clone();
            self.symbol(&lens, symbol);
        }

        fn bytes(&mut self, data: &[u8]) {
            for &b in data {
                self.lit(b.into());
                self.data.push(b);
            }
        }

        fn repeat(&mut self, len: &Number, dist: &Number) {
            self.lit(257 + len.symbol);
            self.bits(len.bits, len.extra);
            self.dist(dist.symbol);
            self.bits(dist.bits, dist.extra);
            for _ in 0..len.value {
                self.data.push(self.data[self.data.len() - dist.value]);
            }
        }

        fn end_block(&mut self) {
            self.lit(256);
        }

        /// The whole stream, its sums added.
        fn end(mut self) -> Vec<u8> {
            self.packed.extend(crc(&self.data).to_le_bytes());
            let len = u32::try_from(self.data.len()).unwrap();
            self.packed.extend(len.to_le_bytes());
            self.packed
        }
    }

    /// The code `Packer` sends code lengths in: 13 of 4 bits, 6 of 5.
    const LENGTHS_CODE: [u8; 19] = [4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5, 5];

    /// A length or a distance as it is sent.
    struct Number {
        /// Of lengths, counted from the first one's, 257.
        symbol: usize,
        bits: usize,
        extra: usize,
        value: usize,
    }

    /// The lowest and the highest number of a symbol.
    fn both_ends(symbol: usize, bits: usize, base: usize) -> [Number; 2] {
        [0, (1 << bits) - 1].map(|extra| Number {
            symbol,
            bits,
            extra,
            value: base + extra,
        })
    }

    /// Every length's symbol.  From the ninth on, four share a number of
    /// extra bits; the last is for the longest match alone.
    fn lengths() -> Vec<Number> {
        // autorewritten
        let of = |symbol| match symbol {
            0..8 => both_ends(symbol, 0, 3 + symbol),
            28 => both_ends(symbol, 0, 258),
            _ => {
                let bits = symbol / 4 - 1;
                both_ends(symbol, bits, 3 + ((4 + symbol % 4) << bits))
            }
        };
        (0..29).flat_map(of).collect()
    }

    /// Every distance's symbol.  From the fifth on, two share a number of
    /// extra bits.
    fn distances() -> Vec<Number> {
        let of = |symbol| {
            if symbol < 4 {
                return both_ends(symbol, 0, 1 + symbol);
            }
            let bits = symbol / 2 - 1;
            both_ends(symbol, bits, 1 + ((2 + symbol % 2) << bits))
        };
        (0..30).flat_map(of).collect()
    }

    /// DATA as a gzip stream of stored blocks, made here.
    pub(crate) fn pack(data: &[u8]) -> Vec<u8> {
        // autorewritten
        let mut p = Packer::new();
        let mut blocks = data.chunks(0xffff).peekable();
        if data.is_empty() {
            p.stored(true, b"");
        }
        while let Some(b) = blocks.next() {
            p.stored(blocks.peek().is_none(), b);
        }
        p.end()
    }

    /// The system's own gzip, which every Debian has.
    fn gzip(level: &str, data: &[u8]) -> Vec<u8> {
        // autorewritten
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
        // autorewritten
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

    fn crc(data: &[u8]) -> u32 {
        let mut crc = Crc::default();
        crc.update(data);
        crc.value()
    }

    // How the streams are read.

    /// Everything it gives, and how it ended.
    fn all(packed: &[u8], limit: u64) -> (Vec<u8>, Result<Tail, String>) {
        let mut g = Box::new(Gunzip::new(packed, limit));
        let mut out = Vec::new();
        let r = g.read_to_end(&mut out);
        let end = g.finish();
        assert_eq!(r.is_err(), end.is_err(), "{r:?} {end:?}");
        (out, end)
    }

    /// PACKED is sound, and is DATA.
    fn gives(packed: &[u8], data: &[u8]) {
        let (out, end) = all(packed, 1 << 30);
        assert_eq!(end, Ok(Tail::default()));
        assert!(out == data, "{} bytes, not {}", out.len(), data.len());
    }

    /// INPUT gives GIVEN, then this error each time it's asked, and `finish`
    /// says the same.
    fn fails_with(input: impl Read, limit: u64, given: &[u8], kind: ErrorKind, text: &str) {
        // autorewritten
        let mut g = Box::new(Gunzip::new(input, limit));
        let mut out = Vec::new();
        let first = g.read_to_end(&mut out).unwrap_err();
        let second = g.read(&mut [0; 9]).unwrap_err();
        for e in [first, second] {
            assert_eq!((e.kind(), e.to_string().as_str()), (kind, text));
        }
        assert!(out == given, "{text}: {} bytes given", out.len());
        assert_eq!(g.finish(), Err(text.into()));
    }

    /// PACKED gives GIVEN, and then is found damaged.
    fn is_damaged(packed: &[u8], given: &[u8], what: &str) {
        let text = format!("damaged gzip data ({what})");
        fails_with(packed, 1 << 30, given, ErrorKind::InvalidData, &text);
    }

    const TOO_SHORT: &str = "the compressed data end too soon";

    /// An input that does as it's told, one step a read, and then ends.
    struct Steps<'a, I> {
        steps: I,
        reads: &'a Cell<usize>,
    }

    impl<'a, I: Iterator<Item = Result<&'a [u8], ErrorKind>>> Read for Steps<'a, I> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            assert_eq!(buf.len(), 24 << 10);
            self.reads.set(self.reads.get() + 1);
            let piece = self.steps.next().unwrap_or(Ok(b""))?;
            buf[..piece.len()].copy_from_slice(piece);
            Ok(piece.len())
        }
    }

    // Sound streams.

    #[test]
    fn what_gzip_packed_comes_back() {
        // autorewritten
        let samples = [
            Vec::new(),
            b"a".to_vec(),
            b"hello hello hello hello".to_vec(),
            vec![0; 1_000_000],
            mixed(700_000),
        ];
        for data in &samples {
            for level in ["-1", "-6", "-9"] {
                gives(&gzip(level, data), data);
            }
            gives(&pack(data), data);
        }
    }

    #[test]
    fn every_byte_length_and_distance_comes_back() {
        // autorewritten
        let far = mixed(33_000);
        let bytes: Vec<u8> = (0..=255).collect();
        let (lengths, distances) = (lengths(), distances());
        let mut p = Packer::new();
        // Often enough to come by the end of the buffer.
        for _ in 0..4 {
            p.stored(false, &far);
            p.fixed(false);
            p.bytes(&bytes);
            for len in &lengths {
                p.repeat(len, &distances[0]);
                p.repeat(len, &distances[59]);
            }
            for dist in &distances {
                // Behind a run of one byte, all near distances are alike.
                p.bytes(b"varied");
                p.repeat(&lengths[0], dist);
                p.bytes(b"varied");
                p.repeat(&lengths[56], dist);
            }
            p.end_block();
        }
        p.stored(true, b"");
        let data = p.data.clone();
        gives(&p.end(), &data);
    }

    #[test]
    fn codes_of_every_length_come_back() {
        // autorewritten
        let up: Vec<u8> = (1..=15).chain([15]).collect();
        let down: Vec<u8> = up.iter().rev().copied().collect();
        let (lengths, distances) = (lengths(), distances());
        for of in [up, down] {
            // Eleven bytes, the end and four lengths; and every other distance.
            let mut lits = vec![0; 286];
            lits[100..111].copy_from_slice(&of[..11]);
            for (symbol, len) in [256, 257, 265, 284, 285].into_iter().zip(&of[11..]) {
                lits[symbol] = *len;
            }
            let mut dists = vec![0; 30];
            for (i, len) in of[..15].iter().enumerate() {
                dists[2 * i] = *len;
            }
            dists[29] = of[15];

            let mut p = Packer::new();
            p.stored(false, &mixed(33_000));
            p.dynamic(true, &lits, &dists);
            p.bytes(&(100..111).collect::<Vec<u8>>());
            for len in lengths.iter().filter(|n| lits[257 + n.symbol] > 0) {
                for dist in distances.iter().filter(|n| dists[n.symbol] > 0) {
                    p.repeat(len, dist);
                    p.bytes(b"defghijklmn");
                }
            }
            p.end_block();
            let data = p.data.clone();
            gives(&p.end(), &data);
        }
    }

    #[test]
    fn blocks_of_every_kind_follow_each_other() {
        // autorewritten
        let mut lits = vec![0; 257];
        lits[usize::from(b'x')] = 1;
        lits[256] = 1;
        let mut p = Packer::new();
        // Each kind behind each, itself too.
        for kind in [0, 0, 1, 1, 2, 2, 0, 2, 1, 0] {
            match kind {
                0 => p.stored(false, b"stored"),
                1 => p.fixed(false),
                _ => p.dynamic(false, &lits, &[1, 1]),
            }
            if kind > 0 {
                p.bytes(b"xx");
                p.end_block();
            }
            p.stored(false, b"");
        }
        p.fixed(true);
        p.end_block();
        let data = p.data.clone();
        gives(&p.end(), &data);
    }

    /// A dynamic block whose code lengths are sent as these symbols, each
    /// with its extra bits: 257 for lits, 4 for distances.
    fn with_lengths(sent: &[(usize, usize)]) -> Packer {
        let mut p = Packer::new();
        p.lengths_code(true, 257, 4);
        for &(symbol, extra) in sent {
            p.symbol(&LENGTHS_CODE, symbol);
            let bits = [2, 3, 7];
            p.bits(symbol.checked_sub(16).map_or(0, |i| bits[i]), extra);
        }
        p
    }

    /// 97 zeros, 12 fours for a to l, 147 zeros, and then a 2 for the end of
    /// the block.  Four more for the distances are up to the test.  The
    /// shortest and the longest run of each kind are there.
    const RUNS: [(usize, usize); 12] = [
        (18, 0),
        (18, 73 - 11),
        (17, 10 - 3),
        (17, 0),
        (4, 0),
        (16, 0),
        (16, 6 - 3),
        (4, 0),
        (4, 0),
        (18, 138 - 11),
        (17, 9 - 3),
        (2, 0),
    ];

    #[test]
    fn runs_of_code_lengths_go_from_one_code_into_the_other() {
        // autorewritten
        // The four one by one, or as a repeat of the first code's last.
        for four in [&[(2, 0); 4][..], &[(16, 4 - 3)]] {
            let mut p = with_lengths(&[&RUNS[..], four].concat());
            p.lits = vec![0; 257];
            p.lits[97..109].fill(4);
            p.lits[256] = 2;
            p.bytes(b"abcdefghijkl");
            p.end_block();
            gives(&p.end(), b"abcdefghijkl");
        }
        // One more than there is room for.
        for last in [(16, 5 - 3), (17, 5 - 3), (18, 0)] {
            let packed = with_lengths(&[&RUNS[..], &[last]].concat()).end();
            is_damaged(&packed, b"", "too many code lengths");
        }
    }

    #[test]
    fn a_header_with_any_optional_part_is_passed_over() {
        // autorewritten
        let plain = pack(b"data");
        let long = [&b"\x03\x01"[..], &[7; 0x103]].concat();
        let parts: [(u8, &[u8]); 7] = [
            (0, b""),
            // It's only said to be text.
            (1, b""),
            (2, b"\x12\x34"),
            (4, &long),
            (8, b"name\0"),
            (16, b"comment\0"),
            (0x1f, b"\x03\0abcname\0comment\0\x12\x34"),
        ];
        for (flags, part) in parts {
            let mut p = [&plain[..10], part, &plain[10..]].concat();
            p[3] = flags;
            // The time, the level and the system say nothing.
            p[4..10].fill(0xff);
            gives(&p, b"data");
        }
    }

    #[test]
    fn zeros_after_the_stream_are_counted_and_anything_else_is_damage() {
        // autorewritten
        // Fewer than are held as bits, and more than the input buffer has.
        for zeros in [1, 3, 10_000, 100_000] {
            let mut p = pack(b"x");
            p.resize(p.len() + zeros, 0);
            let tail = Tail {
                zeros: zeros as u64,
                other: false,
            };
            assert_eq!(all(&p, 9), (b"x".to_vec(), Ok(tail)));
            p.push(1);
            is_damaged(&p, b"x", "other data follow it");
        }
    }

    #[test]
    fn the_crc_is_zlibs_whatever_pieces_it_is_made_of() {
        // autorewritten
        assert_eq!(crc(b""), 0);
        assert_eq!(crc(b"123456789"), 0xcbf4_3926);
        let data = mixed(300);
        let mut bitwise = u32::MAX;
        for &b in &data {
            bitwise ^= u32::from(b);
            for _ in 0..8 {
                bitwise = (bitwise >> 1) ^ if bitwise & 1 == 1 { 0xedb8_8320 } else { 0 };
            }
        }
        for size in 1..20 {
            let mut crc = Crc::default();
            data.chunks(size).for_each(|piece| crc.update(piece));
            assert_eq!(crc.value(), !bitwise, "{size}");
        }
    }

    // Damaged ones.

    #[test]
    fn what_is_no_gzip_header_is_said_to_be_none() {
        // autorewritten
        let good = pack(b"data");
        let magic_and_method = 0..24;
        let reserved_flags = 29..32;
        for bit in magic_and_method.chain(reserved_flags) {
            let mut p = good.clone();
            p[bit / 8] ^= 1 << (bit % 8);
            is_damaged(&p, b"", "not a gzip header");
        }
        // Not before all ten bytes are there.
        fails_with(&[0; 9][..], 9, b"", ErrorKind::UnexpectedEof, TOO_SHORT);
        is_damaged(&[0; 10], b"", "not a gzip header");
    }

    #[test]
    fn a_damaged_block_is_damage_after_what_came_before_it() {
        // autorewritten
        /// What MAKE adds to "abc" is damage of this kind.
        fn check(what: &str, make: impl FnOnce(&mut Packer)) {
            let mut p = Packer::new();
            p.stored(false, b"abc");
            make(&mut p);
            let given = p.data.clone();
            is_damaged(&p.end(), &given, what);
        }
        check("a block type", |p| p.block(true, 3));
        for byte in 0..4 {
            check("a stored block's length", |p| {
                p.stored(true, b"data");
                let at = p.packed.len() - 8 + byte;
                p.packed[at] ^= 0x10;
                p.data.truncate(3);
            });
        }
        for symbol in [286, 287] {
            check("a match's length", |p| {
                p.fixed(true);
                p.bytes(b"de");
                p.lit(symbol);
            });
        }
        for symbol in [30, 31] {
            check("a match's distance", |p| {
                p.fixed(true);
                p.bytes(b"de");
                p.lit(257);
                p.dist(symbol);
            });
        }
        // Five bytes back is the first; then there are eight, and not nine.
        check("a match from before the start", |p| {
            p.fixed(true);
            p.bytes(b"de");
            p.repeat(&lengths()[0], &distances()[8]);
            p.lit(257);
            p.dist(6);
            p.bits(2, 0);
        });
    }

    #[test]
    fn a_dynamic_block_needs_sound_codes() {
        // autorewritten
        /// A block in these codes, which ends at once.
        fn block(lits: &[u8], dists: &[u8]) -> Vec<u8> {
            let mut p = Packer::new();
            p.dynamic(true, lits, dists);
            p.end_block();
            p.end()
        }
        /// The lengths for the first bytes, and for the end of the block.
        fn lits(first: &[u8], end: u8) -> Vec<u8> {
            let mut lens = vec![0; 257];
            lens[..first.len()].copy_from_slice(first);
            lens[256] = end;
            lens
        }
        let whole = lits(&[1], 1);
        gives(&block(&whole, &[1, 1]), b"");
        gives(&block(&whole, &[2, 1, 2]), b"");
        // None, or a single one of one bit, is as good.
        gives(&block(&whole, &[0]), b"");
        gives(&block(&whole, &[1]), b"");
        gives(&block(&whole, &[0, 0, 1]), b"");
        gives(&block(&lits(&[], 1), &[0]), b"");

        let bad = |lits: &[u8], dists: &[u8], what| is_damaged(&block(lits, dists), b"", what);
        let missing = "codes are missing";
        bad(&lits(&[], 2), &[1, 1], missing);
        bad(&lits(&[2], 2), &[1, 1], missing);
        bad(&lits(&[1, 3], 3), &[1, 1], missing);
        bad(&whole, &[2], missing);
        bad(&whole, &[2, 2], missing);
        bad(&whole, &[1, 15], missing);
        let too_many = "more codes than fit";
        bad(&lits(&[1, 1], 1), &[1, 1], too_many);
        bad(&lits(&[1, 1], 15), &[1, 1], too_many);
        bad(&whole, &[1, 1, 1], too_many);
        bad(&whole, &[1, 2, 2, 15], too_many);
        // The first code is looked at first.
        bad(&lits(&[1, 1], 1), &[2], too_many);
        bad(&lits(&[], 2), &[1, 1, 1], missing);

        bad(&lits(&[1, 1], 0), &[1, 1], "a block without an end");
        bad(&[1; 287], &[1], "too many codes");
        bad(&whole, &[5; 31], "too many codes");
        is_damaged(&with_lengths(&[(16, 0)]).end(), b"", "a repeat of nothing");
    }

    #[test]
    fn the_code_of_the_code_lengths_must_be_whole() {
        // autorewritten
        // The lengths sent are for the symbols 16, 17, 18, 0, 8 and on.
        let block = |lens: &[usize]| {
            let mut p = Packer::new();
            p.block(true, 2);
            p.bits(10, 0);
            p.bits(4, lens.len() - 4);
            lens.iter().for_each(|&len| p.bits(3, len));
            p.bits(32, 0);
            p.end()
        };
        for (lens, what) in [
            ([1, 0, 0, 0], "codes are missing"),
            ([0, 2, 2, 0], "codes are missing"),
            ([1, 1, 1, 0], "more codes than fit"),
            ([0, 0, 0, 0], "an unknown code"),
            ([1, 1, 0, 0], "a repeat of nothing"),
        ] {
            is_damaged(&block(&lens), b"", what);
        }
    }

    #[test]
    fn a_code_that_no_symbol_has_is_unknown() {
        // autorewritten
        let mut lits = vec![0; 258];
        lits[usize::from(b'a')] = 1;
        lits[256..].fill(2);
        // No distance at all, or only that of one byte.
        for dists in [[0, 0], [1, 0]] {
            let mut p = Packer::new();
            p.dynamic(true, &lits, &dists);
            p.bytes(b"aa");
            p.lit(257);
            p.bits(1, 1);
            is_damaged(&p.end(), b"aa", "an unknown code");
        }
        // With fewer bits left than the longest code's 15, it could still
        // become a known one.
        for left in [14, 15] {
            let mut p = Packer::new();
            p.dynamic(true, &lits, &[0]);
            // So that the bits of the length and those left fill a byte.
            while p.free != (2 + left) % 8 {
                p.bytes(b"a");
            }
            p.lit(257);
            p.bits(left as usize, 0);
            if left < 15 {
                let kind = ErrorKind::UnexpectedEof;
                fails_with(&p.packed[..], 99, &p.data, kind, TOO_SHORT);
            } else {
                is_damaged(&p.packed, &p.data, "an unknown code");
            }
        }
    }

    #[test]
    fn wrong_sums_are_damage_after_all_the_data() {
        // autorewritten
        let good = pack(b"some data");
        let sums = good.len() - 8;
        for i in 0..8 {
            let mut p = good.clone();
            p[sums + i] ^= 1;
            let what = ["its CRC is wrong", "its length is wrong"][i / 4];
            is_damaged(&p, b"some data", what);
            // The CRC is what is said when both are wrong.
            p[sums] ^= 2;
            p[sums + 7] ^= 2;
            is_damaged(&p, b"some data", "its CRC is wrong");
        }
    }

    #[test]
    fn no_flipped_bit_gives_other_data_without_an_error() {
        // autorewritten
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
    fn a_stream_cut_anywhere_is_said_to_be_and_gives_what_it_had() {
        // autorewritten
        let data = mixed(3000);
        for (packed, data) in [
            (gzip("-9", &data), &data[..]),
            (pack(&data), &data),
            (gzip("-9", b"aaaaaaaab"), b"aaaaaaaab"),
        ] {
            let mut before = 0;
            for n in 0..packed.len() {
                let given = all(&packed[..n], 1 << 20).0;
                assert!(data.starts_with(&given) && given.len() >= before);
                before = given.len();
                fails_with(
                    &packed[..n],
                    1 << 20,
                    &given,
                    ErrorKind::UnexpectedEof,
                    TOO_SHORT,
                );
            }
            // Only the sums were missing.
            assert_eq!(before, data.len());
        }
        // Of a stored block, each byte that is there.
        let packed = pack(&data);
        for n in [15, 16, 17, 18, 22, 23, 1000, 3014] {
            assert_eq!(all(&packed[..n], 1 << 20).0, data[..n - 15]);
        }
    }

    // The limit, the input and the end.

    #[test]
    fn it_gives_its_limit_and_no_more() {
        // autorewritten
        let bomb = gzip("-9", &vec![0; 3_000_000]);
        assert!(all(&bomb, 3_000_000).1.is_ok());
        for limit in [0, 1, 65_536, 2_999_999] {
            let text = format!("it unpacks to over {limit} bytes");
            let given = vec![0; usize::try_from(limit).unwrap()];
            fails_with(&bomb[..], limit, &given, ErrorKind::InvalidData, &text);
        }
        assert_eq!(all(&pack(b""), 0), (Vec::new(), Ok(Tail::default())));
        // Damage found along with it is what is said.
        let mut p = Packer::new();
        p.fixed(true);
        p.bytes(b"abc");
        p.lit(286);
        let text = "damaged gzip data (a match's length)";
        fails_with(&p.end()[..], 2, b"ab", ErrorKind::InvalidData, text);
    }

    #[test]
    fn the_pieces_it_is_read_in_change_nothing() {
        // autorewritten
        let data = mixed(120_000);
        let packed = gzip("-6", &data);
        let mut pieces = Vec::new();
        for piece in packed.chunks(1) {
            // An interrupted read is only tried again.
            pieces.extend([Err(ErrorKind::Interrupted), Ok(piece)]);
        }
        let reads = Cell::new(0);
        let mut g = Gunzip::new(
            Steps {
                steps: pieces.into_iter(),
                reads: &reads,
            },
            1 << 30,
        );
        let mut out: Vec<u8> = Vec::new();
        let mut buf = [0; 777];
        loop {
            match g.read(&mut buf).unwrap() {
                0 => break,
                n => out.extend(&buf[..n]),
            }
        }
        assert!(out == data);
        // The end was asked for once.
        assert_eq!(reads.get(), 2 * packed.len() + 1);
        assert_eq!(Box::new(g).finish(), Ok(Tail::default()));
    }

    #[test]
    fn the_input_is_read_only_for_a_buffer_that_was_all_given() {
        // autorewritten
        let data = mixed(100_000);
        let packed = pack(&data);
        let reads = Cell::new(0);
        let steps = packed.chunks(1).map(Ok);
        let mut g = Gunzip::new(
            Steps {
                steps,
                reads: &reads,
            },
            1 << 30,
        );
        assert_eq!(g.read(&mut []).unwrap(), 0);
        assert_eq!(reads.get(), 0);

        // The buffer is full when a match of 258 might not fit in its 96 KiB.
        // Before it: the stream's header, and those of two blocks.
        let full = (96 << 10) - 257;
        let mut out = vec![0; data.len()];
        g.read_exact(&mut out[..1]).unwrap();
        assert_eq!(reads.get(), 10 + 5 + 5 + full);
        g.read_exact(&mut out[1..full]).unwrap();
        assert_eq!(reads.get(), 10 + 5 + 5 + full);

        // The rest, the sums and the end, and never again.
        g.read_exact(&mut out[full..=full]).unwrap();
        assert_eq!(reads.get(), packed.len() + 1);
        g.read_exact(&mut out[full + 1..]).unwrap();
        assert_eq!(g.read(&mut [0; 9]).unwrap(), 0);
        assert_eq!(reads.get(), packed.len() + 1);
        assert!(out == data);
    }

    #[test]
    fn an_input_that_ended_or_failed_is_not_asked_again() {
        // autorewritten
        let mut p = Packer::new();
        p.fixed(true);
        p.bytes(b"some data");
        p.end_block();
        let packed = p.end();
        let cut = &packed[..packed.len() - 1];
        let denied = ErrorKind::PermissionDenied;
        for (piece, stop, kind, text) in [
            (cut, Ok(&b""[..]), ErrorKind::UnexpectedEof, TOO_SHORT),
            (cut, Err(denied), denied, "can't be read: permission denied"),
            // Even where only the end was to come.
            (
                &packed,
                Err(denied),
                denied,
                "can't be read: permission denied",
            ),
        ] {
            let reads = Cell::new(0);
            let steps = [Ok(piece), stop, Ok(&packed)].into_iter();
            let input = Steps {
                steps,
                reads: &reads,
            };
            fails_with(input, 99, b"some data", kind, text);
            assert_eq!(reads.get(), 2);
        }
    }

    /// The input is read ahead, 7 bytes and more, but no further than that:
    /// so much comes out before it fails.
    #[test]
    fn an_input_that_fails_midway_gives_what_was_unpacked_before() {
        // autorewritten
        // The first five have codes of 9 bits, the others of 8.
        let data = b"\xf0\xf1\xf2\xf3\xf4, and more bytes of data";
        let mut p = Packer::new();
        p.fixed(true);
        p.bytes(data);
        p.end_block();
        let coded = p.end();
        // Before each code 48 bits are wanted, and then two bytes are read.
        let from_codes = |n: usize| match n {
            ..18 => 0,
            _ => (2 + (n - 18) / 2 * 2).min(data.len()),
        };
        // The first five bytes come with the block's length.
        let from_stored = |n: usize| match n {
            ..20 => 0,
            _ => (n - 15).min(data.len()),
        };
        for n in 0..coded.len() {
            fails_at(&coded, n, &data[..from_codes(n)]);
        }
        let stored = pack(data);
        for n in 0..stored.len() {
            fails_at(&stored, n, &data[..from_stored(n)]);
        }
        // An error among the optional parts isn't passed over with them.
        let header = b"\x1f\x8b\x08\x1f\0\0\0\0\0\x03\x09\0nine bytename\0comment\0\x12\x34";
        for n in 0..header.len() {
            fails_at(header, n, b"");
        }
    }

    /// Only GIVEN comes out when reading fails after N bytes, in whatever
    /// pieces they came.
    fn fails_at(packed: &[u8], n: usize, given: &[u8]) {
        // autorewritten
        for size in [1, 5, 1000] {
            let steps = packed[..n].chunks(size).map(Ok);
            let input = Steps {
                steps: steps.chain([Err(ErrorKind::TimedOut)]),
                reads: &Cell::new(0),
            };
            let text = "can't be read: timed out";
            fails_with(input, 99, given, ErrorKind::TimedOut, text);
        }
    }

    #[test]
    fn a_stream_not_read_to_its_end_is_not_called_sound() {
        // autorewritten
        let not_all = Err("not read to its end".into());
        let good = pack(b"some data");
        let finish_after = |p: &[u8], n: usize| {
            let mut g = Box::new(Gunzip::new(p, 1 << 20));
            g.read_exact(&mut vec![0; n]).unwrap();
            g.finish()
        };
        assert_eq!(finish_after(&good, 0), not_all);
        assert_eq!(finish_after(&good, 4), not_all);
        // The sums were seen to with the last of the data.
        assert_eq!(finish_after(&good, 9), Ok(Tail::default()));
        // Here the buffer was full before them.
        let long = pack(&vec![7; 98_047]);
        assert_eq!(finish_after(&long, 98_047), not_all);

        // Damage is told as soon as it's known.
        let mut p = good.clone();
        p[good.len() - 1] ^= 1;
        let wrong = "damaged gzip data (its length is wrong)";
        assert_eq!(finish_after(&p, 4), Err(wrong.into()));
    }
}
