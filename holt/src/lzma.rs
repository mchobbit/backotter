//! A raw LZMA (LZMA1) decoder, for what GRUB compresses with it: the
//! i386-pc core.img's kernel and modules (load/grubprefix.rs reads the
//! prefix from them).  No header: the caller gives the properties (lc, lp,
//! pb) and the uncompressed size, as GRUB's `lzma_decompress.img` has them.
//! The dictionary is the output itself (it is all kept), so no dictionary
//! size is needed.  It follows the LZMA specification's reference decoder
//! (the LZMA SDK's LzmaSpec.cpp): a range decoder, the literal, match and
//! rep coders, and the 12-state machine.  A stream that is corrupt, or
//! ends before SIZE bytes (with an end marker or without one), is an Err.
//!
//! The stream is a series of packets.  Each adds to the output either one
//! byte (a literal) or a copy of earlier output: a match, which names its
//! distance, or a rep, which reuses one of the last four distances.  A short
//! rep is one of a single byte, from the latest distance.

// --- The range coder ---------------------------------------------------------

/// How likely a bit is to be 0, in 2048ths.  Each place in the format that a
/// bit can come from has its own, which adapts to the bits seen there.
type Prob = u16;

const PROB_BITS: u32 = 11;
const CERTAIN: Prob = 1 << PROB_BITS;
/// What every probability starts as: 0 and 1 are equally likely.
const EVEN: Prob = CERTAIN / 2;
/// Each bit seen moves its probability 1/32 of the way towards that bit.
const ADAPT_SHIFT: u32 = 5;

/// A range below this takes in another byte, so that it stays wide enough
/// to be split by a probability.
const MIN_RANGE: u32 = 1 << 24;

/// The stream as a sequence of bits.  RANGE is the width of the interval that
/// the bits so far have left, and CODE is where in it the stream points, so
/// CODE is always below RANGE.  Each bit splits the interval in two, and the
/// part that CODE is in says which bit it was.
struct RangeDecoder<'a> {
    rest: std::slice::Iter<'a, u8>,
    range: u32,
    code: u32,
}

impl<'a> RangeDecoder<'a> {
    // autorewritten
    fn new(stream: &'a [u8]) -> Result<Self, &'static str> {
        let Some(([first, code @ ..], rest)) = stream.split_first_chunk::<5>() else {
            return Err("an LZMA stream of under 5 bytes");
        };
        if *first != 0 {
            return Err("an LZMA stream whose first byte isn't 0");
        }
        let (range, code) = (u32::MAX, u32::from_be_bytes(*code));
        if code == range {
            return Err("a corrupt LZMA stream (its first code is all ones)");
        }
        Ok(Self {
            rest: rest.iter(),
            range,
            code,
        })
    }

    /// Takes in the next byte if the range has become too narrow.  One is always
    /// enough: no bit, however unlikely, leaves less than 2^16 of the range.
    fn refill(&mut self) -> Result<(), &'static str> {
        if self.range < MIN_RANGE {
            let byte = self.rest.next().ok_or("the LZMA stream ends early")?;
            self.range <<= 8;
            self.code = (self.code << 8) | u32::from(*byte);
        }
        Ok(())
    }

    /// The next bit, which is 0 with probability PROB.
    // autorewritten
    fn bit(&mut self, prob: &mut Prob) -> Result<usize, &'static str> {
        let zero_part = (self.range >> PROB_BITS) * u32::from(*prob);
        let bit = if self.code < zero_part {
            self.range = zero_part;
            *prob += (CERTAIN - *prob) >> ADAPT_SHIFT;
            0
        } else {
            self.range -= zero_part;
            self.code -= zero_part;
            *prob -= *prob >> ADAPT_SHIFT;
            1
        };
        self.refill()?;
        Ok(bit)
    }

    /// A number of COUNT bits, highest first, each as likely 0 as 1.
    // autorewritten
    fn direct_bits(&mut self, count: usize) -> Result<usize, &'static str> {
        let mut number = 0;
        for _ in 0..count {
            self.range >>= 1;
            // Such a bit can't be predicted, so this avoids a branch on it.
            let bit = u32::from(self.code >= self.range);
            self.code -= self.range * bit;
            // An odd range has one value left over, which no encoder uses.
            if self.code == self.range {
                return Err("a corrupt LZMA stream (direct bits)");
            }
            self.refill()?;
            number = (number << 1) | bit as usize;
        }
        Ok(number)
    }

    /// A number below `PROBS.len()` (a power of two), highest bit first.  The
    /// bits lead down a binary tree with a probability at each node: the root
    /// is node 1, and node N's children are 2N and 2N + 1.
    fn tree(&mut self, probs: &mut [Prob]) -> Result<usize, &'static str> {
        let mut node = 1;
        while node < probs.len() {
            node = (node << 1) | self.bit(&mut probs[node])?;
        }
        Ok(node - probs.len())
    }

    /// As `tree`, but the number's lowest bit comes first.
    fn reverse_tree(&mut self, probs: &mut [Prob]) -> Result<usize, &'static str> {
        let (mut node, mut number, mut place) = (1, 0, 0);
        while node < probs.len() {
            let bit = self.bit(&mut probs[node])?;
            node = (node << 1) | bit;
            number |= bit << place;
            place += 1;
        }
        Ok(number)
    }
}

