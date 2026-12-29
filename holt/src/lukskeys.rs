//! Key files that open a LUKS container though crypttab doesn't name them
//! (docs/design/linuxlite.md, "The key file's key slot"; layload.md,
//! "Keys follow the original system").  Calamares's luksbootkeyfile
//! writes `/crypto_keyfile.bin` and adds it to every LUKS volume with
//! `cryptsetup luksAddKey`, a key slot beside the passphrase's, while its
//! crypttab may say `none` (Linux Lite 8.2's).  Nothing at boot reads the
//! file there, but the source had the slot, and a restore that makes the
//! container with the passphrase only loses it: the restored file then
//! opens nothing.
//!
//! dump can't tell that from the files: whether a file is a key of the
//! container is only known by trying it.  So the dump tries each
//! candidate with `cryptsetup open --test-passphrase` (no mapping is made)
//! on a private copy of the header (`crate::lukscopy`: on the source itself
//! cryptsetup would repair a damaged header copy), and records in the LUKS
//! device's content which file opened which key slot
//! (`content.key_files`: `key_file`, `slot`, and for LUKS1 that slot's
//! PBKDF2 `iterations`, read from the header).  load adds the restored
//! file's slot back from that record only (`load::lukskeys`), never from
//! a guess.
//!
//! Where crypttab names a key file, load adds its slot by itself, and the
//! dump tries that one file on that one container, for the slot's number
//! and cost alone (`content.crypttab_key_file`, the same three fields; one
//! object): load otherwise takes the cheapest slot's cost.  LUKS1's has
//! `other_iterations` too where that slot is the first active one, whose
//! cost the header's record has: the next one's that clevis doesn't hold and
//! that isn't too cheap for a passphrase, which is the passphrase's as far
//! as the dump can tell.  Not tried, so
//! nothing recorded and load's rule as it was: a file that isn't plain
//! (below), one crypttab reads a part of (`keyfile-offset=`,
//! `keyfile-size=`), a test that costs too much (`affordable`), and those
//! left once the tests have taken `TESTS_LIMIT` (a warning names them).
//!
//! A container crypttab gives no key and OpenRC's dmcrypt does
//! (/etc/conf.d/dmcrypt, `storage.dmcrypt`; docs/design/gentoo-finish.md,
//! GF6a) is load's to key as crypttab's is, so its key file is tried and
//! recorded so too, on the same terms and in the same field.  The
//! candidates below are tried there as well: one of them may be the
//! passphrase (`gentoo-luks`: the bytes of crypttab's key file for the
//! root), so the dump knows of both slots.  LUKS1's record of the header
//! has the first active slot's cost only: where that is the key file's,
//! `other_iterations` is the passphrase's slot's, as far as the tests tell
//! (`other_iterations`).
//!
//! The candidates for `key_files` are tried on the other containers: those
//! no crypttab line names a key for (its key field `none`, `-` or empty, or
//! no line).  They are
//! `/crypto_keyfile.bin`, mkinitcpio's encrypt-hook file
//! (`boot.initramfs.encrypt_key`), dracut's `install_items` key file
//! (`boot.initramfs.dracut_key`: `rd.luks.key=`'s path, which needn't be
//! /crypto_keyfile.bin), and the key files crypttab names for
//! other containers: each an absolute path in the system's tree (not under
//! /dev, /proc, /sys or /run, not systemd's path:device form), a regular
//! file of at most 8 MiB (cryptsetup's default key-file limit), with no
//! symbolic link on its way, written plainly (no `//` or `/./`).  Nothing
//! is tried under --sysroot (no command runs) or without root, nor on a
//! LUKS2 device whose tokens the dump hasn't.
//!
//! One test, one answer (`test_key`): `cryptsetup open --test-passphrase
//! --verbose --key-file=FILE` (with `--disable-external-tokens` where a
//! token of the LUKS2 header holds a key slot: systemd-tpm2's could open
//! it by itself).  Exit 0 naming a key slot no token holds: the file opens
//! that slot (naming none: it opens the container, the slot unknown).  A
//! token's slot, or exit 2 ("No key available"): not a key of it, nothing
//! recorded.  Anything else (another exit, the time limit) is a dump
//! warning: unknown, and nothing recorded.  Each key file is tried on a
//! device once: `boot.initramfs.dracut_key.opens`
//! (`crate::keyboard::dracut_key`)
//! takes the record's answer where the record tried dracut's key file on
//! the container, and tries it itself only where the record didn't, by
//! the same test and on the same terms: a plain file (`plain_file`, else
//! null and a warning, nothing run), root, commands run.  Which
//! containers it leaves out for a crypttab key is load's rule
//! (`crate::load::layout::crypttab_line`: the line named as the open
//! mapping, or `UUID=`), not the record's (the line's device, resolved):
//! a container a line names by its path (`/dev/vda2`) has no key from
//! crypttab as load reads it, and `opens` answers for it.

use crate::json::{Obj, Value};
use crate::sys::Sys;
use std::time::{Duration, Instant};

/// Calamares's luksbootkeyfile key file.
pub(crate) const CALAMARES_KEY_FILE: &str = "/crypto_keyfile.bin";

/// cryptsetup's default largest key file (`--keyfile-size`'s default
/// limit, 8 MiB): a larger one isn't a key file it reads whole.
const KEY_FILE_MAX: u64 = 8 << 20;

/// Whether the absolute path K is written in its one plain form: no empty
/// component (`//`, a trailing `/`), no `.` or `..`.  The boot stage's
/// check of the restored file (`bko-holt key-path --expect`,
/// `crate::keylink`) compares the path as text with the one it resolves to,
/// so `/./crypto_keyfile.bin` would never match.
pub(crate) fn normal_path(k: &str) -> bool {
    k.strip_prefix('/')
        .is_some_and(|path| path.split('/').all(|part| !matches!(part, "" | "." | "..")))
}

/// Whether K names a file a restore brings back: an absolute path, no
/// `..`, not systemd's path:device form, not under /dev, /proc, /sys or
/// /run (load's `restorable_key_file`, the same rule), written in its
/// one plain form (`normal_path`).
fn restorable(k: &str) -> bool {
    crate::load::commands::restorable_key_file(k) && normal_path(k)
}

/// Whether K, in SYS's tree, is a regular file of 1 byte to `KEY_FILE_MAX`
/// with no symbolic link anywhere on its path (neither it nor a directory
/// above it): what cryptsetup reads is then the file the backup has.
pub(crate) fn plain_file(sys: &Sys, k: &str) -> bool {
    // autorewritten
    if !restorable(k) {
        return false;
    }
    let path = sys.p(k);
    let regular = std::fs::symlink_metadata(&path)
        .is_ok_and(|m| m.is_file() && (1..=KEY_FILE_MAX).contains(&m.len()));
    if !regular {
        return false;
    }
    // With a link above it, the path resolves to another one.  So does one
    // in the upper layer of /etc's overlay (`Sys::p`): never plain.
    let root = std::fs::canonicalize(sys.root()).unwrap_or_else(|_| sys.root().to_path_buf());
    let as_written = root.join(k.trim_start_matches('/'));
    std::fs::canonicalize(&path).is_ok_and(|resolved| resolved == as_written)
}

/// The key slots LUKS1 has.
const LUKS1_SLOTS: u64 = 8;

/// The key slots a LUKS2 header can have (cryptsetup's
/// `LUKS2_KEYSLOTS_MAX`).
const LUKS2_SLOTS: u64 = 32;

/// How many key slots LUKS VERSION ("1" or "2") has.
pub(crate) fn slots_of(version: &str) -> u64 {
    if version == "1" {
        LUKS1_SLOTS
    } else {
        LUKS2_SLOTS
    }
}

/// The key slot cryptsetup's `--verbose` output says opened: its
/// "Key slot N unlocked." line.  None when there is none (a cryptsetup
/// that doesn't say).
pub(crate) fn unlocked_slot(out: &str) -> Option<u64> {
    out.lines().find_map(|line| {
        line.trim()
            .strip_prefix("Key slot ")?
            .strip_suffix(" unlocked.")?
            .parse()
            .ok()
    })
}

/// The LUKS2 key slots a token holds (systemd-tpm2's, -fido2's, clevis's):
/// a file opening one would be a token's key, never a key file's.
pub(crate) fn token_slots(c: &Value) -> Vec<u64> {
    // autorewritten
    let mut held = Vec::new();
    for token in c.get_arr("tokens").into_iter().flatten() {
        for slot in token.get_arr("keyslots").into_iter().flatten() {
            // LUKS2's JSON has the slot's number as a string.
            let text = || slot.as_str()?.parse().ok();
            held.extend(slot.as_u64().or_else(text));
        }
    }
    held
}

/// LUKS1 key slot N's PBKDF2 iterations, from the header on NODE: None
/// unless the slot is active there.
fn luks1_iterations(sys: &Sys, node: &str, n: u64) -> Option<u64> {
    // autorewritten
    use crate::bytes::{ByteSource, be32, sub};
    const ACTIVE: u32 = 0x00ac_71f3;
    if n >= LUKS1_SLOTS {
        return None;
    }
    let header = sys.open_dev(node)?.read_exact_at(0, 4096)?;
    if sub(&header, 0, 6) != b"LUKS\xba\xbe" {
        return None;
    }
    // The slots' records, 48 bytes each: the state, then the iterations.
    let at = 208 + 48 * usize::try_from(n).ok()?;
    (be32(&header, at) == ACTIVE).then(|| u64::from(be32(&header, at + 4)))
}

/// Where the key file's slot N is the first active one of the LUKS1 header
/// on NODE, whose cost is the content's `keyslot_iterations`: the PBKDF2
/// iterations of the slot that is the passphrase's as far as the dump can
/// tell, of the other active ones the first that no key file opened (FOUND,
/// the `key_files` entries), else the first.  None when N is the only one,
/// and when another comes before it: `keyslot_iterations` isn't the key
/// file's then, and stays the passphrase's, as without a key file (a slot
/// that no key file opened may be anyone's, and cost far less).  HELD:
/// slots that aren't a passphrase's, never taken.
fn other_iterations(sys: &Sys, node: &str, n: u64, found: &[Value], held: &[u64]) -> Option<u64> {
    // autorewritten
    // Each with its iterations.
    let mut others: Vec<(u64, u64)> = (0..LUKS1_SLOTS)
        .filter(|&slot| slot != n)
        .filter_map(|slot| Some((slot, luks1_iterations(sys, node, slot)?)))
        .collect();
    // Before HELD's are left out: one of those can be the first, too.
    if others.first().is_some_and(|&(slot, _)| slot < n) {
        return None;
    }
    others.retain(|(slot, _)| !held.contains(slot));
    let opened = |slot: u64| found.iter().any(|e| e.get_u64("slot") == Some(slot));
    others
        .iter()
        .find(|&&(slot, _)| !opened(slot))
        .or(others.first())
        .map(|&(_, iterations)| iterations)
}

