//! `bko-holt luks1-digest DEV VOLUME-KEY-FILE ITERATIONS`: gives a LUKS1
//! header the volume key digest iterations its source had (not in the
//! usage: run by load's assemble stage after a LUKS1 luksFormat,
//! commands.rs `luks()`).
//!
//! A LUKS1 header checks a volume key by its digest: PBKDF2 of the key
//! with the header's hash, its mkDigestSalt and its mkDigestIterations, 20
//! bytes (cryptsetup's lib/luks1/keymanage.c).  cryptsetup's luksFormat
//! takes the keyslot's iterations (`--pbkdf-force-iterations`), but sets
//! the digest's itself: benchmarked, or 1000 (`LUKS_MKD_ITERATIONS_MIN`)
//! whenever the keyslot's count is forced, and no option names it.  So a
//! LUKS1 container load makes again would have 1000 where the source had
//! its own count (Guix's 394795: docs/design/guix.md "guix15-luks", run
//! glk3's judge).
//!
//! This sets mkDigestIterations to ITERATIONS and the digest to match, from
//! the volume key load gave luksFormat (`--volume-key-file`), in place:
//! header bytes 112..132 (mkDigest) and 164..168 (mkDigestIterations),
//! nothing else.  First it checks that the key is the header's (its digest
//! with the header's own count), and after writing it reads the header
//! back; a header already at ITERATIONS is left as it is.  SHA-256 headers
//! only (cryptsetup's LUKS1 default since 1.7); load doesn't run it for
//! another hash.

use crate::bytes::Sha256;
use std::fs::OpenOptions;
use std::io::{Read, Seek, Write};

// A LUKS1 header's fields, by their byte offsets; its numbers are big-endian.
const MAGIC: &[u8] = b"LUKS\xba\xbe"; // then the version, two bytes
const HASH: usize = 72; // hashSpec: 32 bytes, the name up to a NUL
const KEY_BYTES: usize = 108; // keyBytes
const DIGEST: usize = 112; // mkDigest
const DIGEST_LEN: usize = 20;
const SALT: usize = 132; // mkDigestSalt
const SALT_LEN: usize = 32;
const ITER: usize = 164; // mkDigestIterations
const HEADER: usize = 592; // the whole header, its key slots included

/// The most iterations a digest is made with: cryptsetup benchmarks its
/// own to an eighth of a second, about 100000 to 1000000 (Guix's 394795).
/// load's plan refuses a dump with more (commands.rs `luks()`), and
/// `redigest` too, so a damaged or crafted count can't hold the assemble
/// stage for hours (ext-audit 013).
pub const ITERATIONS_MAX: u32 = 10_000_000;

/// Key material (the volume key as read, an HMAC key's block and its pads),
/// wiped with `crate::recovery::zeroize_bytes` when it goes, however its
/// function returns (ext-audit 006).  As luksfetch.rs wipes its buffers.
struct Wiped<T: AsMut<[u8]>>(T);

impl<T: AsMut<[u8]>> Drop for Wiped<T> {
    fn drop(&mut self) {
        crate::recovery::zeroize_bytes(self.0.as_mut());
    }
}

/// HMAC-SHA-256 (RFC 2104) keyed once: the inner and the outer hash with
/// the key's pads taken in, cloned for each message, so a PBKDF2
/// iteration hashes two blocks, not four, and allocates nothing
/// (ext-audit 015).  Both states stand for the key: `Sha256` wipes itself
/// when it goes.
struct Hmac {
    inner: Sha256,
    outer: Sha256,
}

impl Hmac {
    fn new(key: &[u8]) -> Self {
        // autorewritten
        // The key filled up with zeros to SHA-256's block of 64 bytes; of a
        // longer key, its hash.
        let mut block = Wiped([0; 64]);
        if key.len() > 64 {
            let mut hash = Sha256::new();
            hash.update(key);
            block.0[..32].copy_from_slice(&Wiped(hash.finish()).0);
        } else {
            block.0[..key.len()].copy_from_slice(key);
        }
        Self {
            inner: Self::keyed(&block.0, 0x36),
            outer: Self::keyed(&block.0, 0x5c),
        }
    }

    /// A hash that has taken in KEY, each of its bytes XOR PAD.
    fn keyed(key: &[u8; 64], pad: u8) -> Sha256 {
        let mut padded = Wiped([pad; 64]);
        for (p, k) in padded.0.iter_mut().zip(key) {
            *p ^= k;
        }
        let mut hash = Sha256::new();
        hash.update(&padded.0);
        hash
    }

