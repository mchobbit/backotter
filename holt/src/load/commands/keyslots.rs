//! Which LUKS keyslot is the passphrase's, what it cost to open, and whether
//! the tools here, and the source's GRUB, can open what is made.

use super::Builder;
use super::cmd::Cmd;
use super::names::{num, s};
use crate::json::Value;
use crate::keyboard::grub_cryptodisk_on;
use crate::load::layout::Layout;
use crate::load::{RUN_DIR, shell_quote};
use std::collections::BTreeSet;

/// The keyslots other than PINNED, lowest first: where the keys go that
/// aren't the one crypttab's `key-slot=` names (luksFormat's key takes
/// the first: `crate::keylink`'s text names it).
pub(crate) fn other_keyslots(pinned: u64) -> impl Iterator<Item = u64> {
    (0..).filter(move |&s| s != pinned)
}

/// A LUKS cipher the partition stage tries before any disk is written
/// (`cipher_probes`), as the container's luksFormat will use it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CipherProbe {
    /// The LUKS version, 1 or 2.
    pub version: u8,
    pub cipher: String,
    /// The volume key's bits.
    pub bits: Option<u64>,
    /// LUKS2's encryption sector size (`--sector-size`).
    pub sector: Option<u64>,
}

/// The LUKS ciphers that aren't AES of LAYOUT's containers that RESTORED
/// says are on disks being restored (by the container's device name) and
/// that load makes and opens (`Builder::luks`), each once.  Not one that was
/// closed when the dump was made: load makes nothing on its partition, and
/// needs no cipher for that.  AES is every rescue kernel's (and
/// `cipher_null`, an OPAL drive's container, is no cipher to miss); another
/// (openKylin's sm4-xts-plain64, serpent, twofish, adiantum) may be missing
/// from the rescue's kernel or unusable by its cryptsetup.  The notes: a container
/// passed over, with why (a LUKS version that isn't 1 or 2; LUKS2 with
/// authenticated encryption, whose probe would need `--integrity` and a
/// dm-integrity format of its own).
pub(crate) fn non_aes_ciphers(
    layout: &Layout,
    restored: &dyn Fn(&str) -> bool,
) -> (Vec<CipherProbe>, Vec<String>) {
    // autorewritten
    let mut out: Vec<CipherProbe> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for d in crate::load::layout::all_devices(&layout.v) {
        let is_luks = |c: &&Value| c.get_str("type") == Some("crypto_LUKS");
        let Some(c) = d.get("content").filter(is_luks) else {
            continue;
        };
        let name = s(d, "name").unwrap_or_default();
        let is_opened = layout.arr(&["storage", "dm_devices"]).iter().any(|dm| {
            let dm_name = dm.get_str("name").unwrap_or_default();
            dm.str_at(&["dm", "target"]) == Some("crypt")
                && layout.slaves(dm_name).first() == Some(&name)
                && layout.random_key_crypt(dm_name).is_none()
        });
        if !is_opened || !restored(&name) {
            continue;
        }
        match cipher_probe_of(&name, c) {
            Ok(probe) => out.extend(probe.filter(|p| !out.contains(p))),
            Err(note) => notes.push(note),
        }
    }
    (out, notes)
}

/// The probe that the LUKS container on NAME (content C) needs, None for AES;
/// Err: a note of why it gets none.
fn cipher_probe_of(name: &str, c: &Value) -> Result<Option<CipherProbe>, String> {
    // autorewritten
    let version = match c.get_str("version") {
        Some("1") => 1u8,
        Some("2") | None => 2,
        Some(v) => {
            return Err(format!(
                "LUKS on {name}: version {v:?}, neither 1 nor 2: no cipher probe before the disks are written"
            ));
        }
    };
    let seg = c.at(&["segments", "0"]).unwrap_or(&Value::Null);
    let (cipher, bits, sector) = if version == 1 {
        (s(c, "cipher"), num(c, "key_bits"), None)
    } else {
        (
            s(seg, "encryption"),
            luks2_key_bits(c, &luks_passphrase_keyslot(c)),
            num(seg, "sector_size"),
        )
    };
    let needs_none =
        |x: &str| x.is_empty() || x.starts_with("aes-") || x.starts_with("cipher_null");
    let Some(cipher) = cipher.filter(|x| !needs_none(x)) else {
        return Ok(None);
    };
    if let Some(i) = seg.get_str("integrity").filter(|i| !i.is_empty()) {
        return Err(format!(
            "LUKS2 on {name}: {cipher} with integrity {i}: no cipher probe before the disks are written (it would need --integrity and a dm-integrity format of its own)"
        ));
    }
    Ok(Some(CipherProbe {
        version,
        cipher,
        bits,
        sector,
    }))
}

