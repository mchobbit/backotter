//! Small helpers with no dependency: CRC-32, SHA-256, a deterministic RNG,
//! and how a fuzz input is split into a selector and the rest.

/// The selector byte and the rest: the first byte picks an arm (`% n`).
pub fn arm(data: &[u8], n: usize) -> (usize, &[u8]) {
    match data.split_first() {
        Some((&b, rest)) => (usize::from(b) % n.max(1), rest),
        None => (0, data),
    }
}

/// Bytes as text, as a parser of text from outside reads them (invalid
/// UTF-8 replaced).
pub fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// A little-endian integer of up to 8 bytes at `at` (missing bytes 0).
pub fn le(b: &[u8], at: usize, n: usize) -> u64 {
    (0..n).fold(0u64, |v, i| v | u64::from(b.get(at + i).copied().unwrap_or(0)) << (8 * i))
}

/// CRC-32 (IEEE 802.3, as GPT, zlib and ZFS's labels' outer layers use).
/// Eight bytes a step, by table, and a block of zeros in one: this crate is
/// instrumented as holt is, every loop round and branch a call into
/// libFuzzer, and bit by bit the checksums of a GPT's entries (nearly all
/// zeros) cost an input more than its parsing.
pub fn crc32(b: &[u8]) -> u32 {
    !b.chunks(ZEROS).fold(!0u32, |c, block| {
        if block == [0; ZEROS] {
            return (0..4).fold(0, |v, i| v ^ CRC_ZEROS[i][(c >> (8 * i) & 0xff) as usize]);
        }
        let steps = block.chunks_exact(8);
        let rest = steps.remainder();
        let c = steps.fold(c, |c, s| {
            let v = c ^ u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
            let at = |t: usize, x: u32| CRC[t][(x & 0xff) as usize];
            at(7, v) ^ at(6, v >> 8) ^ at(5, v >> 16) ^ at(4, v >> 24)
                ^ at(3, u32::from(s[4])) ^ at(2, u32::from(s[5])) ^ at(1, u32::from(s[6])) ^ at(0, u32::from(s[7]))
        });
        rest.iter().fold(c, |c, &x| CRC[0][((c ^ u32::from(x)) & 0xff) as usize] ^ (c >> 8))
    })
}

/// What `crc32` takes in one step when it is all zeros.
const ZEROS: usize = 1024;

/// `CRC_ZEROS[i][x]`: the state whose byte I is X (the rest 0), `ZEROS`
/// zero bytes on.  A state's bytes go on each by itself, xored.
static CRC_ZEROS: [[u32; 256]; 4] = {
    let mut t = [[0u32; 256]; 4];
    let mut i = 0;
    while i < 1024 {
        let (mut c, mut n) = ((i as u32 % 256) << (8 * (i / 256)), 0);
        while n < ZEROS {
            c = CRC[0][(c & 0xff) as usize] ^ (c >> 8);
            n += 1;
        }
        t[i / 256][i % 256] = c;
        i += 1;
    }
    t
};

/// `CRC[n][x]`: the byte X with N zero bytes after it.
static CRC: [[u32; 256]; 8] = {
    let mut t = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let (mut c, mut k) = (i as u32, 0);
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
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
            t[n][i] = t[0][(c & 0xff) as usize] ^ (c >> 8);
            i += 1;
        }
        n += 1;
    }
    t
};

/// SHA-256 of B, as 64 lower-case hex digits.
pub fn sha256_hex(b: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut m = b.to_vec();
    let bits = (b.len() as u64).wrapping_mul(8);
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&bits.to_be_bytes());
    for chunk in m.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, c) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (a, x) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(x);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// xorshift64*: deterministic, as rescue's testkit (a mutator's choices
/// come from libFuzzer's seed, so a run replays).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.max(1))
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// 0 to `n - 1` (0 when `n` is 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }

    pub fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_values() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let long = vec![b'a'; 1000];
        assert_eq!(sha256_hex(&long), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
    }

    #[test]
    fn crc32_known_value() {
        assert_eq!((crc32(b""), crc32(b"123456789")), (0, 0xcbf4_3926));
        // Against holt's own, at every length about its step.
        let b: Vec<u8> = (0..70u32).map(|i| (i * 37 + 5) as u8).collect();
        for n in 0..b.len() {
            assert_eq!(crc32(&b[..n]), bko_holt::bytes::crc32(&b[..n]), "{n} bytes");
        }
        // And with blocks of zeros, before, between and after others.
        let mut b = vec![0u8; 16 << 10];
        assert_eq!(crc32(&b), bko_holt::bytes::crc32(&b));
        b[2000..2070].fill(7);
        b[9000] = 1;
        for n in [16 << 10, (16 << 10) - 1, 8193, 1024, 1023] {
            assert_eq!(crc32(&b[..n]), bko_holt::bytes::crc32(&b[..n]), "{n} bytes");
        }
    }

    #[test]
    fn arm_splits() {
        assert_eq!(arm(&[5, 1, 2], 3), (2, &[1u8, 2][..]));
        assert_eq!(arm(&[], 3), (0, &[][..]));
    }
}
