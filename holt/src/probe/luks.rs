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

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| {
        x.as_str()
            .map(str::to_string)
            .or_else(|| x.as_u64().map(|n| n.to_string()))
    })
}

/// Picks the layout-relevant parts of the LUKS2 JSON metadata.
fn summarize(v: &Value, d: &mut Obj) {
    let mut segments = Vec::new();
    if let Some(Value::Obj(segs)) = v.get("segments") {
        for (id, seg) in segs {
            segments.push(
                Obj::new()
                    .set("id", id.as_str())
                    .set("type", s(seg, "type"))
                    .set("offset", s(seg, "offset"))
                    .set("size", s(seg, "size"))
                    .set("encryption", s(seg, "encryption"))
                    .set(
                        "sector_size",
                        seg.get("sector_size").and_then(Value::as_u64),
                    )
                    .set("integrity", seg.get("integrity").and_then(|i| s(i, "type")))
                    .set(
                        "flags",
                        seg.get("flags").cloned().unwrap_or(Value::Arr(vec![])),
                    )
                    .build(),
            );
        }
    }
    let mut keyslots = Vec::new();
    if let Some(Value::Obj(ks)) = v.get("keyslots") {
        for (id, k) in ks {
            let kdf = k.get("kdf");
            keyslots.push(
                Obj::new()
                    .set("id", id.as_str())
                    .set("type", s(k, "type"))
                    .set(
                        "key_bits",
                        k.get("key_size")
                            .and_then(Value::as_u64)
                            .map(|n| n.saturating_mul(8)),
                    )
                    .set("priority", k.get("priority").and_then(Value::as_u64))
                    .set("cipher", k.get("area").and_then(|a| s(a, "encryption")))
                    .set("kdf", kdf.and_then(|x| s(x, "type")))
                    .set("kdf_hash", kdf.and_then(|x| s(x, "hash")))
                    .set(
                        "kdf_time",
                        kdf.and_then(|x| x.get("time")).and_then(Value::as_u64),
                    )
                    .set(
                        "kdf_memory",
                        kdf.and_then(|x| x.get("memory")).and_then(Value::as_u64),
                    )
                    .set(
                        "kdf_cpus",
                        kdf.and_then(|x| x.get("cpus")).and_then(Value::as_u64),
                    )
                    .set(
                        "kdf_iterations",
                        kdf.and_then(|x| x.get("iterations"))
                            .and_then(Value::as_u64),
                    )
                    .build(),
            );
        }
    }
    let mut tokens = Vec::new();
    if let Some(Value::Obj(ts)) = v.get("tokens") {
        for (id, t) in ts {
            tokens.push(
                Obj::new()
                    .set("id", id.as_str())
                    .set("type", s(t, "type"))
                    .set(
                        "keyslots",
                        t.get("keyslots").cloned().unwrap_or(Value::Arr(vec![])),
                    )
                    .build(),
            );
        }
    }
    let digest_hashes: Vec<String> = match v.get("digests") {
        Some(Value::Obj(ds)) => ds.iter().filter_map(|(_, dg)| s(dg, "hash")).collect(),
        _ => vec![],
    };
    let cfg = v.get("config");
    d.put("segments", segments);
    d.put("keyslots", keyslots);
    d.put("tokens", tokens);
    d.put("digest_hashes", digest_hashes);
    d.put("json_size", cfg.and_then(|c| s(c, "json_size")));
    d.put("keyslots_size", cfg.and_then(|c| s(c, "keyslots_size")));
    d.put(
        "config_flags",
        cfg.and_then(|c| c.get("flags"))
            .cloned()
            .unwrap_or(Value::Arr(vec![])),
    );
    d.put(
        "config_requirements",
        cfg.and_then(|c| c.get("requirements"))
            .cloned()
            .unwrap_or(Value::Null),
    );
}

#[cfg(test)]
pub mod sample {
    /// A LUKS2 header like `cryptsetup luksFormat --type luks2` makes, with
    /// one argon2id keyslot and the 16 KiB default header.
    pub fn luks2(uuid: &str, label: &str) -> Vec<u8> {
        with_json(
            uuid,
            label,
            r#"{"keyslots":{"0":{"type":"luks2","key_size":64,"af":{"type":"luks1","stripes":4000,"hash":"sha256"},"area":{"type":"raw","offset":"32768","size":"258048","encryption":"aes-xts-plain64","key_size":64},"kdf":{"type":"argon2id","time":4,"memory":1048576,"cpus":4,"salt":"c2FsdA=="}}},"tokens":{"0":{"type":"systemd-tpm2","keyslots":["0"]}},"segments":{"0":{"type":"crypt","offset":"16777216","size":"dynamic","iv_tweak":"0","encryption":"aes-xts-plain64","sector_size":4096}},"digests":{"0":{"type":"pbkdf2","keyslots":["0"],"segments":["0"],"hash":"sha256","iterations":1000,"salt":"eA==","digest":"eA=="}},"config":{"json_size":"12288","keyslots_size":"16744448","flags":["allow-discards"]}}"#,
        )
    }