/// The partition stage's first steps for PROBES (`non_aes_ciphers`): a
/// throwaway container of each cipher, key and sector size made in
/// `RUN_DIR`, opened and closed, before anything is written to a disk, so
/// a rescue whose kernel or cryptsetup can't use it stops here, not after
/// wipefs.  Not `cryptsetup benchmark`: it goes through `AF_ALG` only,
/// which kernel 7.3's `af_alg_restrict` (1 by default) refuses for SM4,
/// where luksFormat and open fall back to dm-crypt
/// (docs/design/openkylin.md, "SM4 on the `BackOtter` rescue").  A close
/// that fails says so, not that the cipher is unusable.  The 17 MiB that
/// luksFormat writes (LUKS2's header and keyslots take 16) are written
/// first, so that a full /run is dd's error, not the cipher's.  Nothing for
/// an AES-only layout.
pub(crate) fn cipher_probes(probes: &[CipherProbe]) -> Vec<Cmd> {
    probes.iter().map(cipher_probe).collect()
}

fn cipher_probe(p: &CipherProbe) -> Cmd {
    // autorewritten
    let f = format!("{RUN_DIR}/cipher-probe.img");
    let n = "bko-holt-cipher-probe";
    let option =
        |name: &str, value: Option<u64>| value.map_or(String::new(), |v| format!(" --{name}={v}"));
    let ks = option("key-size", p.bits);
    let ss = option("sector-size", p.sector);
    let what = match p.bits {
        Some(b) => format!("{} ({b}-bit key)", p.cipher),
        None => p.cipher.clone(),
    };
    let q = shell_quote(&p.cipher);
    let ty = shell_quote(&format!("luks{}", p.version));
    let msg = shell_quote(&format!(
        "the rescue can't use the LUKS cipher {what} the source's container has: its kernel lacks it for dm-crypt, or its cryptsetup can't make a keyslot with it; nothing was written to a disk; restore from a rescue that has it"
    ));
    let closing = shell_quote(&format!(
        "the cipher probe's mapping {n} (LUKS cipher {what}, which works here) wouldn't close: close it (cryptsetup close {n}) and run the stage again; nothing was written to a disk"
    ));
    let script = format!(
        "f={f}; n={n}; trap 'cryptsetup close $n 2>/dev/null; rm -f $f' EXIT; cryptsetup close $n 2>/dev/null; mkdir -p -m 700 {RUN_DIR} && rm -f $f && dd if=/dev/zero of=$f bs=1M count=17 status=none && truncate -s 32M $f || exit 1; printf bko-holt-probe | cryptsetup luksFormat --batch-mode --type={ty} --cipher={q}{ks}{ss} --pbkdf=pbkdf2 --pbkdf-force-iterations=1000 --key-file=- $f && printf bko-holt-probe | cryptsetup open --key-file=- $f $n || {{ echo {msg} >&2; exit 1; }}; cryptsetup close $n || {{ echo {closing} >&2; exit 1; }}"
    );
    Cmd::new(&["sh", "-c", &script]).why(format!(
        "LUKS cipher {what}: the rescue makes, opens and closes a throwaway container with it before any disk is written"
    ))
}

/// Each keyslot of the LUKS2 content C that a token names (its id), with the
/// token's type.
fn luks_token_keyslots(c: &Value) -> Vec<(String, Option<String>)> {
    // autorewritten
    let id = |k: &Value| {
        let text = k.as_str().map(str::to_string);
        text.or_else(|| k.as_u64().map(|n| n.to_string()))
    };
    let mut named = Vec::new();
    for token in c.arr_at(&["tokens"]) {
        let ids = token.arr_at(&["keyslots"]).iter().filter_map(id);
        named.extend(ids.map(|k| (k, s(token, "type"))));
    }
    named
}

/// The LUKS2 content C's keyslots, in the dump's order.
fn luks_keyslots(c: &Value) -> impl Iterator<Item = &Value> {
    c.arr_at(&["keyslots"]).iter()
}

/// The keyslot that is the typed passphrase's for sure (the user's decision,
/// 2026-12-14): the LUKS2 content C's only one that deepin's `TOKEN` and no
/// other token names.
fn deepin_passphrase_keyslot(c: &Value) -> Option<Value> {
    // autoreviewed: original kept
    let named = luks_token_keyslots(c);
    let mut typed = luks_keyslots(c).filter(|k| {
        let id = s(k, "id");
        let mut by = named
            .iter()
            .filter(|(n, _)| Some(n) == id.as_ref())
            .map(|(_, t)| t.as_deref() == Some(crate::deepin::TOKEN))
            .peekable();
        by.peek().is_some() && by.all(|deepin| deepin)
    });
    match (typed.next(), typed.next()) {
        (Some(k), None) => Some(k.clone()),
        _ => None,
    }
}