// --- Lengths and distances ---------------------------------------------------

/// The most position states there are (pb is at most 4): the output's length
/// modulo 2^pb, for data whose bytes depend on their alignment.
const POS_STATES: usize = 1 << 4;

const MIN_LENGTH: usize = 2;

/// Reads how many bytes a match or a rep copies: 2 to 9, 10 to 17 or 18 to
/// 273.
struct LengthDecoder {
    above_low: Prob,
    above_mid: Prob,
    low: [[Prob; 8]; POS_STATES],
    mid: [[Prob; 8]; POS_STATES],
    high: [Prob; 256],
}

impl LengthDecoder {
    fn new() -> Self {
        Self {
            above_low: EVEN,
            above_mid: EVEN,
            low: [[EVEN; 8]; POS_STATES],
            mid: [[EVEN; 8]; POS_STATES],
            high: [EVEN; 256],
        }
    }

    fn decode(&mut self, rc: &mut RangeDecoder<'_>, pos_state: usize) -> Result<usize, String> {
        let above_min = if rc.bit(&mut self.above_low)? == 0 {
            rc.tree(&mut self.low[pos_state])?
        } else if rc.bit(&mut self.above_mid)? == 0 {
            8 + rc.tree(&mut self.mid[pos_state])?
        } else {
            16 + rc.tree(&mut self.high)?
        };
        Ok(MIN_LENGTH + above_min)
    }
}

/// Matches of 2, 3, 4 and "5 or more" bytes each have their own slot tree.
const LENGTH_CLASSES: usize = 4;

/// The slots below this one are distances themselves; from it on, a slot
/// gives a distance's two highest bits and how many more follow.
const FIRST_SLOT_WITH_MORE_BITS: usize = 4;
/// From this slot on, only the lowest `ALIGN_BITS` bits have probabilities.
const FIRST_SLOT_WITH_DIRECT_BITS: usize = 14;
const ALIGN_BITS: usize = 4;

/// The end marker is written as the longest distance.
const END_MARKER: usize = u32::MAX as usize;

/// Reads how far back a match copies from.
struct DistanceDecoder {
    slot: [[Prob; 64]; LENGTH_CLASSES],
    /// The bits after the slot, at most 5: a tree for each slot that has them
    /// all here.
    low_bits: [[Prob; 1 << 5]; FIRST_SLOT_WITH_DIRECT_BITS - FIRST_SLOT_WITH_MORE_BITS],
    align: [Prob; 1 << ALIGN_BITS],
}

impl DistanceDecoder {
    fn new() -> Self {
        Self {
            slot: [[EVEN; 64]; LENGTH_CLASSES],
            low_bits: [[EVEN; 1 << 5]; FIRST_SLOT_WITH_DIRECT_BITS - FIRST_SLOT_WITH_MORE_BITS],
            align: [EVEN; 1 << ALIGN_BITS],
        }
    }

    /// The distance of a match of LENGTH bytes (1 is the last byte), or None
    /// for the end marker.
    // autorewritten
    fn decode(
        &mut self,
        rc: &mut RangeDecoder<'_>,
        length: usize,
    ) -> Result<Option<usize>, String> {
        let length_class = (length - MIN_LENGTH).min(LENGTH_CLASSES - 1);
        let slot = rc.tree(&mut self.slot[length_class])?;
        // The stream counts distances from 0.
        let stored = if slot < FIRST_SLOT_WITH_MORE_BITS {
            slot
        } else {
            let more_count = (slot >> 1) - 1;
            let top = (2 | (slot & 1)) << more_count;
            if slot < FIRST_SLOT_WITH_DIRECT_BITS {
                let tree = &mut self.low_bits[slot - FIRST_SLOT_WITH_MORE_BITS];
                top + rc.reverse_tree(&mut tree[..1 << more_count])?
            } else {
                let middle = rc.direct_bits(more_count - ALIGN_BITS)? << ALIGN_BITS;
                top + middle + rc.reverse_tree(&mut self.align)?
            }
        };
        Ok((stored != END_MARKER).then(|| stored + 1))
    }
}

// --- Literals ----------------------------------------------------------------

/// The probabilities of a literal's bits, as trees (see `RangeDecoder::tree`).
#[derive(Clone)]
struct LiteralProbs {
    plain: [Prob; 256],
    /// For a bit that is 0 in the match byte, and for one that is 1.
    matched: [[Prob; 256]; 2],
}

/// Reads single bytes.  Their probabilities depend on the position's low LP
/// bits and the high LC bits of the byte before; LC is at most 8.
struct LiteralDecoder {
    lc: u32,
    lp: u32,
    probs: Vec<LiteralProbs>,
}

impl LiteralDecoder {
    // autorewritten
    fn new(lc: u32, lp: u32) -> Self {
        let even = LiteralProbs {
            plain: [EVEN; 256],
            matched: [[EVEN; 256]; 2],
        };
        Self {
            lc,
            lp,
            probs: vec![even; 1 << (lc + lp)],
        }
    }