/// Whether ITERATIONS of PBKDF2 are too few for a typed passphrase, as a
/// random key's are, and so not the cost to take for it past a key file's
/// slot: under `WEAK_PASSPHRASE_ITERATIONS`, unless FILE, the iterations of
/// the key file's own, are fewer still.
pub(crate) fn too_cheap(iterations: u64, file: Option<u64>) -> bool {
    iterations < crate::load::commands::WEAK_PASSPHRASE_ITERATIONS
        && file.is_none_or(|file| file >= iterations)
}

/// For crypttab's key file in slot N of the LUKS1 header on NODE:
/// `other_iterations`, but of no slot that clevis holds, nor one too cheap
/// for a passphrase (`too_cheap`).
fn past_key_file(sys: &Sys, node: &str, n: u64) -> Option<u64> {
    let file = luks1_iterations(sys, node, n);
    let mut held = clevis_slots(sys, node)?;
    for slot in 0..LUKS1_SLOTS {
        if luks1_iterations(sys, node, slot).is_some_and(|i| too_cheap(i, file)) {
            held.push(slot);
        }
    }
    other_iterations(sys, node, n, &[], &held)
}

/// The slots that clevis holds in the LUKS1 header on NODE (luksmeta, in
/// the gap before the data): random keys, at a cost too low for a
/// passphrase.  None when the header can't be read.
fn clevis_slots(sys: &Sys, node: &str) -> Option<Vec<u64>> {
    // autorewritten
    use crate::bytes::{ByteSource, be32};
    const MOST: usize = 16 << 20;
    let dev = sys.open_dev(node)?;
    // Where the data starts, in sectors.
    let data = be32(&dev.read_exact_at(0, 4096)?, 104);
    let gap_end = usize::try_from(u64::from(data) * 512).ok()?.min(MOST);
    let slots = crate::source::parse::luksmeta_clevis(&dev.read_exact_at(0, gap_end)?);
    let slots = slots.unwrap_or_default();
    Some(slots.iter().filter_map(|slot| slot.parse().ok()).collect())
}

/// What `test_key` found of a key file on a LUKS device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyTest {
    /// cryptsetup's exit 0, opening the key slot it named, which no token
    /// holds (None: it named none, on a header where no token holds a key
    /// slot).
    Opens(Option<u64>),
    /// Exit 0 naming no key slot (always None), on a header where a token
    /// holds one: the record takes it as opened, its slot unknown;
    /// `dracut_key.opens` doesn't.
    Unsaid(Option<u64>),
    /// Exit 0, opening this key slot, which a token holds.
    Token(u64),
    /// Exit 2, "No key available with this passphrase": not a key of it.
    NotKey,
    /// Anything else: not known, and a dump warning says why.
    Unknown,
}

/// How `test_key` knows a device again: its node with the links on its
/// way followed (/dev/disk/by-uuid/U and /dev/vda2 are one), in the tree.
fn device_id(sys: &Sys, node: &str) -> String {
    let root = std::fs::canonicalize(sys.root()).unwrap_or_else(|_| sys.root().to_path_buf());
    let device = std::fs::canonicalize(sys.p(node)).ok();
    let in_tree = device.as_deref().and_then(|d| d.strip_prefix(&root).ok());
    in_tree.map_or_else(|| node.to_string(), |d| format!("/{}", d.display()))
}

/// Whether the key file K opens the LUKS VERSION ("1" or "2") device ON,
/// whose header (`content`, or the probe's details) is HEADER: cryptsetup's
/// test on a private copy (`crate::lukscopy`), run once per key file and
/// device (`Sys::key_test` keeps the answer; `record` and
/// `crate::keyboard::dracut_key` both ask).  The caller has checked the
/// dump runs commands, as root.
pub(crate) fn test_key(
    sys: &Sys,
    k: &str,
    on: &crate::lukscopy::Header<'_>,
    version: &str,
    header: &Value,
) -> KeyTest {
    let else_ = "a restore gives it no key slot";
    test_key_for(sys, k, on, version, header, else_)
}

/// `test_key`, a warning of it saying what the restore does then: ELSE.
fn test_key_for(
    sys: &Sys,
    k: &str,
    on: &crate::lukscopy::Header<'_>,
    version: &str,
    header: &Value,
    else_: &str,
) -> KeyTest {
    // autorewritten
    kept_test(sys, k, on.node()).unwrap_or_else(|| {
        let answer = test_key_once(sys, k, on, version, header, else_);
        sys.keep_key_test((k.to_string(), device_id(sys, on.node())), answer);
        answer
    })
}

/// `test_key`'s answer for the key file K on the device NODE, when it has
/// tried them: no header read, no cryptsetup run.
pub(crate) fn kept_test(sys: &Sys, k: &str, node: &str) -> Option<KeyTest> {
    sys.key_test(&(k.to_string(), device_id(sys, node)))
}

/// `test_key`'s one cryptsetup test.
fn test_key_once(
    sys: &Sys,
    k: &str,
    on: &crate::lukscopy::Header<'_>,
    version: &str,
    header: &Value,
    else_: &str,
) -> KeyTest {
    // autorewritten
    let node = on.node();
    let untested = |why: &str| {
        sys.warn(format!("{node}: the key file {k} wasn't tested, so whether it is a key of the container isn't known, and {else_}: {why}"));
        KeyTest::Unknown
    };
    // Any failure but "not a key" (no memory for an argon2 slot, a
    // cryptsetup without --disable-external-tokens, the time limit) leaves
    // it unknown, and the restore then gives it no slot: said.
    let undecided = |how: &str| {
        sys.warn(format!("{node}: cryptsetup's test of the key file {k} {how}: whether it is a key of the container isn't known, and {else_}"));
        KeyTest::Unknown
    };

    let luks2 = version != "1";
    if luks2 && header.get_arr("tokens").is_none() {
        return untested("the LUKS2 header's tokens weren't read");
    }
    let held = token_slots(header);
    let tokened = luks2 && !held.is_empty();
    let key_file = format!("--key-file={k}");
    let test = |on: &str| {
        let mut args = vec!["open", "--test-passphrase", "--verbose", &key_file];
        // A token (systemd-tpm2's) could open it by itself, with
        // no word of the key file: external tokens are left out.
        if tokened {
            args.push("--disable-external-tokens");
        }
        args.push(on);
        sys.run_code("cryptsetup", &args)
    };
    // Exit 2 is an answer too: "No key available with this passphrase".
    let failed = |r: &Option<(String, i32)>| matches!(r, Some((_, exit)) if !matches!(exit, 0 | 2));

    match on.run(test, failed) {
        Err(why) => untested(&why),
        Ok(None) => undecided("didn't finish"),
        Ok(Some((_, 2))) => KeyTest::NotKey,
        Ok(Some((said, 0))) => match unlocked_slot(&said).filter(|&n| n < slots_of(version)) {
            Some(n) if held.contains(&n) => KeyTest::Token(n),
            None if tokened => KeyTest::Unsaid(None),
            slot => KeyTest::Opens(slot),
        },
        Ok(Some((_, exit))) => undecided(&format!("failed (exit {exit})")),
    }
}

/// How long the dump's key tests may take, all containers together, before
/// crypttab's key files are tried no more (`record`).
const TESTS_LIMIT: Duration = Duration::from_secs(30);

/// Whether one test of a key file on the LUKS container of CONTENT is worth
/// its cost to the running system: cryptsetup tries the key slots in turn,
/// each about as long as an unlock (some 2 s) and, argon2, with the slot's
/// own memory (1 GiB, usually).  So: at most four slots no token holds, one
/// at least, and twice the memory of the largest is available.
fn affordable(sys: &Sys, version: &str, content: &Value) -> bool {
    // autoreviewed: original kept
    let (open, memory) = if version == "1" {
        (content.get_u64_lenient("keyslots_active"), 0)
    } else {
        let held = token_slots(content);
        let slots = content
            .get("keyslots")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        let open = slots
            .clone()
            .filter(|k| k.get_u64_lenient("id").is_some_and(|i| !held.contains(&i)))
            .count();
        (
            Some(open as u64),
            slots
                .filter_map(|k| k.get_u64_lenient("kdf_memory"))
                .max()
                .unwrap_or(0),
        )
    };
    open.is_some_and(|n| (1..=4).contains(&n))
        && crate::load::kernelfs::available_kib(sys).is_none_or(|kib| kib / 2 >= memory)
}

/// A line of crypttab, or an entry of OpenRC's dmcrypt, as `record` reads it.
struct Line {
    /// Its device, by kernel name.
    to: Option<String>,
    key: Option<String>,
    /// The key file is read whole.
    whole: bool,
}

impl Line {
    /// The entries of `storage.crypttab`.
    fn crypttab(v: &Value) -> Vec<Line> {
        Self::all(v, |e| {
            !e.get("options")
                .map(Value::compact)
                .is_some_and(|o| o.contains("keyfile-offset=") || o.contains("keyfile-size="))
        })
    }