/// The LUKS2 content C's keyslot that deepin's token says is its typed
/// passphrase's; else the first that no token names (a passphrase's or a key
/// file's, which on deepin its owner added); else Null: every one is a
/// token's, or which is the passphrase's can't be told.
pub(crate) fn luks_passphrase_keyslot(c: &Value) -> Value {
    deepin_passphrase_keyslot(c)
        .or_else(|| luks_untokened_keyslots(c).into_iter().next())
        .unwrap_or(Value::Null)
}

/// The packages whose version is GRUB's own (boot/packages.rs).  Debian's
/// `-signed` ones put their own before it ("1+2.12+9"), and anduinos-grub
/// and grub-btrfs count their own releases.
const GRUB_PACKAGES: &[&str] = &[
    "grub",
    "grub2",
    "grub-common",
    "grub2-common",
    "grub2-tools",
    "grub-pc",
    "grub-pc-bin",
    "grub-bios",
    "grub-i386-pc",
    "grub2-pc",
    "grub2-i386-pc",
    "grub-efi",
    "grub-efi-amd64",
    "grub-efi-amd64-bin",
    "grub-efi-ia32",
    "grub-efi-ia32-bin",
    "grub-efi-arm64",
    "grub-efi-arm64-bin",
    "grub-x86_64-efi",
    "grub-arm64-efi",
    "grub2-efi",
    "grub2-efi-x64",
    "grub2-efi-aa64",
    "grub2-x86_64-efi",
];

/// KEYSLOTS by their ids, in words: "keyslot 1", "keyslots 1, 2".
pub(super) fn keyslots_called(keyslots: &[Value]) -> String {
    // autoreviewed: original kept
    let ids: Vec<String> = keyslots
        .iter()
        .map(|k| s(k, "id").unwrap_or_else(|| "?".into()))
        .collect();
    format!(
        "keyslot{} {}",
        if ids.len() == 1 { "" } else { "s" },
        ids.join(", ")
    )
}

/// How many times the iterations of the keyslot whose cost a new passphrase
/// would get a key file's PBKDF2 keyslot of the same hash may have before
/// that cost is in doubt (`luks_grub_passphrase_keyslot`).  cryptsetup takes
/// a keyslot's count from a benchmark of the machine as it is just then, so
/// two made alike on one machine differ by chance (2011023 and 1923992, say):
/// that says nothing of whose they are.  (Of two hashes they differ anyhow:
/// about three times as many sha256 iterations take as long as sha512's.)
const KEY_FILE_KEYSLOT_MARGIN: u64 = 2;

/// Why a keyslot isn't taken for the passphrase's, in a note's words.
pub(super) const KEY_FILES: &str =
    "left out as a key file's (as the dump found, or crypttab's key-slot= says)";

/// PBKDF2 iterations below which a copied cost is little for a typed
/// passphrase, and worth a note when the source's may have had another
/// (a key file's argon2 one).  cryptsetup's benchmark, two seconds of
/// PBKDF2, gives millions on the farm's machines (4.4 to 7.2 million sha256
/// a second, 1.3 to 2.5 million sha512) and hundreds of thousands on one ten
/// times slower, so a count under this one is no benchmark's: somebody chose
/// it, as for a random key, which needs none (1000 is cryptsetup's least,
/// and what systemd-cryptenroll gives its own).
pub(crate) const WEAK_PASSPHRASE_ITERATIONS: u64 = 100_000;

/// The luks2 keyslots of C, the whole LUKS2 content, that may be the
/// passphrase's which GRUB asks for, and those left out as key files'.  The
/// one deepin's token names is the passphrase's, whatever else there is.
/// Else they are the ones no token names, less those VIEW
/// (`Builder::passphrase_cost_view`) hasn't, a key file's by the dump or
/// crypttab.
pub(super) fn grub_passphrase_keyslots(c: &Value, view: &Value) -> (Vec<Value>, Vec<Value>) {
    if let Some(k) = deepin_passphrase_keyslot(c) {
        return (vec![k], Vec::new());
    }
    let left = luks_untokened_keyslots(view);
    luks_untokened_keyslots(c)
        .into_iter()
        .filter(|k| s(k, "type").is_none_or(|t| t == "luks2"))
        .partition(|k| left.contains(k))
}

/// Those of KEYSLOTS whose KDF is KDF: "pbkdf2", or "argon2", either kind.
pub(super) fn keyslots_of(keyslots: &[Value], kdf: &str) -> Vec<Value> {
    keyslots
        .iter()
        .filter(|k| s(k, "kdf").is_some_and(|d| d.starts_with(kdf)))
        .cloned()
        .collect()
}

/// Why `luks_grub_passphrase_keyslot` copies no keyslot's cost.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KeyslotDoubt {
    /// The reasons, in a note's words.
    pub(super) why: Vec<String>,
    /// The hash for the new keyslot.  None for the volume key digest's,
    /// which GRUB checks whatever keyslot it opens.
    pub(super) hash: Option<String>,
    /// The first keyslot that may be the passphrase's, of any KDF, for the
    /// container's key size (`luks2_key_bits`); Null when there is none.
    pub(super) first: Value,
}