    /// The byte that follows OUT.  Right after a copy, `MATCH_BYTE` is the byte
    /// that would have made the copy one longer.  The literal usually differs
    /// from it, but often only in its low bits, so it helps to predict the bits
    /// up to the first that differs.
    // autorewritten
    fn decode(
        &mut self,
        rc: &mut RangeDecoder<'_>,
        out: &[u8],
        match_byte: Option<u8>,
    ) -> Result<u8, String> {
        let previous = usize::from(out.last().copied().unwrap_or(0));
        let position = out.len() & ((1 << self.lp) - 1);
        let context = (position << self.lc) | (previous >> (8 - self.lc));
        let probs = &mut self.probs[context];

        // A 1 and then the bits so far: the place in the tree.
        let mut node = 1;
        if let Some(match_byte) = match_byte {
            for place in (0..8).rev() {
                let expected = usize::from((match_byte >> place) & 1);
                let bit = rc.bit(&mut probs.matched[expected][node])?;
                node = (node << 1) | bit;
                if bit != expected {
                    break;
                }
            }
        }
        while node < 256 {
            node = (node << 1) | rc.bit(&mut probs.plain[node])?;
        }
        // Now all 8 bits are there: the lowest byte of NODE, below the 1.
        Ok(node.to_le_bytes()[0])
    }
}

// --- The decoder -------------------------------------------------------------

/// What the last packets were, by LZMA's numbers; the probabilities of the
/// next packet's kind depend on it.  A "copy" is a match or either kind of rep.
///
/// - 7, 8, 9: a match, a rep, a short rep, right after a literal
/// - 10, 11: a match, a rep of either kind, right after another copy
/// - 4, 5, 6: one literal after state 7 or 10, 8 or 11, 9
/// - 1, 2, 3: two literals after the same
/// - 0: three literals or more, or no copy yet
#[derive(Clone, Copy)]
struct State(usize);

const STATES: usize = 12;

impl State {
    fn last_is_literal(self) -> bool {
        self.0 < 7
    }

    fn after_literal(self) -> Self {
        Self(match self.0 {
            0..=3 => 0,
            s @ 4..=9 => s - 3,
            s => s - 6,
        })
    }

    fn after_match(self) -> Self {
        Self(if self.last_is_literal() { 7 } else { 10 })
    }

    fn after_rep(self) -> Self {
        Self(if self.last_is_literal() { 8 } else { 11 })
    }

    fn after_short_rep(self) -> Self {
        Self(if self.last_is_literal() { 9 } else { 11 })
    }
}

/// The output so far, and all that decoding the next packet depends on.
struct Decoder<'a> {
    rc: RangeDecoder<'a>,
    out: Vec<u8>,
    size: usize,
    pos_mask: usize,
    state: State,
    /// The last four distances, the latest first.  Each is within the output as
    /// soon as there is any: it is an initial 1, or `new_match` checked it.
    recent: [usize; 4],

    // The bits that say what the next packet is.
    is_copy: [[Prob; POS_STATES]; STATES],
    is_rep: [Prob; STATES],
    is_not_recent_0: [Prob; STATES],
    is_not_recent_1: [Prob; STATES],
    is_not_recent_2: [Prob; STATES],
    is_long_rep: [[Prob; POS_STATES]; STATES],

    literals: LiteralDecoder,
    match_lengths: LengthDecoder,
    rep_lengths: LengthDecoder,
    distances: DistanceDecoder,
}

impl<'a> Decoder<'a> {
    // autorewritten
    fn new(rc: RangeDecoder<'a>, lc: u32, lp: u32, pb: u32, size: usize) -> Self {
        Self {
            rc,
            out: Vec::with_capacity(size),
            size,
            pos_mask: (1 << pb) - 1,
            state: State(0),
            recent: [1; 4],
            is_copy: [[EVEN; POS_STATES]; STATES],
            is_rep: [EVEN; STATES],
            is_not_recent_0: [EVEN; STATES],
            is_not_recent_1: [EVEN; STATES],
            is_not_recent_2: [EVEN; STATES],
            is_long_rep: [[EVEN; POS_STATES]; STATES],
            literals: LiteralDecoder::new(lc, lp),
            match_lengths: LengthDecoder::new(),
            rep_lengths: LengthDecoder::new(),
            distances: DistanceDecoder::new(),
        }
    }

    /// Reads one packet and adds what it stands for to the output.
    // autorewritten
    fn packet(&mut self) -> Result<(), String> {
        let state = self.state.0;
        let pos_state = self.out.len() & self.pos_mask;
        if self.rc.bit(&mut self.is_copy[state][pos_state])? == 0 {
            self.literal()
        } else if self.rc.bit(&mut self.is_rep[state])? == 0 {
            self.new_match(pos_state)
        } else {
            self.rep(pos_state)
        }
    }

    // autorewritten
    fn literal(&mut self) -> Result<(), String> {
        let match_byte = if self.state.last_is_literal() {
            None
        } else {
            Some(self.out[self.out.len() - self.recent[0]])
        };
        let byte = self.literals.decode(&mut self.rc, &self.out, match_byte)?;
        self.out.push(byte);
        self.state = self.state.after_literal();
        Ok(())
    }

