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
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    #[test]
    fn normal_path_is_the_plain_form() {
        assert!(normal_path("/crypto_keyfile.bin") && normal_path("/etc/keys/x.key"));
        for k in [
            "//crypto_keyfile.bin",
            "/./crypto_keyfile.bin",
            "/etc/keys/",
            "/etc/../x",
            "crypto_keyfile.bin",
            "/",
        ] {
            assert!(!normal_path(k), "{k}");
        }
    }

    #[test]
    fn unlocked_slot_reads_verbose_output() {
        assert_eq!(
            unlocked_slot("Key slot 1 unlocked.\nCommand successful.\n"),
            Some(1)
        );
        assert_eq!(
            unlocked_slot("No usable token is available.\nKey slot 0 unlocked.\n"),
            Some(0)
        );
        assert_eq!(unlocked_slot("Command successful.\n"), None);
        assert_eq!(unlocked_slot("Key slot x unlocked.\n"), None);
    }

    fn luks(name: &str, version: &str, tokens: &str) -> Value {
        crate::json::parse(&format!(
            r#"{{"name":"{name}","path":"/dev/{name}","content":{{"type":"crypto_LUKS","version":"{version}","tokens":{tokens}}}}}"#
        ))
        .unwrap()
    }

    fn disk(parts: Vec<Value>) -> Value {
        let mut d = crate::json::parse(r#"{"name":"vda"}"#).unwrap();
        d.put("partitions", Value::Arr(parts));
        d
    }

    fn tab(lines: &[(&str, Option<&str>)]) -> Value {
        Value::Arr(
            lines
                .iter()
                .map(|(to, k)| {
                    Obj::new()
                        .set("resolves_to", *to)
                        .set("key_file", *k)
                        .build()
                })
                .collect(),
        )
    }

    /// A tree with the containers' device files.
    fn tree(name: &str) -> Tree {
        let t = Tree::new(name);
        for d in ["vda2", "vda3"] {
            t.file(&format!("/dev/{d}"), crate::lukscopy::sample_device());
        }
        t
    }

    /// What the test is run on for /dev/D: the private copy of its header.
    fn on(d: &str) -> String {
        crate::lukscopy::fake_node(&format!("/dev/{d}")).to_string()
    }

    const TEST: &str = "cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin";

    /// The Linux Lite shape: crypttab `none` on both, the key file in slot
    /// 1 of each; recorded on each, with the slot.
    #[test]
    fn records_the_slot_a_key_file_opens() {
        let t = tree("lukskeys-record");
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        let r = FakeRunner::default()
            .with(
                &format!("{TEST} {}", on("vda2")),
                "Key slot 1 unlocked.\nCommand successful.\n",
            )
            .with(
                &format!("{TEST} {}", on("vda3")),
                "Key slot 1 unlocked.\nCommand successful.\n",
            );
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut disks = vec![disk(vec![luks("vda2", "2", "[]"), luks("vda3", "2", "[]")])];
        record(
            &sys,
            &mut [&mut disks],
            &tab(&[("vda2", None), ("vda3", None)]),
            &Value::Null,
            &[],
        );
        for i in ["0", "1"] {
            assert_eq!(
                disks[0]
                    .at(&["partitions", i, "content", "key_files"])
                    .map(Value::compact)
                    .as_deref(),
                Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":1}]"#)
            );
        }
        assert_eq!(calls.borrow().len(), 2, "{:?}", calls.borrow());
    }

    /// Nothing tried or recorded: crypttab names a key for it and the dump
    /// has no key slot of it (`affordable`); the file
    /// fails; no key file; a link; not root; --sysroot; a token's slot.
    #[test]
    fn records_nothing_it_did_not_see() {
        let t = tree("lukskeys-none");
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        let opens = "Key slot 0 unlocked.\n";
        let run = |sys: &Sys, d: &mut Vec<Value>, crypttab: &Value| {
            record(sys, &mut [d], crypttab, &Value::Null, &[]);
            d[0].at(&["partitions", "0", "content", "key_files"])
                .map(Value::compact)
        };
        // crypttab names the key file for it, no key slot is known; not tried.
        let r = FakeRunner::default().with(&format!("{TEST} {}", on("vda2")), opens);
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
        assert_eq!(
            run(&sys, &mut d, &tab(&[("vda2", Some("/crypto_keyfile.bin"))])),
            None
        );
        assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
        // The key file doesn't open it (cryptsetup exits 2): nothing, and
        // no warning.
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().exits(&format!("{TEST} {}", on("vda2")), 2)),
            true,
        );
        let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
        assert_eq!(run(&sys, &mut d, &Value::Null), None);
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // The test fails otherwise (exit 1: no memory for argon2, an old
        // cryptsetup) or doesn't finish: nothing recorded, and a warning.
        for r in [
            FakeRunner::default().exits(&format!("{TEST} {}", on("vda2")), 1),
            FakeRunner::default(),
        ] {
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
            assert_eq!(run(&sys, &mut d, &Value::Null), None);
            assert!(
                sys.warnings().iter().any(|w| w.starts_with(
                    "/dev/vda2: cryptsetup's test of the key file /crypto_keyfile.bin "
                )),
                "{:?}",
                sys.warnings()
            );
        }
        // LUKS2 whose tokens the dump hasn't: not tried (a token could
        // open it by itself).
        let r = FakeRunner::default().with(&format!("{TEST} {}", on("vda2")), opens);
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "2", "null")])];
        assert_eq!(run(&sys, &mut d, &Value::Null), None);
        assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
        // Not root, or --sysroot: nothing runs.
        for sys in [
            Sys::new(
                t.root(),
                Box::new(FakeRunner::default().with(&format!("{TEST} {}", on("vda2")), opens)),
                false,
            ),
            Sys::sysroot(t.root(), true),
        ] {
            let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
            assert_eq!(run(&sys, &mut d, &Value::Null), None);
        }
        // A token's slot (systemd-tpm2 opened it, not the file): left out;
        // external tokens are kept out of the test.
        let r = FakeRunner::default().with(
            &format!("{TEST} --disable-external-tokens {}", on("vda2")),
            opens,
        );
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks(
            "vda2",
            "2",
            r#"[{"id":"0","type":"systemd-tpm2","keyslots":["0"]}]"#,
        )])];
        assert_eq!(run(&sys, &mut d, &Value::Null), None);
        // No key file, or a link in its place: nothing tried.
        for (n, setup) in [
            ("lukskeys-nofile", 0),
            ("lukskeys-link", 1),
            ("lukskeys-dirlink", 2),
            ("lukskeys-empty", 3),
        ] {
            let t = tree(n);
            match setup {
                1 => {
                    t.file("/etc/k.bin", vec![7u8; 16]);
                    std::os::unix::fs::symlink("/etc/k.bin", t.p("/crypto_keyfile.bin")).unwrap();
                }
                2 => {
                    t.file("/real/k.bin", vec![7u8; 16]);
                    std::os::unix::fs::symlink(t.p("/real"), t.p("/keys")).unwrap();
                }
                3 => {
                    t.file("/crypto_keyfile.bin", "");
                }
                _ => {}
            }
            let r = FakeRunner::default()
                .with(&format!("{TEST} {}", on("vda2")), opens)
                .with(
                    &format!(
                        "cryptsetup open --test-passphrase --verbose --key-file=/keys/k.bin {}",
                        on("vda2")
                    ),
                    opens,
                );
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
            // /keys/k.bin is crypttab's for another container, reached through a link.
            assert_eq!(
                run(&sys, &mut d, &tab(&[("vda9", Some("/keys/k.bin"))])),
                None,
                "{n}"
            );
            assert!(calls.borrow().is_empty(), "{n}: {:?}", calls.borrow());
        }
    }

    /// Tried on a private copy of the header, which cryptsetup may write to,
    /// never on the source (crate::lukscopy).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_key_is_tried_on_a_copy() {
        struct Opens;
        impl crate::sys::Runner for Opens {
            fn run(&self, _: &str, args: &[&str]) -> Option<String> {
                let on = args.last()?;
                assert!(on.starts_with("/proc/"), "{args:?}");
                std::fs::write(on, b"repaired").ok()?;
                Some("Key slot 1 unlocked.\n".into())
            }
        }
        let t = Tree::new("lukskeys-copy");
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        t.file("/dev/vda2", vec![3u8; 70_000]);
        let sys = Sys::new(t.root(), Box::new(Opens), true);
        let mut d = vec![disk(vec![luks("vda2", "2", "[]")])];
        record(&sys, &mut [&mut d], &Value::Null, &Value::Null, &[]);
        assert_eq!(
            d[0].at(&["partitions", "0", "content", "key_files"])
                .map(Value::compact)
                .as_deref(),
            Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":1}]"#)
        );
        assert!(std::fs::read(t.p("/dev/vda2")).unwrap() == vec![3u8; 70_000]);
    }

    /// A LUKS2 token that holds no key slot is no token here (`token_slots`
    /// empty): the test runs without `--disable-external-tokens`, and a
    /// success naming no slot opens the container, the slot unknown, as on
    /// a header with no token.  The record keeps it (slot null).
    #[test]
    fn token_holding_no_slot_is_no_guard() {
        let t = tree("lukskeys-slotless-token");
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        let r =
            FakeRunner::default().with(&format!("{TEST} {}", on("vda2")), "Command successful.\n");
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let tokens = r#"[{"id":"0","type":"systemd-recovery","keyslots":[]}]"#;
        let mut d = vec![disk(vec![luks("vda2", "2", tokens)])];
        record(
            &sys,
            &mut [&mut d],
            &tab(&[("vda2", None)]),
            &Value::Null,
            &[],
        );
        assert_eq!(
            d[0].at(&["partitions", "0", "content", "key_files"])
                .map(Value::compact)
                .as_deref(),
            Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":null}]"#)
        );
        assert_eq!(*calls.borrow(), [format!("{TEST} {}", on("vda2"))]);
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // A token holding a slot: guarded, and no slot said is said so.
        let guarded = format!("{TEST} --disable-external-tokens {}", on("vda2"));
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(&guarded, "Command successful.\n")),
            true,
        );
        let h =
            crate::json::parse(r#"{"tokens":[{"type":"systemd-tpm2","keyslots":["0"]}]}"#).unwrap();
        assert_eq!(
            test_key(
                &sys,
                "/crypto_keyfile.bin",
                &crate::lukscopy::Header::new(&sys, "/dev/vda2"),
                "2",
                &h
            ),
            KeyTest::Unsaid(None)
        );
    }

    /// NAME's content with these LUKS2 key slots (ID, KDF, KiB of memory),
    /// or LUKS1's count of them.
    fn with_slots(name: &str, tokens: &str, slots: &[(u32, &str, u64)]) -> Value {
        let ks: Vec<String> = slots
            .iter()
            .map(|(i, k, m)| format!(r#"{{"id":"{i}","kdf":"{k}","kdf_memory":{m}}}"#))
            .collect();
        let mut d = luks(name, "2", tokens);
        d.get_mut("content").unwrap().put(
            "keyslots",
            crate::json::parse(&format!("[{}]", ks.join(","))).unwrap(),
        );
        d
    }

    /// crypttab's key file is tried on its own container alone, once, and
    /// the slot it opens recorded (LUKS1: with its iterations): two
    /// containers with one key file, argon2id and PBKDF2.  No other
    /// candidate is tried there, and nothing of the file itself is kept.
    #[test]
    fn records_the_slot_crypttabs_key_file_opens() {
        let t = tree("lukskeys-tab");
        t.file("/etc/keys/x.key", b"notforthedump".to_vec());
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        t.file("/proc/meminfo", "MemAvailable:    4000000 kB\n");
        // vda2: LUKS1, slot 1 active at 1000000 iterations.
        let mut h = crate::lukscopy::sample_device();
        h.resize(h.len().max(4096), 0);
        h[..8].copy_from_slice(b"LUKS\xba\xbe\0\x01");
        h[256..260].copy_from_slice(&0x00ac_71f3_u32.to_be_bytes());
        h[260..264].copy_from_slice(&1_000_000_u32.to_be_bytes());
        t.file("/dev/vda2", h);
        let test = |d: &str| {
            format!(
                "cryptsetup open --test-passphrase --verbose --key-file=/etc/keys/x.key {}",
                on(d)
            )
        };
        let one = |d: Value, keyed: &Value, r: FakeRunner| {
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut ds = vec![disk(vec![d])];
            record(&sys, &mut [&mut ds], keyed, &Value::Null, &[]);
            assert!(
                !ds[0].compact().contains("notforthedump")
                    && ds[0]
                        .at(&["partitions", "0", "content", "key_files"])
                        .is_none()
            );
            let got = ds[0]
                .at(&["partitions", "0", "content", "crypttab_key_file"])
                .map(Value::compact);
            let n = calls.borrow().len();
            (got, n, sys.warnings())
        };
        let keyed = tab(&[
            ("vda2", Some("/etc/keys/x.key")),
            ("vda3", Some("/etc/keys/x.key")),
        ]);
        let opens = |d: &str, n: u32| {
            FakeRunner::default().with(
                &test(d),
                &format!("Key slot {n} unlocked.\nCommand successful.\n"),
            )
        };
        let mut one_luks1 = luks("vda2", "1", "null");
        one_luks1
            .get_mut("content")
            .unwrap()
            .put("keyslots_active", crate::json::parse("2").unwrap());
        assert_eq!(
            one(one_luks1.clone(), &keyed, opens("vda2", 1)),
            (
                Some(r#"{"key_file":"/etc/keys/x.key","slot":1,"iterations":1000000}"#.into()),
                1,
                vec![]
            )
        );
        let two = with_slots(
            "vda3",
            "[]",
            &[(0, "argon2id", 1_048_576), (1, "pbkdf2", 0)],
        );
        for n in [0, 1] {
            let want = format!(r#"{{"key_file":"/etc/keys/x.key","slot":{n}}}"#);
            assert_eq!(
                one(two.clone(), &keyed, opens("vda3", n)),
                (Some(want), 1, vec![])
            );
        }
        // It opens nothing: no record, no word.  The test fails: a warning.
        assert_eq!(
            one(
                two.clone(),
                &keyed,
                FakeRunner::default().exits(&test("vda3"), 2)
            ),
            (None, 1, vec![])
        );
        let (got, _, warned) = one(
            two.clone(),
            &keyed,
            FakeRunner::default().exits(&test("vda3"), 1),
        );
        assert!(
            got.is_none()
                && warned.len() == 1
                && warned[0].ends_with(
                    "isn't known, and its key slot may come back with another number and cost"
                ),
            "{warned:?}"
        );
        // A token's slot, or none named: no record.
        let held = with_slots(
            "vda3",
            r#"[{"id":"0","type":"systemd-recovery","keyslots":["1"]}]"#,
            &[(0, "argon2id", 1000), (1, "pbkdf2", 0)],
        );
        for out in ["Key slot 1 unlocked.\n", "Command successful.\n"] {
            let r = FakeRunner::default().with(
                &test("vda3").replace("x.key ", "x.key --disable-external-tokens "),
                out,
            );
            assert_eq!(one(held.clone(), &keyed, r), (None, 1, vec![]), "{out}");
        }
        // Not tried: the file isn't there; crypttab reads a part of it; the
        // slots are many, all a token's, or need too much of the memory.
        let gone = tab(&[("vda3", Some("/etc/keys/gone.key"))]);
        let part = crate::json::parse(r#"[{"resolves_to":"vda3","key_file":"/etc/keys/x.key","options":["luks","keyfile-size=32"]}]"#).unwrap();
        let many: Vec<(u32, &str, u64)> = (0..5).map(|i| (i, "pbkdf2", 0)).collect();
        for (d, keyed) in [
            (two.clone(), &gone),
            (two, &part),
            (with_slots("vda3", "[]", &many), &keyed),
            (
                with_slots(
                    "vda3",
                    r#"[{"id":"0","type":"systemd-tpm2","keyslots":["0"]}]"#,
                    &[(0, "pbkdf2", 0)],
                ),
                &keyed,
            ),
            (
                with_slots("vda3", "[]", &[(0, "argon2id", 2_000_001)]),
                &keyed,
            ),
        ] {
            assert_eq!(one(d, keyed, opens("vda3", 0)), (None, 0, vec![]));
        }
        // No time left for them: neither is tried, and one line says so.
        let r = opens("vda3", 0);
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let slots = [(0, "pbkdf2", 0)];
        let mut ds = vec![disk(vec![
            with_slots("vda2", "[]", &slots),
            with_slots("vda3", "[]", &slots),
        ])];
        record_within(
            &sys,
            &mut [&mut ds],
            &keyed,
            &Value::Null,
            &[],
            Duration::ZERO,
        );
        assert!(
            calls.borrow().is_empty() && !ds[0].compact().contains("crypttab_key_file"),
            "{:?}",
            calls.borrow()
        );
        let w = sys.warnings();
        assert!(
            w.len() == 1
                && w[0].starts_with("crypttab's key file wasn't tried on /dev/vda2, /dev/vda3: "),
            "{w:?}"
        );
    }

    /// An entry of `storage.dmcrypt` giving /dev/D the key file K, MORE
    /// among its fields.
    fn openrc(d: &str, k: &str, more: &str) -> Value {
        crate::json::parse(&format!(
            r#"{{"entries":[{{"name":"cryptdata","type":"target","key_file":"{k}","resolves_to":"{d}"{more}}}],"other_lines":[]}}"#
        ))
        .unwrap()
    }

    /// OpenRC's dmcrypt's key file, where crypttab gives the container
    /// none: tried and recorded as crypttab's, on the same terms, and
    /// crypttab's key files for other containers still tried beside it.
    /// `gentoo-luks`: the root's key file is the passphrase, in slot 0.
    #[test]
    fn records_the_slot_dmcrypts_key_file_opens() {
        let t = tree("lukskeys-openrc");
        t.file("/etc/keys/data.key", vec![1u8; 64]);
        t.file("/etc/keys/root.key", b"k3y".to_vec());
        t.file("/proc/meminfo", "MemAvailable:    4000000 kB\n");
        // vda2: LUKS1, slots 1, 3 and 6 active.
        let mut h = crate::lukscopy::sample_device();
        h.resize(h.len().max(4096), 0);
        h[..8].copy_from_slice(b"LUKS\xba\xbe\0\x01");
        for (i, n) in [(1usize, 1_000_000_u32), (3, 3_000_000), (6, 6_000_000)] {
            let at = 208 + 48 * i;
            h[at..at + 4].copy_from_slice(&0x00ac_71f3_u32.to_be_bytes());
            h[at + 4..at + 8].copy_from_slice(&n.to_be_bytes());
        }
        t.file("/dev/vda2", h);
        let test = |k: &str, d: &str| {
            format!(
                "cryptsetup open --test-passphrase --verbose --key-file=/etc/keys/{k}.key {}",
                on(d)
            )
        };
        // What DATA's test and ROOT's say (a slot; None: exit 2) on D.
        let one = |d: Value,
                   dev: &str,
                   dm: &Value,
                   tab: &Value,
                   (data, root): (Option<u32>, Option<u32>),
                   limit: Duration| {
            let mut r = FakeRunner::default();
            for (k, n) in [("data", data), ("root", root)] {
                r = match n {
                    Some(n) => r.with(&test(k, dev), &format!("Key slot {n} unlocked.\n")),
                    None => r.exits(&test(k, dev), 2),
                };
            }
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut ds = vec![disk(vec![d])];
            record_within(&sys, &mut [&mut ds], tab, dm, &[], limit);
            let c = ds[0].at(&["partitions", "0", "content"]).unwrap();
            let got = |k: &str| c.get(k).map(Value::compact).unwrap_or_default();
            let n = calls
                .borrow()
                .iter()
                .filter(|c| **c == test("data", dev))
                .count();
            (
                got("crypttab_key_file"),
                got("key_files"),
                n,
                sys.warnings(),
            )
        };
        let root = tab(&[("vda9", Some("/etc/keys/root.key"))]);
        let two = with_slots(
            "vda3",
            "[]",
            &[(0, "argon2id", 1_048_576), (1, "argon2id", 1_048_576)],
        );
        let dm = openrc("vda3", "/etc/keys/data.key", "");
        let rec = |n: u32| format!(r#"{{"key_file":"/etc/keys/data.key","slot":{n}}}"#);
        let pass = r#"[{"key_file":"/etc/keys/root.key","slot":0}]"#.to_string();
        assert_eq!(
            one(
                two.clone(),
                "vda3",
                &dm,
                &root,
                (Some(1), Some(0)),
                TESTS_LIMIT
            ),
            (rec(1), pass.clone(), 1, vec![])
        );
        // No crypttab: no candidate, dmcrypt's file still tried.
        assert_eq!(
            one(
                two.clone(),
                "vda3",
                &dm,
                &Value::Null,
                (Some(0), None),
                TESTS_LIMIT
            ),
            (rec(0), String::new(), 1, vec![])
        );
        // It opens nothing; a file that isn't there, a gpg key, one on
        // another device, part of a file, a detached header, a loop file;
        // too little memory: the record of `key_files` alone.
        let nothing = |n: usize| (String::new(), pass.clone(), n, vec![]);
        assert_eq!(
            one(
                two.clone(),
                "vda3",
                &dm,
                &root,
                (None, Some(0)),
                TESTS_LIMIT
            ),
            nothing(1)
        );
        for dm in [
            openrc("vda3", "/etc/keys/gone.key", ""),
            openrc("vda3", "/etc/keys/data.key:gpg", ""),
            openrc(
                "vda3",
                "/etc/keys/data.key:LABEL=KEYS",
                r#","remdev":"LABEL=KEYS""#,
            ),
            openrc(
                "vda3",
                "/etc/keys/data.key",
                r#","cryptsetup_options":"--allow-discards --keyfile-size=32""#,
            ),
            openrc(
                "vda3",
                "/etc/keys/data.key",
                r#","cryptsetup_options":"-l 32""#,
            ),
            openrc("vda3", "/etc/keys/data.key", r#","header":"/boot/h.img""#),
            openrc("vda3", "/etc/keys/data.key", r#","loop_file":"/srv/c.img""#),
            openrc("vda8", "/etc/keys/data.key", ""),
        ] {
            assert_eq!(
                one(
                    two.clone(),
                    "vda3",
                    &dm,
                    &root,
                    (Some(1), Some(0)),
                    TESTS_LIMIT
                ),
                nothing(0),
                "{}",
                dm.compact()
            );
        }
        let big = with_slots(
            "vda3",
            "[]",
            &[(0, "argon2id", 1_048_576), (1, "argon2id", 2_000_001)],
        );
        assert_eq!(
            one(big, "vda3", &dm, &root, (Some(1), Some(0)), TESTS_LIMIT),
            nothing(0)
        );
        // A slot a token holds is no key file's.
        let held = with_slots(
            "vda3",
            r#"[{"id":"0","type":"systemd-recovery","keyslots":["1"]}]"#,
            &[(0, "pbkdf2", 0), (1, "pbkdf2", 0)],
        );
        let guarded = |k: &str| test(k, "vda3").replace(".key ", ".key --disable-external-tokens ");
        let r = FakeRunner::default()
            .with(&guarded("data"), "Key slot 1 unlocked.\n")
            .with(&guarded("root"), "Key slot 0 unlocked.\n");
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut ds = vec![disk(vec![held])];
        record(&sys, &mut [&mut ds], &root, &dm, &[]);
        assert!(
            !ds[0].compact().contains("crypttab_key_file") && ds[0].compact().contains(&pass),
            "{}",
            ds[0].compact()
        );
        // No time left: said, the candidates tried as ever.
        let (own, files, n, w) = one(
            two.clone(),
            "vda3",
            &dm,
            &root,
            (Some(1), Some(0)),
            Duration::ZERO,
        );
        assert_eq!((own.as_str(), files, n), ("", pass, 0));
        assert!(
            w.len() == 1
                && w[0].starts_with("/etc/conf.d/dmcrypt's key file wasn't tried on /dev/vda3: "),
            "{w:?}"
        );
        // crypttab gives the container a key: its alone is tried.
        let keyed = tab(&[("vda3", Some("/etc/keys/root.key"))]);
        let root0 = r#"{"key_file":"/etc/keys/root.key","slot":0}"#.to_string();
        assert_eq!(
            one(two, "vda3", &dm, &keyed, (Some(1), Some(0)), TESTS_LIMIT),
            (root0, String::new(), 0, vec![])
        );
        // LUKS1: its iterations, and, where it is the first active slot,
        // those of the passphrase's: the first other one no key file
        // opened, else the first other.
        let mut v1 = luks("vda2", "1", "null");
        v1.get_mut("content")
            .unwrap()
            .put("keyslots_active", crate::json::parse("3").unwrap());
        let dm = openrc("vda2", "/etc/keys/data.key", "");
        for (data, other_key, n, other) in [
            (1, Some(3), 1_000_000, Some(6_000_000)),
            (1, None, 1_000_000, Some(3_000_000)),
            (3, Some(1), 3_000_000, None),
            (6, Some(3), 6_000_000, None),
        ] {
            let (own, ..) = one(
                v1.clone(),
                "vda2",
                &dm,
                &root,
                (Some(data), other_key),
                TESTS_LIMIT,
            );
            let other = other.map_or(String::new(), |i| format!(r#","other_iterations":{i}"#));
            assert_eq!(
                own,
                format!(
                    r#"{{"key_file":"/etc/keys/data.key","slot":{data},"iterations":{n}{other}}}"#
                )
            );
        }
    }

    /// LUKS1's other slot when a key file opened every one: the first of
    /// them (the passphrase is one's); none when there is no other, or one
    /// before the key file's.
    #[test]
    fn other_iterations_of_the_passphrases_slot() {
        let t = Tree::new("lukskeys-other-iterations");
        let mut h = vec![0u8; 4096];
        h[..8].copy_from_slice(b"LUKS\xba\xbe\0\x01");
        for (i, n) in [(0usize, 1000_u32), (1, 2000)] {
            let at = 208 + 48 * i;
            h[at..at + 4].copy_from_slice(&0x00ac_71f3_u32.to_be_bytes());
            h[at + 4..at + 8].copy_from_slice(&n.to_be_bytes());
        }
        t.file("/dev/vda2", h.clone());
        h[208..212].copy_from_slice(&0x0000_dead_u32.to_be_bytes());
        t.file("/dev/vda3", h);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let found = [Obj::new().set("key_file", "/k").set("slot", 1u64).build()];
        assert_eq!(
            other_iterations(&sys, "/dev/vda2", 0, &found, &[]),
            Some(2000)
        );
        assert_eq!(other_iterations(&sys, "/dev/vda2", 1, &[], &[]), None);
        assert_eq!(other_iterations(&sys, "/dev/vda3", 1, &[], &[]), None);
    }

    /// LUKS1 with crypttab's key file in the first active slot: the next
    /// one's count is the passphrase's, but not a slot's that clevis holds
    /// (luksmeta) nor one too cheap for a passphrase; with another before
    /// it, or no other left, no count.
    #[test]
    fn crypttabs_first_luks1_slot_has_the_passphrases_count_too() {
        let other = |slots: &[(usize, u32)], clevis: &[usize], file: u32| {
            let t = tree("lukskeys-tab-other");
            t.file("/etc/keys/x.key", vec![1u8; 64]);
            t.file("/proc/meminfo", "MemAvailable:    4000000 kB\n");
            let mut h = crate::lukscopy::sample_device();
            h.resize(h.len().max(16384), 0);
            h[..8].copy_from_slice(b"LUKS\xba\xbe\0\x01");
            h[104..108].copy_from_slice(&32_u32.to_be_bytes());
            for (i, n) in slots {
                let at = 208 + 48 * i;
                h[at..at + 4].copy_from_slice(&0x00ac_71f3_u32.to_be_bytes());
                h[at + 4..at + 8].copy_from_slice(&n.to_be_bytes());
            }
            if !clevis.is_empty() {
                h[8192..8200].copy_from_slice(b"LUKSMETA");
            }
            for i in clevis {
                let at = 8192 + 16 + 32 * i;
                h[at..at + 16].copy_from_slice(&crate::source::parse::CLEVIS_UUID);
            }
            t.file("/dev/vda2", h);
            let test = format!(
                "cryptsetup open --test-passphrase --verbose --key-file=/etc/keys/x.key {}",
                on("vda2")
            );
            let r = FakeRunner::default().with(&test, &format!("Key slot {file} unlocked.\n"));
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut d = vec![disk(vec![luks("vda2", "1", "null")])];
            d[0].at_mut(&["partitions", "0", "content"])
                .unwrap()
                .put("keyslots_active", slots.len() as u64);
            record(
                &sys,
                &mut [&mut d],
                &tab(&[("vda2", Some("/etc/keys/x.key"))]),
                &Value::Null,
                &[],
            );
            let e = d[0]
                .at(&["partitions", "0", "content", "crypttab_key_file"])
                .unwrap();
            assert_eq!(e.get_u64("slot"), Some(u64::from(file)));
            e.get_u64("other_iterations")
        };
        const K: u32 = 1000;
        assert_eq!(other(&[(0, 500 * K), (1, 600 * K)], &[], 0), Some(600_000));
        assert_eq!(
            other(&[(2, 500 * K), (4, 600 * K), (5, 700 * K)], &[], 2),
            Some(600_000)
        );
        assert_eq!(
            other(&[(0, 500 * K), (1, 300 * K), (2, 700 * K)], &[1], 0),
            Some(700_000)
        );
        assert_eq!(other(&[(0, 500 * K), (1, 300 * K)], &[1], 0), None);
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
    }

    /// A crypttab line giving a device a key (by its device, resolved):
    /// the record tries no other file there; a line with no key: tried.
    #[test]
    fn crypttab_keyed_devices_are_not_tried() {
        let t = tree("lukskeys-keyed");
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        let r =
            FakeRunner::default().with(&format!("{TEST} {}", on("vda3")), "Key slot 1 unlocked.\n");
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "1", "[]"), luks("vda3", "1", "[]")])];
        record(
            &sys,
            &mut [&mut d],
            &tab(&[("vda2", Some("/etc/keys/root.key")), ("vda3", None)]),
            &Value::Null,
            &[],
        );
        assert_eq!(*calls.borrow(), [format!("{TEST} {}", on("vda3"))]);
    }

    /// Another container's crypttab key file is a candidate too; with no
    /// "Key slot" line the slot is null.
    #[test]
    fn other_crypttab_key_file_and_unknown_slot() {
        let t = tree("lukskeys-other");
        t.file("/etc/keys/home.key", vec![1u8; 64]);
        let r = FakeRunner::default().with(
            &format!(
                "cryptsetup open --test-passphrase --verbose --key-file=/etc/keys/home.key {}",
                on("vda2")
            ),
            "Command successful.\n",
        );
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "2", "[]")])];
        record(
            &sys,
            &mut [&mut d],
            &tab(&[("vda2", None), ("vda3", Some("/etc/keys/home.key"))]),
            &Value::Null,
            &[],
        );
        assert_eq!(
            d[0].at(&["partitions", "0", "content", "key_files"])
                .map(Value::compact)
                .as_deref(),
            Some(r#"[{"key_file":"/etc/keys/home.key","slot":null}]"#)
        );
        // The same file written otherwise (`//`, `/./`): not tried, since
        // the boot stage's check compares the path as text.
        for k in ["//etc/keys/home.key", "/etc/./keys/home.key"] {
            let r = FakeRunner::default().with(
                &format!(
                    "cryptsetup open --test-passphrase --verbose --key-file={k} {}",
                    on("vda2")
                ),
                "Key slot 1 unlocked.\n",
            );
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut d = vec![disk(vec![luks("vda2", "2", "[]")])];
            record(
                &sys,
                &mut [&mut d],
                &tab(&[("vda2", None), ("vda3", Some(k))]),
                &Value::Null,
                &[],
            );
            assert_eq!(
                d[0].at(&["partitions", "0", "content", "key_files"]),
                None,
                "{k}"
            );
            assert!(calls.borrow().is_empty(), "{k}: {:?}", calls.borrow());
        }
    }
}
