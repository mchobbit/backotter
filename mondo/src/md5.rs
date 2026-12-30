//! MD5 (RFC 1321), for the sum Mondo keeps of each big file.  It shows
//! damage, nothing more: whoever can change a backup can change its sums.
//! The RFC's own names: `a` to `d`, `k` and `s`, and, in capitals there, `f` to
//! `i`, `t` and `x` to `z`.

#[derive(Clone)]
pub struct Md5 {
    /// A, B, C and D, after the last whole block.
    state: [u32; 4],
    /// The bytes so far.  It may wrap: the RFC counts bits modulo 2^64.
    len: u64,
    /// Starts with the `len % 64` bytes that don't fill a block yet; the rest is stale.
    block: [u8; 64],
}

impl Default for Md5 {
    fn default() -> Self {
        Self {
            state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
            len: 0,
            block: [0; 64],
        }
    }
}

impl Md5 {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, mut data: &[u8]) {
        // autorewritten
        let held = self.held();
        self.len = self.len.wrapping_add(data.len() as u64);
        if held > 0 {
            let Some((head, tail)) = data.split_at_checked(64 - held) else {
                self.block[held..held + data.len()].copy_from_slice(data);
                return;
            };
            self.block[held..].copy_from_slice(head);
            add_block(&mut self.state, &self.block);
            data = tail;
        }
        // Whole blocks are summed where they lie, without a copy.
        let (blocks, rest) = data.as_chunks();
        for block in blocks {
            add_block(&mut self.state, block);
        }
        self.block[..rest.len()].copy_from_slice(rest);
    }

    /// The padding is a 1 bit, then zeros up to the last 8 bytes of a block,
    /// which hold the length in bits, modulo 2^64.
    pub fn finish(mut self) -> [u8; 16] {
        // autorewritten
        let held = self.held();
        self.block[held] = 0x80;
        self.block[held + 1..].fill(0);
        if held >= 56 {
            // No room left for the length: it goes at the end of one more block.
            add_block(&mut self.state, &self.block);
            self.block.fill(0);
        }
        self.block[56..].copy_from_slice(&self.len.wrapping_mul(8).to_le_bytes());
        add_block(&mut self.state, &self.block);

        let mut sum = [0; 16];
        for (bytes, word) in sum.as_chunks_mut().0.iter_mut().zip(self.state) {
            *bytes = word.to_le_bytes();
        }
        sum
    }

    /// Right even after `len` has wrapped: 64 divides 2^64.
    fn held(&self) -> usize {
        (self.len % 64) as usize
    }
}

/// The RFC's T: `floor(2^32 * abs(sin(step)))`, where `step` counts from 1 to 64,
/// through all four rounds.  Here each round has a table of its own.
const T: [[[u32; 4]; 4]; 4] = [
    [
        [0xd76a_a478, 0xe8c7_b756, 0x2420_70db, 0xc1bd_ceee],
        [0xf57c_0faf, 0x4787_c62a, 0xa830_4613, 0xfd46_9501],
        [0x6980_98d8, 0x8b44_f7af, 0xffff_5bb1, 0x895c_d7be],
        [0x6b90_1122, 0xfd98_7193, 0xa679_438e, 0x49b4_0821],
    ],
    [
        [0xf61e_2562, 0xc040_b340, 0x265e_5a51, 0xe9b6_c7aa],
        [0xd62f_105d, 0x0244_1453, 0xd8a1_e681, 0xe7d3_fbc8],
        [0x21e1_cde6, 0xc337_07d6, 0xf4d5_0d87, 0x455a_14ed],
        [0xa9e3_e905, 0xfcef_a3f8, 0x676f_02d9, 0x8d2a_4c8a],
    ],
    [
        [0xfffa_3942, 0x8771_f681, 0x6d9d_6122, 0xfde5_380c],
        [0xa4be_ea44, 0x4bde_cfa9, 0xf6bb_4b60, 0xbebf_bc70],
        [0x289b_7ec6, 0xeaa1_27fa, 0xd4ef_3085, 0x0488_1d05],
        [0xd9d4_d039, 0xe6db_99e5, 0x1fa2_7cf8, 0xc4ac_5665],
    ],
    [
        [0xf429_2244, 0x432a_ff97, 0xab94_23a7, 0xfc93_a039],
        [0x655b_59c3, 0x8f0c_cc92, 0xffef_f47d, 0x8584_5dd1],
        [0x6fa8_7e4f, 0xfe2c_e6e0, 0xa301_4314, 0x4e08_11a1],
        [0xf753_7e82, 0xbd3a_f235, 0x2ad7_d2bb, 0xeb86_d391],
    ],
];

