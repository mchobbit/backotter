//! LUKS1 and LUKS2 headers.  Records what cryptsetup would need to make the
//! same container again (cipher, key size, sector size, KDF, data offset,
//! label, UUID); never salts, digests or key material.  One salt's hash
//! names which luksFormat made the header (`format_id`), so that one made
//! again under the same UUID tells itself apart.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, be16, be32, be64, cstr, is_zero, label, sha256_hex, sub};
use crate::json::{self, Obj, Value};

const MAGIC: &[u8] = b"LUKS\xba\xbe";
const MAGIC2: &[u8] = b"SKUL\xba\xbe"; // LUKS2 secondary header

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autoreviewed: original kept
    let b = src.read_exact_at(0, 4096)?;
    if sub(&b, 0, 6) != MAGIC {
        return None;
    }
    match be16(&b, 6) {
        1 => Some(luks1(&b)),
        2 => Some(luks2(src, &b)),
        _ => None,
    }
}

fn luks1(b: &[u8]) -> Content {
    // autorewritten
    let cipher = cstr(sub(b, 8, 32));
    let mode = cstr(sub(b, 40, 32));
    // Eight key slots of 48 bytes from offset 208: active (0x00ac71f3),
    // PBKDF2 iterations, salt, key material offset, stripes.
    let active_iterations: Vec<u32> = sub(b, 208, 8 * 48)
        .chunks_exact(48)
        .filter(|slot| be32(slot, 0) == 0x00ac_71f3)
        .map(|slot| be32(slot, 4))
        .collect();
    let details = Obj::new()
        .set("cipher", format!("{cipher}-{mode}"))
        .set("hash", cstr(sub(b, 72, 32)))
        // On disk the key's size is in bytes, the data's offset in sectors.
        .set("key_bits", u64::from(be32(b, 108)) * 8)
        .set("data_offset_bytes", u64::from(be32(b, 104)) * 512)
        .set("keyslots_active", active_iterations.len())
        .set("mk_iterations", be32(b, 164))
        // The first active slot's PBKDF2 iterations: what a passphrase costs to
        // try, and what GRUB's cryptomount spends opening it (Guix's installer
        // makes LUKS1 that GRUB opens, docs/design/guix.md "guix15-luks").
        .set_some("keyslot_iterations", active_iterations.first().copied())
        // The volume key digest's salt (mkDigestSalt).
        .set_some("format_id", format_id(sub(b, 132, 32)));
    Content {
        kind: "crypto_LUKS".into(),
        usage: "crypto",
        uuid: Some(cstr(sub(b, 168, 40))),
        label: None,
        version: Some("1".into()),
        details,
        extra: None,
    }
}

/// The sizes a header (4 KiB binary, then JSON) may have.
const MIN_SIZE: u64 = 16 << 10;
const MAX_SIZE: u64 = 4 << 20;

fn luks2(src: &dyn ByteSource, b: &[u8]) -> Content {
    // autorewritten
    let size = be64(b, 8);
    let mut details = Obj::new()
        .set("header_size", size)
        .set("sequence_id", be64(b, 16))
        .set_some("subsystem", label(sub(b, 208, 48)))
        .set("checksum_algorithm", cstr(sub(b, 72, 32)))
        // The primary binary header's salt (for its checksum).
        .set_some("format_id", format_id(sub(b, 104, 64)));
    match metadata(src, size) {
        Ok(json) => summarize(&json, &mut details),
        Err(why) => details.put("json_error", why),
    }
    // The secondary header follows the primary; at a damaged size it is still
    // looked for, but no further out than it can be.
    let secondary = src.read_at(size.min(MAX_SIZE), MAGIC2.len());
    details.put("secondary_header", secondary == MAGIC2);
    Content {
        kind: "crypto_LUKS".into(),
        usage: "crypto",
        uuid: Some(cstr(sub(b, 168, 40))),
        label: label(sub(b, 24, 48)),
        version: Some("2".into()),
        details,
        extra: None,
    }
}

/// The JSON of a header of SIZE bytes, which is all that follows the 4 KiB
/// binary header, or what is wrong with it.
fn metadata(src: &dyn ByteSource, size: u64) -> Result<Value, String> {
    if !(MIN_SIZE..=MAX_SIZE).contains(&size) {
        return Err(format!("implausible header size {size}"));
    }
    let area = src.read_at(4096, (size - 4096) as usize);
    json::parse(&cstr(&area)).map_err(|e| format!("{} at {}", e.message, e.offset))
}

/// Which luksFormat made a header, from SALT, a random salt luksFormat
/// wrote into it once (LUKS2: the primary binary header's; LUKS1: the
/// volume key digest's): the first 16 hex digits of its SHA-256, never the
/// salt.  Keyslot changes keep it; a container made again (under the same
/// UUID, as load makes the source's) has another; luksHeaderRestore puts
/// the same one back.  None where the salt is all zero (not a real
/// header's).
fn format_id(salt: &[u8]) -> Option<String> {
    if is_zero(salt) {
        return None;
    }
    let mut id = sha256_hex(salt);
    id.truncate(16);
    Some(id)
}