    // autorewritten
    fn new_match(&mut self, pos_state: usize) -> Result<(), String> {
        let length = self.match_lengths.decode(&mut self.rc, pos_state)?;
        let done = self.out.len();
        let Some(distance) = self.distances.decode(&mut self.rc, length)? else {
            // The end marker, though bytes are still wanted.
            return Err(format!(
                "the LZMA stream ends after {done} of {} bytes",
                self.size
            ));
        };
        if distance > done {
            return Err(format!(
                "a corrupt LZMA stream (a match {distance} back at byte {done})"
            ));
        }
        let [first, second, third, _] = self.recent;
        self.recent = [distance, first, second, third];
        self.state = self.state.after_match();
        self.copy(length);
        Ok(())
    }

    // autorewritten
    fn rep(&mut self, pos_state: usize) -> Result<(), String> {
        if self.out.is_empty() {
            return Err("a corrupt LZMA stream (a rep match at the start)".into());
        }
        let state = self.state.0;
        let which = self.which_recent()?;
        if which == 0 && self.rc.bit(&mut self.is_long_rep[state][pos_state])? == 0 {
            self.state = self.state.after_short_rep();
            self.copy(1);
            return Ok(());
        }
        // The distance used moves to the front.
        self.recent[..=which].rotate_right(1);
        let length = self.rep_lengths.decode(&mut self.rc, pos_state)?;
        self.state = self.state.after_rep();
        self.copy(length);
        Ok(())
    }

    /// Which of the recent distances a rep uses.
    fn which_recent(&mut self) -> Result<usize, String> {
        let state = self.state.0;
        if self.rc.bit(&mut self.is_not_recent_0[state])? == 0 {
            Ok(0)
        } else if self.rc.bit(&mut self.is_not_recent_1[state])? == 0 {
            Ok(1)
        } else {
            Ok(2 + self.rc.bit(&mut self.is_not_recent_2[state])?)
        }
    }

    /// Copies LENGTH bytes, or as many as are still wanted, from the latest
    /// distance.  A copy may be longer than its distance: it then repeats the
    /// bytes from START on.  Each run copies those that are there by now, which
    /// is a whole number of repeats, so the next run goes on from START too.
    fn copy(&mut self, length: usize) {
        let start = self.out.len() - self.recent[0];
        let mut left = length.min(self.size - self.out.len());
        while left > 0 {
            let run = left.min(self.out.len() - start);
            self.out.extend_from_within(start..start + run);
            left -= run;
        }
    }
}

/// SIZE bytes decoded from the raw LZMA stream B with properties LC, LP and
/// PB (GRUB's i386-pc core: 3, 0, 2).  Nothing after them is looked at; an end
/// marker before them is an Err.  SIZE bytes are reserved up front, so the
/// caller bounds it (`core_prefix` caps it at `MAX_CORE`, 16 MiB).
///
/// # Errors
///
/// When LC, LP or PB is out of LZMA's range, when B is under 5 bytes or
/// doesn't start as a range coder's stream does, when the stream is
/// corrupt (a match reaching back before the output's start, bad direct
/// bits), and when it ends before SIZE bytes.
// autorewritten
pub fn decode(b: &[u8], lc: u32, lp: u32, pb: u32, size: usize) -> Result<Vec<u8>, String> {
    if lc > 8 || lp > 4 || pb > 4 {
        return Err(format!(
            "LZMA properties lc={lc} lp={lp} pb={pb} out of range"
        ));
    }
    let mut decoder = Decoder::new(RangeDecoder::new(b)?, lc, lp, pb, size);
    while decoder.out.len() < size {
        decoder.packet()?;
    }
    Ok(decoder.out)
}