    fn mac(&self, msg: &[u8]) -> [u8; 32] {
        let mut inner = self.inner.clone();
        inner.update(msg);
        let mut outer = self.outer.clone();
        outer.update(&inner.finish());
        outer.finish()
    }
}

/// HMAC-SHA-256 (RFC 2104) of MSG with KEY.
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    Hmac::new(key).mac(msg)
}

/// PBKDF2-HMAC-SHA-256 (RFC 8018), LEN bytes.  0 iterations are done as 1.
pub fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32, len: usize) -> Vec<u8> {
    // autorewritten
    let hmac = Hmac::new(password);
    let mut out = vec![0; len];
    // Each 32 bytes are the XOR of a chain of MACs, which starts from the
    // salt and the block's number, counted from 1.
    for (number, block) in (1u32..).zip(out.chunks_mut(32)) {
        let mut link = hmac.mac(&[salt, &number.to_be_bytes()].concat());
        let mut sum = link;
        for _ in 1..iterations {
            link = hmac.mac(&link);
            for (s, l) in sum.iter_mut().zip(link) {
                *s ^= l;
            }
        }
        block.copy_from_slice(&sum[..block.len()]);
    }
    out
}

/// HEADER with its digest made for KEY at ITERATIONS: Ok(None) when it is
/// at ITERATIONS already.
///
/// # Errors
///
/// When HEADER is no LUKS1 SHA-256 header, KEY isn't its volume key, or
/// ITERATIONS is below cryptsetup's least or above `ITERATIONS_MAX`.
pub fn redigest(header: &[u8], key: &[u8], iterations: u32) -> Result<Option<Vec<u8>>, String> {
    // autorewritten
    if header.len() < HEADER || !header.starts_with(MAGIC) || header[6..8] != [0, 1] {
        return Err("no LUKS1 header".into());
    }
    let hash = crate::bytes::cstr(&header[HASH..HASH + 32]);
    if hash != "sha256" {
        return Err(format!("its hash is {hash}: only sha256 is done"));
    }
    let key_bytes = crate::bytes::be32(header, KEY_BYTES) as usize;
    if key.len() != key_bytes {
        return Err(format!(
            "the volume key file has {} bytes, the header's key {key_bytes}",
            key.len()
        ));
    }
    if iterations < 1000 {
        return Err(format!(
            "{iterations} iterations: cryptsetup's least is 1000"
        ));
    }
    if iterations > ITERATIONS_MAX {
        return Err(format!(
            "{iterations} iterations: more than bko-holt's most, {ITERATIONS_MAX}"
        ));
    }

    let salt = &header[SALT..SALT + SALT_LEN];
    let digest_at = |count| pbkdf2_sha256(key, salt, count, DIGEST_LEN);
    let own_count = crate::bytes::be32(header, ITER);
    if digest_at(own_count) != header[DIGEST..DIGEST + DIGEST_LEN] {
        return Err("the volume key file isn't this header's key (its digest differs)".into());
    }
    if own_count == iterations {
        return Ok(None);
    }
    let mut new = header[..HEADER].to_vec();
    new[DIGEST..DIGEST + DIGEST_LEN].copy_from_slice(&digest_at(iterations));
    new[ITER..ITER + 4].copy_from_slice(&iterations.to_be_bytes());
    Ok(Some(new))
}

/// The volume key in the file named, at most 1024 bytes.  It is read
/// straight into a buffer with room for one byte more, which tells a longer
/// file, and that is wiped when it goes: no regrowth leaves a copy behind
/// (ext-audit 006).
fn read_key(key_file: &str) -> Result<Wiped<Vec<u8>>, String> {
    let mut key = Wiped(Vec::with_capacity(1025));
    std::fs::File::open(key_file)
        .and_then(|f| f.take(1025).read_to_end(&mut key.0))
        .map_err(|e| format!("{key_file}: {e}"))?;
    if key.0.len() > 1024 {
        return Err(format!("{key_file}: more than 1024 bytes"));
    }
    Ok(key)
}

/// The whole command on one DEV: what was done, or what went wrong.
fn one(dev: &str, key_file: &str, iterations: u32) -> Result<String, String> {
    let key = read_key(key_file)?;
    set_iterations(dev, &key.0, iterations)
        .map(|done| format!("{dev}: {done}"))
        .map_err(|e| format!("{dev}: {e}"))
}

