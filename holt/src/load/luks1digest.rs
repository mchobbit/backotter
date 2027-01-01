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

/// Key material, wiped (`crate::recovery::zeroize_bytes`) when it goes,
/// however its function returns (ext-audit 006): the volume key as read,
/// an HMAC key's block and its pads.  As luksfetch.rs wipes its buffers.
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
        // autoreviewed: original kept
        let mut k = Wiped([0u8; 64]);
        if key.len() > 64 {
            let mut h = Sha256::new();
            h.update(key);
            let d = Wiped(h.finish());
            k.0[..32].copy_from_slice(&d.0);
        } else {
            k.0[..key.len()].copy_from_slice(key);
        }
        let mut pad = Wiped([0u8; 64]);
        let mut keyed = |x: u8| {
            for (p, b) in pad.0.iter_mut().zip(k.0.iter()) {
                *p = b ^ x;
            }
            let mut h = Sha256::new();
            h.update(&pad.0);
            h
        };
        Self {
            inner: keyed(0x36),
            outer: keyed(0x5c),
        }
    }

    fn mac(&self, msg: &[u8]) -> [u8; 32] {
        let mut h = self.inner.clone();
        h.update(msg);
        let ih = h.finish();
        let mut h = self.outer.clone();
        h.update(&ih);
        h.finish()
    }
}

/// HMAC-SHA-256 (RFC 2104) of MSG with KEY.
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    Hmac::new(key).mac(msg)
}