    /// A plain `cryptsetup -q luksFormat` with cryptsetup 2.7's defaults
    /// (Ubuntu 24.04; TUXEDO OS's tux-install.sh, HoltTest1 tux1's source
    /// dump): one argon2id keyslot (time 6, 1 GiB, 4 threads), 512-byte
    /// sectors, no token and no persistent flags.
    pub fn luks2_plain(uuid: &str, label: &str) -> Vec<u8> {
        with_json(
            uuid,
            label,
            r#"{"keyslots":{"0":{"type":"luks2","key_size":64,"af":{"type":"luks1","stripes":4000,"hash":"sha256"},"area":{"type":"raw","offset":"32768","size":"258048","encryption":"aes-xts-plain64","key_size":64},"kdf":{"type":"argon2id","time":6,"memory":1048576,"cpus":4,"salt":"c2FsdA=="}}},"tokens":{},"segments":{"0":{"type":"crypt","offset":"16777216","size":"dynamic","iv_tweak":"0","encryption":"aes-xts-plain64","sector_size":512}},"digests":{"0":{"type":"pbkdf2","keyslots":["0"],"segments":["0"],"hash":"sha256","iterations":1000,"salt":"eA==","digest":"eA=="}},"config":{"json_size":"12288","keyslots_size":"16744448"}}"#,
        )
    }

    /// `gentoo-luks`'s data volume (gentoo-finish.md GF6a, HoltTest1 of
    /// 2026-12-26): `luks2_plain`, with argon2id keyslots 0 (time 10) and 1
    /// (time 9), no token.
    pub fn luks2_two(uuid: &str) -> Vec<u8> {
        let slot = |id: u32, time: u32| {
            format!(
                r#""{id}":{{"type":"luks2","key_size":64,"af":{{"type":"luks1","stripes":4000,"hash":"sha256"}},"area":{{"type":"raw","offset":"{}","size":"258048","encryption":"aes-xts-plain64","key_size":64}},"kdf":{{"type":"argon2id","time":{time},"memory":1048576,"cpus":4,"salt":"c2FsdA=="}}}}"#,
                32768 + 258_048 * id
            )
        };
        with_json(
            uuid,
            "",
            &format!(
                r#"{{"keyslots":{{{},{}}},"tokens":{{}},"segments":{{"0":{{"type":"crypt","offset":"16777216","size":"dynamic","iv_tweak":"0","encryption":"aes-xts-plain64","sector_size":512}}}},"digests":{{"0":{{"type":"pbkdf2","keyslots":["0","1"],"segments":["0"],"hash":"sha256","iterations":1000,"salt":"eA==","digest":"eA=="}}}},"config":{{"json_size":"12288","keyslots_size":"16744448"}}}}"#,
                slot(0, 10),
                slot(1, 9)
            ),
        )
    }

    /// Both binary headers (16 KiB each) with JSON as their metadata.
    pub(super) fn with_json(uuid: &str, label: &str, json: &str) -> Vec<u8> {
        let mut img = vec![0u8; 1 << 20];
        for off in [0usize, 16384] {
            let h = &mut img[off..off + 4096];
            h[0..6].copy_from_slice(if off == 0 {
                b"LUKS\xba\xbe"
            } else {
                b"SKUL\xba\xbe"
            });
            h[6..8].copy_from_slice(&2u16.to_be_bytes());
            h[8..16].copy_from_slice(&16384u64.to_be_bytes());
            h[16..24].copy_from_slice(&3u64.to_be_bytes());
            h[24..24 + label.len()].copy_from_slice(label.as_bytes());
            h[72..78].copy_from_slice(b"sha256");
            h[168..168 + uuid.len()].copy_from_slice(uuid.as_bytes());
            img[off + 4096..off + 4096 + json.len()].copy_from_slice(json.as_bytes());
        }
        seal(&mut img);
        img
    }

