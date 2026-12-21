//! The property generator: draws values from an input's bytes, in the
//! order it is asked (rescue's testkit style: no dependency).  A byte past
//! the input's end reads 0, so every draw ends: lengths 0, the first
//! choice of every pick.  `Gen::seeded` fills an input from xorshift64*
//! (util::Rng) for the host checks and the tests.

use crate::util::Rng;

pub struct Gen {
    data: Vec<u8>,
    i: usize,
}

/// Characters a parser or a quoter treats on their own.
const SPECIAL: &[char] = &[
    '\u{7f}', '"', '\\', '\'', '/', ' ', '\t', '\n', '\r', '$', '`', '!', '*', '?', '~', '#', '=', '%', ';',
    '&', '|', '<', '>', '(', ')', '{', '}', '[', ']', '-', '.', ',', ':', '@', '+', '_', '^', 'é', 'ß',
    '\u{a0}', '\u{2028}', '\u{2029}', '\u{feff}', '\u{fdd0}', '\u{fdef}', '\u{fffe}', '\u{ffff}',
    '\u{10ffff}', '😀', '\u{1f468}', '\u{300}',
];

impl Gen {
    pub fn new(data: &[u8]) -> Gen {
        Gen { data: data.to_vec(), i: 0 }
    }

    /// LEN bytes from xorshift64* seeded with SEED.
    pub fn seeded(seed: u64, len: usize) -> Gen {
        let mut r = Rng::new(seed ^ 0x6f67_3270_726f_70);
        Gen::new(&(0..len).map(|_| r.next_u64() as u8).collect::<Vec<_>>())
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.data
    }

    pub fn exhausted(&self) -> bool {
        self.i >= self.data.len()
    }

    pub fn byte(&mut self) -> u8 {
        let b = self.data.get(self.i).copied().unwrap_or(0);
        self.i += 1;
        b
    }

    pub fn u16(&mut self) -> u16 {
        u16::from(self.byte()) | u16::from(self.byte()) << 8
    }

    pub fn u32(&mut self) -> u32 {
        u32::from(self.u16()) | u32::from(self.u16()) << 16
    }

    pub fn u64(&mut self) -> u64 {
        u64::from(self.u32()) | u64::from(self.u32()) << 32
    }

    /// 0 to N - 1 (0 when N is 0 or 1).
    pub fn below(&mut self, n: usize) -> usize {
        match n {
            0 | 1 => 0,
            2..=256 => usize::from(self.byte()) % n,
            257..=65536 => usize::from(self.u16()) % n,
            _ => (self.u64() % n as u64) as usize,
        }
    }

    /// True with probability K/256.
    pub fn chance(&mut self, k: u8) -> bool {
        self.byte() < k
    }

    pub fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len())]
    }

    /// A length up to MAX, short ones likelier.
    pub fn len(&mut self, max: usize) -> usize {
        match self.byte() % 4 {
            0 => self.below(4.min(max + 1)),
            1 | 2 => self.below(16.min(max + 1)),
            _ => self.below(max + 1),
        }
    }

    /// A u64 from the edges (0, 1, powers of two and their neighbours, the
    /// type's max) or anywhere.
    pub fn edge_u64(&mut self) -> u64 {
        match self.byte() % 6 {
            0 => self.pick(&[0, 1, 2, 127, 128, 255, 256, 65535, 65536, u64::from(u32::MAX), 1 << 32, u64::MAX, u64::MAX - 1, 1 << 53, (1 << 53) + 1, i64::MAX as u64, (i64::MAX as u64) + 1]),
            1 => {
                let b = self.below(64);
                let d = self.pick(&[-1i64, 0, 1]);
                (1u64 << b).wrapping_add(d as u64)
            }
            2 => u64::from(self.byte()),
            _ => self.u64(),
        }
    }

    pub fn edge_i64(&mut self) -> i64 {
        match self.byte() % 5 {
            0 => self.pick(&[0, 1, -1, i64::MIN, i64::MAX, i64::MIN + 1, i64::from(i32::MIN), i64::from(i32::MAX), -(1 << 53) - 1, 1 << 53]),
            1 => (self.edge_u64() as i64).wrapping_abs().wrapping_neg(),
            _ => self.u64() as i64,
        }
    }

    /// A character: printable ASCII, a control, a special, any scalar.
    pub fn char(&mut self) -> char {
        match self.byte() % 8 {
            0..=3 => char::from(0x20 + self.byte() % 0x5f),
            4 => char::from(self.byte() % 0x20),
            5 | 6 => self.pick(SPECIAL),
            _ => {
                let u = self.u32() % 0x11_0000;
                char::from_u32(u).unwrap_or('\u{fffd}')
            }
        }
    }

    /// A string of up to MAX characters; NUL left out when NO_NUL.
    pub fn string(&mut self, max: usize, no_nul: bool) -> String {
        let n = self.len(max);
        let mut s = String::new();
        for _ in 0..n {
            let c = self.char();
            if !(no_nul && c == '\0') {
                s.push(c);
            }
        }
        s
    }

    pub fn bytes(&mut self, max: usize) -> Vec<u8> {
        let n = self.len(max);
        (0..n).map(|_| self.byte()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_input_draws_plain_values() {
        let mut g = Gen::new(&[]);
        assert_eq!(g.len(100), 0);
        assert_eq!(g.string(10, true), "");
        assert_eq!(g.below(7), 0);
        assert!(g.exhausted());
    }

    #[test]
    fn seeded_replays() {
        let a: Vec<String> = (0..20).map(|_| Gen::seeded(7, 64).string(30, false)).collect();
        assert!(a.windows(2).all(|w| w[0] == w[1]));
        assert_ne!(Gen::seeded(7, 64).into_bytes(), Gen::seeded(8, 64).into_bytes());
    }
}