    /// The entries of `storage.dmcrypt`: without those with a detached
    /// header or a loop file, which load refuses.  `options=` are
    /// cryptsetup's own (`-l` is --keyfile-size).
    fn dmcrypt(v: &Value) -> Vec<Line> {
        // autoreviewed: original kept
        let list = v
            .get("entries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        let made = list
            .filter(|e| e.get_str("header").is_none() && e.get_str("loop_file").is_none())
            .cloned()
            .collect();
        Self::all(&Value::Arr(made), |e| {
            !e.get_str("cryptsetup_options").is_some_and(|o| {
                o.split_whitespace()
                    .any(|w| w.starts_with("-l") || w.starts_with("--keyfile-"))
            })
        })
    }

    fn all(v: &Value, whole: impl Fn(&Value) -> bool) -> Vec<Line> {
        // autoreviewed: original kept
        v.as_array()
            .into_iter()
            .flatten()
            .map(|e| Line {
                to: e.get_str("resolves_to").map(str::to_string),
                key: e.get_str("key_file").map(str::to_string),
                whole: whole(e),
            })
            .collect()
    }

    /// The first of LINES that gives the device NAME a key: the key, and
    /// whether it is read whole.
    fn key_of<'a>(lines: &'a [Line], name: &str) -> Option<(&'a str, bool)> {
        lines
            .iter()
            .filter(|l| l.to.as_deref() == Some(name))
            .find_map(|l| Some((l.key.as_deref()?, l.whole)))
    }
}

/// Records the key files of the LUKS devices of SECTIONS (the dump's disks
/// with their partitions, md and dm devices).  Where a CRYPTTAB line (the
/// dump's `storage.crypttab`) gives one, or else an entry of DMCRYPT (its
/// `storage.dmcrypt`): `content.crypttab_key_file`, the slot that file
/// opens.  Where no crypttab line does: `content.key_files`, the candidates
/// (`/crypto_keyfile.bin`, INITRAMFS_KEYS (mkinitcpio's encrypt-hook file
/// and dracut's `install_items` one, `rd.luks.key=`'s path among them),
/// crypttab's other key files) that open it (`test_key`), each with the
/// key slot it opened.
pub(crate) fn record(
    sys: &Sys,
    sections: &mut [&mut Vec<Value>],
    crypttab: &Value,
    dmcrypt: &Value,
    initramfs_keys: &[String],
) {
    // autoreviewed: original kept
    record_within(
        sys,
        sections,
        crypttab,
        dmcrypt,
        initramfs_keys,
        TESTS_LIMIT,
    );
}