/// The keyslot whose cost and hash a new passphrase that GRUB asks for gets
/// (crypto-3): of the PBKDF2 ones that may be the passphrase's
/// (`grub_passphrase_keyslots` of C and VIEW), the one with the most
/// iterations (the first of those on a tie), which has at least the
/// passphrase's.  Or why none is copied, and the hash to benchmark with.
/// The whole rule, with its reasons: docs/design/layload.md, "Encryption".
/// ARGON2: the source's GRUB, in a note's words, when it may open argon2
/// keyslots (`Builder::grub_opens_argon2`).
pub(crate) fn luks_grub_passphrase_keyslot(
    c: &Value,
    view: &Value,
    argon2: Option<&str>,
) -> Result<Value, KeyslotDoubt> {
    // autorewritten
    let (left, key_files) = grub_passphrase_keyslots(c, view);
    let first = left.first().cloned().unwrap_or(Value::Null);
    let pbkdf2 = keyslots_of(&left, "pbkdf2");
    let Some((_, most)) = pbkdf2
        .iter()
        .enumerate()
        .max_by_key(|(i, k)| (iterations(k).unwrap_or(0), std::cmp::Reverse(*i)))
    else {
        return Err(KeyslotDoubt {
            why: vec![no_pbkdf2_keyslot(c)],
            hash: None,
            first,
        });
    };
    let (mut why, mut hash) = doubts_among(&left, &pbkdf2, most, argon2);
    if why.is_empty() {
        (why, hash) = key_files_doubts(c, &key_files, most, argon2);
    }
    if why.is_empty() {
        Ok(most.clone())
    } else {
        Err(KeyslotDoubt { why, hash, first })
    }
}

fn iterations(keyslot: &Value) -> Option<u64> {
    num(keyslot, "kdf_iterations")
}

fn kdf_hash(keyslot: &Value) -> Option<&str> {
    keyslot.get_str("kdf_hash")
}

fn hash_word(keyslot: &Value) -> String {
    kdf_hash(keyslot).unwrap_or("not recorded").to_string()
}

fn cost_word(keyslot: &Value) -> String {
    format!("{} iterations", iterations(keyslot).unwrap_or(0))
}

/// "keyslot 1".
fn keyslot_called(keyslot: &Value) -> String {
    keyslots_called(std::slice::from_ref(keyslot))
}

/// Each of KEYSLOTS with a WORD about it: "keyslot 1 (sha256), keyslot 2
/// (sha512)".
fn each(keyslots: &[Value], word: fn(&Value) -> String) -> String {
    let each: Vec<String> = keyslots
        .iter()
        .map(|k| format!("{} ({})", keyslot_called(k), word(k)))
        .collect();
    each.join(", ")
}

fn has_or_have(keyslots: &[Value]) -> &'static str {
    if keyslots.len() == 1 { "has" } else { "have" }
}

/// Why no keyslot's cost is copied where none that may be the passphrase's is
/// PBKDF2.  (An argon2 cost says nothing of PBKDF2's, whatever GRUB opens.)
fn no_pbkdf2_keyslot(c: &Value) -> String {
    // autorewritten
    let none = match deepin_passphrase_keyslot(c) {
        Some(k) => format!(
            "{}, the passphrase's as deepin's {} token says, is {}",
            keyslot_called(&k),
            crate::deepin::TOKEN,
            k.get_str("kdf").unwrap_or("of no recorded kind")
        ),
        None => "no keyslot that no token names is PBKDF2, or only one a key file opens, as the dump found or crypttab's key-slot= says".into(),
    };
    format!("the source has no PBKDF2 keyslot of the passphrase's to take the cost of ({none})")
}

/// The doubts that MOST (of PBKDF2, the PBKDF2 ones of LEFT, that with the
/// most iterations) says what the passphrase's keyslot cost, by the others
/// LEFT that may be the passphrase's; and the hash to benchmark with then.
fn doubts_among(
    left: &[Value],
    pbkdf2: &[Value],
    most: &Value,
    argon2: Option<&str>,
) -> (Vec<String>, Option<String>) {
    // autorewritten
    let mut why = Vec::new();
    let mut hash = kdf_hash(most);
    // The passphrase's may be an argon2 one, and every PBKDF2 one a key
    // file's that nothing places, by a hash GRUB may not know.
    let costly = keyslots_of(left, "argon2");
    if let Some(grub) = argon2.filter(|_| !costly.is_empty()) {
        why.push(format!(
            "the dump doesn't say which of the source's keyslots the passphrase opened: the source's GRUB ({grub}) may open argon2 ones too (2.14 and later do), so it may be {} (argon2), and {} (PBKDF2) a key file's, whose cost may be far below what a typed passphrase needs and isn't copied",
            keyslots_called(&costly),
            keyslots_called(pbkdf2)
        ));
        hash = hash.filter(|h| *h == "sha256");
    }
    // sha256 is what GRUB's install tools take a LUKS2 container to need.
    if pbkdf2.iter().any(|k| kdf_hash(k) != kdf_hash(most)) {
        let hashes: Vec<String> = pbkdf2
            .iter()
            .map(|k| format!("{} {}", keyslot_called(k), hash_word(k)))
            .collect();
        why.push(format!(
            "the source's PBKDF2 keyslots don't all have the same hash ({}), and the dump doesn't say which of them the passphrase opened: another's hash may be one GRUB can't open it with, so neither a hash nor iterations are copied",
            hashes.join(", ")
        ));
        hash = Some("sha256");
    }
    (why, hash.map(str::to_string))
}