// The RFC's F, G, H and I, one for each round.

fn f(x: u32, y: u32, z: u32) -> u32 {
    (x & y) | (!x & z)
}

fn g(x: u32, y: u32, z: u32) -> u32 {
    (x & z) | (y & !z)
}

fn h(x: u32, y: u32, z: u32) -> u32 {
    x ^ y ^ z
}

fn i(x: u32, y: u32, z: u32) -> u32 {
    y ^ (x | !z)
}

/// Adds one block to the state, in the RFC's four rounds.  Each has its own
/// function and its own order of the block's words.
fn add_block(state: &mut [u32; 4], block: &[u8; 64]) {
    // autorewritten
    let mut x = [0; 16];
    for (word, bytes) in x.iter_mut().zip(block.as_chunks().0) {
        *word = u32::from_le_bytes(*bytes);
    }
    let mut abcd = *state;
    abcd = steps(abcd, &x, f, |n| n, [7, 12, 17, 22], &T[0]);
    abcd = steps(abcd, &x, g, |n| 5 * n + 1, [5, 9, 14, 20], &T[1]);
    abcd = steps(abcd, &x, h, |n| 3 * n + 5, [4, 11, 16, 23], &T[2]);
    abcd = steps(abcd, &x, i, |n| 7 * n, [6, 10, 15, 21], &T[3]);
    for (old, new) in state.iter_mut().zip(abcd) {
        *old = old.wrapping_add(new);
    }
}

/// The 16 steps of one round, each `a = b + ((a + mix(b, c, d) + x[k] + t) <<< s)`,
/// after which the four letters move on by one place.  `k` gets the step's
/// number within its round, from 0, and gives its word's number in the block,
/// modulo 16.
// The RFC's own letters.
#[allow(clippy::many_single_char_names)]
fn steps(
    [mut a, mut b, mut c, mut d]: [u32; 4],
    x: &[u32; 16],
    mix: impl Fn(u32, u32, u32) -> u32,
    k: impl Fn(usize) -> usize,
    s: [u32; 4],
    t: &[[u32; 4]; 4],
) -> [u32; 4] {
    // autorewritten
    for row in 0..4 {
        for col in 0..4 {
            let sum = a
                .wrapping_add(mix(b, c, d))
                .wrapping_add(x[k(4 * row + col) % 16])
                .wrapping_add(t[row][col]);
            (a, b, c, d) = (d, b.wrapping_add(sum.rotate_left(s[col])), b, c);
        }
    }
    [a, b, c, d]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(parts: &[&[u8]]) -> String {
        let mut m = Md5::new();
        for p in parts {
            m.update(p);
        }
        format!("{:032x}", u128::from_be_bytes(m.finish()))
    }

    #[test]
    fn the_rfcs_own_examples() {
        assert_eq!(hex(&[b""]), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(&[b"abc"]), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(&[&b"1234567890".repeat(8)]),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn the_pieces_it_comes_in_change_nothing() {
        let data: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
        let whole = hex(&[&data]);
        for n in [1, 55, 56, 63, 64, 65, 200] {
            let parts: Vec<&[u8]> = data.chunks(n).collect();
            assert_eq!(hex(&parts), whole, "{n}");
        }
    }
}