/// PBKDF2-HMAC-SHA-256 (RFC 8018), LEN bytes.
pub fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32, len: usize) -> Vec<u8> {
    // autoreviewed: original kept
    let mac = Hmac::new(password);
    let mut out = Vec::with_capacity(len);
    let mut block = 1u32;
    while out.len() < len {
        let mut m = salt.to_vec();
        m.extend(block.to_be_bytes());
        let mut u = mac.mac(&m);
        let mut t = u;
        for _ in 1..iterations.max(1) {
            u = mac.mac(&u);
            for (x, y) in t.iter_mut().zip(u) {
                *x ^= y;
            }
        }
        out.extend_from_slice(&t[..(len - out.len()).min(32)]);
        block += 1;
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
    use crate::bytes::hex;
    use crate::testutil::Tree;

    /// The volume key of the headers below, and one that isn't it.
    const KEY: [u8; 64] = [0x5a; 64];
    const OTHER: [u8; 64] = [0x5b; 64];

    /// RFC 4231's test cases 1, 2 and 6 (a key longer than the block), and
    /// keys of no byte, of the block's 64 and of one more (Python's hmac).
    #[test]
    fn hmac_sha256_vectors() {
        // autorewritten
        let mac = |key: &[u8], msg: &[u8]| hex(&hmac_sha256(key, msg));
        assert_eq!(
            mac(&[0x0b; 20], b"Hi There"),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            mac(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            mac(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            ),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
        assert_eq!(
            mac(&[], b"Hi There"),
            "e48411262715c8370cd5e7bf8e82bef53bd53712d007f3429351843b77c7bb9b"
        );
        assert_eq!(
            mac(&[0xaa; 64], b"Hi There"),
            "ebef34e13d0a0fe04593d043bc7a865106db0604211d404c18206d862e5d7852"
        );
        assert_eq!(
            mac(&[0xaa; 65], b"Hi There"),
            "00af6c42340b99e2e1d9a1cdf1547be431fe2e9bab3215c68d013ba858891927"
        );
    }

    /// RFC 7914's first PBKDF2-HMAC-SHA-256 vector (section 11), and the
    /// common ones for "password"/"salt" (RFC 6070's inputs), one of them
    /// to a second block (Python's hashlib).
    #[test]
    fn pbkdf2_sha256_vectors() {
        // autorewritten
        let derived = |password: &[u8], salt: &[u8], iterations, len| {
            hex(&pbkdf2_sha256(password, salt, iterations, len))
        };
        let passwd = "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc\
                      49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783";
        assert_eq!(derived(b"passwd", b"salt", 1, 64), passwd);
        assert_eq!(
            derived(b"password", b"salt", 1, 32),
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );
        assert_eq!(
            derived(b"password", b"salt", 2, 64),
            "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43\
             830651afcb5c862f0b249bd031f7a67520d136470f5ec271ece91c07773253d9"
        );
        assert_eq!(
            derived(b"password", b"salt", 4096, 20),
            "c5e478d59288c841aa530db6845c4c8d962893a0"
        );
        // Any length is a start of the same bytes; 0 iterations count as 1.
        for len in [0, 1, 31, 32, 33, 63] {
            assert_eq!(derived(b"passwd", b"salt", 0, len), passwd[..2 * len]);
        }
    }

    fn put(header: &mut [u8], at: usize, field: &[u8]) {
        header[at..at + field.len()].copy_from_slice(field);
    }

    /// A LUKS1 header as cryptsetup lays one out (`struct luks_phdr`), with
    /// KEY's digest at COUNT.  Its offsets are written out, not the module's
    /// own.  Of the bytes the module has no business with, only the NULs that
    /// end cipherName and cipherMode are 0.
    fn header(key: &[u8], count: u32, hash: &str) -> Vec<u8> {
        // autorewritten
        let mut h = vec![0xc5u8; 592];
        let key_bytes = u32::try_from(key.len()).unwrap();
        let salt: Vec<u8> = (1..225).step_by(7).collect();
        put(&mut h, 0, b"LUKS\xba\xbe\x00\x01");
        put(&mut h, 8, b"aes\0");
        put(&mut h, 40, b"xts-plain64\0");
        put(&mut h, 72, &[0; 32]);
        put(&mut h, 72, hash.as_bytes());
        put(&mut h, 108, &key_bytes.to_be_bytes());
        put(&mut h, 112, &pbkdf2_sha256(key, &salt, count, 20));
        put(&mut h, 132, &salt);
        put(&mut h, 164, &count.to_be_bytes());
        put(&mut h, 168, b"e28d");
        h
    }

    #[test]
    fn redigest_sets_the_count_and_a_digest_the_key_checks_against() {
        // autorewritten
        let old = header(&KEY, 1000, "sha256");
        let new = redigest(&old, &KEY, 2345).unwrap().unwrap();
        // The digest is Python's hashlib.pbkdf2_hmac's; the rest is as it was.
        assert_eq!(
            hex(&new[112..132]),
            "51f0dcd806a93aaeeb520bb701310e21be7c9c8a"
        );
        assert_eq!(new, header(&KEY, 2345, "sha256"));
        // Again: nothing to do.
        assert_eq!(redigest(&new, &KEY, 2345), Ok(None));
        // Down to cryptsetup's least, with bytes past the header left out.
        let device = [&new[..], &[0xee; 100]].concat();
        assert_eq!(redigest(&device, &KEY, 1000), Ok(Some(old)));
    }

    /// What the header says itself is taken: a count of 0 is one iteration,
    /// a volume key can have no bytes.
    #[test]
    fn redigest_takes_the_headers_own_count_and_key_size() {
        let mut none = header(&KEY, 1, "sha256");
        put(&mut none, 164, &[0; 4]);
        let thousand = header(&KEY, 1000, "sha256");
        assert_eq!(redigest(&none, &KEY, 1000), Ok(Some(thousand)));
        let empty = header(&[], 1000, "sha256");
        assert_eq!(redigest(&empty, &[], 1000), Ok(None));
    }

    /// Everything wrong at once, then put right one by one: each error in
    /// its turn, the costly check of the key last.
    #[test]
    fn redigest_refuses_in_order() {
        // autorewritten
        let mut h = header(&KEY, 1000, "sha1");
        h[7] = 2;
        let refusal = |h: &[u8], key: &[u8], count| redigest(h, key, count).unwrap_err();
        assert_eq!(refusal(&h, &OTHER[..32], 999), "no LUKS1 header");
        h[7] = 1;
        assert_eq!(
            refusal(&h, &OTHER[..32], 999),
            "its hash is sha1: only sha256 is done"
        );
        put(&mut h, 72, b"sha256");
        assert_eq!(
            refusal(&h, &OTHER[..32], 999),
            "the volume key file has 32 bytes, the header's key 64"
        );
        assert_eq!(
            refusal(&h, &OTHER, 999),
            "999 iterations: cryptsetup's least is 1000"
        );
        assert_eq!(
            refusal(&h, &OTHER, 10_000_001),
            "10000001 iterations: more than bko-holt's most, 10000000"
        );
        // The most itself is fine, and a wrong key is one at the header's
        // own count too.
        for count in [ITERATIONS_MAX, 1000] {
            assert_eq!(
                refusal(&h, &OTHER, count),
                "the volume key file isn't this header's key (its digest differs)"
            );
        }
        assert_eq!(redigest(&h, &KEY, 1000), Ok(None));
    }

    #[test]
    fn redigest_refuses_another_header() {
        // autorewritten
        let good = header(&KEY, 1000, "sha256");
        for len in [0, 5, 7, 100, 591] {
            let short = redigest(&good[..len], &KEY, 2345);
            assert_eq!(short, Err("no LUKS1 header".into()), "{len} bytes");
        }
        // The magic and the version, each byte of them.
        for at in 0..8 {
            let mut h = good.clone();
            h[at] ^= 0x20;
            let damaged = redigest(&h, &KEY, 2345);
            assert_eq!(damaged, Err("no LUKS1 header".into()), "byte {at}");
        }
        // The name exactly, and all 32 bytes of a field without a NUL.
        for hash in ["", "SHA256", "sha256 ", "sha256-and-26-more-letters-of-it"] {
            assert_eq!(
                redigest(&header(&KEY, 1000, hash), &KEY, 2345),
                Err(format!("its hash is {hash}: only sha256 is done"))
            );
        }
        // A key too long; and the size's four bytes, the first the highest.
        assert_eq!(
            redigest(&good, &[0x5a; 65], 2345).unwrap_err(),
            "the volume key file has 65 bytes, the header's key 64"
        );
        let mut h = good;
        put(&mut h, 108, &[1, 0, 0, 64]);
        assert_eq!(
            redigest(&h, &KEY, 2345).unwrap_err(),
            "the volume key file has 64 bytes, the header's key 16777280"
        );
    }

    /// NAME in the tree, as an argument.
    fn arg(t: &Tree, name: &str) -> String {
        t.p(name).to_string_lossy().into_owned()
    }

    /// The volume key file: read whole up to 1024 bytes, refused past
    /// that, its open and read errors said with its name (ext-audit 006).
    #[test]
    fn read_key_takes_at_most_1024_bytes() {
        // autorewritten
        let t = Tree::new("luks1-digest-key");
        let file = arg(&t, "/key");
        for len in [0, 32, 64, 1024] {
            t.file("/key", vec![0x42; len]);
            let key = &read_key(&file).unwrap().0;
            assert_eq!(*key, vec![0x42; len], "{len}");
            // Room for the most from the start: no regrowth left a copy.
            assert!(key.capacity() > 1024, "{len}");
        }
        for len in [1025, 5000] {
            t.file("/key", vec![0x42; len]);
            let e = read_key(&file).err();
            assert_eq!(e, Some(format!("{file}: more than 1024 bytes")), "{len}");
        }
        t.dir("/dir");
        for unreadable in [arg(&t, "/none"), arg(&t, "/dir")] {
            let e = read_key(&unreadable).err().unwrap();
            assert!(e.starts_with(&format!("{unreadable}: ")), "{e}");
        }
    }

    #[test]
    fn the_helper_rewrites_a_device_in_place() {
        // autorewritten
        let t = Tree::new("luks1-digest");
        let payload = [0xee; 4096];
        let image = |count| [&header(&KEY, count, "sha256")[..], &payload].concat();
        let on_disk = || std::fs::read(t.p("/dev")).unwrap();
        t.file("/dev", image(1000)).file("/key", KEY);
        let (dev, key) = (arg(&t, "/dev"), arg(&t, "/key"));

        assert_eq!(main(&[dev.clone(), key.clone(), "3000".into()]), 0);
        assert!(on_disk() == image(3000));
        // Again: nothing to do, and no error.
        assert_eq!(
            one(&dev, &key, 3000),
            Ok(format!(
                "{dev}: volume key digest at 3000 iterations already"
            ))
        );
        assert_eq!(main(&[dev.clone(), key.clone(), "+3000".into()]), 0);
        assert!(on_disk() == image(3000));
        assert_eq!(
            one(&dev, &key, 1500),
            Ok(format!("{dev}: volume key digest 3000 -> 1500 iterations"))
        );
        assert!(on_disk() == image(1500));
    }

    /// The key file's error comes first, then DEV's; DEV is neither made nor
    /// changed.
    #[test]
    fn the_helper_says_what_failed() {
        // autorewritten
        let t = Tree::new("luks1-digest-failed");
        let image = header(&KEY, 1000, "sha256");
        t.file("/dev", &image).file("/short", &image[..591]);
        t.file("/key", KEY).file("/other", OTHER);
        let [dev, short, key, other, none] =
            ["/dev", "/short", "/key", "/other", "/none"].map(|name| arg(&t, name));

        let e = one("/nonexistent/dev", &none, 3000).unwrap_err();
        assert!(e.starts_with(&format!("{none}: ")), "{e}");
        let e = one(&none, &key, 3000).unwrap_err();
        assert!(e.starts_with(&format!("{none}: ")), "{e}");
        assert!(!t.p("/none").exists());
        assert_eq!(
            one(&short, &key, 3000),
            Err(format!(
                "{short}: reading its header: failed to fill whole buffer"
            ))
        );
        assert_eq!(
            one(&dev, &other, 3000),
            Err(format!(
                "{dev}: the volume key file isn't this header's key (its digest differs)"
            ))
        );
        // A count out of range is a failure, not wrong usage.
        assert_eq!(main(&[dev, key, "999".into()]), 1);
        assert!(std::fs::read(t.p("/dev")).unwrap() == image);
    }

    /// Exit 2 before any file is opened: these two don't exist.
    #[test]
    fn wrong_usage_is_told_from_failure() {
        // autorewritten
        let run = |args: &[&str]| main(&args.iter().map(ToString::to_string).collect::<Vec<_>>());
        let (dev, key) = ("/nonexistent/dev", "/nonexistent/key");
        assert_eq!(run(&[]), 2);
        assert_eq!(run(&[dev]), 2);
        assert_eq!(run(&[dev, key]), 2);
        assert_eq!(run(&[dev, key, "3000", "3000"]), 2);
        for count in ["", "x", " 3000", "-1", "4294967296"] {
            assert_eq!(run(&[dev, key, count]), 2, "{count:?}");
        }
        for count in ["3000", "03000", "4294967295"] {
            assert_eq!(run(&[dev, key, count]), 1, "{count:?}");
        }
    }

    /// The process that holds the volume key leaves no core dump.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_helper_dumps_no_core() {
        main(&["/nonexistent/dev", "/nonexistent/key", "3000"].map(String::from));
        let limits = std::fs::read_to_string("/proc/self/limits").unwrap();
        let core = limits.lines().find(|l| l.starts_with("Max core file size"));
        let soft_and_hard = core.unwrap().split_whitespace().skip(4).take(2);
        assert!(soft_and_hard.eq(["0", "0"]), "{core:?}");
    }
}