/// The same doubts by `KEY_FILES`, the keyslots of C left out as key files':
/// MOST is one to copy, but a key file can hold the typed passphrase itself,
/// the keyslots left then being other keys', at any cost.
fn key_files_doubts(
    c: &Value,
    key_files: &[Value],
    most: &Value,
    argon2: Option<&str>,
) -> (Vec<String>, Option<String>) {
    // autorewritten
    let mut why = Vec::new();
    let mut hash = kdf_hash(most);
    let one = std::slice::from_ref(most);
    let (same, other): (Vec<Value>, Vec<Value>) = keyslots_of(key_files, "pbkdf2")
        .into_iter()
        .partition(|k| kdf_hash(k) == kdf_hash(most));
    if !other.is_empty() {
        why.push(format!(
            "{}, {KEY_FILES}, {} another hash than {}, whose cost would be copied: the key file may hold the typed passphrase itself, the iterations of two hashes don't compare, and GRUB may know only one of the two, so neither a hash nor iterations are copied",
            each(&other, hash_word),
            has_or_have(&other),
            each(one, hash_word)
        ));
        hash = Some("sha256");
    }
    let margin = iterations(most).map(|m| m.saturating_mul(KEY_FILE_KEYSLOT_MARGIN));
    let is_past_margin = |k: &Value| margin.is_some_and(|m| iterations(k).is_some_and(|n| n > m));
    let stronger: Vec<Value> = same.into_iter().filter(is_past_margin).collect();
    if !stronger.is_empty() {
        why.push(format!(
            "{}, {KEY_FILES}, {} more than twice the iterations of {}, the most of the others: the key file may hold the typed passphrase itself, and the others be other keys', whose cost may be far below what a typed passphrase needs and isn't copied",
            each(&stronger, cost_word),
            has_or_have(&stronger),
            each(one, cost_word)
        ));
    }
    let costly = keyslots_of(key_files, "argon2");
    // (The volume key digest's hash is one GRUB knows: it checked it,
    // whatever keyslot it opened.)
    let digest = luks2_digest_hash(c);
    let is_unsure = hash.is_some_and(|h| h != "sha256" && digest.as_deref() != Some(h));
    if let Some(grub) = argon2.filter(|_| is_unsure && !costly.is_empty()) {
        why.push(format!(
            "{} (argon2), {KEY_FILES}, may be the one the passphrase opened: the source's GRUB ({grub}) may open argon2 ones too (2.14 and later do), the key file may hold the typed passphrase itself, and GRUB may not know the hash of {}, whose cost would be copied, so neither a hash nor iterations are copied",
            keyslots_called(&costly),
            each(one, hash_word)
        ));
        hash = None;
    }
    (why, hash.map(str::to_string))
}

/// The same where crypttab's key file has the first keyslot, which PAST is
/// without (`Builder::past_key_file`): what the key file's cost is doesn't
/// matter.  With too few iterations for a passphrase, none is copied; nor
/// with a hash that GRUB may not know: PAST doesn't show that the key file's
/// keyslot, or a cheap one, has another, and GRUB may have opened that one.
pub(super) fn luks_grub_keyslot_past_key_file(
    past: &Value,
    argon2: Option<&str>,
) -> Result<Value, KeyslotDoubt> {
    // autorewritten
    let k = luks_grub_passphrase_keyslot(past, past, argon2)?;
    let most = format!(
        "beside crypttab's key file's keyslot, the source's PBKDF2 keyslot with the most iterations is {}",
        keyslot_called(&k)
    );
    let mut why = Vec::new();
    if let Some(n) = iterations(&k).filter(|&n| n < WEAK_PASSPHRASE_ITERATIONS) {
        why.push(format!("{most}, whose {n} are too few for a typed passphrase (under {WEAK_PASSPHRASE_ITERATIONS}) and aren't copied"));
    }
    // (The digest's hash is one GRUB knows: it checked it, whatever keyslot
    // it opened.)
    let digest = luks2_digest_hash(past);
    let is_known = kdf_hash(&k).is_some_and(|h| h == "sha256" || digest.as_deref() == Some(h));
    if !is_known {
        why.push(format!(
            "{most}, whose hash ({}) is neither sha256 nor known to be the volume key digest's: the passphrase may have opened another keyslot, and GRUB may not know this one's hash, so neither a hash nor iterations are copied",
            hash_word(&k)
        ));
    }
    if why.is_empty() {
        return Ok(k);
    }
    Err(KeyslotDoubt {
        why,
        hash: None,
        first: k,
    })
}