/// Redigests DEV's header in place, and reads back what it wrote.
fn set_iterations(dev: &str, key: &[u8], iterations: u32) -> Result<String, String> {
    // autorewritten
    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dev)
        .map_err(|e| e.to_string())?;
    let mut header = [0; HEADER];
    f.read_exact(&mut header)
        .map_err(|e| format!("reading its header: {e}"))?;
    let Some(new) = redigest(&header, key, iterations)? else {
        return Ok(format!(
            "volume key digest at {iterations} iterations already"
        ));
    };
    f.rewind()
        .and_then(|()| f.write_all(&new))
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("writing its header: {e}"))?;
    let mut back = [0; HEADER];
    f.rewind()
        .and_then(|()| f.read_exact(&mut back))
        .map_err(|e| format!("reading its header back: {e}"))?;
    if new != back {
        return Err("its header reads back other than written".into());
    }
    let from = crate::bytes::be32(&header, ITER);
    Ok(format!(
        "volume key digest {from} -> {iterations} iterations"
    ))
}

/// `bko-holt luks1-digest DEV VOLUME-KEY-FILE ITERATIONS`: the exit status,
/// 0 done or nothing to do, 1 an error, 2 wrong usage.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let iterations = args.get(2).and_then(|n| n.parse().ok());
    let ([dev, key_file, _], Some(iterations)) = (args, iterations) else {
        eprintln!("usage: bko-holt luks1-digest DEV VOLUME-KEY-FILE ITERATIONS");
        return 2;
    };
    // No core dump: this process holds the volume key (Secrets, item 10).
    crate::sys::no_core_dumps();
    match one(dev, key_file, iterations) {
        Ok(done) => {
            println!("luks1-digest: {done}");
            0
        }
        Err(e) => {
            eprintln!("bko-holt luks1-digest: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// RFC 4231's test cases 1, 2 and 6 (a key longer than the block).
    #[test]
    fn hmac_sha256_vectors() {
        // autoreviewed: original kept
        assert_eq!(
            hmac_sha256(&[0x0b; 20], b"Hi There").to_vec(),
            hex("b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7")
        );
        assert_eq!(
            hmac_sha256(b"Jefe", b"what do ya want for nothing?").to_vec(),
            hex("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843")
        );
        assert_eq!(
            hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )
            .to_vec(),
            hex("60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54")
        );
    }

    /// RFC 7914's PBKDF2-HMAC-SHA-256 vectors (section 11), and the
    /// common ones for "password"/"salt".
    #[test]
    fn pbkdf2_sha256_vectors() {
        // autoreviewed: original kept
        assert_eq!(
            pbkdf2_sha256(b"passwd", b"salt", 1, 64),
            hex(
                "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"
            )
        );
        assert_eq!(
            pbkdf2_sha256(b"password", b"salt", 1, 32),
            hex("120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b")
        );
        assert_eq!(
            pbkdf2_sha256(b"password", b"salt", 2, 32),
            hex("ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43")
        );
        assert_eq!(
            pbkdf2_sha256(b"password", b"salt", 4096, 20),
            hex("c5e478d59288c841aa530db6845c4c8d962893a0")
        );
    }

    /// A LUKS1 header as cryptsetup lays one out, with KEY's digest at ITER.
    fn header(key: &[u8], iter: u32, hash: &str) -> Vec<u8> {
        // autoreviewed: original kept
        let mut h = vec![0u8; HEADER];
        h[..6].copy_from_slice(MAGIC);
        h[6..8].copy_from_slice(&[0, 1]);
        h[8..11].copy_from_slice(b"aes");
        h[40..52].copy_from_slice(b"xts-plain64\0");
        h[HASH..HASH + hash.len()].copy_from_slice(hash.as_bytes());
        h[104..108].copy_from_slice(&4096u32.to_be_bytes());
        h[KEY_BYTES..KEY_BYTES + 4].copy_from_slice(&(key.len() as u32).to_be_bytes());
        for (i, b) in h[SALT..SALT + SALT_LEN].iter_mut().enumerate() {
            *b = i as u8 * 7 + 1;
        }
        let d = pbkdf2_sha256(key, &h[SALT..SALT + SALT_LEN], iter, DIGEST_LEN);
        h[DIGEST..DIGEST + DIGEST_LEN].copy_from_slice(&d);
        h[ITER..ITER + 4].copy_from_slice(&iter.to_be_bytes());
        h[168..172].copy_from_slice(b"e28d");
        h
    }

    #[test]
    fn redigest_sets_the_count_and_a_digest_the_key_checks_against() {
        // autoreviewed: original kept
        let key = [0x5au8; 64];
        let h = header(&key, 1000, "sha256");
        let new = redigest(&h, &key, 2345).unwrap().unwrap();
        assert_eq!(crate::bytes::be32(&new, ITER), 2345);
        assert_eq!(
            new[DIGEST..DIGEST + DIGEST_LEN],
            pbkdf2_sha256(&key, &h[SALT..SALT + SALT_LEN], 2345, DIGEST_LEN)[..]
        );
        // Only the digest and its count changed.
        for (i, (a, b)) in h.iter().zip(&new).enumerate() {
            if !(DIGEST..DIGEST + DIGEST_LEN).contains(&i) && !(ITER..ITER + 4).contains(&i) {
                assert_eq!(a, b, "byte {i}");
            }
        }
        // Again: nothing to do.
        assert_eq!(redigest(&new, &key, 2345).unwrap(), None);
    }

    #[test]
    fn redigest_refuses_another_key_hash_or_header() {
        // autoreviewed: original kept
        let key = [0x5au8; 64];
        let h = header(&key, 1000, "sha256");
        assert!(
            redigest(&h, &[0x5b; 64], 2345)
                .unwrap_err()
                .contains("isn't this header's key")
        );
        assert!(
            redigest(&h, &[0x5a; 32], 2345)
                .unwrap_err()
                .contains("32 bytes")
        );
        assert!(
            redigest(&h, &key, 999)
                .unwrap_err()
                .contains("least is 1000")
        );
        assert!(
            redigest(&h, &key, ITERATIONS_MAX + 1)
                .unwrap_err()
                .contains("most, 10000000")
        );
        assert!(
            redigest(&header(&key, 1000, "sha1"), &key, 2345)
                .unwrap_err()
                .contains("sha1")
        );
        let mut two = h.clone();
        two[6..8].copy_from_slice(&[0, 2]);
        assert!(redigest(&two, &key, 2345).unwrap_err().contains("no LUKS1"));
        assert!(redigest(&h[..100], &key, 2345).is_err());
    }

    /// The volume key file: read whole up to 1024 bytes, refused past
    /// that, its open error said with its name (ext-audit 006).
    #[test]
    fn read_key_takes_at_most_1024_bytes() {
        // autoreviewed: original kept
        let t = crate::testutil::Tree::new("luks1-digest-key");
        let f = |n: usize| {
            let p = t.p(&format!("/k{n}"));
            std::fs::write(&p, vec![0x42u8; n]).unwrap();
            p.to_string_lossy().into_owned()
        };
        for n in [0, 32, 64, 1024] {
            assert_eq!(read_key(&f(n)).unwrap().0, vec![0x42u8; n], "{n}");
        }
        assert!(read_key(&f(1025)).is_err_and(|e| e.ends_with("more than 1024 bytes")));
        let missing = t.p("/none").to_string_lossy().into_owned();
        assert!(read_key(&missing).is_err_and(|e| e.starts_with(&format!("{missing}: "))));
    }

    #[test]
    fn the_helper_rewrites_a_device_in_place() {
        // autoreviewed: original kept
        let d = std::env::temp_dir().join(format!("bko-luks1-digest-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let key = [0x11u8; 64];
        let dev = d.join("dev");
        let kf = d.join("vk");
        let mut img = header(&key, 1000, "sha256");
        img.extend(vec![0xeeu8; 4096]);
        std::fs::write(&dev, &img).unwrap();
        std::fs::write(&kf, key).unwrap();
        let (dv, kv) = (
            dev.to_string_lossy().into_owned(),
            kf.to_string_lossy().into_owned(),
        );
        assert_eq!(main(&[dv.clone(), kv.clone(), "3000".into()]), 0);
        let after = std::fs::read(&dev).unwrap();
        assert_eq!(crate::bytes::be32(&after, ITER), 3000);
        assert_eq!(after[HEADER..], img[HEADER..]);
        assert_eq!(redigest(&after, &key, 3000).unwrap(), None);
        assert!(one(&dv, &kv, 3000).unwrap().contains("already"));
        assert_eq!(main(&[dv.clone(), kv, "x".into()]), 2);
        assert_eq!(main(&[dv]), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