    /// Both copies in IMG made whole: each one's offset and checksum, after
    /// a change of its metadata too.
    pub fn seal(img: &mut [u8]) {
        for off in [0usize, 16384] {
            let h = &mut img[off..off + 16384];
            h[256..264].copy_from_slice(&(off as u64).to_be_bytes());
            h[448..512].fill(0);
            let sum = crate::bytes::sha256(h);
            h[448..480].copy_from_slice(&sum);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{MemSource, sha256_hex};

    const U: &str = "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a";

    #[test]
    fn luks2_summary() {
        let c = probe(&MemSource(sample::luks2(U, "cryptroot"))).unwrap();
        assert_eq!(c.kind, "crypto_LUKS");
        assert_eq!(c.usage, "crypto");
        assert_eq!(c.version.as_deref(), Some("2"));
        assert_eq!(c.uuid.as_deref(), Some(U));
        assert_eq!(c.label.as_deref(), Some("cryptroot"));
        let d = c.details.build();
        assert_eq!(d.get("header_size").and_then(Value::as_u64), Some(16384));
        assert_eq!(d.get("secondary_header"), Some(&Value::Bool(true)));
        assert_eq!(
            d.at(&["segments", "0", "encryption"])
                .and_then(Value::as_str),
            Some("aes-xts-plain64")
        );
        assert_eq!(
            d.at(&["segments", "0", "offset"]).and_then(Value::as_str),
            Some("16777216")
        );
        assert_eq!(
            d.at(&["segments", "0", "sector_size"])
                .and_then(Value::as_u64),
            Some(4096)
        );
        assert_eq!(
            d.at(&["keyslots", "0", "kdf"]).and_then(Value::as_str),
            Some("argon2id")
        );
        assert_eq!(
            d.at(&["keyslots", "0", "key_bits"]).and_then(Value::as_u64),
            Some(512)
        );
        assert_eq!(
            d.at(&["keyslots", "0", "kdf_memory"])
                .and_then(Value::as_u64),
            Some(1_048_576)
        );
        assert_eq!(
            d.at(&["tokens", "0", "type"]).and_then(Value::as_str),
            Some("systemd-tpm2")
        );
        assert_eq!(
            d.get("config_flags"),
            Some(&Value::from(vec!["allow-discards"]))
        );
        assert_eq!(d.get("digest_hashes"), Some(&Value::from(vec!["sha256"])));
        // Secrets stay out of the report.
        let text = d.compact();
        for secret in ["salt", "digest\"", "c2FsdA"] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
    }

    /// cryptsetup 2.7's plain luksFormat (TUXEDO OS): no token, no
    /// persistent flag, 512-byte sectors.
    #[test]
    fn luks2_plain_summary() {
        let d = probe(&MemSource(sample::luks2_plain(U, "")))
            .unwrap()
            .details
            .build();
        assert_eq!(d.get("tokens"), Some(&Value::Arr(vec![])));
        assert_eq!(d.get("config_flags"), Some(&Value::Arr(vec![])));
        assert_eq!(
            d.at(&["segments", "0", "sector_size"])
                .and_then(Value::as_u64),
            Some(512)
        );
        assert_eq!(
            d.at(&["keyslots", "0", "kdf_time"]).and_then(Value::as_u64),
            Some(6)
        );
    }

    #[test]
    fn luks2_key_size_past_u64_bits() {
        let img = sample::with_json(
            "a3a3a3a3-0000-4000-8000-000000000004",
            "",
            r#"{"keyslots":{"0":{"type":"luks2","key_size":18446744073709551615}},"tokens":{},"segments":{},"digests":{},"config":{}}"#,
        );
        let d = probe(&MemSource(img)).unwrap().details.build();
        assert_eq!(
            d.get_arr("keyslots").unwrap()[0].get_u64("key_bits"),
            Some(u64::MAX)
        );
    }

    #[test]
    fn luks2_bad_json_and_sizes() {
        let mut img = sample::luks2(U, "");
        img[4096] = b'x';
        let d = probe(&MemSource(img)).unwrap().details.build();
        assert!(
            d.get("json_error")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("unexpected character")
        );
        let mut img = sample::luks2(U, "");
        img[8..16].copy_from_slice(&100u64.to_be_bytes());
        let c = probe(&MemSource(img)).unwrap();
        assert_eq!(c.label, None);
        let d = c.details.build();
        assert!(
            d.get("json_error")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("implausible")
        );
        let mut img = sample::luks2(U, "");
        img[16384] = 0;
        assert_eq!(
            probe(&MemSource(img))
                .unwrap()
                .details
                .build()
                .get("secondary_header"),
            Some(&Value::Bool(false))
        );
    }

    /// `format_id`: a hash of the salt luksFormat wrote once (LUKS2's
    /// primary binary header's, LUKS1's digest's), 16 hex digits, not the
    /// salt; another salt (a container made again under the same UUID) has
    /// another; keyslots, label and sequence id don't move it; an all-zero
    /// salt has none.
    #[test]
    fn format_id_names_the_luksformat_that_made_the_header() {
        let id = |img: &[u8]| {
            probe(&MemSource(img.to_vec()))
                .unwrap()
                .details
                .build()
                .get("format_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let mut a = sample::luks2(U, "cryptroot");
        assert_eq!(id(&a), None);
        a[104..168].fill(0x5a);
        let got = id(&a).unwrap();
        assert_eq!(got.len(), 16);
        assert!(got.bytes().all(|b| b.is_ascii_hexdigit()), "{got}");
        assert_eq!(got, sha256_hex(&[0x5a; 64])[..16]);
        // The same header with another sequence id, label and keyslots.
        let mut same = sample::luks2_plain(U, "other");
        same[104..168].fill(0x5a);
        same[16..24].copy_from_slice(&9u64.to_be_bytes());
        assert_eq!(id(&same).as_deref(), Some(got.as_str()));
        let mut again = a.clone();
        again[104] = 0x5b;
        assert_ne!(id(&again).as_deref(), Some(got.as_str()));
        // LUKS1: the digest's salt, bytes 132..164.
        let mut b = vec![0u8; 4096];
        b[0..6].copy_from_slice(MAGIC);
        b[6..8].copy_from_slice(&1u16.to_be_bytes());
        assert_eq!(id(&b), None);
        b[132..164].fill(0x77);
        assert_eq!(id(&b).unwrap(), sha256_hex(&[0x77; 32])[..16]);
    }

    #[test]
    fn luks1_header() {
        let mut b = vec![0u8; 4096];
        b[0..6].copy_from_slice(MAGIC);
        b[6..8].copy_from_slice(&1u16.to_be_bytes());
        b[8..11].copy_from_slice(b"aes");
        b[40..52].copy_from_slice(b"xts-plain64\0");
        b[72..78].copy_from_slice(b"sha256");
        b[104..108].copy_from_slice(&4096u32.to_be_bytes());
        b[108..112].copy_from_slice(&64u32.to_be_bytes());
        b[168..168 + U.len()].copy_from_slice(U.as_bytes());
        b[208..212].copy_from_slice(&0x00ac_71f3u32.to_be_bytes());
        b[208 + 48 * 3..212 + 48 * 3].copy_from_slice(&0x00ac_71f3u32.to_be_bytes());
        b[212..216].copy_from_slice(&6_297_752u32.to_be_bytes());
        b[212 + 48 * 3..216 + 48 * 3].copy_from_slice(&2_000_000u32.to_be_bytes());
        b[208 + 48..212 + 48].copy_from_slice(&0x0000_deadu32.to_be_bytes());
        b[212 + 48..216 + 48].copy_from_slice(&42u32.to_be_bytes());
        let c = probe(&MemSource(b.clone())).unwrap();
        assert_eq!(c.version.as_deref(), Some("1"));
        assert_eq!(c.uuid.as_deref(), Some(U));
        let d = c.details.build();
        assert_eq!(
            d.get("cipher").and_then(Value::as_str),
            Some("aes-xts-plain64")
        );
        assert_eq!(d.get("key_bits").and_then(Value::as_u64), Some(512));
        assert_eq!(
            d.get("data_offset_bytes").and_then(Value::as_u64),
            Some(4096 * 512)
        );
        assert_eq!(d.get("keyslots_active").and_then(Value::as_u64), Some(2));
        // The first active slot's (0), not an inactive one's (1) nor a later one's (3).
        assert_eq!(
            d.get("keyslot_iterations").and_then(Value::as_u64),
            Some(6_297_752)
        );
        let mut later = b.clone();
        later[208..212].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(
            probe(&MemSource(later))
                .unwrap()
                .details
                .build()
                .get("keyslot_iterations")
                .and_then(Value::as_u64),
            Some(2_000_000)
        );
        // No active slot: no figure.
        let mut none = b.clone();
        for i in 0..8 {
            none[208 + 48 * i..212 + 48 * i].copy_from_slice(&0u32.to_be_bytes());
        }
        assert_eq!(
            probe(&MemSource(none))
                .unwrap()
                .details
                .build()
                .get("keyslot_iterations"),
            None
        );
        b[7] = 3;
        assert!(probe(&MemSource(b)).is_none());
        assert!(probe(&MemSource(vec![0u8; 4096])).is_none());
    }
}