/// The LUKS2 content C's keyslots that no token names, in the dump's order.
fn luks_untokened_keyslots(c: &Value) -> Vec<Value> {
    let named = luks_token_keyslots(c);
    luks_keyslots(c)
        .filter(|k| s(k, "id").is_none_or(|id| !named.iter().any(|(n, _)| *n == id)))
        .cloned()
        .collect()
}

/// The key size load gives luksFormat for the LUKS2 content C, the volume
/// key's: KS's, the keyslot whose cost the new passphrase's takes, or with
/// none taken one that may be the passphrase's (`KeyslotDoubt::first`); the
/// dump's first keyslot's when KS is Null.
pub(super) fn luks2_key_bits(c: &Value, ks: &Value) -> Option<u64> {
    num(ks, "key_bits").or_else(|| c.at(&["keyslots", "0"]).and_then(|k| num(k, "key_bits")))
}

/// A hw-opal-crypt container (C, KS as `luks2_key_bits`'s) whose recorded
/// key, the cipher's and the drive's (256 bits) together, is more than the
/// cipher takes, so luksFormat refuses it: (its bits, the cipher's most, the
/// cipher).  None for one it takes (XTS's 256 bits and the drive's: made as
/// software encryption with 512), and for any other container.
pub(super) fn opal_key_too_big(c: &Value, ks: &Value) -> Option<(u64, u64, String)> {
    // autoreviewed: original kept
    let seg = c.at(&["segments", "0"])?;
    if seg.get_str("type") != Some("hw-opal-crypt") {
        return None;
    }
    // (With no cipher recorded, luksFormat's own: aes-xts-plain64.)
    let cipher = seg.get_str("encryption").unwrap_or("aes-xts-plain64");
    let max = cipher_key_max(cipher)?;
    luks2_key_bits(c, ks)
        .filter(|&k| k > max)
        .map(|k| (k, max, cipher.to_string()))
}

/// The most key bits luksFormat takes for CIPHER.  Tried on 2.7.5, 2.8.4 and
/// 2.8.9: XTS up to 512, blowfish 384, CBC and adiantum 256 and not 384 or
/// 512.  None for `cipher_null`, which takes any (1024 tried).
fn cipher_key_max(cipher: &str) -> Option<u64> {
    // autoreviewed: original kept
    if cipher.starts_with("cipher_null") {
        None
    } else if cipher.contains("xts") {
        Some(512)
    } else if cipher.starts_with("blowfish") {
        Some(448)
    } else {
        Some(256)
    }
}

/// The requirements of the LUKS2 content C's header (config.requirements)
/// that decide whether a kept one can be written back: those for which every
/// cryptsetup refuses it, and those for which some do
/// (`Builder::kept_requirements`).
pub(crate) fn kept_header_requirements(c: &Value) -> (Vec<String>, Vec<String>) {
    c.arr_at(&["config_requirements", "mandatory"])
        .iter()
        .map(|r| r.as_str().map_or_else(|| r.compact(), str::to_string))
        .filter(|r| r != "online-reencrypt-v2")
        .partition(|r| matches!(r.as_str(), "offline-reencrypt" | "opal"))
}

/// Whether the LUKS2 content C has inline integrity: the requirement
/// `inline-hw-tags`, cryptsetup 2.8's: the tags in the drive's own metadata,
/// with no dm-integrity device, which load refuses, under it.
pub(super) fn inline_integrity(c: &Value) -> bool {
    let required = c.arr_at(&["config_requirements", "mandatory"]);
    required
        .iter()
        .any(|r| r.as_str() == Some("inline-hw-tags"))
}

/// A container with inline integrity (C, KS as `luks2_key_bits`'s) that
/// luksFormat without --integrity, all load runs, refuses: why, None when it
/// takes it (`luks_integrity_dropped` says so then), and for any other
/// container.  Tried on 2.7.5, 2.8.4
/// and 2.8.9: a key with the integrity's in it past the cipher's (XTS's 512
/// bits and hmac-sha256's 256), and a cipher with a random IV (aes-gcm-random,
/// aegis128-random, aes-xts-random), whatever its key.
pub(super) fn inline_integrity_refused(c: &Value, ks: &Value) -> Option<String> {
    // autoreviewed: original kept
    if !inline_integrity(c) {
        return None;
    }
    let seg = c.at(&["segments", "0"])?;
    let cipher = seg.get_str("encryption").unwrap_or("aes-xts-plain64");
    if cipher.ends_with("-random") {
        return Some(format!("its cipher, {cipher}, works only with integrity"));
    }
    let bits = luks2_key_bits(c, ks)?;
    (bits > cipher_key_max(cipher)?)
        .then(|| format!("its recorded key, {bits} bits, has the integrity's key in it and is more than {cipher} takes"))
}