/// `record`, with LIMIT for `TESTS_LIMIT`.
fn record_within(
    sys: &Sys,
    sections: &mut [&mut Vec<Value>],
    crypttab: &Value,
    dmcrypt: &Value,
    initramfs_keys: &[String],
    limit: Duration,
) {
    // autoreviewed: original kept
    if !sys.privileged || !sys.runs_commands() {
        return;
    }
    let tab = Line::crypttab(crypttab);
    let openrc = Line::dmcrypt(dmcrypt);
    let mut candidates: Vec<String> = std::iter::once(CALAMARES_KEY_FILE.to_string())
        .chain(initramfs_keys.iter().cloned())
        .chain(tab.iter().filter_map(|l| l.key.clone()))
        .filter(|k| plain_file(sys, k))
        .collect();
    candidates.sort();
    candidates.dedup();
    if candidates.is_empty()
        && !openrc
            .iter()
            .any(|l| l.key.as_deref().is_some_and(|k| plain_file(sys, k)))
    {
        return;
    }
    let entry = |k: &str, slot: Option<u64>, version: &str, node: &str| {
        let mut e = Obj::new().set("key_file", k).set("slot", slot);
        if version == "1" {
            e.put_some(
                "iterations",
                slot.and_then(|n| luks1_iterations(sys, node, n)),
            );
        }
        e.build()
    };
    let mut spent = Duration::ZERO;
    // The devices whose own key file there was no time for: crypttab's,
    // dmcrypt's.
    let mut late: [Vec<String>; 2] = Default::default();
    let mut each = |d: &mut Value| {
        let Some(name) = d.get("name").and_then(Value::as_str).map(str::to_string) else {
            return;
        };
        let Some(c) = d.get("content") else {
            return;
        };
        if c.get("type").and_then(Value::as_str) != Some("crypto_LUKS") {
            return;
        }
        let version = c
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("2")
            .to_string();
        // LUKS2 without its tokens in the dump: which slots a token
        // holds isn't known, and a token could open a slot by itself
        // (systemd-tpm2's) while the test reads as the file's.  Not tried.
        if version != "1" && c.get("tokens").and_then(Value::as_array).is_none() {
            return;
        }
        let node = d
            .get("path")
            .and_then(Value::as_str)
            .map_or_else(|| format!("/dev/{name}"), str::to_string);
        // The slot its own key file K opens, the one crypttab or dmcrypt
        // (LATE's index) gives it.
        let mut own_slot = |k: &str, whole: bool, by: usize| {
            if !(whole
                && plain_file(sys, k)
                && sys.installed("cryptsetup")
                && affordable(sys, &version, c))
            {
                return None;
            }
            if spent >= limit {
                late[by].push(node.clone());
                return None;
            }
            let start = Instant::now();
            let else_ = "its key slot may come back with another number and cost";
            let on = crate::lukscopy::Header::new(sys, &node);
            let tested = test_key_for(sys, k, &on, &version, c, else_);
            spent += start.elapsed();
            match tested {
                KeyTest::Opens(n) => n,
                _ => None,
            }
        };
        // crypttab gives it a key (a file, or a keyctl name): load's own
        // key steps cover it, and only which slot the file opens is asked.
        if let Some((k, whole)) = Line::key_of(&tab, &name) {
            if let Some(n) = own_slot(k, whole, 0) {
                let mut e = entry(k, Some(n), &version, &node);
                if version == "1" {
                    if let Some(i) = past_key_file(sys, &node, n) {
                        e.put("other_iterations", i);
                    }
                }
                if let Some(c) = d.get_mut("content") {
                    c.put("crypttab_key_file", e);
                }
            }
            return;
        }
        // dmcrypt does: asked too, and the candidates tried still.
        let own =
            Line::key_of(&openrc, &name).and_then(|(k, whole)| Some((k, own_slot(k, whole, 1)?)));
        let start = Instant::now();
        let header = crate::lukscopy::Header::new(sys, &node);
        let mut found = Vec::new();
        for k in &candidates {
            let (KeyTest::Opens(slot) | KeyTest::Unsaid(slot)) =
                test_key(sys, k, &header, &version, c)
            else {
                continue;
            };
            found.push(entry(k, slot, &version, &node));
        }
        spent += start.elapsed();
        if let Some((k, n)) = own {
            let mut e = entry(k, Some(n), &version, &node);
            if version == "1" {
                if let Some(i) = other_iterations(sys, &node, n, &found, &[]) {
                    e.put("other_iterations", i);
                }
            }
            if let Some(c) = d.get_mut("content") {
                c.put("crypttab_key_file", e);
            }
        }
        if !found.is_empty() {
            if let Some(c) = d.get_mut("content") {
                c.put("key_files", Value::Arr(found));
            }
        }
    };
    for sect in sections.iter_mut() {
        for d in sect.iter_mut() {
            each(d);
            if let Some(parts) = d.get_mut("partitions").and_then(Value::as_array_mut) {
                for p in parts {
                    each(p);
                }
            }
        }
    }
    for (whose, late) in ["crypttab's", "/etc/conf.d/dmcrypt's"]
        .iter()
        .zip(&late)
        .filter(|(_, l)| !l.is_empty())
    {
        sys.warn(format!("{whose} key file wasn't tried on {}: the tests before took {} s or more; its key slot there may come back with another number and cost", late.join(", "), limit.as_secs()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lukscopy::{Header, fake_node, sample_device};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;
    use std::os::unix::fs::symlink;

    /// crypttab's key file, or dmcrypt's, in most tests.
    const X: &str = "/etc/keys/x.key";
    const ROOT: &str = "/etc/keys/root.key";
    const FIRST_SLOT: &str = "Key slot 0 unlocked.\nCommand successful.\n";
    const SECOND_SLOT: &str = "Key slot 1 unlocked.\nCommand successful.\n";
    const NO_SLOT: &str = "Command successful.\n";

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap()
    }

    /// A tree with the containers' device files, LUKS1 headers without an
    /// active key slot, and the key files KEYS.
    fn tree(name: &str, keys: &[&str]) -> Tree {
        // autorewritten
        let t = Tree::new(name);
        for d in ["vda2", "vda3"] {
            t.file(&format!("/dev/{d}"), sample_device());
        }
        for k in keys {
            t.file(k, "notforthedump");
        }
        t.file("/proc/meminfo", "MemAvailable:    4000000 kB\n");
        t
    }

    /// A LUKS1 device with these key slots active: their numbers and
    /// iterations.
    fn luks1_device(slots: &[(usize, u32)]) -> Vec<u8> {
        let mut h = sample_device();
        h.resize(16384, 0);
        for (i, iterations) in slots {
            let at = 208 + 48 * i;
            h[at..at + 4].copy_from_slice(&0x00ac_71f3_u32.to_be_bytes());
            h[at + 4..at + 8].copy_from_slice(&iterations.to_be_bytes());
        }
        h
    }

    /// The dump's entry of /dev/NAME, a LUKS VERSION container, MORE among
    /// its content.
    fn luks(name: &str, version: &str, more: &str) -> Value {
        json(&format!(
            r#"{{"name":"{name}","path":"/dev/{name}","content":{{"type":"crypto_LUKS","version":"{version}"{more}}}}}"#
        ))
    }

    /// LUKS1, with so many active key slots.
    fn luks1(name: &str, active: usize) -> Value {
        luks(name, "1", &format!(r#","keyslots_active":{active}"#))
    }

    /// LUKS2, with TOKENS and these key slots: their ids, and their KDF's
    /// memory in KiB.
    fn luks2(name: &str, tokens: &str, slots: &[(u32, u64)]) -> Value {
        // autorewritten
        let slots: Vec<String> = slots
            .iter()
            .map(|(id, memory)| format!(r#"{{"id":"{id}","kdf_memory":{memory}}}"#))
            .collect();
        let slots = slots.join(",");
        luks(
            name,
            "2",
            &format!(r#","tokens":{tokens},"keyslots":[{slots}]"#),
        )
    }

    /// A token that holds SLOTS.
    fn token(slots: &str) -> String {
        format!(r#"[{{"id":"0","type":"systemd-tpm2","keyslots":{slots}}}]"#)
    }

    /// `storage.crypttab`: the device of each line and its key.
    fn tab(lines: &[(&str, Option<&str>)]) -> Value {
        let line = |(to, k): &(&str, Option<&str>)| {
            let line = Obj::new().set("resolves_to", *to).set("key_file", *k);
            line.build()
        };
        Value::Arr(lines.iter().map(line).collect())
    }

    /// `storage.dmcrypt` with an entry that gives /dev/D the key file K,
    /// MORE among its fields.
    fn openrc(d: &str, k: &str, more: &str) -> Value {
        json(&format!(
            r#"{{"entries":[{{"name":"cryptdata","type":"target","key_file":"{k}","resolves_to":"{d}"{more}}}],"other_lines":[]}}"#
        ))
    }

    /// cryptsetup's test of the key file K for /dev/D: on the private copy
    /// of its header.
    fn test_of(k: &str, d: &str) -> String {
        let node = format!("/dev/{d}");
        let on = fake_node(&node);
        format!("cryptsetup open --test-passphrase --verbose --key-file={k} {on}")
    }

    /// The same where a token holds a key slot.
    fn guarded(k: &str, d: &str) -> String {
        test_of(k, d).replace(
            &format!("--key-file={k} "),
            &format!("--key-file={k} --disable-external-tokens "),
        )
    }

    /// What a `record` did.
    struct Done {
        disk: Value,
        calls: Vec<String>,
        warnings: Vec<String>,
    }

    impl Done {
        /// The I-th partition's `content.crypttab_key_file`.
        fn own(&self, i: &str) -> Option<String> {
            self.field(i, "crypttab_key_file")
        }

        /// Its `content.key_files`.
        fn key_files(&self, i: &str) -> Option<String> {
            self.field(i, "key_files")
        }

        fn field(&self, i: &str, name: &str) -> Option<String> {
            let field = self.disk.at(&["partitions", i, "content", name]);
            field.map(Value::compact)
        }

        /// Nothing was run, recorded or said.
        fn nothing(&self) -> bool {
            let said = self.disk.compact();
            self.calls.is_empty()
                && self.warnings.is_empty()
                && !said.contains("key_file\"")
                && !said.contains("key_files\"")
        }
    }

    /// The disk with the partitions PARTS after RECORD.
    fn recorded(parts: &[Value], record: impl FnOnce(&mut Vec<Value>)) -> Value {
        let disk = Obj::new().set("name", "vda");
        let mut disks = vec![disk.set("partitions", Value::Arr(parts.to_vec())).build()];
        record(&mut disks);
        disks.remove(0)
    }

    /// RECORD as root, in the tree T, with cryptsetup's answers in R.
    fn run(
        t: &Tree,
        r: FakeRunner,
        parts: &[Value],
        record: impl FnOnce(&Sys, &mut Vec<Value>),
    ) -> Done {
        // autorewritten
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        Done {
            disk: recorded(parts, |disks| record(&sys, disks)),
            calls: calls.take(),
            warnings: sys.warnings(),
        }
    }

    fn dump(t: &Tree, r: FakeRunner, parts: &[Value], crypttab: &Value, dmcrypt: &Value) -> Done {
        run(t, r, parts, |sys, disks| {
            record(sys, &mut [disks], crypttab, dmcrypt, &[]);
        })
    }

    /// `dump`, with LIMIT for the time the tests may take.
    fn dump_within(
        limit: Duration,
        t: &Tree,
        r: FakeRunner,
        parts: &[Value],
        crypttab: &Value,
        dmcrypt: &Value,
    ) -> Done {
        // autorewritten
        run(t, r, parts, |sys, disks| {
            record_within(sys, &mut [disks], crypttab, dmcrypt, &[], limit);
        })
    }

    #[test]
    fn normal_path_is_the_plain_form() {
        // autorewritten
        for k in [CALAMARES_KEY_FILE, X, "/...", "/.x"] {
            assert!(normal_path(k), "{k}");
        }
        for k in [
            "//crypto_keyfile.bin",
            "/./crypto_keyfile.bin",
            "/etc//x",
            "/etc/keys/",
            "/etc/../x",
            "/etc/.",
            "/etc/..",
            "crypto_keyfile.bin",
            "/",
            "",
        ] {
            assert!(!normal_path(k), "{k}");
        }
    }

    /// Of 1 byte to 8 MiB, with no link on its way, and where a restore
    /// brings it back.
    #[test]
    fn a_plain_file_is_what_the_backup_has() {
        // autorewritten
        const MAX: usize = 8 << 20;
        let t = Tree::new("lukskeys-plain");
        t.file("/k/1", "1").file("/k/max", vec![0; MAX]);
        t.file("/k/0", "").file("/k/over", vec![0; MAX + 1]);
        for k in ["/k/a:LABEL=b", "/dev/k", "/proc/k", "/sys/k", "/run/k"] {
            t.file(k, "1");
        }
        symlink("1", t.p("/k/link")).unwrap();
        symlink("k", t.p("/dirlink")).unwrap();
        // A link above the tree is no link in it.
        let above = Tree::new("lukskeys-plain-above");
        symlink(t.root(), above.p("/root")).unwrap();
        for root in [t.root().to_path_buf(), above.p("/root")] {
            let sys = Sys::new(root, Box::new(FakeRunner::default()), true);
            for k in ["/k/1", "/k/max"] {
                assert!(plain_file(&sys, k), "{k}");
            }
            for k in [
                "/k/0",
                "/k/over",
                "/k/link",
                "/dirlink/1",
                "/k",
                "/k/gone",
                "/k//1",
                "/k/./1",
                "/k/../k/1",
                "k/1",
                "/k/a:LABEL=b",
                "/dev/k",
                "/proc/k",
                "/sys/k",
                "/run/k",
            ] {
                assert!(!plain_file(&sys, k), "{k}");
            }
        }
    }

    #[test]
    fn unlocked_slot_reads_verbose_output() {
        // autorewritten
        for (out, slot) in [
            (SECOND_SLOT, Some(1)),
            (
                "No usable token is available.\nKey slot 0 unlocked.\n",
                Some(0),
            ),
            ("  Key slot 12 unlocked. \r\n", Some(12)),
            // The first line that says one.
            ("Key slot 2 unlocked.\nKey slot 1 unlocked.\n", Some(2)),
            ("Key slot x unlocked.\nKey slot 1 unlocked.\n", Some(1)),
            (NO_SLOT, None),
            ("Key slot x unlocked.\n", None),
            ("Key slot -1 unlocked.\n", None),
            ("Key slot  1 unlocked.\n", None),
            ("Key slot 1 unlocked\n", None),
            ("Key slot 1 is not active.\n", None),
            ("", None),
        ] {
            assert_eq!(unlocked_slot(out), slot, "{out:?}");
        }
    }

    #[test]
    fn slots_a_header_has() {
        assert_eq!(["1", "2", ""].map(slots_of), [8, 32, 32]);
    }

    /// Numbers, and strings as in LUKS2's own JSON; anything else is passed
    /// over.
    #[test]
    fn token_slots_of_odd_headers() {
        let odd = r#"{"tokens":[{"keyslots":["3",1]},7,{},{"keyslots":"5"},
            {"keyslots":["0x4","",-1,1.5,null,["6"],"3"]},{"keyslots":["0"]}]}"#;
        assert_eq!(token_slots(&json(odd)), [3, 1, 3, 0]);
        for none in ["null", "{}", r#"{"tokens":null}"#, r#"{"tokens":{}}"#] {
            assert!(token_slots(&json(none)).is_empty(), "{none}");
        }
    }

    #[test]
    fn too_cheap_for_a_passphrase() {
        // autorewritten
        for (iterations, file, cheap) in [
            (99_999, None, true),
            (100_000, None, false),
            (99_999, Some(500_000), true),
            (100_000, Some(500_000), false),
            // As few as the key file's own, or more.
            (1000, Some(1000), true),
            (1001, Some(1000), false),
        ] {
            assert_eq!(too_cheap(iterations, file), cheap, "{iterations} {file:?}");
        }
    }

    /// `test_key`'s answer for the output OUT, on a header with TOKENS.
    fn answer(out: &str, version: &str, tokens: &str) -> KeyTest {
        // autorewritten
        let t = tree("lukskeys-answer", &[]);
        let r = FakeRunner::default()
            .with(&test_of(X, "vda2"), out)
            .with(&guarded(X, "vda2"), out);
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let on = Header::new(&sys, "/dev/vda2");
        let header = json(&format!(r#"{{"tokens":{tokens}}}"#));
        let got = test_key(&sys, X, &on, version, &header);
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        let ran = calls.take();
        // External tokens are kept out where one could open the container.
        let guard = version != "1" && tokens.contains(r#"keyslots":[""#);
        let test = if guard { guarded } else { test_of };
        assert_eq!(ran, [test(X, "vda2")]);
        got
    }

    #[test]
    fn what_cryptsetups_success_says() {
        // autorewritten
        let held = &token(r#"["1"]"#);
        for (out, version, tokens, want) in [
            (SECOND_SLOT, "2", "[]", KeyTest::Opens(Some(1))),
            (NO_SLOT, "2", "[]", KeyTest::Opens(None)),
            (NO_SLOT, "2", &token("[]"), KeyTest::Opens(None)),
            (FIRST_SLOT, "2", held, KeyTest::Opens(Some(0))),
            (SECOND_SLOT, "2", held, KeyTest::Token(1)),
            (NO_SLOT, "2", held, KeyTest::Unsaid(None)),
            // LUKS1 has no tokens: its test needs no guard.
            (SECOND_SLOT, "1", "null", KeyTest::Opens(Some(1))),
            (NO_SLOT, "1", held, KeyTest::Opens(None)),
            (SECOND_SLOT, "1", held, KeyTest::Token(1)),
            // A slot the header can't have is none named.
            ("Key slot 7 unlocked.", "1", "[]", KeyTest::Opens(Some(7))),
            ("Key slot 8 unlocked.", "1", "[]", KeyTest::Opens(None)),
            ("Key slot 31 unlocked.", "2", "[]", KeyTest::Opens(Some(31))),
            ("Key slot 32 unlocked.", "2", "[]", KeyTest::Opens(None)),
            ("Key slot 32 unlocked.", "2", held, KeyTest::Unsaid(None)),
        ] {
            assert_eq!(answer(out, version, tokens), want, "{out:?} {tokens}");
        }
    }

    /// Without a success: what is said, and that each key file is tried on
    /// a device once, by whatever path it is named.
    #[test]
    fn what_cryptsetups_failure_says() {
        // autorewritten
        let on_source = test_of(X, "vda2").replace(fake_node("/dev/vda2"), "/dev/vda2");
        let exits = |code| {
            FakeRunner::default()
                .exits(&test_of(X, "vda2"), code)
                .exits(&on_source, code)
        };
        let test_said = "/dev/vda2: cryptsetup's test of the key file /etc/keys/x.key";
        let then =
            "whether it is a key of the container isn't known, and a restore gives it no key slot";
        let none = "{}";
        let read = r#"{"tokens":[]}"#;
        for (r, header, want, warning) in [
            (exits(2), read, KeyTest::NotKey, None),
            (
                exits(1),
                read,
                KeyTest::Unknown,
                Some(format!("{test_said} failed (exit 1): {then}")),
            ),
            (
                FakeRunner::default(),
                read,
                KeyTest::Unknown,
                Some(format!("{test_said} didn't finish: {then}")),
            ),
            (
                exits(2),
                none,
                KeyTest::Unknown,
                Some(format!(
                    "/dev/vda2: the key file /etc/keys/x.key wasn't tested, so {then}: the LUKS2 header's tokens weren't read"
                )),
            ),
        ] {
            let t = tree("lukskeys-failure", &[]);
            t.dir("/dev/disk/by-uuid");
            symlink("../../vda2", t.p("/dev/disk/by-uuid/U")).unwrap();
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            assert_eq!(kept_test(&sys, X, "/dev/vda2"), None);
            let ask = |node: &str| test_key(&sys, X, &Header::new(&sys, node), "2", &json(header));
            assert_eq!(ask("/dev/vda2"), want);
            let ran = calls.borrow().len();
            assert_eq!(ask("/dev/disk/by-uuid/U"), want);
            assert_eq!(calls.borrow().len(), ran);
            assert_eq!(kept_test(&sys, X, "/dev/disk/by-uuid/U"), Some(want));
            assert_eq!(kept_test(&sys, X, "/dev/vda3"), None);
            assert_eq!(kept_test(&sys, ROOT, "/dev/vda2"), None);
            assert_eq!(sys.warnings(), Vec::from_iter(warning));
            // Two devices that aren't there aren't one.
            assert_eq!(ask("/dev/gone"), KeyTest::Unknown);
            assert_eq!(kept_test(&sys, X, "/dev/gone"), Some(KeyTest::Unknown));
            assert_eq!(kept_test(&sys, X, "/dev/lost"), None);
        }
    }

    /// Where cryptsetup fails on the copy, the source itself is tried; not
    /// after its two answers, nor when it doesn't finish.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_test_is_tried_on_the_source() {
        // autorewritten
        let on_copy = test_of(X, "vda2");
        let on_source = on_copy.replace(fake_node("/dev/vda2"), "/dev/vda2");
        for (code, want, ran) in [
            (Some(1), KeyTest::Opens(Some(1)), 2),
            (Some(2), KeyTest::NotKey, 1),
            (None, KeyTest::Unknown, 1),
        ] {
            let t = tree("lukskeys-source", &[]);
            let mut r = FakeRunner::default().with(&on_source, SECOND_SLOT);
            if let Some(code) = code {
                r = r.exits(&on_copy, code);
            }
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let on = Header::new(&sys, "/dev/vda2");
            assert_eq!(test_key(&sys, X, &on, "1", &Value::Null), want);
            let both = [on_copy.clone(), on_source.clone()];
            assert_eq!(*calls.borrow(), both[..ran]);
        }
    }

    /// Tried on a private copy of the header, which cryptsetup may write to,
    /// never on the source (`crate::lukscopy`).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_key_is_tried_on_a_copy() {
        // autorewritten
        struct Opens;
        impl crate::sys::Runner for Opens {
            fn run(&self, _: &str, args: &[&str]) -> Option<String> {
                let on = args.last()?;
                assert!(on.starts_with("/proc/"), "{args:?}");
                std::fs::write(on, b"repaired").ok()?;
                Some(SECOND_SLOT.into())
            }
        }
        let t = Tree::new("lukskeys-copy");
        t.file(CALAMARES_KEY_FILE, "key");
        t.file("/dev/vda2", vec![3u8; 70_000]);
        let sys = Sys::new(t.root(), Box::new(Opens), true);
        let disk = recorded(&[luks2("vda2", "[]", &[])], |disks| {
            record(&sys, &mut [disks], &Value::Null, &Value::Null, &[]);
        });
        let found = disk.at(&["partitions", "0", "content", "key_files"]);
        assert_eq!(
            found.map(Value::compact).as_deref(),
            Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":1}]"#)
        );
        assert!(std::fs::read(t.p("/dev/vda2")).unwrap() == vec![3u8; 70_000]);
    }

    /// The Linux Lite shape: crypttab `none` on both, the key file in slot
    /// 1 of each; recorded on each, with the slot.
    #[test]
    fn records_the_slot_a_key_file_opens() {
        // autorewritten
        let t = tree("lukskeys-record", &[CALAMARES_KEY_FILE]);
        let r = FakeRunner::default()
            .with(&test_of(CALAMARES_KEY_FILE, "vda2"), SECOND_SLOT)
            .with(&test_of(CALAMARES_KEY_FILE, "vda3"), SECOND_SLOT);
        let parts = [luks2("vda2", "[]", &[]), luks2("vda3", "[]", &[])];
        let none = tab(&[("vda2", None), ("vda3", None)]);
        let got = dump(&t, r, &parts, &none, &Value::Null);
        for i in ["0", "1"] {
            assert_eq!(
                got.key_files(i).as_deref(),
                Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":1}]"#)
            );
            assert_eq!(got.own(i), None);
        }
        assert_eq!(got.calls.len(), 2, "{:?}", got.calls);
        assert!(!got.disk.compact().contains("notforthedump"));
    }

    /// A file that opens nothing (exit 2) isn't recorded; nor is one whose
    /// test fails (exit 1: no memory for argon2, an old cryptsetup) or
    /// doesn't finish, with a warning.
    #[test]
    fn a_key_file_that_opens_nothing_isnt_recorded() {
        // autorewritten
        let t = tree("lukskeys-none", &[CALAMARES_KEY_FILE]);
        let test = test_of(CALAMARES_KEY_FILE, "vda2");
        let try_with = |r| dump(&t, r, &[luks("vda2", "1", "")], &Value::Null, &Value::Null);
        let got = try_with(FakeRunner::default().exits(&test, 2));
        assert_eq!((got.key_files("0"), got.warnings), (None, vec![]));
        for r in [FakeRunner::default().exits(&test, 1), FakeRunner::default()] {
            let got = try_with(r);
            assert_eq!(got.key_files("0"), None);
            let warned = &got.warnings;
            assert!(
                warned.len() == 1
                    && warned[0].starts_with(
                        "/dev/vda2: cryptsetup's test of the key file /crypto_keyfile.bin "
                    )
                    && warned[0].ends_with("and a restore gives it no key slot"),
                "{warned:?}"
            );
        }
    }

    /// A token's slot (systemd-tpm2 opened it, not the file) is left out.
    /// Beside a token, a success that names no slot is recorded, the slot
    /// unknown.
    #[test]
    fn a_tokens_slot_is_not_the_key_files() {
        // autorewritten
        let t = tree("lukskeys-token", &[CALAMARES_KEY_FILE]);
        let part = luks2("vda2", &token(r#"["0"]"#), &[]);
        for (out, want) in [
            (FIRST_SLOT, None),
            (
                NO_SLOT,
                Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":null}]"#),
            ),
        ] {
            let r = FakeRunner::default().with(&guarded(CALAMARES_KEY_FILE, "vda2"), out);
            let part = std::slice::from_ref(&part);
            let got = dump(&t, r, part, &Value::Null, &Value::Null);
            assert_eq!(got.key_files("0").as_deref(), want);
            assert_eq!(got.calls.len(), 1);
            assert!(got.warnings.is_empty(), "{:?}", got.warnings);
        }
    }

    /// A LUKS2 token that holds no key slot is no token here (`token_slots`
    /// empty): the test runs without `--disable-external-tokens`, and a
    /// success naming no slot opens the container, the slot unknown, as on
    /// a header with no token.  The record keeps it (slot null).
    #[test]
    fn token_holding_no_slot_is_no_guard() {
        // autorewritten
        let t = tree("lukskeys-slotless-token", &[CALAMARES_KEY_FILE]);
        let test = test_of(CALAMARES_KEY_FILE, "vda2");
        let got = dump(
            &t,
            FakeRunner::default().with(&test, NO_SLOT),
            &[luks2("vda2", &token("[]"), &[])],
            &tab(&[("vda2", None)]),
            &Value::Null,
        );
        assert_eq!(
            got.key_files("0").as_deref(),
            Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":null}]"#)
        );
        assert_eq!(got.calls, [test]);
        assert!(got.warnings.is_empty(), "{:?}", got.warnings);
    }

    /// Not root, or --sysroot: nothing runs.
    #[test]
    fn only_root_on_a_running_system_tries_keys() {
        // autorewritten
        let t = tree("lukskeys-user", &[CALAMARES_KEY_FILE]);
        let r = FakeRunner::default().with(&test_of(CALAMARES_KEY_FILE, "vda2"), FIRST_SLOT);
        let calls = r.calls.clone();
        for sys in [
            Sys::new(t.root(), Box::new(r), false),
            Sys::sysroot(t.root(), true),
        ] {
            let disk = recorded(&[luks("vda2", "1", "")], |disks| {
                record(&sys, &mut [disks], &Value::Null, &Value::Null, &[]);
            });
            assert!(!disk.compact().contains("key_files"));
            assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        }
        assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
    }

    /// Not tried: a LUKS2 container whose tokens the dump hasn't (one could
    /// open it by itself), something that is no LUKS container, a device
    /// without a name.
    #[test]
    fn only_a_container_the_dump_knows_is_tried() {
        // autorewritten
        let t = tree("lukskeys-unknown", &[CALAMARES_KEY_FILE]);
        for part in [
            luks("vda2", "2", r#","tokens":null"#),
            luks("vda2", "2", ""),
            json(r#"{"name":"vda2","path":"/dev/vda2","content":{"type":"crypto_LUKS"}}"#),
            json(r#"{"name":"vda2","path":"/dev/vda2","content":{"type":"ext4","tokens":[]}}"#),
            json(r#"{"name":"vda2","path":"/dev/vda2","content":null}"#),
            json(r#"{"path":"/dev/vda2","content":{"type":"crypto_LUKS","version":"1"}}"#),
        ] {
            let r = FakeRunner::default().with(&test_of(CALAMARES_KEY_FILE, "vda2"), FIRST_SLOT);
            let part = &[part];
            assert!(dump(&t, r, part, &Value::Null, &Value::Null).nothing());
        }
    }

    /// No key file, or a link in its place or on its way: nothing tried.
    #[test]
    fn a_missing_empty_or_linked_key_file_is_not_tried() {
        // autorewritten
        for setup in ["nofile", "link", "dirlink", "empty"] {
            let t = tree(&format!("lukskeys-{setup}"), &[]);
            match setup {
                "link" => {
                    t.file("/etc/k.bin", "key");
                    symlink("/etc/k.bin", t.p(CALAMARES_KEY_FILE)).unwrap();
                }
                "dirlink" => {
                    t.file("/real/k.bin", "key");
                    symlink(t.p("/real"), t.p("/keys")).unwrap();
                }
                "empty" => {
                    t.file(CALAMARES_KEY_FILE, "");
                }
                _ => {}
            }
            let r = FakeRunner::default()
                .with(&test_of(CALAMARES_KEY_FILE, "vda2"), FIRST_SLOT)
                .with(&test_of("/keys/k.bin", "vda2"), FIRST_SLOT);
            // /keys/k.bin is crypttab's for another container, reached
            // through a link.
            let other = tab(&[("vda9", Some("/keys/k.bin"))]);
            let got = dump(&t, r, &[luks("vda2", "1", "")], &other, &Value::Null);
            assert!(got.nothing(), "{setup}: {:?}", got.calls);
        }
    }

    /// The candidates: `/crypto_keyfile.bin`, the initramfs's and crypttab's
    /// for other containers, each tried once, in the order of their names.
    /// On a whole disk too, without a path or a version (LUKS2) in the
    /// dump, and in every section.
    #[test]
    fn every_candidate_is_tried_on_every_container() {
        // autorewritten
        let t = tree("lukskeys-candidates", &["/a", CALAMARES_KEY_FILE, X]);
        let keys = ["/a", CALAMARES_KEY_FILE, X];
        let mut r = FakeRunner::default();
        for d in ["vda2", "vda3"] {
            r = r
                .with(&test_of("/a", d), SECOND_SLOT)
                .with(&test_of(X, d), FIRST_SLOT)
                .exits(&test_of(CALAMARES_KEY_FILE, d), 2);
        }
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let content = r#""content":{"type":"crypto_LUKS","tokens":[]}"#;
        let mut disks = vec![json(&format!(r#"{{"name":"vda2",{content}}}"#))];
        let mut dm = vec![json(&format!(
            r#"{{"name":"dm-0","path":"/dev/vda3",{content}}}"#
        ))];
        record(
            &sys,
            &mut [&mut disks, &mut dm],
            &tab(&[("vda9", Some(X)), ("vda8", Some(X))]),
            &Value::Null,
            &[X, "/gone", "/a"].map(str::to_string),
        );
        for d in [&disks[0], &dm[0]] {
            assert_eq!(
                d.at(&["content", "key_files"]).unwrap().compact(),
                r#"[{"key_file":"/a","slot":1},{"key_file":"/etc/keys/x.key","slot":0}]"#
            );
        }
        let tests = ["vda2", "vda3"].map(|d| keys.map(|k| test_of(k, d)));
        assert_eq!(*calls.borrow(), tests.concat());
    }

    /// Another container's crypttab key file is a candidate too; with no
    /// "Key slot" line the slot is null.  Written otherwise (`//`, `/./`) it
    /// isn't tried, since the boot stage's check compares the path as text.
    #[test]
    fn other_crypttab_key_file_and_unknown_slot() {
        // autorewritten
        let t = tree("lukskeys-other", &["/etc/keys/home.key"]);
        for (k, want) in [
            (
                "/etc/keys/home.key",
                Some(r#"[{"key_file":"/etc/keys/home.key","slot":null}]"#),
            ),
            ("//etc/keys/home.key", None),
            ("/etc/./keys/home.key", None),
        ] {
            let got = dump(
                &t,
                FakeRunner::default().with(&test_of(k, "vda2"), NO_SLOT),
                &[luks2("vda2", "[]", &[])],
                &tab(&[("vda2", None), ("vda3", Some(k))]),
                &Value::Null,
            );
            assert_eq!(got.key_files("0").as_deref(), want, "{k}");
            assert_eq!(got.calls.len(), usize::from(want.is_some()), "{k}");
        }
    }

    /// A crypttab line giving a device a key (by its device, resolved):
    /// the record tries no other file there; a line with no key: tried.
    #[test]
    fn crypttab_keyed_devices_are_not_tried() {
        // autorewritten
        let t = tree("lukskeys-keyed", &[CALAMARES_KEY_FILE]);
        let test = test_of(CALAMARES_KEY_FILE, "vda3");
        let got = dump(
            &t,
            FakeRunner::default().with(&test, SECOND_SLOT),
            &[luks1("vda2", 1), luks1("vda3", 1)],
            &tab(&[("vda2", None), ("vda2", Some(ROOT)), ("vda3", None)]),
            &openrc("vda2", CALAMARES_KEY_FILE, ""),
        );
        assert_eq!(got.calls, [test]);
        assert_eq!((got.own("0"), got.key_files("0")), (None, None));
    }

    /// crypttab's key file is tried on its own container alone, once, and
    /// the slot it opens recorded (LUKS1: with its iterations): two
    /// containers with one key file.  No other candidate is tried there, and
    /// nothing of the file itself is kept.
    #[test]
    fn records_the_slot_crypttabs_key_file_opens() {
        // autorewritten
        let t = tree("lukskeys-tab", &[X, CALAMARES_KEY_FILE]);
        t.file("/dev/vda2", luks1_device(&[(1, 1_000_000)]));
        let r = FakeRunner::default()
            .with(&test_of(X, "vda2"), SECOND_SLOT)
            .with(&test_of(X, "vda3"), SECOND_SLOT);
        let two = luks2("vda3", "[]", &[(0, 1_048_576), (1, 0)]);
        let keyed = tab(&[("vda2", Some(X)), ("vda3", Some(X))]);
        let got = dump(&t, r, &[luks1("vda2", 2), two], &keyed, &Value::Null);
        assert_eq!(
            got.own("0").as_deref(),
            Some(r#"{"key_file":"/etc/keys/x.key","slot":1,"iterations":1000000}"#)
        );
        assert_eq!(
            got.own("1").as_deref(),
            Some(r#"{"key_file":"/etc/keys/x.key","slot":1}"#)
        );
        assert_eq!((got.key_files("0"), got.key_files("1")), (None, None));
        assert_eq!(got.calls, [test_of(X, "vda2"), test_of(X, "vda3")]);
        assert!(got.warnings.is_empty(), "{:?}", got.warnings);
        assert!(!got.disk.compact().contains("notforthedump"));
    }

    /// What is no record of crypttab's key file: it opens nothing, its test
    /// fails (a warning), a token's slot, no slot named beside a token's.
    #[test]
    fn crypttabs_key_file_without_a_slot_of_its_own() {
        // autorewritten
        let t = tree("lukskeys-tab-none", &[X]);
        let keyed = tab(&[("vda3", Some(X))]);
        let free = luks2("vda3", "[]", &[(0, 1_048_576), (1, 0)]);
        let held = luks2("vda3", &token(r#"["1"]"#), &[(0, 1000), (1, 0)]);
        let r = FakeRunner::default;
        let (test, guarded) = (test_of(X, "vda3"), guarded(X, "vda3"));
        for (part, r) in [
            (&free, r().exits(&test, 2)),
            (&free, r().with(&test, NO_SLOT)),
            (&held, r().with(&guarded, SECOND_SLOT)),
            (&held, r().with(&guarded, NO_SLOT)),
        ] {
            let got = dump(&t, r, std::slice::from_ref(part), &keyed, &Value::Null);
            assert_eq!((got.own("0"), got.key_files("0")), (None, None));
            assert_eq!(got.calls.len(), 1);
            assert!(got.warnings.is_empty(), "{:?}", got.warnings);
        }
        let got = dump(&t, r().exits(&test, 1), &[free], &keyed, &Value::Null);
        assert_eq!((got.own("0"), got.key_files("0")), (None, None));
        let warned = &got.warnings;
        assert!(
            warned.len() == 1
                && warned[0].ends_with(
                    "isn't known, and its key slot may come back with another number and cost"
                ),
            "{warned:?}"
        );
    }

    /// Which containers are worth a test of their own key file
    /// (`affordable`): one slot to four that no token holds, and memory for
    /// two of the largest (`tree` has 4000000 KiB).
    #[test]
    fn a_test_that_costs_too_much_is_not_run() {
        // autorewritten
        let t = tree("lukskeys-cost", &[X]);
        let keyed = tab(&[("vda2", Some(X))]);
        let cheap = |n: u32| -> Vec<(u32, u64)> { (0..n).map(|id| (id, 0)).collect() };
        let held = &token(r#"["0"]"#);
        for (tries, part) in [
            (false, luks("vda2", "1", "")),
            (false, luks1("vda2", 0)),
            (true, luks1("vda2", 1)),
            (true, luks1("vda2", 4)),
            (false, luks1("vda2", 5)),
            (false, luks2("vda2", "[]", &[])),
            (true, luks2("vda2", "[]", &cheap(4))),
            (false, luks2("vda2", "[]", &cheap(5))),
            (true, luks2("vda2", held, &cheap(5))),
            (false, luks2("vda2", held, &cheap(1))),
            (true, luks2("vda2", "[]", &[(0, 2_000_000), (1, 0)])),
            (false, luks2("vda2", "[]", &[(0, 0), (1, 2_000_001)])),
            // A token's slot too: cryptsetup may try it.
            (false, luks2("vda2", held, &[(0, 2_000_001), (1, 0)])),
        ] {
            let r = FakeRunner::default()
                .with(&test_of(X, "vda2"), "Key slot 3 unlocked.")
                .with(&guarded(X, "vda2"), "Key slot 3 unlocked.");
            let got = dump(&t, r, std::slice::from_ref(&part), &keyed, &Value::Null);
            assert_eq!(got.own("0").is_some(), tries, "{}", part.compact());
            assert!(tries || got.nothing(), "{:?}", got.calls);
        }
        // How much memory there is isn't known: tried.
        std::fs::remove_file(t.p("/proc/meminfo")).unwrap();
        let r = FakeRunner::default().with(&test_of(X, "vda2"), FIRST_SLOT);
        let big = luks2("vda2", "[]", &[(0, 2_000_001)]);
        assert!(dump(&t, r, &[big], &keyed, &Value::Null).own("0").is_some());
    }

    /// crypttab's key file isn't tried when it isn't there, crypttab reads
    /// a part of it, or there is no cryptsetup.
    #[test]
    fn crypttabs_key_file_is_tried_whole_or_not_at_all() {
        // autorewritten
        let t = tree("lukskeys-tab-part", &[X]);
        let line = |options: &str| {
            json(&format!(
                r#"[{{"resolves_to":"vda3","key_file":"{X}","options":{options}}}]"#
            ))
        };
        let there = FakeRunner::default;
        for (tab, r, tries) in [
            (line(r#"["luks","key-slot=1"]"#), there(), true),
            (line("null"), there(), true),
            (line(r#"["luks","keyfile-size=32"]"#), there(), false),
            (line(r#"["keyfile-offset=32"]"#), there(), false),
            (line(r#""luks,keyfile-size=32""#), there(), false),
            (line("[]"), there().without("cryptsetup"), false),
            (tab(&[("vda3", Some("/etc/keys/gone.key"))]), there(), false),
        ] {
            let r = r.with(&test_of(X, "vda3"), FIRST_SLOT);
            let part = luks2("vda3", "[]", &[(0, 0)]);
            let got = dump(&t, r, &[part], &tab, &Value::Null);
            assert_eq!(got.own("0").is_some(), tries, "{}", tab.compact());
            assert!(tries || got.nothing(), "{}", tab.compact());
        }
    }

    /// No time left for the containers' own key files: none is tried, and
    /// one line for each table says so.  The candidates are tried as ever.
    #[test]
    fn a_key_file_there_was_no_time_for_is_said() {
        // autorewritten
        let t = tree("lukskeys-late", &[X, ROOT]);
        let part = |d| luks2(d, "[]", &[(0, 0)]);
        let said = |whose: &str, on: &str| {
            format!(
                "{whose} key file wasn't tried on {on}: the tests before took 0 s or more; its key slot there may come back with another number and cost"
            )
        };
        let r = FakeRunner::default().with(&test_of(X, "vda3"), FIRST_SLOT);
        let both = tab(&[("vda2", Some(X)), ("vda3", Some(X))]);
        let parts = [part("vda2"), part("vda3")];
        let got = dump_within(Duration::ZERO, &t, r, &parts, &both, &Value::Null);
        assert!(got.calls.is_empty(), "{:?}", got.calls);
        assert!(!got.disk.compact().contains("crypttab_key_file"));
        assert_eq!(got.warnings, [said("crypttab's", "/dev/vda2, /dev/vda3")]);
        // dmcrypt's container comes first here, its warning still last.
        let r = FakeRunner::default()
            .exits(&test_of(X, "vda2"), 2)
            .with(&test_of(ROOT, "vda2"), FIRST_SLOT);
        let one = tab(&[("vda3", Some(ROOT)), ("vda9", Some(ROOT))]);
        let dm = openrc("vda2", "/etc/keys/x.key", "");
        let got = dump_within(Duration::ZERO, &t, r, &parts, &one, &dm);
        assert_eq!(got.calls, [test_of(ROOT, "vda2")]);
        assert_eq!(got.own("0"), None);
        assert_eq!(
            got.key_files("0").as_deref(),
            Some(r#"[{"key_file":"/etc/keys/root.key","slot":0}]"#)
        );
        assert_eq!(
            got.warnings,
            [
                said("crypttab's", "/dev/vda3"),
                said("/etc/conf.d/dmcrypt's", "/dev/vda2")
            ]
        );
    }

    /// The time of every test counts for the limit: a container's own key
    /// file's, and a candidate's on another container.
    #[test]
    fn every_test_takes_of_the_time_there_is() {
        // autorewritten
        let t = tree("lukskeys-spent", &[X]);
        let parts = ["vda2", "vda3"].map(|d| luks2(d, "[]", &[(0, 0)]));
        for first in [Some(X), None] {
            let got = dump_within(
                Duration::from_nanos(1),
                &t,
                FakeRunner::default().with(&test_of(X, "vda2"), FIRST_SLOT),
                &parts,
                &tab(&[("vda2", first), ("vda3", Some(X))]),
                &Value::Null,
            );
            assert_eq!(got.calls, [test_of(X, "vda2")]);
            assert_eq!(got.own("0").is_some(), first.is_some());
            let warned = &got.warnings;
            assert!(
                warned.len() == 1
                    && warned[0].starts_with("crypttab's key file wasn't tried on /dev/vda3: "),
                "{warned:?}"
            );
        }
    }

    /// OpenRC's dmcrypt's key file, where crypttab gives the container
    /// none: tried and recorded as crypttab's, on the same terms, and
    /// crypttab's key files for other containers still tried beside it.
    /// `gentoo-luks`: the root's key file is the passphrase, in slot 0.
    #[test]
    fn records_the_slot_dmcrypts_key_file_opens() {
        // autorewritten
        let t = tree("lukskeys-openrc", &[X, ROOT]);
        // What X's test and ROOT's say.
        let answers = |x: Option<&str>, root: Option<&str>| {
            [(X, x), (ROOT, root)].into_iter().fold(
                FakeRunner::default(),
                |r, (k, out)| match out {
                    Some(out) => r.with(&test_of(k, "vda3"), out),
                    None => r.exits(&test_of(k, "vda3"), 2),
                },
            )
        };
        let part = [luks2("vda3", "[]", &[(0, 1_048_576), (1, 1_048_576)])];
        let dm = openrc("vda3", X, "");
        let other = tab(&[("vda9", Some(ROOT))]);
        let own = r#"{"key_file":"/etc/keys/x.key","slot":1}"#;
        let passphrase = r#"[{"key_file":"/etc/keys/root.key","slot":0}]"#;
        let opens = || answers(Some(SECOND_SLOT), Some(FIRST_SLOT));

        let got = dump(&t, opens(), &part, &other, &dm);
        assert_eq!(got.own("0").as_deref(), Some(own));
        assert_eq!(got.key_files("0").as_deref(), Some(passphrase));
        assert_eq!(got.calls, [test_of(X, "vda3"), test_of(ROOT, "vda3")]);
        assert!(got.warnings.is_empty(), "{:?}", got.warnings);
        // In this order.
        let both = format!(r#","crypttab_key_file":{own},"key_files":{passphrase}}}"#);
        assert!(got.disk.compact().contains(&both));

        // No crypttab: no candidate, dmcrypt's file still tried.
        let got = dump(&t, opens(), &part, &Value::Null, &dm);
        assert_eq!(
            (got.own("0").as_deref(), got.key_files("0")),
            (Some(own), None)
        );
        assert_eq!(got.calls, [test_of(X, "vda3")]);
        assert!(got.warnings.is_empty(), "{:?}", got.warnings);

        // It opens nothing: the record of `key_files` alone.
        let got = dump(&t, answers(None, Some(FIRST_SLOT)), &part, &other, &dm);
        assert_eq!(got.own("0"), None);
        assert_eq!(got.key_files("0").as_deref(), Some(passphrase));
        assert_eq!(got.calls.len(), 2, "{:?}", got.calls);
        assert!(got.warnings.is_empty(), "{:?}", got.warnings);

        // It is a candidate too, for crypttab's other container: run once,
        // recorded in both.
        let got = dump(&t, opens(), &part, &tab(&[("vda9", Some(X))]), &dm);
        assert_eq!(got.own("0").as_deref(), Some(own));
        assert_eq!(got.key_files("0"), Some(format!("[{own}]")));
        assert_eq!(got.calls, [test_of(X, "vda3")]);

        // crypttab gives the container a key: its alone is tried.
        let got = dump(&t, opens(), &part, &tab(&[("vda3", Some(ROOT))]), &dm);
        assert_eq!(
            got.own("0").as_deref(),
            Some(r#"{"key_file":"/etc/keys/root.key","slot":0}"#)
        );
        assert_eq!(got.key_files("0"), None);
        assert_eq!(got.calls, [test_of(ROOT, "vda3")]);
        assert!(got.warnings.is_empty(), "{:?}", got.warnings);
    }

    /// dmcrypt's key file isn't tried: a file that isn't there, a gpg key,
    /// one on another device, part of a file, a detached header, a loop
    /// file, another container's; too little memory.  Nor is a slot that a
    /// token holds its.  The candidates are recorded all the same.
    #[test]
    fn dmcrypts_key_file_on_the_same_terms() {
        // autorewritten
        let t = tree("lukskeys-openrc-not", &[X, ROOT]);
        let part = luks2("vda3", "[]", &[(0, 1_048_576), (1, 1_048_576)]);
        let big = luks2("vda3", "[]", &[(0, 1_048_576), (1, 2_000_001)]);
        let other = tab(&[("vda9", Some(ROOT))]);
        let elsewhere = format!("{X}:LABEL=KEYS");
        let remdev = r#","remdev":"LABEL=KEYS""#;
        let options = |o: &str| format!(r#","cryptsetup_options":"{o}""#);
        for (part, dm, tries) in [
            (&part, openrc("vda3", X, &options("--allow-discards")), 1),
            (&part, openrc("vda3", "/etc/keys/gone.key", ""), 0),
            (&part, openrc("vda3", &format!("{X}:gpg"), ""), 0),
            (&part, openrc("vda3", &elsewhere, remdev), 0),
            (
                &part,
                openrc("vda3", X, &options("--allow-discards --keyfile-size=32")),
                0,
            ),
            (&part, openrc("vda3", X, &options("--keyfile-offset=1")), 0),
            (&part, openrc("vda3", X, &options("-l 32")), 0),
            (&part, openrc("vda3", X, r#","header":"/boot/h.img""#), 0),
            (&part, openrc("vda3", X, r#","loop_file":"/srv/c.img""#), 0),
            (&part, openrc("vda8", X, ""), 0),
            (&big, openrc("vda3", X, ""), 0),
        ] {
            let r = FakeRunner::default()
                .with(&test_of(X, "vda3"), SECOND_SLOT)
                .with(&test_of(ROOT, "vda3"), FIRST_SLOT);
            let got = dump(&t, r, std::slice::from_ref(part), &other, &dm);
            assert_eq!(got.own("0").is_some(), tries == 1, "{}", dm.compact());
            assert_eq!(
                got.key_files("0").as_deref(),
                Some(r#"[{"key_file":"/etc/keys/root.key","slot":0}]"#)
            );
            let tests = got.calls.iter().filter(|c| **c == test_of(X, "vda3"));
            assert_eq!(tests.count(), tries, "{}", dm.compact());
            assert!(got.warnings.is_empty(), "{:?}", got.warnings);
        }
        let r = FakeRunner::default()
            .with(&guarded(X, "vda3"), SECOND_SLOT)
            .with(&guarded(ROOT, "vda3"), FIRST_SLOT);
        let held = luks2("vda3", &token(r#"["1"]"#), &[(0, 0), (1, 0)]);
        let got = dump(&t, r, &[held], &other, &openrc("vda3", X, ""));
        assert_eq!(got.own("0"), None);
        assert_eq!(
            got.key_files("0").as_deref(),
            Some(r#"[{"key_file":"/etc/keys/root.key","slot":0}]"#)
        );
    }

    /// An entry that load refuses (a detached header) hides no later one for
    /// the device; one that reads a part of the file does.
    #[test]
    fn the_first_entry_of_dmcrypt_counts() {
        // autorewritten
        let t = tree("lukskeys-openrc-two", &[X, ROOT]);
        for (more, slot) in [
            (r#""header":"""#, Some("0")),
            (r#""cryptsetup_options":"-l 32""#, None),
        ] {
            let dm = json(&format!(
                r#"{{"entries":[{{"resolves_to":"vda3","key_file":"{X}",{more}}},{{"resolves_to":"vda3","key_file":"{ROOT}"}}]}}"#
            ));
            let r = FakeRunner::default()
                .with(&test_of(X, "vda3"), SECOND_SLOT)
                .with(&test_of(ROOT, "vda3"), FIRST_SLOT);
            let part = luks2("vda3", "[]", &[(0, 0), (1, 0)]);
            let got = dump(&t, r, &[part], &Value::Null, &dm);
            let want = slot.map(|n| format!(r#"{{"key_file":"{ROOT}","slot":{n}}}"#));
            assert_eq!(got.own("0"), want, "{more}");
        }
    }

    /// dmcrypt's key file on LUKS1: its iterations, and, where it is the
    /// first active slot, those of the passphrase's: the first other one no
    /// key file opened, else the first other.  An inactive slot has none.
    #[test]
    fn dmcrypts_first_luks1_slot_has_the_passphrases_count_too() {
        // autorewritten
        let t = tree("lukskeys-openrc-luks1", &[X, ROOT]);
        let device = luks1_device(&[(1, 1_000_000), (3, 3_000_000), (6, 6_000_000)]);
        t.file("/dev/vda2", device);
        for (x, root, counts) in [
            (
                1,
                Some(3),
                r#","iterations":1000000,"other_iterations":6000000"#,
            ),
            (
                1,
                None,
                r#","iterations":1000000,"other_iterations":3000000"#,
            ),
            (3, Some(1), r#","iterations":3000000"#),
            (6, Some(3), r#","iterations":6000000"#),
            (0, None, r#","other_iterations":1000000"#),
        ] {
            let opens = |n: u32| format!("Key slot {n} unlocked.\n");
            let r = FakeRunner::default().with(&test_of(X, "vda2"), &opens(x));
            let test = test_of(ROOT, "vda2");
            let r = match root {
                Some(n) => r.with(&test, &opens(n)),
                None => r.exits(&test, 2),
            };
            let other = tab(&[("vda9", Some(ROOT))]);
            let dm = openrc("vda2", X, "");
            let got = dump(&t, r, &[luks1("vda2", 3)], &other, &dm);
            let want = format!(r#"{{"key_file":"/etc/keys/x.key","slot":{x}{counts}}}"#);
            assert_eq!(got.own("0"), Some(want));
            let key_files = root.map(|n| {
                let count = n * 1_000_000;
                format!(r#"[{{"key_file":"{ROOT}","slot":{n},"iterations":{count}}}]"#)
            });
            assert_eq!(got.key_files("0"), key_files);
        }
    }

    /// LUKS1's other slot when a key file opened every one: the first of
    /// them (the passphrase is one's); none when there is no other, or one
    /// before the key file's, HELD or not.
    #[test]
    fn other_iterations_of_the_passphrases_slot() {
        // autorewritten
        let t = Tree::new("lukskeys-other-iterations");
        let two = luks1_device(&[(0, 1000), (1, 2000)]);
        let mut one = two.clone();
        // LUKS1's word for a slot not in use.
        one[208..212].copy_from_slice(&0x0000_dead_u32.to_be_bytes());
        // The header alone, with nothing after it.
        t.file("/dev/header", &two[..4096]);
        // Two that are no LUKS1 header: damaged, and shorter than one.
        let mut damaged = two.clone();
        damaged[0] = 0;
        t.file("/dev/short", &two[..4095]);
        t.file("/dev/vda2", two).file("/dev/vda3", one);
        t.file("/dev/damaged", damaged);
        let last = luks1_device(&[(2, 1000), (6, 6000), (7, 7000)]);
        t.file("/dev/last", last);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let opened = |slot: u64| Obj::new().set("key_file", "/k").set("slot", slot).build();
        let unsaid = Obj::new().set("key_file", "/k").set("slot", None::<u64>);
        let of = |d: &str, n, found: &[Value], held: &[u64]| {
            other_iterations(&sys, &format!("/dev/{d}"), n, found, held)
        };
        assert_eq!(of("vda2", 0, &[opened(1)], &[]), Some(2000));
        assert_eq!(of("header", 0, &[opened(1)], &[]), Some(2000));
        assert_eq!(of("vda2", 0, &[unsaid.build()], &[]), Some(2000));
        assert_eq!(of("vda2", 0, &[], &[1]), None);
        assert_eq!(of("vda2", 1, &[], &[]), None);
        assert_eq!(of("vda3", 1, &[], &[]), None);
        assert_eq!(of("last", 2, &[opened(6)], &[]), Some(7000));
        assert_eq!(of("last", 2, &[opened(6)], &[7]), Some(6000));
        assert_eq!(of("last", 6, &[], &[2]), None);
        assert_eq!(of("damaged", 0, &[], &[]), None);
        assert_eq!(of("short", 0, &[], &[]), None);
    }

    /// LUKS1 with crypttab's key file in the first active slot: the next
    /// one's count is the passphrase's, but not a slot's that clevis holds
    /// (luksmeta) nor one too cheap for a passphrase; with another before
    /// it, or no other left, no count.
    #[test]
    fn crypttabs_first_luks1_slot_has_the_passphrases_count_too() {
        // autorewritten
        // The key file in slot FILE of a device with its data SECTORS in.
        let from = |slots: &[(usize, u32)], clevis: &[usize], file: u32, sectors: u32| {
            let t = tree("lukskeys-tab-other", &[X]);
            let mut h = luks1_device(slots);
            h[104..108].copy_from_slice(&sectors.to_be_bytes());
            if !clevis.is_empty() {
                h[8192..8200].copy_from_slice(b"LUKSMETA");
            }
            for i in clevis {
                let at = 8192 + 16 + 32 * i;
                h[at..at + 16].copy_from_slice(&crate::source::parse::CLEVIS_UUID);
            }
            t.file("/dev/vda2", h);
            let said = format!("Key slot {file} unlocked.\n");
            let got = dump(
                &t,
                FakeRunner::default().with(&test_of(X, "vda2"), &said),
                &[luks1("vda2", slots.len())],
                &tab(&[("vda2", Some(X))]),
                &Value::Null,
            );
            let own = json(&got.own("0").unwrap());
            assert_eq!(own.get_u64("slot"), Some(u64::from(file)));
            own.get_u64("other_iterations")
        };
        let other = |slots: &[_], clevis: &[_], file| from(slots, clevis, file, 32);
        const K: u32 = 1000;
        assert_eq!(other(&[(0, 500 * K), (1, 600 * K)], &[], 0), Some(600_000));
        assert_eq!(
            other(&[(2, 500 * K), (4, 600 * K), (5, 700 * K)], &[], 2),
            Some(600_000)
        );
        let three = [(0, 500 * K), (1, 300 * K), (2, 700 * K)];
        assert_eq!(other(&three, &[1], 0), Some(700_000));
        assert_eq!(other(&three[..2], &[1], 0), None);
        assert_eq!(other(&[(0, 500 * K), (1, 600 * K)], &[], 1), None);
        assert_eq!(other(&[(3, 500 * K)], &[], 3), None);
        // A random key's few are passed over (layout A), or leave none (B),
        // unless the key file's own are fewer still.
        assert_eq!(
            other(&[(0, 500 * K), (1, K), (2, 700 * K)], &[], 0),
            Some(700_000)
        );
        assert_eq!(other(&[(0, 500 * K), (1, 99_999)], &[], 0), None);
        assert_eq!(other(&[(0, 500 * K), (1, 100 * K)], &[], 0), Some(100_000));
        assert_eq!(other(&[(0, K), (1, K), (2, 3 * K)], &[], 0), Some(3000));
        // luksmeta counts only before the data, and a device that ends
        // before its data has no count.
        assert_eq!(from(&three, &[1], 0, 0), Some(300_000));
        assert_eq!(from(&three, &[1], 0, 16), Some(300_000));
        assert_eq!(from(&three, &[1], 0, 33), None);
    }
}
