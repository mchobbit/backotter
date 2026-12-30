//! SHA-256 (FIPS 180-4), without a dependency: it tells whether a layout is still
//! the accepted one, and which of the loaders on the ESP are the same.
//!
//! The names and the order of the terms are the standard's, for reading the two
//! side by side; a § is a section of it.

/// §4.2.2: the first 32 bits of the fractional parts of the cube roots of the
/// first 64 primes.
#[allow(clippy::unreadable_literal)] // as the standard prints them
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// §5.3.3, the state before the first block: the first 32 bits of the fractional
/// parts of the square roots of the first 8 primes.
#[allow(clippy::unreadable_literal)] // as the standard prints them
const START: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// The sum of DATA in lower-case hex, as `sha256sum` prints it.
pub fn hex(data: &[u8]) -> String {
    // autorewritten
    let mut state = START;
    let (blocks, rest) = data.as_chunks::<64>();
    for block in blocks {
        round(&mut state, block);
    }

    // §5.1.1, the padding: a 1 bit, zeros, and the length of the data in bits as
    // the last 8 bytes of a block.  A rest of more than 55 bytes leaves no room
    // for it, so a second block follows.
    let mut tail = [0; 128];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let end = (rest.len() + 1 + 8).next_multiple_of(64);
    // No overflow: that would take 2^61 bytes of memory.
    let bits = data.len() as u64 * 8;
    tail[end - 8..end].copy_from_slice(&bits.to_be_bytes());
    for block in tail[..end].chunks_exact(64) {
        round(&mut state, block);
    }

    state.map(|word| format!("{word:08x}")).concat()
}

/// §6.2.2: takes one BLOCK of 64 bytes into the STATE.
#[allow(clippy::many_single_char_names)]
fn round(state: &mut [u32; 8], block: &[u8]) {
    // autorewritten
    // The message schedule: the block's 16 words, and 48 more made from them.
    let mut w = [0; 64];
    for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*bytes);
    }
    for t in 16..64 {
        w[t] = add([
            small_sigma1(w[t - 2]),
            w[t - 7],
            small_sigma0(w[t - 15]),
            w[t - 16],
        ]);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (k, w) in K.into_iter().zip(w) {
        let t1 = add([h, big_sigma1(e), ch(e, f, g), k, w]);
        let t2 = add([big_sigma0(a), maj(a, b, c)]);
        [a, b, c, d, e, f, g, h] = [add([t1, t2]), a, b, c, add([d, t1]), e, f, g];
    }
    for (old, new) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *old = add([*old, new]);
    }
}

/// The standard's `+`: modulo 2^32.
fn add<const N: usize>(words: [u32; N]) -> u32 {
    words.into_iter().fold(0, u32::wrapping_add)
}

// §4.1.2, the six functions; Σ is `big_sigma` here, and σ `small_sigma`.

/// Each bit of X chooses: Y's bit if it is set, Z's if not.
fn ch(x: u32, y: u32, z: u32) -> u32 {
    (x & y) ^ (!x & z)
}

/// Each bit is what at least two of the three have.
fn maj(x: u32, y: u32, z: u32) -> u32 {
    (x & y) ^ (x & z) ^ (y & z)
}

fn big_sigma0(x: u32) -> u32 {
    x.rotate_right(2) ^ x.rotate_right(13) ^ x.rotate_right(22)
}

fn big_sigma1(x: u32) -> u32 {
    x.rotate_right(6) ^ x.rotate_right(11) ^ x.rotate_right(25)
}

// In the small ones the last term is a shift, not a rotation.

fn small_sigma0(x: u32) -> u32 {
    x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3)
}

fn small_sigma1(x: u32) -> u32 {
    x.rotate_right(17) ^ x.rotate_right(19) ^ (x >> 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No data at all, and the examples of FIPS 180-2, appendix B: one block, two,
    /// and many.
    #[test]
    fn published_examples() {
        // autorewritten
        let million = "a".repeat(1_000_000);
        for (text, sum) in [
            (
                "",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                "abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            ),
            // 8,000,000 bits: a length of three bytes.
            (
                &million,
                "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
            ),
        ] {
            assert_eq!(hex(text.as_bytes()), sum, "{} bytes", text.len());
        }
    }

    /// The padding takes a second block from 56 bytes on, and again from 120.
    /// The bytes all differ, so none can be lost or change places; the last of the
    /// 256 is a zero, which must count like any other.  The sums are those of
    /// coreutils:
    /// `perl -e 'print pack "C*", reverse 0..255' | head -c LENGTH | sha256sum`
    #[test]
    fn lengths_around_the_end_of_a_block() {
        // autorewritten
        let data: Vec<u8> = (0..=255).rev().collect();
        for (length, sum) in [
            (
                55,
                "c7d053ff9b2f821dec7e62ccc69fcbb4c87e6160886f4e00c97785b0ecbeca09",
            ),
            (
                56,
                "ad33529839481919ab4435bc653a1e85b72fe0c585b8807fecb54774dc141093",
            ),
            (
                63,
                "c5bc6a0bd3be1fd925001d387346390e62125991a96e34b4e032e5143960eb58",
            ),
            (
                64,
                "bf86051d941bc496b3a75d2229962c216e614e8e67b4b73e293aa6960db28aba",
            ),
            (
                119,
                "a30ece120479ddeeb4e3c0af22972d0521cee92fca687ddd1709ef1791da2d55",
            ),
            (
                120,
                "5299e3a18d8111cc5e7cd8e2e01c9b456520964a7f730ef5a98149fe56dc84dd",
            ),
            (
                256,
                "cd6816b77f68d70001fc3eaa4d42bdd67cb5973b3151cc5292ecc02a3daac6ab",
            ),
        ] {
            assert_eq!(hex(&data[..length]), sum, "{length} bytes");
        }
    }

    /// The zeros at the head of a sum are printed, the line end of a text counts,
    /// and 60 bytes take just one more block.  The number in the line was found by
    /// trying them in turn; `echo 'The sum of ... 1383286' | sha256sum` gives the
    /// sum.
    #[test]
    fn a_line_whose_sum_begins_with_zeros() {
        assert_eq!(
            hex(b"The sum of this line begins with five zeros: number 1383286\n"),
            "00000338147c99151a9f94637c67379a1a0c53cda0104a1ef928b533d58ae073"
        );
    }
}