/// Picks the layout-relevant parts of the LUKS2 JSON metadata.
fn summarize(v: &Value, d: &mut Obj) {
    // autorewritten
    let digest_hashes: Vec<String> = entries(v, "digests")
        .iter()
        .filter_map(|(_, digest)| text(digest, "hash"))
        .collect();
    let config = part(v, "config");
    d.put("segments", summaries(v, "segments", segment));
    d.put("keyslots", summaries(v, "keyslots", keyslot));
    d.put("tokens", summaries(v, "tokens", token));
    d.put("digest_hashes", digest_hashes);
    d.put("json_size", text(config, "json_size"));
    d.put("keyslots_size", text(config, "keyslots_size"));
    d.put("config_flags", list(config, "flags"));
    d.put("config_requirements", config.get("requirements").cloned());
}

fn segment(id: &str, segment: &Value) -> Obj {
    // autorewritten
    Obj::new()
        .set("id", id)
        .set("type", text(segment, "type"))
        .set("offset", text(segment, "offset"))
        .set("size", text(segment, "size"))
        .set("encryption", text(segment, "encryption"))
        .set("sector_size", segment.get_u64("sector_size"))
        .set("integrity", text(part(segment, "integrity"), "type"))
        .set("flags", list(segment, "flags"))
}

fn keyslot(id: &str, keyslot: &Value) -> Obj {
    // autorewritten
    let key_bytes = keyslot.get_u64("key_size");
    let kdf = part(keyslot, "kdf");
    Obj::new()
        .set("id", id)
        .set("type", text(keyslot, "type"))
        .set("key_bits", key_bytes.map(|n| n.saturating_mul(8)))
        .set("priority", keyslot.get_u64("priority"))
        .set("cipher", text(part(keyslot, "area"), "encryption"))
        .set("kdf", text(kdf, "type"))
        .set("kdf_hash", text(kdf, "hash"))
        .set("kdf_time", kdf.get_u64("time"))
        .set("kdf_memory", kdf.get_u64("memory"))
        .set("kdf_cpus", kdf.get_u64("cpus"))
        .set("kdf_iterations", kdf.get_u64("iterations"))
}

fn token(id: &str, token: &Value) -> Obj {
    Obj::new()
        .set("id", id)
        .set("type", text(token, "type"))
        .set("keyslots", list(token, "keyslots"))
}

/// SUMMARY of each entry of V's object KEY.
fn summaries(v: &Value, key: &str, summary: fn(&str, &Value) -> Obj) -> Vec<Obj> {
    entries(v, key)
        .iter()
        .map(|(id, entry)| summary(id, entry))
        .collect()
}

/// The entries of V's object KEY, by id and in the header's order; none when
/// it is missing or no object.
fn entries<'a>(v: &'a Value, key: &str) -> &'a [(String, Value)] {
    part(v, key).as_object().map_or(&[], Vec::as_slice)
}

/// V's KEY; null when missing, in which any further key is missing too.
fn part<'a>(v: &'a Value, key: &str) -> &'a Value {
    v.get(key).unwrap_or(&Value::Null)
}

/// V's KEY as text: LUKS2 writes sizes and offsets as strings of digits, and
/// one written as a plain number reads the same.
fn text(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::Str(s) => Some(s.clone()),
        other => other.as_u64().map(|n| n.to_string()),
    }
}

/// V's KEY, a list in a sound header, as it is; an empty one when missing.
fn list(v: &Value, key: &str) -> Value {
    v.get(key).cloned().unwrap_or(Value::Arr(vec![]))
}

#[cfg(test)]
pub mod sample {
    /// Where the two copies of a header start, and how long each is:
    /// luksFormat's default.
    const COPIES: [usize; 2] = [0, 16384];
    const COPY_SIZE: usize = 16384;

    /// A LUKS2 header like `cryptsetup luksFormat --type luks2` makes, with
    /// one argon2id keyslot and the 16 KiB default header.
    pub fn luks2(uuid: &str, label: &str) -> Vec<u8> {
        let tokens = r#"{"0": {"type": "systemd-tpm2", "keyslots": ["0"]}}"#;
        let flags = r#", "flags": ["allow-discards"]"#;
        with_json(uuid, label, &metadata(&[4], tokens, 4096, flags))
    }

    /// A plain `cryptsetup -q luksFormat` with cryptsetup 2.7's defaults
    /// (Ubuntu 24.04; TUXEDO OS's tux-install.sh, HoltTest1 tux1's source
    /// dump): one argon2id keyslot (time 6, 1 GiB, 4 threads), 512-byte
    /// sectors, no token and no persistent flags.
    pub fn luks2_plain(uuid: &str, label: &str) -> Vec<u8> {
        with_json(uuid, label, &metadata(&[6], "{}", 512, ""))
    }