// --- Tests -------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // Where the streams come from.  "By liblzma": Python's
    // `lzma.compress(..., FORMAT_RAW, filters=[...])` with FILTER_LZMA1, whose
    // streams end with an end marker.  "By hand": a throwaway range encoder
    // wrote the packets listed; liblzma decodes the sound streams to the same
    // bytes (but for those with lc + lp > 4, which it doesn't take).  They are
    // listed so:
    //
    //   'a'      a literal
    //   M(d, n)  a match: N bytes from distance D
    //   R0(n)    a rep: N bytes from the latest distance; R1 to R3: older ones
    //   S        a short rep
    //   end      the end marker

    /// `decode` with GRUB's properties, which most streams here have.
    fn unpack(b: &[u8], size: usize) -> Result<Vec<u8>, String> {
        decode(b, 3, 0, 2, size)
    }

    /// The error that `unpack` gives.
    fn error(b: &[u8], size: usize) -> String {
        unpack(b, size).unwrap_err()
    }

    /// The plain text that the fixture holds compressed: text with repeats near
    /// and far (literals, matches, reps, long distances), from a fixed LCG.
    // autorewritten
    fn plain() -> Vec<u8> {
        const SIZE: usize = 70_000;
        const WORDS: [&[u8]; 10] = [
            b"grub",
            b"prefix",
            b"(,gpt3)",
            b"/@/boot/grub",
            b"normal.mod",
            b"biosdisk",
            b"part_gpt",
            b"btrfs",
            b"\0\0\0\0",
            b"mimg",
        ];
        let mut seed: u32 = 12345;
        let mut random = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as usize & 0x7fff
        };
        let mut out = Vec::new();
        while out.len() < SIZE {
            let r = random();
            match r % 7 {
                0..=2 => out.extend(WORDS[r / 7 % WORDS.len()]),
                3 => out.push((r >> 3).to_le_bytes()[0]),
                4 if out.len() > 5000 => {
                    let back = 1 + random() * 3 % (out.len() - 1).min(60_000);
                    let len = 2 + random() % 300;
                    for _ in 0..len {
                        out.push(out[out.len() - back]);
                    }
                }
                _ => out.push(b' '),
            }
        }
        out.truncate(SIZE);
        out
    }

    /// `plain()` by liblzma (tests/fixtures/lzma/README.md): lc=3 lp=0 pb=2,
    /// a 64 KiB dictionary (GRUB's mkimage settings).
    const PLAIN: &[u8] = include_bytes!("../tests/fixtures/lzma/plain.lzma1");

    #[test]
    fn decodes_liblzma_raw_lzma1() {
        let plain = plain();
        assert_eq!(unpack(PLAIN, plain.len()).unwrap(), plain);
        assert_eq!(unpack(PLAIN, 1000).unwrap(), plain[..1000]);
        assert_eq!(
            error(PLAIN, plain.len() + 1),
            "the LZMA stream ends after 70000 of 70001 bytes"
        );
    }

    const TEXT: &[u8] = b"She sells seashells by the seashore. SHE SELLS 1234, 1235!";

    /// TEXT by liblzma, with GRUB's properties: lc=3 lp=0 pb=2.
    const TEXT_3_0_2: &[u8] = b"\
        \x00\x29\x9a\x08\xa2\x03\x35\x98\x3f\x37\x45\xb5\xe1\x34\x24\x6f\x4b\xb7\xa9\x54\x27\
        \x48\x6e\x6d\x43\xca\xaa\xfb\xf6\x4a\xbf\x81\x90\xd0\x03\xb1\x8b\xff\xa2\xbe\xc5\x1d\
        \x3e\x3f\x21\xd5\x3e\x62\x08\x5d\xff\xff\xfa\x09\x00\x00";

    /// How much of `TEXT_3_0_2` it takes to decode TEXT; the end marker follows.
    const TEXT_NEEDS: usize = 51;

    #[test]
    // autorewritten
    fn refuses_what_is_cut_or_corrupt() {
        let size = TEXT.len();
        assert_eq!(unpack(TEXT_3_0_2, size).unwrap(), TEXT);
        assert_eq!(unpack(&TEXT_3_0_2[..TEXT_NEEDS], size).unwrap(), TEXT);
        for cut in 5..TEXT_NEEDS {
            let cut = &TEXT_3_0_2[..cut];
            assert_eq!(error(cut, size), "the LZMA stream ends early");
        }
        // A damaged byte: an Err or other bytes, never a panic.  (The last
        // bytes needed only fill up the range decoder's code.)
        for at in 0..TEXT_NEEDS - 4 {
            for damage in [0x01, 0x5a, 0x80, 0xff] {
                let mut damaged = TEXT_3_0_2.to_vec();
                damaged[at] ^= damage;
                assert_ne!(unpack(&damaged, size).as_deref(), Ok(TEXT), "{at}");
            }
        }
    }

    #[test]
    // autorewritten
    fn follows_the_properties() {
        // TEXT, by liblzma but for the last, which is by hand: at each point the
        // longest and nearest match if of 3 bytes or more, or else a literal.
        let streams: [([u32; 3], &[u8]); 4] = [
            (
                [4, 0, 0],
                b"\
                \x00\x29\x9a\xd9\xd4\x73\x9a\x96\xbf\x56\x58\x09\x20\x46\x54\xae\xd1\x1a\x48\
                \x6a\x75\x11\x7d\xec\x75\x59\xf1\xe7\xcf\x1b\x20\x1d\xa0\x4e\xf0\xeb\x51\xd3\
                \x9e\x1d\xa5\x11\xdc\x76\xde\xdd\x2b\x3f\xc0\xcc\x39\xf9\xff\x38\xb1\x80\x00",
            ),
            (
                [0, 4, 4],
                b"\
                \x00\x29\x9a\x08\xa2\x03\x99\x94\xd9\x87\x38\x44\x98\x4e\x66\x88\xc6\x5a\xa4\
                \xb8\x1d\xc8\x03\x65\x65\x73\xfe\x93\x32\x6d\x7c\x3b\x08\xc9\x07\x3c\xb9\x53\
                \x2d\x9a\xeb\x95\x4f\xc9\x66\x32\xb1\xdc\x04\x59\x1f\xff\xff\xf2\x01\x90\x00",
            ),
            (
                [1, 3, 2],
                b"\
                \x00\x29\x9a\x08\xa2\x03\xb6\x6e\x93\x93\x2d\xab\x1f\xae\xf7\x6c\x88\x43\x71\
                \x2b\x7b\x4e\x90\xb2\x99\x6c\xf8\x20\x62\xb4\xd8\x48\xd7\x47\x4a\xda\x82\xaa\
                \x72\xe8\xf4\xc9\x2c\xa4\xf6\xd6\xb9\xfe\x36\x9d\x37\xff\xff\xe0\x42\x20\x00",
            ),
            (
                [8, 4, 4],
                b"\
                \x00\x29\x9a\x08\xa2\x03\x99\x94\xd8\x6c\x39\xc2\x24\xc2\x73\x34\x46\x99\x35\
                \x78\xdf\xb1\xfa\xf6\x2b\x81\xc9\x54\xc5\xed\xc4\x91\x72\xa8\x34\x62\xc4\x68\
                \xc3\xf0\xaa\xed\xc9\xaf\xea\xb2\x01\x6a\x9a\xa9\x59\xd1\x9b\xd2\x00\x00",
            ),
        ];
        for ([lc, lp, pb], stream) in streams {
            let text = decode(stream, lc, lp, pb, TEXT.len());
            assert_eq!(text.as_deref(), Ok(TEXT), "lc={lc} lp={lp} pb={pb}");
        }
    }

    #[test]
    fn refuses_properties_out_of_range() {
        for (lc, lp, pb) in [(9, 0, 2), (3, 5, 2), (3, 0, 5)] {
            // The properties are looked at first: this stream is bad too.
            assert_eq!(
                decode(&[], lc, lp, pb, 1).unwrap_err(),
                format!("LZMA properties lc={lc} lp={lp} pb={pb} out of range")
            );
        }
    }

    #[test]
    // autorewritten
    fn refuses_a_bad_start() {
        for size in [0, 1, usize::MAX] {
            for short in [&[][..], &[0; 4], &[1; 4], &[0xff; 4]] {
                assert_eq!(error(short, size), "an LZMA stream of under 5 bytes");
            }
            assert_eq!(
                error(&[1, 0xff, 0xff, 0xff, 0xff], size),
                "an LZMA stream whose first byte isn't 0"
            );
            assert_eq!(
                error(&[0, 0xff, 0xff, 0xff, 0xff], size),
                "a corrupt LZMA stream (its first code is all ones)"
            );
        }
    }

    #[test]
    fn reads_no_more_than_it_needs() {
        // The first 5 bytes are always read, and are enough for no output.
        assert_eq!(unpack(&[0; 5], 0).unwrap(), []);
        assert_eq!(unpack(&[0, 0xff, 0xff, 0xff, 0xfe], 0).unwrap(), []);
        // A stream of 0s is one of zero bytes: 9 bits each, ever cheaper.
        assert_eq!(error(&[0; 5], 1), "the LZMA stream ends early");
        assert_eq!(unpack(&[0; 6], 1).unwrap(), [0]);
        assert_eq!(error(&[0; 6], 2), "the LZMA stream ends early");
        assert_eq!(unpack(&[0; 7], 2).unwrap(), [0; 2]);
    }

    #[test]
    #[should_panic(expected = "capacity overflow")]
    fn reserves_the_size_asked() {
        let _ = unpack(&[0; 5], usize::MAX);
    }

    #[test]
    // autorewritten
    fn decodes_every_length() {
        // By hand: 'a' M(1, len) end, and 'a' R0(len) end.  These are the
        // shortest and the longest of each of the three kinds of length.
        let streams: [(usize, &[u8], &[u8]); 6] = [
            (
                2,
                b"\x00\x30\xc0\x00\x20\xff\xff\xff\xfe\x00\x80\x00",
                b"\x00\x30\xe8\x3d\xff\xff\xff\xff\xe0\x00\x00\x00",
            ),
            (
                9,
                b"\x00\x30\xce\x00\x20\xff\xff\xff\xfd\xf0\x00\x00",
                b"\x00\x30\xeb\xbd\xff\xff\xff\xff\xe0\x00\x00\x00",
            ),
            (
                10,
                b"\x00\x30\xcf\xfe\x0f\x7f\xff\xff\xff\x08\x00\x00\x00",
                b"\x00\x30\xec\x1c\xff\xff\xff\xff\xf0\x00\x00\x00",
            ),
            (
                17,
                b"\x00\x30\xd6\xfe\x0f\x7f\xff\xff\xff\x08\x00\x00\x00",
                b"\x00\x30\xed\xdc\xff\xff\xff\xff\xf0\x00\x00\x00",
            ),
            (
                18,
                b"\x00\x30\xd7\xfc\x10\x7b\xff\xff\xff\xf8\x40\x00\x00",
                b"\x00\x30\xed\xfd\x07\xff\xff\xff\xff\x80\x00\x00\x00",
            ),
            (
                273,
                b"\x00\x30\xdf\xf4\x10\x7b\xff\xff\xff\xf8\x40\x00\x00",
                b"\x00\x30\xef\xfb\x07\xff\xff\xff\xff\x80\x00\x00\x00",
            ),
        ];
        for (len, new_match, rep) in streams {
            for stream in [new_match, rep] {
                let size = 1 + len;
                assert_eq!(unpack(stream, size).unwrap(), vec![b'a'; size]);
                // One fewer cuts the match short.
                assert_eq!(unpack(stream, len).unwrap(), vec![b'a'; len]);
                assert_eq!(
                    error(stream, 1000),
                    format!("the LZMA stream ends after {size} of 1000 bytes")
                );
            }
        }
    }

    #[test]
    // autorewritten
    fn refuses_a_match_before_the_start() {
        // By hand: 'a' 'b' 'c' M(back, 2).  The distances are of every kind: 4
        // is all in its slot, 5 to 128 have low bits with probabilities, the
        // others direct bits too, up to the greatest.  At 161's first direct
        // bit the code is just the half range, the least that is a 1.
        let streams: [(u32, &[u8]); 8] = [
            (4, b"\x00\x30\x98\x88\xa3\xb7\xfc\x00\x00"),
            (5, b"\x00\x30\x98\x88\xa3\xba\x63\x20\x00"),
            (100, b"\x00\x30\x98\x88\xa3\xd1\xd0\x98\x00\x00"),
            (128, b"\x00\x30\x98\x88\xa3\xd2\x57\x27\x00\x00"),
            (129, b"\x00\x30\x98\x88\xa3\xd2\x6a\x60\x00\x00"),
            (161, b"\x00\x30\x98\x88\xa3\xd3\x9d\xf0\x00\x00"),
            (
                1_000_000,
                b"\x00\x30\x98\x88\xa4\x10\x71\xa3\x68\x38\x00\x00",
            ),
            (
                u32::MAX,
                b"\x00\x30\x98\x88\xa4\x4a\x8e\x9f\xff\xa9\x7f\x80\x00",
            ),
        ];
        for (back, stream) in streams {
            assert_eq!(unpack(stream, 3).unwrap(), b"abc");
            assert_eq!(
                error(stream, 5),
                format!("a corrupt LZMA stream (a match {back} back at byte 3)")
            );
        }
        // One less than the least of them is the first byte: M(3, 2).
        let first_byte = b"\x00\x30\x98\x88\xa3\xb5\x94\xe0\x00";
        assert_eq!(unpack(first_byte, 5).unwrap(), b"abcab");
    }

    #[test]
    // autorewritten
    fn refuses_a_match_at_the_start() {
        // By hand: M(1, 2); R0(2); S.
        assert_eq!(
            error(b"\x00\x7f\xff\xfc\x00\x00", 2),
            "a corrupt LZMA stream (a match 1 back at byte 0)"
        );
        for rep in [b"\x00\xcf\xff\xfc\x00", b"\x00\xbf\xff\xfc\x00"] {
            assert_eq!(
                error(rep, 2),
                "a corrupt LZMA stream (a rep match at the start)"
            );
        }
    }

    #[test]
    fn refuses_an_end_marker_at_the_start() {
        // By hand: end.
        let stream = b"\x00\x83\xff\xfb\xff\xff\xc0\x00\x00\x00";
        assert_eq!(unpack(stream, 0).unwrap(), []);
        assert_eq!(error(stream, 1), "the LZMA stream ends after 0 of 1 bytes");
    }

    #[test]
    // autorewritten
    fn refuses_bad_direct_bits() {
        // By hand: 'a', M(1, 5) three times, and a match up to its distance's
        // slot, 31.  In the second stream M(1, 5) comes five times, and after
        // the slot come the first 2 direct bits, both 0.  Each leaves an odd
        // range, and the code is the last in it: once the range is halved for
        // the next bit, the code is in neither half.
        let streams: [&[u8]; 2] = [
            b"\x00\x30\xc6\x00\x63\x57\x50\xa9\x59\x3a\xbf",
            b"\x00\x30\xc6\x00\x63\x57\x50\x85\x5c\x49\x0d\xa5\xe9\x14",
        ];
        for stream in streams {
            assert_eq!(error(stream, 1000), "a corrupt LZMA stream (direct bits)");
        }
    }

    #[test]
    // autorewritten
    fn keeps_the_last_four_distances() {
        let streams: [(&[u8], &[u8]); 7] = [
            // By hand: 'a' 'b', then a rep of 2 bytes, of each distance.  All
            // four are 1 at first.
            (b"\x00\x30\x98\xb0\x00\x00\x00\x00", b"abbb"),
            (b"\x00\x30\x98\xb4\x00\x00\x00\x00", b"abbb"),
            (b"\x00\x30\x98\xb8\x00\x00\x00\x00", b"abbb"),
            (b"\x00\x30\x98\xba\x00\x00\x00\x00", b"abbb"),
            // By hand: 'a' to 'h', M(8, 2) M(3, 2) M(7, 2) M(5, 2), then reps
            // of 2 bytes: R3 four times; R2 R3 R2 R3; R1 R2 R1 R3.
            (
                b"\
                \x00\x30\x98\x88\x98\x3e\xcb\xe2\x6f\x38\x56\x0a\x8a\x71\x92\x4f\x3c\xae\x00\
                \x57\x47\x2b\x7c\x00",
                b"abcdefghabhafgbhabhagbbh",
            ),
            (
                b"\
                \x00\x30\x98\x88\x98\x3e\xcb\xe2\x6f\x38\x56\x0a\x8a\x71\x92\x4f\x1e\xb6\x78\
                \x18\xf4\x64\xbf\x00",
                b"abcdefghabhafgbhgbhahghg",
            ),
            (
                b"\
                \x00\x30\x98\x88\x98\x3e\xcb\xe2\x6f\x38\x56\x0a\x8a\x71\x92\x4e\xe4\x7a\xc4\
                \xf1\xd5\x36\xe4",
                b"abcdefghabhafgbhbhhbgbbh",
            ),
        ];
        for (stream, text) in streams {
            assert_eq!(unpack(stream, text.len()).unwrap(), text);
        }
    }

    #[test]
    // autorewritten
    fn decodes_a_literal_after_a_match() {
        // By hand: 0xff, then twice over: S and a literal, nine times.  The
        // first eight literals differ from their match byte in just bit 7, 6,
        // ... 0, the ninth in none.
        let stream = b"\
            \x00\x7f\xe1\xfb\x07\xf7\xe2\xcb\xd4\xef\xa9\xd2\x07\xd5\x79\x19\x59\xec\x84\xe7\
            \xff\x1d\x47\x2b\xd7\xa3\x52\xb2\x8e\xbe\x77\xf5";
        let text = b"\
            \xff\xff\x7f\x7f\x3f\x3f\x1f\x1f\x0f\x0f\x07\x07\x03\x03\x01\x01\x00\x00\x00\x00\
            \x80\x80\xc0\xc0\xe0\xe0\xf0\xf0\xf8\xf8\xfc\xfc\xfe\xfe\xff\xff\xff";
        assert_eq!(unpack(stream, text.len()).unwrap(), text);
    }

    #[test]
    fn starts_as_if_after_a_zero_byte() {
        // By hand: five literals, with lc=8, so that each byte has its own
        // probabilities for the next: the third and fifth literals share theirs
        // with the first only if a 0 came before that.
        let stream = b"\x00\x03\x7f\xfd\x1a\x08\xbb\x47\x28\xc8";
        let text = [7, 0, 7, 0, 7];
        assert_eq!(decode(stream, 8, 0, 0, text.len()).unwrap(), text);
    }

    #[test]
    // autorewritten
    fn follows_every_state() {
        // By hand, with L, M, R and S for a literal, a match, a rep and a short
        // rep.  These lead to states 0 to 11, whatever the state before:
        //
        //   LLL MLL RLL LSLL ML RL LSL LM LR LS MM MR
        //
        // The stream has them all four times, with an L after each the first
        // time, then an M, an R and an S: each kind of packet from each state.
        // Packet I (from 0) is the letter 'a' + I % 26, M(1 + 7 * I % done, n) or
        // a rep R0 to R3, by I % 4, of N bytes; N is 2 + I % 3, and DONE is how
        // many bytes there are before it.
        let stream = b"\
            \x00\x30\x98\x88\x98\x46\x7e\x69\xef\xde\xe1\xb6\xd6\xe6\x51\xe9\x02\xf7\xce\xb3\
            \x40\x7f\xea\x86\xa4\x5b\xd1\x3d\x02\x64\xd8\x7a\x95\x0d\x60\xd1\xa0\xe0\x8a\x68\
            \x52\xe3\x6a\x53\xef\xb1\x23\xe1\xcf\xa3\x52\x42\xce\x7b\x4a\x84\xd2\xa8\x12\x54\
            \x3b\xe4\x22\xac\x6c\xa7\x5a\x85\x74\xff\xd7\xb6\xff\x76\x19\x6b\xcd\x7e\xfe\x59\
            \x90\x25\xa9\x8e\xf4\x5a\xd3\x18\x51\xe0\x57\xc7\x4d\x87\x76\x1e\xc9\xb1\x92\x52\
            \xf5\x51\xac\xda\x00\xdd\xe2\xe2\x1c\xfe\x9a\x39\x62\xd1\xaa\x7b\x36\x5d\x8f\x8d\
            \xcc\xa2\x99\x88\x50\xac\x62\xf7\x5d\x28\x25\x5d\xaf\x35\xa4\x07\x5f\x74\x9d\xd8\
            \x2f\x4a\x48\xac\xe6\x98\x48\x32\x8d\xaa\x0d\xe8\x9c\x52\x28\xa7\xca\xd3\x3a\x55\
            \x43\x42\xe0\x4f\xc8\x45\x3e\x0c\x4c\xb5\x59\x27\x17\x8a\x7c\x17\x64\xc9\xf4\xd5\
            \xe6\xef\x31\xec\x5d\x78\xe3\xb8";
        let text = b"\
            abcddddfghhhhhjklmmopqhhjkstmopqvwxkzababadeeeeghhjcdddfmhhhjkpq\
            rsjkmmovwqhhjkstzababaceefeeecdddipqrdfmhlabanapabacrdddfmhlufmh\
            mhluxmluxmdddfghhhjpqklmstmoghitmtmolmvwxkzabpqhjcdsduvhhhzabayh\
            hhjkpqbqhhdkffmhhhfmhqrsjkbaceefenedfmhabbacapabpqrdfdfmhwxymdfm\
            bcadddffglifklmbabaoefmhmrltxvlxqhhjafghhdjpsjjkmmmmqhhj";
        // It can also be stopped anywhere, in the middle of a copy too.
        for size in 0..=text.len() {
            assert_eq!(unpack(stream, size).unwrap(), text[..size]);
        }
    }
}