/// The hash of the LUKS2 content C's volume key digest.
fn luks2_digest_hash(c: &Value) -> Option<String> {
    c.str_at(&["digest_hashes", "0"]).map(str::to_string)
}

/// The PBKDF arguments that give a new LUKS2 keyslot the cost of the
/// source's keyslot KS (no benchmark): an unlock takes what it took there,
/// and needs no more memory than it did.  `--hash` is PBKDF2's hash, or else
/// (argon2) the volume key digest's: one --hash sets both.
pub(crate) fn luks2_keyslot_cost(c: &Value, ks: &Value) -> Vec<String> {
    // autorewritten
    let rounds = num(ks, "kdf_time").or_else(|| iterations(ks));
    let hash = s(ks, "kdf_hash").or_else(|| luks2_digest_hash(c));
    [
        s(ks, "kdf").map(|k| format!("--pbkdf={k}")),
        num(ks, "kdf_memory").map(|m| format!("--pbkdf-memory={m}")),
        num(ks, "kdf_cpus").map(|n| format!("--pbkdf-parallel={n}")),
        rounds.map(|n| format!("--pbkdf-force-iterations={n}")),
        hash.map(|h| format!("--hash={h}")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The PBKDF arguments for the restored key file's keyslot
/// (`restored_key_files`' luksAddKey) on the LUKS header C (VERSION): the
/// source's cost, not a benchmark of the machine load runs on, whose RAM
/// may be far more than the restored machine's (an argon2 keyslot that asks
/// for more memory than the machine has fails to open at boot: emergency
/// mode).  LUKS2: crypttab's `key-slot=` keyslot PIN where the dump has it;
/// else, of the keyslots no token names, the one asking for the least
/// memory (the first of those on a tie): the dump can't say which is the
/// key file's, and that one asks for no more than the key file's did, which
/// opened on the source.  None when every keyslot is a token's, or for
/// LUKS1 (PBKDF2 only, which takes no memory; the dump keeps only the
/// first keyslot's iterations).  None given: cryptsetup benchmarks, as
/// before.
pub(crate) fn key_file_keyslot_cost(c: &Value, version: &str, pin: Option<u64>) -> Vec<String> {
    // autorewritten
    if version == "1" {
        return Vec::new();
    }
    let pinned = pin.and_then(|n| {
        let id = n.to_string();
        luks_keyslots(c)
            .find(|k| k.get_str("id") == Some(id.as_str()))
            .cloned()
    });
    // (Of those with the least memory, `min_by_key` gives the first.)
    let least_memory = || {
        let all = luks_untokened_keyslots(c).into_iter();
        all.min_by_key(|k| num(k, "kdf_memory").unwrap_or(0))
    };
    pinned
        .or_else(least_memory)
        .filter(|k| k.get_str("kdf").is_some())
        .map(|k| luks2_keyslot_cost(c, &k))
        .unwrap_or_default()
}

impl Builder<'_> {
    /// Whether GRUB reads /boot through the device-mapper device NAME: the
    /// loader is GRUB, the dump's /etc/default/grub has
    /// `GRUB_ENABLE_CRYPTODISK` on, and the file system of /boot (of /, with
    /// no /boot of its own) sits on NAME, at any depth (LVM on LUKS, every
    /// device of a multi-device btrfs).  A stale /etc/default/grub under
    /// another loader (systemd-boot, rEFInd, Limine) doesn't count, nor a
    /// /boot mount whose device isn't recorded (not judged by /'s instead).
    pub(super) fn grub_reads_boot_through(&self, name: &str) -> bool {
        self.cryptodisk_boot_device()
            .is_some_and(|dev| self.reaches(dev, name))
    }

    /// The source device of the file system of /boot (of /, with no /boot of
    /// its own), where GRUB reads it from encrypted disks
    /// (`grub_reads_boot_through`).
    fn cryptodisk_boot_device(&self) -> Option<String> {
        // autorewritten
        let cryptodisk = ["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"];
        if self.layout.str_at(&["boot", "loader", "name"]) != Some("grub")
            || !self.layout.str_at(&cryptodisk).is_some_and(grub_cryptodisk_on)
        {
            return None;
        }
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let mount = |at: &str| mounts.iter().find(|m| m.get_str("target") == Some(at));
        s(mount("/boot").or_else(|| mount("/"))?, "device")
    }

    /// The source's GRUB's version, in a note's words, when it may open
    /// argon2 keyslots (crypto-3); None when it opens none.  GRUB does from
    /// 2.14 on (2.13 was only its development version).  Its packages'
    /// versions say, and `LoaderInfo`, the running GRUB's, may say a later one.
    /// `LoaderInfo` alone doesn't rule it out: a 2.12 with argon2 patched in
    /// (the AUR's grub-improved-luks2-git, a package the dump doesn't
    /// record) is a 2.12 there too.  Known limit: such a build under a
    /// package name the dump records, or not in the system at all
    /// (Libreboot's, in flash), can't be told from the release.
    pub(super) fn grub_opens_argon2(&self) -> Option<String> {
        // autoreviewed: original kept
        let packaged: Vec<&str> = GRUB_PACKAGES
            .iter()
            .filter_map(|p| self.layout.str_at(&["boot", "packages", p]))
            .collect();
        if packaged.is_empty() {
            return Some("its version isn't in the dump".into());
        }
        let ran = self
            .layout
            .str_at(&["boot", "efi", "loader_interface", "loader_info"])
            .and_then(|i| i.strip_prefix("GRUB "));
        packaged
            .into_iter()
            .chain(ran)
            .find(|v| crate::load::reformat::package_version(v).is_none_or(|n| n >= (2, 13)))
            .map(str::to_string)
    }

    /// The UUIDs of the LUKS containers GRUB reads /boot through (as
    /// `grub_reads_boot_through`: `GRUB_ENABLE_CRYPTODISK=y`, the file
    /// system of /boot, else of /, at any depth), in the order found.
    fn boot_luks_uuids(&self) -> Vec<String> {
        // autorewritten
        let mut uuids = Vec::new();
        let mut todo: Vec<String> = self.cryptodisk_boot_device().into_iter().collect();
        let mut seen = BTreeSet::new();
        while let Some(d) = todo.pop() {
            if !seen.insert(d.clone()) {
                continue;
            }
            let content = self.layout.content(&d);
            let luks = content.filter(|c| c.get_str("type") == Some("crypto_LUKS"));
            let uuid = luks.and_then(|c| s(c, "uuid"));
            uuids.extend(uuid.filter(|u| !uuids.contains(u)));
            todo.extend(self.layout.slaves(&d));
        }
        uuids
    }

    /// `OpenMandriva` (docs/design/openmandriva.md, "Boot"): with /boot inside
    /// a LUKS container GRUB reads (`boot_luks_uuids`), the grubx64.efi
    /// grub2-install has just written, LOADER (the rescue system's path;
    /// SHOWN, its path on the ESP), must open it: grub2-install embeds
    /// `cryptomount -u` with the container's UUID (without its dashes, as
    /// grub-probe gives it; with them, as older GRUBs did), which load made
    /// again with the source's.
    /// The boot stage stops here when it doesn't, rather than leave a
    /// machine that stops in grub rescue.  None without such a container.
    pub(super) fn cryptomount_check(&self, loader: &str, shown: &str) -> Option<Cmd> {
        // autorewritten
        let uuids = self.boot_luks_uuids();
        let q = shell_quote(loader);
        let checks: Vec<String> = uuids
            .iter()
            .filter(|u| u.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
            .map(|u| {
                let msg = format!("{loader}: no `cryptomount -u {u}` in it: GRUB couldn't open /boot's LUKS container");
                format!(
                    "grep -aqiE 'cryptomount -u ({}|{u})' {q} || {{ printf '%s\\n' {} >&2; exit 1; }}",
                    u.replace('-', ""),
                    shell_quote(&msg)
                )
            })
            .collect();
        if checks.is_empty() {
            return None;
        }
        Some(Cmd::new(&["sh", "-c", &checks.join("; ")]).why(format!(
            "OpenMandriva: /boot is inside LUKS {}: the new {shown} must open it (its embedded cryptomount -u)",
            uuids.join(", ")
        )))
    }

    /// Whether the source device DEV sits on the device-mapper device NAME,
    /// at any depth (or is it): LVM on LUKS, every device of a
    /// multi-device btrfs.
    pub(super) fn reaches(&self, dev: String, name: &str) -> bool {
        // autorewritten
        let mut todo = vec![dev];
        let mut seen = BTreeSet::new();
        while let Some(d) = todo.pop() {
            if d == name {
                return true;
            }
            if !seen.insert(d.clone()) {
                continue;
            }
            todo.extend(self.layout.slaves(&d));
            // A btrfs over several devices: GRUB reads them all (the mount
            // records one).
            if let Some(fs) = self.btrfs_fs_on(&d) {
                let devices = fs.arr_at(&["devices"]).iter();
                todo.extend(devices.filter_map(Value::as_str).map(str::to_string));
            }
        }
        false
    }
}
