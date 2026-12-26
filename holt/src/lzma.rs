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

    /// The plain text the fixtures hold compressed: text with repeats near
    /// and far (literals, matches, reps, long distances), from a fixed LCG.
    pub(crate) fn plain() -> Vec<u8> {
        let mut x: u32 = 12345;
        let mut next = || {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (x >> 16) & 0x7fff
        };
        let words = [
            "grub",
            "prefix",
            "(,gpt3)",
            "/@/boot/grub",
            "normal.mod",
            "biosdisk",
            "part_gpt",
            "btrfs",
            "\0\0\0\0",
            "mimg",
        ];
        let mut out = Vec::new();
        while out.len() < 70000 {
            let r = next();
            match r % 7 {
                0..=2 => out.extend_from_slice(words[(r as usize / 7) % words.len()].as_bytes()),
                3 => out.push((r >> 3) as u8),
                4 if out.len() > 5000 => {
                    let back = 1 + (next() as usize * 3) % (out.len() - 1).min(60000);
                    let n = 2 + (next() as usize % 300);
                    let from = out.len() - back;
                    for i in 0..n {
                        let c = out[from + i % back];
                        out.push(c);
                    }
                }
                _ => out.push(b' '),
            }
        }
        out.truncate(70000);
        out
    }

    /// `python3 -c 'import lzma; ...'` (tests/fixtures/lzma/README.md): liblzma's raw
    /// LZMA1, lc=3 lp=0 pb=2, a 64 KiB dictionary (GRUB's mkimage settings),
    /// with its end marker.
    const RAW: &[u8] = include_bytes!("../tests/fixtures/lzma/plain.lzma1");

    #[test]
    fn decodes_liblzma_raw_lzma1() {
        let p = plain();
        assert_eq!(decode(RAW, 3, 0, 2, p.len()).unwrap(), p);
        // Fewer bytes asked: the first ones.
        assert_eq!(decode(RAW, 3, 0, 2, 1000).unwrap(), p[..1000]);
        // More: the end marker ends it, short.
        assert!(
            decode(RAW, 3, 0, 2, p.len() + 1)
                .unwrap_err()
                .contains("ends after 70000")
        );
    }

    #[test]
    fn refuses_what_is_cut_or_corrupt() {
        let p = plain();
        assert!(decode(&RAW[..RAW.len() / 2], 3, 0, 2, p.len()).is_err());
        assert!(
            decode(&[1, 0, 0, 0, 0, 0], 3, 0, 2, 1)
                .unwrap_err()
                .contains("first byte")
        );
        assert!(decode(&[0, 0, 0], 3, 0, 2, 1).is_err());
        assert!(decode(RAW, 9, 0, 2, 1).is_err());
        // Bytes flipped: an Err or other bytes, never a panic.
        for at in [7usize, 100, 1000, RAW.len() - 10] {
            let mut b = RAW.to_vec();
            b[at] ^= 0x5a;
            if let Ok(o) = decode(&b, 3, 0, 2, p.len()) {
                assert_ne!(o, p, "{at}");
            }
        }
        assert_eq!(decode(RAW, 3, 0, 2, 0).unwrap(), Vec::<u8>::new());
    }
}