    /// `gentoo-luks`'s data volume (gentoo-finish.md GF6a, HoltTest1 of
    /// 2026-12-26): `luks2_plain`, with argon2id keyslots 0 (time 10) and 1
    /// (time 9), no token.
    pub fn luks2_two(uuid: &str) -> Vec<u8> {
        with_json(uuid, "", &metadata(&[10, 9], "{}", 512, ""))
    }

    /// The JSON of a container with an argon2id keyslot for each of TIMES, all
    /// for one volume key.  FLAGS goes in at the end of the config.
    fn metadata(times: &[u32], tokens: &str, sector_size: u32, flags: &str) -> String {
        // autorewritten
        let mut keyslots = Vec::new();
        let mut ids = Vec::new();
        for (id, time) in (0u32..).zip(times) {
            ids.push(format!("\"{id}\""));
            keyslots.push(
                r#""ID": {
                    "type": "luks2",
                    "key_size": 64,
                    "af": {"type": "luks1", "stripes": 4000, "hash": "sha256"},
                    "area": {
                        "type": "raw",
                        "offset": "OFFSET",
                        "size": "258048",
                        "encryption": "aes-xts-plain64",
                        "key_size": 64
                    },
                    "kdf": {
                        "type": "argon2id",
                        "time": TIME,
                        "memory": 1048576,
                        "cpus": 4,
                        "salt": "c2FsdA=="
                    }
                }"#
                .replace("ID", &id.to_string())
                .replace("OFFSET", &(32768 + 258_048 * id).to_string())
                .replace("TIME", &time.to_string()),
            );
        }
        r#"{
            "keyslots": {KEYSLOTS},
            "tokens": TOKENS,
            "segments": {
                "0": {
                    "type": "crypt",
                    "offset": "16777216",
                    "size": "dynamic",
                    "iv_tweak": "0",
                    "encryption": "aes-xts-plain64",
                    "sector_size": SECTOR_SIZE
                }
            },
            "digests": {
                "0": {
                    "type": "pbkdf2",
                    "keyslots": [IDS],
                    "segments": ["0"],
                    "hash": "sha256",
                    "iterations": 1000,
                    "salt": "eA==",
                    "digest": "eA=="
                }
            },
            "config": {"json_size": "12288", "keyslots_size": "16744448" FLAGS}
        }"#
        .replace("KEYSLOTS", &keyslots.join(","))
        .replace("IDS", &ids.join(","))
        .replace("TOKENS", tokens)
        .replace("SECTOR_SIZE", &sector_size.to_string())
        .replace("FLAGS", flags)
        // cryptsetup writes no spaces.
        .split_whitespace()
        .collect()
    }

    /// Both binary headers (16 KiB each) with JSON as their metadata.
    pub(super) fn with_json(uuid: &str, label: &str, json: &str) -> Vec<u8> {
        // autorewritten
        let mut img = vec![0u8; 1 << 20];
        for (start, magic) in COPIES.into_iter().zip([b"LUKS\xba\xbe", b"SKUL\xba\xbe"]) {
            let copy = &mut img[start..];
            put(copy, 0, magic);
            put(copy, 6, &2u16.to_be_bytes());
            put(copy, 8, &(COPY_SIZE as u64).to_be_bytes());
            put(copy, 16, &3u64.to_be_bytes());
            put(copy, 24, label.as_bytes());
            put(copy, 72, b"sha256");
            put(copy, 168, uuid.as_bytes());
            put(copy, 4096, json.as_bytes());
        }
        seal(&mut img);
        img
    }

    /// Both copies in IMG made whole: each one's offset and checksum, after
    /// a change of its metadata too.
    pub fn seal(img: &mut [u8]) {
        for start in COPIES {
            let copy = &mut img[start..][..COPY_SIZE];
            put(copy, 256, &(start as u64).to_be_bytes());
            // The checksum is of the copy with zeros in the checksum's place.
            copy[448..512].fill(0);
            let sum = crate::bytes::sha256(copy);
            put(copy, 448, &sum);
        }
    }

    /// BYTES written into B at AT.
    pub(super) fn put(b: &mut [u8], at: usize, bytes: &[u8]) {
        b[at..][..bytes.len()].copy_from_slice(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::sample::put;
    use super::*;
    use crate::bytes::{MemSource, sha256_hex};
    use crate::json;
    use std::cell::RefCell;

    const U: &str = "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a";

    fn content(img: &[u8]) -> Content {
        probe(&MemSource(img.to_vec())).unwrap()
    }

    fn details(img: &[u8]) -> Value {
        content(img).details.build()
    }

    /// The details of a LUKS2 header with JSON as its metadata.
    fn details_of(json: &str) -> Value {
        details(&sample::with_json(U, "", json))
    }

    /// V is what the JSON text EXPECTED says, its keys in the same order.
    #[track_caller]
    fn assert_json(v: &Value, expected: &str) {
        let expected = json::parse(expected).unwrap();
        assert_eq!(v.compact(), expected.compact());
    }

    #[test]
    fn only_a_whole_header_of_version_1_or_2_is_luks() {
        // autorewritten
        let img = &sample::luks2(U, "")[..4096];
        assert!(probe(&MemSource(img.to_vec())).is_some());
        assert!(probe(&MemSource(img[..4095].to_vec())).is_none());
        for i in 0..6 {
            let mut bad_magic = img.to_vec();
            bad_magic[i] ^= 1;
            assert!(probe(&MemSource(bad_magic)).is_none(), "magic byte {i}");
        }
        for (version, known) in [
            (0u16, false),
            (1, true),
            (2, true),
            (3, false),
            (0x0102, false),
        ] {
            let mut b = img.to_vec();
            put(&mut b, 6, &version.to_be_bytes());
            assert_eq!(probe(&MemSource(b)).is_some(), known, "version {version}");
        }
        assert!(probe(&MemSource(vec![0u8; 4096])).is_none());
    }

    // --- LUKS1

    const ACTIVE: u32 = 0x00ac_71f3;

    /// An empty LUKS1 header with SLOTS: number, state and iterations.
    fn luks1_with_slots(slots: &[(usize, u32, u32)]) -> Vec<u8> {
        let mut b = vec![0u8; 4096];
        put(&mut b, 0, MAGIC);
        put(&mut b, 6, &1u16.to_be_bytes());
        for &(slot, state, iterations) in slots {
            put(&mut b, 208 + 48 * slot, &state.to_be_bytes());
            put(&mut b, 212 + 48 * slot, &iterations.to_be_bytes());
        }
        b
    }

    #[test]
    fn luks1_header() {
        // autorewritten
        let mut b = luks1_with_slots(&[
            (0, ACTIVE, 6_297_752),
            (1, 0x0000_dead, 42),
            (3, ACTIVE, 2_000_000),
        ]);
        put(&mut b, 8, b"aes");
        put(&mut b, 40, b"xts-plain64");
        put(&mut b, 72, b"sha256");
        put(&mut b, 104, &4096u32.to_be_bytes());
        put(&mut b, 108, &64u32.to_be_bytes());
        put(&mut b, 112, &[0xd1; 20]); // the volume key's digest
        put(&mut b, 132, &[0x77; 32]); // and its salt
        put(&mut b, 164, &123_456u32.to_be_bytes());
        put(&mut b, 168, U.as_bytes());
        let c = content(&b);
        assert_eq!(c.kind, "crypto_LUKS");
        assert_eq!(c.usage, "crypto");
        assert_eq!(c.uuid.as_deref(), Some(U));
        assert_eq!(c.label, None);
        assert_eq!(c.version.as_deref(), Some("1"));
        assert!(c.extra.is_none());
        assert_json(
            &c.details.build(),
            r#"{
                "cipher": "aes-xts-plain64",
                "hash": "sha256",
                "key_bits": 512,
                "data_offset_bytes": 2097152,
                "keyslots_active": 2,
                "mk_iterations": 123456,
                "keyslot_iterations": 6297752,
                "format_id": "FORMAT_ID"
            }"#
            .replace("FORMAT_ID", &sha256_hex(&[0x77; 32])[..16])
            .as_str(),
        );
    }

    /// Text that leaves no room for a NUL, and numbers past 32 bits once
    /// they are in bits and bytes.
    #[test]
    fn luks1_fields_filled_to_the_brim() {
        // autorewritten
        let mut b = luks1_with_slots(&[]);
        put(&mut b, 8, &[b'c'; 32]);
        put(&mut b, 40, &[b'm'; 32]);
        put(&mut b, 72, &[b'h'; 32]);
        put(&mut b, 104, &[0xff; 8]);
        put(&mut b, 168, &[b'u'; 40]);
        let c = content(&b);
        assert_eq!(c.uuid, Some("u".repeat(40)));
        let d = c.details.build();
        let cipher = format!("{}-{}", "c".repeat(32), "m".repeat(32));
        assert_eq!(d.get_str("cipher"), Some(cipher.as_str()));
        assert_eq!(d.get_str("hash"), Some("h".repeat(32).as_str()));
        assert_eq!(d.get_u64("key_bits"), Some(0xffff_ffff * 8));
        assert_eq!(d.get_u64("data_offset_bytes"), Some(0xffff_ffff * 512));
    }

    /// `keyslot_iterations` is the first active slot's, not an inactive
    /// one's before it nor a later one's; with no active slot there is none.
    #[test]
    fn luks1_key_slots() {
        // autorewritten
        for (slots, active, iterations) in [
            (vec![], 0, None),
            (vec![(0, 0x0000_dead, 42)], 0, None),
            (vec![(0, 0, 42), (3, ACTIVE, 7), (5, ACTIVE, 8)], 2, Some(7)),
            (vec![(2, ACTIVE, 0), (3, ACTIVE, 8)], 2, Some(0)),
            (vec![(7, ACTIVE, 9)], 1, Some(9)),
            // Eight, and what follows them is no slot.
            ((0..9).map(|i| (i, ACTIVE, 5)).collect(), 8, Some(5)),
        ] {
            let d = details(&luks1_with_slots(&slots));
            assert_eq!(d.get_u64("keyslots_active"), Some(active), "{slots:x?}");
            let got = d.get("keyslot_iterations");
            assert_eq!(got, iterations.map(Value::from).as_ref(), "{slots:x?}");
        }
    }

    #[test]
    fn an_empty_luks1_header() {
        // autorewritten
        let c = content(&luks1_with_slots(&[]));
        assert_eq!(c.uuid.as_deref(), Some(""));
        assert_json(
            &c.details.build(),
            r#"{
                "cipher": "-",
                "hash": "",
                "key_bits": 0,
                "data_offset_bytes": 0,
                "keyslots_active": 0,
                "mk_iterations": 0
            }"#,
        );
    }

    // --- LUKS2

    #[test]
    fn luks2_summary() {
        // autorewritten
        let c = content(&sample::luks2(U, "cryptroot"));
        assert_eq!(c.kind, "crypto_LUKS");
        assert_eq!(c.usage, "crypto");
        assert_eq!(c.uuid.as_deref(), Some(U));
        assert_eq!(c.label.as_deref(), Some("cryptroot"));
        assert_eq!(c.version.as_deref(), Some("2"));
        assert!(c.extra.is_none());
        let d = c.details.build();
        // Secrets stay out of the report.
        let text = d.compact();
        for secret in ["salt", "digest\"", "c2FsdA"] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
        assert_json(
            &d,
            r#"{
                "header_size": 16384,
                "sequence_id": 3,
                "checksum_algorithm": "sha256",
                "segments": [{
                    "id": "0",
                    "type": "crypt",
                    "offset": "16777216",
                    "size": "dynamic",
                    "encryption": "aes-xts-plain64",
                    "sector_size": 4096,
                    "integrity": null,
                    "flags": []
                }],
                "keyslots": [{
                    "id": "0",
                    "type": "luks2",
                    "key_bits": 512,
                    "priority": null,
                    "cipher": "aes-xts-plain64",
                    "kdf": "argon2id",
                    "kdf_hash": null,
                    "kdf_time": 4,
                    "kdf_memory": 1048576,
                    "kdf_cpus": 4,
                    "kdf_iterations": null
                }],
                "tokens": [{"id": "0", "type": "systemd-tpm2", "keyslots": ["0"]}],
                "digest_hashes": ["sha256"],
                "json_size": "12288",
                "keyslots_size": "16744448",
                "config_flags": ["allow-discards"],
                "config_requirements": null,
                "secondary_header": true
            }"#,
        );
    }

    /// cryptsetup 2.7's plain luksFormat (TUXEDO OS): no token, no
    /// persistent flag, 512-byte sectors.
    #[test]
    fn luks2_plain_summary() {
        let d = details(&sample::luks2_plain(U, ""));
        assert_eq!(d.get("tokens"), Some(&Value::Arr(vec![])));
        assert_eq!(d.get("config_flags"), Some(&Value::Arr(vec![])));
        assert_eq!(d.u64_at(&["segments", "0", "sector_size"]), Some(512));
        assert_eq!(d.u64_at(&["keyslots", "0", "kdf_time"]), Some(6));
    }

    #[test]
    fn luks2_two_keyslots() {
        let d = details(&sample::luks2_two(U));
        assert_eq!(d.get_arr("keyslots").unwrap().len(), 2);
        assert_eq!(d.u64_at(&["keyslots", "0", "kdf_time"]), Some(10));
        assert_eq!(d.u64_at(&["keyslots", "1", "kdf_time"]), Some(9));
    }

    /// Every part that the summary has a place for, no two values alike, and
    /// some that must stay out of it.
    #[test]
    fn luks2_metadata_with_everything() {
        // autorewritten
        let d = details_of(
            r#"{
                "keyslots": {
                    "5": {
                        "type": "luks2",
                        "key_size": 96,
                        "priority": 2,
                        "af": {"type": "luks1", "stripes": 4000, "hash": "sha1"},
                        "area": {"type": "raw", "encryption": "serpent-xts-plain64", "key_size": 32},
                        "kdf": {
                            "type": "pbkdf2",
                            "hash": "sha512",
                            "time": 11,
                            "memory": 12,
                            "cpus": 13,
                            "iterations": 14,
                            "salt": "c2FsdA=="
                        }
                    }
                },
                "tokens": {
                    "7": {"type": "clevis", "keyslots": ["5", "1"], "jwe": "a secret"},
                    "2": {"type": "luks2-keyring", "keyslots": ["1"]}
                },
                "segments": {
                    "3": {
                        "type": "crypt",
                        "offset": "32768",
                        "size": "65536",
                        "iv_tweak": "9",
                        "encryption": "aes-gcm-random",
                        "sector_size": 1024,
                        "integrity": {"type": "aead", "journal_encryption": "none"},
                        "flags": ["backup-final"]
                    }
                },
                "digests": {
                    "1": {"type": "pbkdf2", "hash": "whirlpool"},
                    "2": {"type": "pbkdf2"},
                    "0": {"type": "pbkdf2", "hash": "sha256"}
                },
                "config": {
                    "json_size": "12288",
                    "keyslots_size": "4161536",
                    "flags": ["no-journal", "allow-discards"],
                    "requirements": {"mandatory": ["online-reencrypt-v2"]}
                }
            }"#,
        );
        assert_json(
            &d,
            r#"{
                "header_size": 16384,
                "sequence_id": 3,
                "checksum_algorithm": "sha256",
                "segments": [{
                    "id": "3",
                    "type": "crypt",
                    "offset": "32768",
                    "size": "65536",
                    "encryption": "aes-gcm-random",
                    "sector_size": 1024,
                    "integrity": "aead",
                    "flags": ["backup-final"]
                }],
                "keyslots": [{
                    "id": "5",
                    "type": "luks2",
                    "key_bits": 768,
                    "priority": 2,
                    "cipher": "serpent-xts-plain64",
                    "kdf": "pbkdf2",
                    "kdf_hash": "sha512",
                    "kdf_time": 11,
                    "kdf_memory": 12,
                    "kdf_cpus": 13,
                    "kdf_iterations": 14
                }],
                "tokens": [
                    {"id": "7", "type": "clevis", "keyslots": ["5", "1"]},
                    {"id": "2", "type": "luks2-keyring", "keyslots": ["1"]}
                ],
                "digest_hashes": ["whirlpool", "sha256"],
                "json_size": "12288",
                "keyslots_size": "4161536",
                "config_flags": ["no-journal", "allow-discards"],
                "config_requirements": {"mandatory": ["online-reencrypt-v2"]},
                "secondary_header": true
            }"#,
        );
    }

    /// Entries stay in the header's order, not that of their ids.  What one
    /// doesn't say is null, a list empty, and a digest's hash left out.
    #[test]
    fn luks2_entries_that_say_little() {
        // autorewritten
        let d = details_of(
            r#"{
                "segments": {"3": {}, "0": {"integrity": "aead"}},
                "keyslots": {"5": {}, "1": {"area": [], "kdf": "pbkdf2"}},
                "tokens": {"7": {}, "2": 5},
                "digests": {"1": {"hash": "whirlpool"}, "2": {}, "0": {"hash": "sha256"}}
            }"#,
        );
        let segment = |id| {
            format!(
                r#"{{"id": "{id}", "type": null, "offset": null, "size": null, "encryption": null,
                    "sector_size": null, "integrity": null, "flags": []}}"#
            )
        };
        let keyslot = |id| {
            format!(
                r#"{{"id": "{id}", "type": null, "key_bits": null, "priority": null, "cipher": null,
                    "kdf": null, "kdf_hash": null, "kdf_time": null, "kdf_memory": null,
                    "kdf_cpus": null, "kdf_iterations": null}}"#
            )
        };
        let token = |id| format!(r#"{{"id": "{id}", "type": null, "keyslots": []}}"#);
        let two = |a, b| format!("[{a}, {b}]");
        assert_json(d.get("segments").unwrap(), &two(segment(3), segment(0)));
        assert_json(d.get("keyslots").unwrap(), &two(keyslot(5), keyslot(1)));
        assert_json(d.get("tokens").unwrap(), &two(token(7), token(2)));
        assert_json(
            d.get("digest_hashes").unwrap(),
            r#"["whirlpool", "sha256"]"#,
        );
    }

    /// Valid JSON is never an error, whatever it holds: what isn't there or
    /// is no object is empty or null.
    #[test]
    fn luks2_metadata_with_nothing() {
        // autorewritten
        for json in [
            "5",
            "[]",
            "{}",
            r#"{"segments": [1], "keyslots": [2], "tokens": "3", "digests": [4], "config": [5]}"#,
        ] {
            assert_json(
                &details_of(json),
                r#"{
                    "header_size": 16384,
                    "sequence_id": 3,
                    "checksum_algorithm": "sha256",
                    "segments": [],
                    "keyslots": [],
                    "tokens": [],
                    "digest_hashes": [],
                    "json_size": null,
                    "keyslots_size": null,
                    "config_flags": [],
                    "config_requirements": null,
                    "secondary_header": true
                }"#,
            );
        }
    }

    /// What LUKS2 writes as a string may be a number too, but not the other
    /// way round.
    #[test]
    fn luks2_values_of_another_type() {
        // autorewritten
        for (json, as_text, as_number) in [
            (r#""512""#, Value::from("512"), Value::Null),
            (r#""""#, Value::from(""), Value::Null),
            ("512", Value::from("512"), Value::from(512)),
            (
                "18446744073709551615",
                Value::from(u64::MAX.to_string()),
                Value::from(u64::MAX),
            ),
            ("-1", Value::Null, Value::Null),
            ("1.5", Value::Null, Value::Null),
            ("true", Value::Null, Value::Null),
            ("null", Value::Null, Value::Null),
            (r#"["512"]"#, Value::Null, Value::Null),
        ] {
            let d = details_of(&format!(
                r#"{{"segments": {{"0": {{"offset": {json}, "sector_size": {json}}}}}}}"#
            ));
            assert_eq!(d.at(&["segments", "0", "offset"]), Some(&as_text), "{json}");
            assert_eq!(
                d.at(&["segments", "0", "sector_size"]),
                Some(&as_number),
                "{json}"
            );
        }
    }

    /// Flags, requirements and a token's keyslots are kept whatever they
    /// are, a null too.
    #[test]
    fn luks2_lists_are_kept_as_they_are() {
        // autorewritten
        for json in ["null", "7", r#"{"a":["b"]}"#] {
            let d = details_of(&format!(
                r#"{{
                    "segments": {{"0": {{"flags": {json}}}}},
                    "tokens": {{"0": {{"keyslots": {json}}}}},
                    "config": {{"flags": {json}, "requirements": {json}}}
                }}"#
            ));
            for path in [
                &["segments", "0", "flags"][..],
                &["tokens", "0", "keyslots"],
                &["config_flags"],
                &["config_requirements"],
            ] {
                assert_eq!(d.at(path).unwrap().compact(), json, "{path:?}");
            }
        }
    }

    /// Two entries of one id are both told; of a key twice in one entry the
    /// first counts.
    #[test]
    fn luks2_doubled_keys() {
        let d = details_of(
            r#"{"tokens": {"0": {"type": "a", "type": "b"}, "0": {"type": "c"}}, "tokens": {}}"#,
        );
        assert_json(
            d.get("tokens").unwrap(),
            r#"[{"id": "0", "type": "a", "keyslots": []}, {"id": "0", "type": "c", "keyslots": []}]"#,
        );
    }

    #[test]
    fn luks2_key_size_past_u64_bits() {
        let d = details_of(r#"{"keyslots": {"0": {"key_size": 18446744073709551615}}}"#);
        assert_eq!(d.u64_at(&["keyslots", "0", "key_bits"]), Some(u64::MAX));
    }

    #[test]
    fn luks2_binary_header_filled_to_the_brim() {
        // autorewritten
        let mut img = sample::luks2(U, "");
        put(&mut img, 16, &0x0102_0304_0506_0708u64.to_be_bytes());
        put(&mut img, 24, &[b'l'; 48]);
        put(&mut img, 72, &[b'c'; 32]);
        put(&mut img, 168, &[b'u'; 40]);
        put(&mut img, 208, &[b's'; 48]);
        let c = content(&img);
        assert_eq!(c.label, Some("l".repeat(48)));
        assert_eq!(c.uuid, Some("u".repeat(40)));
        let d = c.details.build();
        assert_eq!(d.get_u64("sequence_id"), Some(0x0102_0304_0506_0708));
        assert_eq!(
            d.get_str("checksum_algorithm"),
            Some("c".repeat(32).as_str())
        );
        assert_eq!(d.get_str("subsystem"), Some("s".repeat(48).as_str()));
    }

    /// The label and the subsystem lose the spaces at their end, and are
    /// absent when that leaves nothing; the UUID stays as it is.
    #[test]
    fn luks2_labels_are_trimmed() {
        // autorewritten
        let mut img = sample::luks2("u ", "root ");
        put(&mut img, 208, b"sub ");
        let c = content(&img);
        assert_eq!(c.uuid.as_deref(), Some("u "));
        assert_eq!(c.label.as_deref(), Some("root"));
        assert_eq!(c.details.build().get_str("subsystem"), Some("sub"));
        let c = content(&sample::luks2("", " "));
        assert_eq!(c.uuid.as_deref(), Some(""));
        assert_eq!(c.label, None);
        assert_eq!(c.details.build().get("subsystem"), None);
    }

    #[test]
    fn luks2_json_errors() {
        // autorewritten
        let json_error = |img: &[u8]| {
            let d = details(img);
            assert_eq!(d.get("segments"), None);
            d.get_str("json_error").unwrap().to_string()
        };
        let with = |json: &str| json_error(&sample::with_json(U, "", json));
        assert_eq!(with("x"), "unexpected character at 0");
        assert_eq!(with("{} x"), "trailing characters at 3");
        // The text ends at the first NUL, which is none of it.
        assert_eq!(with(""), "unexpected end at 0");
        assert_eq!(with("{\0}"), "expected a key at 1");
        // A byte that is no UTF-8 counts as the three of its replacement.
        let mut img = sample::with_json(U, "", r#"["?" x"#);
        img[4096 + 2] = 0xff;
        assert_eq!(json_error(&img), "expected ',' or ']' at 7");
        // A device that ends in the JSON area, and right before it.
        let img = sample::luks2(U, "");
        assert_eq!(json_error(&img[..4096 + 12]), "unexpected end at 12");
        assert_eq!(json_error(&img[..4096]), "unexpected end at 0");
    }

    #[test]
    fn luks2_secondary_header() {
        // autorewritten
        let img = sample::luks2(U, "");
        let secondary = |img: &[u8]| details(img).get_bool("secondary_header");
        assert_eq!(secondary(&img[..16384 + 6]), Some(true));
        assert_eq!(secondary(&img[..16384 + 5]), Some(false));
        for i in 0..6 {
            let mut bad_magic = img.clone();
            bad_magic[16384 + i] ^= 1;
            assert_eq!(secondary(&bad_magic), Some(false), "magic byte {i}");
        }
    }

    /// A device that notes where it is read.
    struct Noted {
        img: MemSource,
        reads: RefCell<Vec<(u64, usize)>>,
    }

    impl ByteSource for Noted {
        fn size(&self) -> u64 {
            self.img.size()
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.reads.borrow_mut().push((offset, len));
            self.img.read_at(offset, len)
        }
    }

    /// The JSON area is read only at a size that cryptsetup makes, and as
    /// far as the header goes; the secondary header is looked for at any
    /// size, but never past 4 MiB.
    #[test]
    fn luks2_header_sizes() {
        // autorewritten
        const MAX: u64 = 4 << 20;
        for (size, json_area, secondary_at) in [
            (0, None, 0),
            (100, None, 100),
            (16383, None, 16383),
            (16384, Some(12288), 16384),
            (16385, Some(12289), 16385),
            (MAX, Some((4 << 20) - 4096), MAX),
            (MAX + 1, None, MAX),
            (u64::MAX, None, MAX),
        ] {
            let mut img = sample::luks2(U, "");
            put(&mut img, 8, &size.to_be_bytes());
            let src = Noted {
                img: MemSource(img),
                reads: RefCell::default(),
            };
            let d = probe(&src).unwrap().details.build();
            assert_eq!(d.get_u64("header_size"), Some(size));
            let implausible = format!("implausible header size {size}");
            let error = json_area.is_none().then_some(implausible.as_str());
            assert_eq!(d.get_str("json_error"), error);
            let mut reads = vec![(0, 4096)];
            reads.extend(json_area.map(|len| (4096, len)));
            reads.push((secondary_at, 6));
            assert_eq!(src.reads.into_inner(), reads, "header size {size}");
        }
    }

    /// `format_id`: a hash of the salt luksFormat wrote once (LUKS2's
    /// primary binary header's, LUKS1's digest's), 16 hex digits, not the
    /// salt; another salt (a container made again under the same UUID) has
    /// another; keyslots, label and sequence id don't move it; an all-zero
    /// salt has none.
    #[test]
    fn format_id_names_the_luksformat_that_made_the_header() {
        // autorewritten
        let id = |img: &[u8]| details(img).get_str("format_id").map(str::to_string);
        let luks1 = luks1_with_slots(&[]);
        let luks2 = sample::luks2(U, "cryptroot");
        for (img, salt) in [(luks1, 132..164), (luks2, 104..168)] {
            assert_eq!(id(&img), None);
            let mut a = img.clone();
            a[salt.clone()].fill(0x5a);
            let expected = sha256_hex(&a[salt.clone()])[..16].to_string();
            assert_eq!(id(&a), Some(expected.clone()));
            // Its first and its last byte count.
            for i in [salt.start, salt.end - 1] {
                let mut again = a.clone();
                again[i] = 0x5b;
                assert_ne!(id(&again), Some(expected.clone()));
                let mut one_byte = img.clone();
                one_byte[i] = 1;
                assert!(id(&one_byte).is_some());
            }
        }
        let mut a = sample::luks2(U, "cryptroot");
        a[104..168].fill(0x5a);
        // The same header with another sequence id, label and keyslots.
        let mut same = sample::luks2_plain(U, "other");
        same[104..168].fill(0x5a);
        put(&mut same, 16, &9u64.to_be_bytes());
        assert_eq!(id(&same), id(&a));
    }
}
