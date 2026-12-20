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
//! candidate, read-only, with `cryptsetup open --test-passphrase` (no
//! mapping is made, nothing is written), and records in the LUKS
//! device's content which file opened which key slot
//! (`content.key_files`: `key_file`, `slot`, and for LUKS1 that slot's
//! PBKDF2 `iterations`, read from the header).  load adds the restored
//! file's slot back from that record only (`load::lukskeys`), never from
//! a guess.
//!
//! Only containers load would give such a slot are tried: those no
//! crypttab line names a key for (its key field `none`, `-` or empty, or
//! no line).  A crypttab key file is load's already.  The candidates are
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
//! that slot (exit 0 naming none: it opens the container, the slot
//! unknown, only where no token holds a key slot).  Exit 2 ("No key
//! available"): not a key of it.  Anything else (a token's slot, no slot
//! said where a token holds one, another exit, the time limit) is a dump
//! warning: unknown, and nothing recorded.  Each key file is tried on a device once: dracut's key file's
//! `boot.initramfs.dracut_key.opens` takes the record's answer for it
//! (`crate::keyboard::dracut_key`), never a test of its own beside it,
//! and tries nothing on a container crypttab gives a key, as the record
//! doesn't (`crypttab_keyed`).

use crate::json::{Obj, Value};
use crate::sys::Sys;

/// Calamares's luksbootkeyfile key file.
pub(crate) const CALAMARES_KEY_FILE: &str = "/crypto_keyfile.bin";

/// cryptsetup's default largest key file (`--keyfile-size`'s default
/// limit, 8 MiB): a larger one isn't a key file it reads whole.
const KEY_FILE_MAX: u64 = 8 << 20;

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

/// Whether K names a file a restore brings back: an absolute path, no
/// `..`, not systemd's path:device form, not under /dev, /proc, /sys or
/// /run (load's `restorable_key_file`, the same rule), written in its
/// one plain form (`normal_path`).
fn restorable(k: &str) -> bool {
    crate::load::commands::restorable_key_file(k) && normal_path(k)
}

/// Whether the absolute path K is written in its one plain form: no empty
/// component (`//`, a trailing `/`), no `.` or `..`.  The boot stage's
/// check of the restored file compares the path as text with what
/// `readlink -f` gives, so `/./crypto_keyfile.bin` would never match.
pub(crate) fn normal_path(k: &str) -> bool {
    k.strip_prefix('/')
        .is_some_and(|r| r.split('/').all(|c| !matches!(c, "" | "." | "..")))
}

/// Whether K, in SYS's tree, is a regular file of 1 byte to `KEY_FILE_MAX`
/// with no symbolic link anywhere on its path (neither it nor a directory
/// above it): what cryptsetup reads is then the file the backup has.
fn plain_file(sys: &Sys, k: &str) -> bool {
    if !restorable(k) {
        return false;
    }
    let p = sys.p(k);
    let Ok(m) = std::fs::symlink_metadata(&p) else {
        return false;
    };
    if !m.file_type().is_file() || m.len() == 0 || m.len() > KEY_FILE_MAX {
        return false;
    }
    let root = std::fs::canonicalize(sys.root()).unwrap_or_else(|_| sys.root().to_path_buf());
    std::fs::canonicalize(&p).is_ok_and(|c| c == root.join(k.trim_start_matches('/')))
}

/// The key slot cryptsetup's `--verbose` output says opened: its
/// "Key slot N unlocked." line.  None when there is none (a cryptsetup
/// that doesn't say).
pub(crate) fn unlocked_slot(out: &str) -> Option<u64> {
    out.lines().find_map(|l| {
        l.trim()
            .strip_prefix("Key slot ")?
            .strip_suffix(" unlocked.")?
            .parse()
            .ok()
    })
}

/// The LUKS2 key slots a token holds (systemd-tpm2's, -fido2's, clevis's):
/// a file opening one would be a token's key, never a key file's.
pub(crate) fn token_slots(c: &Value) -> Vec<u64> {
    c.get("tokens")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("keyslots").and_then(Value::as_array))
        .flatten()
        .filter_map(|k| {
            k.as_u64()
                .or_else(|| k.as_str().and_then(|s| s.parse().ok()))
        })
        .collect()
}

/// LUKS1 key slot N's PBKDF2 iterations, from the header on NODE: None
/// unless the slot is active there.
fn luks1_iterations(sys: &Sys, node: &str, n: u64) -> Option<u64> {
    use crate::bytes::{ByteSource, be32, sub};
    if n >= LUKS1_SLOTS {
        return None;
    }
    let src = sys.open_dev(node)?;
    let b = src.read_exact_at(0, 4096)?;
    if sub(&b, 0, 6) != b"LUKS\xba\xbe" {
        return None;
    }
    let at = 208 + 48 * usize::try_from(n).ok()?;
    (be32(&b, at) == 0x00ac_71f3).then(|| u64::from(be32(&b, at + 4)))
}

/// What `test_key` found of a key file on a LUKS device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyTest {
    /// cryptsetup's exit 0, opening the key slot it named, which no token
    /// holds (None: it named none, on a header where no token holds a key
    /// slot).
    Opens(Option<u64>),
    /// Exit 2, "No key available with this passphrase": not a key of it.
    NotKey,
    /// Anything else: not known, and a dump warning says why.
    Unknown,
}

/// How `test_key` knows a device again: its node with the links on its
/// way followed (/dev/disk/by-uuid/U and /dev/vda2 are one), in the tree.
fn device_id(sys: &Sys, node: &str) -> String {
    let root = std::fs::canonicalize(sys.root()).unwrap_or_else(|_| sys.root().to_path_buf());
    std::fs::canonicalize(sys.p(node))
        .ok()
        .and_then(|c| c.strip_prefix(&root).ok().map(|r| format!("/{}", r.display())))
        .unwrap_or_else(|| node.to_string())
}

/// Whether the key file K opens the LUKS VERSION ("1" or "2") device NODE,
/// whose header (`content`, or the probe's details) is HEADER: cryptsetup's
/// read-only test, run once per key file and device (`Sys::key_test`
/// keeps the answer; `record` and `crate::keyboard::dracut_key` both ask).
/// The caller has checked the dump runs commands, as root.
pub(crate) fn test_key(sys: &Sys, k: &str, node: &str, version: &str, header: &Value) -> KeyTest {
    if let Some(t) = kept_test(sys, k, node) {
        return t;
    }
    let t = test_key_once(sys, k, node, version, header);
    sys.keep_key_test((k.to_string(), device_id(sys, node)), t);
    t
}

/// `test_key`'s answer for the key file K on the device NODE, when it has
/// tried them: no header read, no cryptsetup run.
pub(crate) fn kept_test(sys: &Sys, k: &str, node: &str) -> Option<KeyTest> {
    sys.key_test(&(k.to_string(), device_id(sys, node)))
}

/// Whether `record` found a crypttab line giving the device NODE a key
/// (its kernel name, links followed, the line's `resolves_to`): it tried
/// no key file there, and `crate::keyboard::dracut_key` tries none.  The
/// record is made first (`crate::report::build`).
pub(crate) fn crypttab_keyed(sys: &Sys, node: &str) -> bool {
    let id = device_id(sys, node);
    id.rsplit('/').next().is_some_and(|n| sys.crypttab_keyed(n))
}

/// `test_key`'s one cryptsetup run.
fn test_key_once(sys: &Sys, k: &str, node: &str, version: &str, header: &Value) -> KeyTest {
    let unknown = |why: String| {
        sys.warn(format!(
            "{node}: cryptsetup's read-only test of the key file {k} {why}: whether it is a key of the container isn't known, and a restore gives it no key slot"
        ));
        KeyTest::Unknown
    };
    let tokens = header.get("tokens").and_then(Value::as_array);
    match version {
        "1" => {}
        "2" if tokens.is_some() => {}
        "2" => return unknown("wasn't made (the LUKS2 header's tokens weren't read)".to_string()),
        v => return unknown(format!("wasn't made (LUKS version {v:?})")),
    }
    // A token (systemd-tpm2's) could open it by itself, with no word of
    // the key file: external tokens are left out, and a token's slot is
    // no answer.  A token that holds no key slot (`token_slots`) opens
    // none: no guard for it.
    let held = token_slots(header);
    let tokened = version == "2" && !held.is_empty();
    let key = format!("--key-file={k}");
    let mut args = vec!["open", "--test-passphrase", "--verbose", key.as_str()];
    if tokened {
        args.push("--disable-external-tokens");
    }
    args.push(node);
    // Exit 2 is cryptsetup's "No key available with this passphrase": not
    // a key of it.  Any other failure (no memory for an argon2 slot, a
    // cryptsetup without --disable-external-tokens, the time limit) leaves
    // it unknown, and the restore then gives it no slot: said.
    match sys.run_code("cryptsetup", &args) {
        Some((out, 0)) => match unlocked_slot(&out).filter(|&n| n < slots_of(version)) {
            Some(n) if held.contains(&n) => unknown(format!("opened key slot {n}, which a token holds")),
            Some(n) => KeyTest::Opens(Some(n)),
            None if !tokened => KeyTest::Opens(None),
            None => unknown("succeeded but didn't say which key slot opened, and a token of the header holds a key slot".to_string()),
        },
        Some((_, 2)) => KeyTest::NotKey,
        r => unknown(r.map_or_else(|| "didn't finish".to_string(), |(_, c)| format!("failed (exit {c})"))),
    }
}

/// Records `content.key_files` in each LUKS device of SECTIONS (the dump's
/// disks with their partitions, md and dm devices) that no CRYPTTAB line
/// (the dump's `storage.crypttab`) gives a key for: the candidates
/// (`/crypto_keyfile.bin`, INITRAMFS_KEYS (mkinitcpio's encrypt-hook file
/// and dracut's `install_items` one, `rd.luks.key=`'s path among them),
/// crypttab's other key files) that open it (`test_key`), each with the
/// key slot it opened.
pub(crate) fn record(sys: &Sys, sections: &mut [&mut Vec<Value>], crypttab: &Value, initramfs_keys: &[String]) {
    if !sys.privileged || !sys.runs_commands() {
        return;
    }
    let tab: Vec<(Option<String>, Option<String>)> = crypttab
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            (
                e.get("resolves_to").and_then(Value::as_str).map(str::to_string),
                e.get("key_file").and_then(Value::as_str).map(str::to_string),
            )
        })
        .collect();
    // Kept for `dracut_key`'s `opens`, made after this: it tries nothing
    // where this doesn't (`crypttab_keyed`).
    sys.keep_crypttab_keyed(
        tab.iter()
            .filter(|(_, k)| k.is_some())
            .filter_map(|(to, _)| to.clone())
            .collect(),
    );
    let mut candidates: Vec<String> = std::iter::once(CALAMARES_KEY_FILE.to_string())
        .chain(initramfs_keys.iter().cloned())
        .chain(tab.iter().filter_map(|(_, k)| k.clone()))
        .filter(|k| plain_file(sys, k))
        .collect();
    candidates.sort();
    candidates.dedup();
    if candidates.is_empty() {
        return;
    }
    let each = |d: &mut Value| {
        let Some(name) = d.get("name").and_then(Value::as_str).map(str::to_string) else {
            return;
        };
        let Some(c) = d.get("content") else {
            return;
        };
        if c.get("type").and_then(Value::as_str) != Some("crypto_LUKS") {
            return;
        }
        // crypttab gives it a key (a file, or a keyctl name): load's
        // own key steps cover it, and nothing is tried.
        if tab
            .iter()
            .any(|(to, k)| to.as_deref() == Some(name.as_str()) && k.is_some())
        {
            return;
        }
        let version = c.get("version").and_then(Value::as_str).unwrap_or("2").to_string();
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
        let mut found = Vec::new();
        for k in &candidates {
            let KeyTest::Opens(slot) = test_key(sys, k, &node, &version, c) else {
                continue;
            };
            let mut e = Obj::new().set("key_file", k.as_str()).set("slot", slot);
            if version == "1" {
                e.put_some("iterations", slot.and_then(|n| luks1_iterations(sys, &node, n)));
            }
            found.push(e.build());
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    #[test]
    fn normal_path_is_the_plain_form() {
        assert!(normal_path("/crypto_keyfile.bin") && normal_path("/etc/keys/x.key"));
        for k in ["//crypto_keyfile.bin", "/./crypto_keyfile.bin", "/etc/keys/", "/etc/../x", "crypto_keyfile.bin", "/"] {
            assert!(!normal_path(k), "{k}");
        }
    }

    #[test]
    fn unlocked_slot_reads_verbose_output() {
        assert_eq!(unlocked_slot("Key slot 1 unlocked.\nCommand successful.\n"), Some(1));
        assert_eq!(unlocked_slot("No usable token is available.\nKey slot 0 unlocked.\n"), Some(0));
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
                .map(|(to, k)| Obj::new().set("resolves_to", *to).set("key_file", *k).build())
                .collect(),
        )
    }

    const TEST: &str = "cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin";

    /// The Linux Lite shape: crypttab `none` on both, the key file in slot
    /// 1 of each; recorded on each, with the slot.
    #[test]
    fn records_the_slot_a_key_file_opens() {
        let t = Tree::new("lukskeys-record");
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        let r = FakeRunner::default()
            .with(&format!("{TEST} /dev/vda2"), "Key slot 1 unlocked.\nCommand successful.\n")
            .with(&format!("{TEST} /dev/vda3"), "Key slot 1 unlocked.\nCommand successful.\n");
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut disks = vec![disk(vec![luks("vda2", "2", "[]"), luks("vda3", "2", "[]")])];
        record(&sys, &mut [&mut disks], &tab(&[("vda2", None), ("vda3", None)]), &[]);
        for i in ["0", "1"] {
            assert_eq!(
                disks[0].at(&["partitions", i, "content", "key_files"]).map(Value::compact).as_deref(),
                Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":1}]"#)
            );
        }
        assert_eq!(calls.borrow().len(), 2, "{:?}", calls.borrow());
    }

    /// Nothing tried or recorded: crypttab names a key for it; the file
    /// fails; no key file; a link; not root; --sysroot; a token's slot.
    #[test]
    fn records_nothing_it_did_not_see() {
        let t = Tree::new("lukskeys-none");
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        let opens = "Key slot 0 unlocked.\n";
        let run = |sys: &Sys, d: &mut Vec<Value>, crypttab: &Value| {
            record(sys, &mut [d], crypttab, &[]);
            d[0].at(&["partitions", "0", "content", "key_files"]).map(Value::compact)
        };
        // crypttab names the key file for it: load's crypttab path; not tried.
        let r = FakeRunner::default().with(&format!("{TEST} /dev/vda2"), opens);
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
        assert_eq!(run(&sys, &mut d, &tab(&[("vda2", Some("/crypto_keyfile.bin"))])), None);
        assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
        // The key file doesn't open it (cryptsetup exits 2): nothing, and
        // no warning.
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default().exits(&format!("{TEST} /dev/vda2"), 2)), true);
        let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
        assert_eq!(run(&sys, &mut d, &Value::Null), None);
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // The test fails otherwise (exit 1: no memory for argon2, an old
        // cryptsetup) or doesn't finish: nothing recorded, and a warning.
        for r in [FakeRunner::default().exits(&format!("{TEST} /dev/vda2"), 1), FakeRunner::default()] {
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
            assert_eq!(run(&sys, &mut d, &Value::Null), None);
            assert!(
                sys.warnings().iter().any(|w| w.starts_with("/dev/vda2: cryptsetup's read-only test of the key file /crypto_keyfile.bin ")),
                "{:?}",
                sys.warnings()
            );
        }
        // LUKS2 whose tokens the dump hasn't: not tried (a token could
        // open it by itself).
        let r = FakeRunner::default().with(&format!("{TEST} /dev/vda2"), opens);
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "2", "null")])];
        assert_eq!(run(&sys, &mut d, &Value::Null), None);
        assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
        // Not root, or --sysroot: nothing runs.
        for sys in [
            Sys::new(t.root(), Box::new(FakeRunner::default().with(&format!("{TEST} /dev/vda2"), opens)), false),
            Sys::sysroot(t.root(), true),
        ] {
            let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
            assert_eq!(run(&sys, &mut d, &Value::Null), None);
        }
        // A token's slot (systemd-tpm2 opened it, not the file): left out;
        // external tokens are kept out of the test.
        let r = FakeRunner::default().with(&format!("{TEST} --disable-external-tokens /dev/vda2"), opens);
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "2", r#"[{"id":"0","type":"systemd-tpm2","keyslots":["0"]}]"#)])];
        assert_eq!(run(&sys, &mut d, &Value::Null), None);
        // No key file, or a link in its place: nothing tried.
        for (n, setup) in [("lukskeys-nofile", 0), ("lukskeys-link", 1), ("lukskeys-dirlink", 2), ("lukskeys-empty", 3)] {
            let t = Tree::new(n);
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
                .with(&format!("{TEST} /dev/vda2"), opens)
                .with("cryptsetup open --test-passphrase --verbose --key-file=/keys/k.bin /dev/vda2", opens);
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
            // /keys/k.bin is crypttab's for another container, reached through a link.
            assert_eq!(run(&sys, &mut d, &tab(&[("vda9", Some("/keys/k.bin"))])), None, "{n}");
            assert!(calls.borrow().is_empty(), "{n}: {:?}", calls.borrow());
        }
    }

    /// A LUKS2 token that holds no key slot is no token here (`token_slots`
    /// empty): the test runs without `--disable-external-tokens`, and a
    /// success naming no slot opens the container, the slot unknown, as on
    /// a header with no token.  The record keeps it (slot null).
    #[test]
    fn token_holding_no_slot_is_no_guard() {
        let t = Tree::new("lukskeys-slotless-token");
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        let r = FakeRunner::default().with(&format!("{TEST} /dev/vda2"), "Command successful.\n");
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let tokens = r#"[{"id":"0","type":"systemd-recovery","keyslots":[]}]"#;
        let mut d = vec![disk(vec![luks("vda2", "2", tokens)])];
        record(&sys, &mut [&mut d], &tab(&[("vda2", None)]), &[]);
        assert_eq!(
            d[0].at(&["partitions", "0", "content", "key_files"]).map(Value::compact).as_deref(),
            Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":null}]"#)
        );
        assert_eq!(*calls.borrow(), [format!("{TEST} /dev/vda2")]);
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // A token holding a slot: guarded, and no slot said is unknown.
        let guarded = format!("{TEST} --disable-external-tokens /dev/vda2");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default().with(&guarded, "Command successful.\n")), true);
        let h = crate::json::parse(r#"{"tokens":[{"type":"systemd-tpm2","keyslots":["0"]}]}"#).unwrap();
        assert_eq!(test_key(&sys, "/crypto_keyfile.bin", "/dev/vda2", "2", &h), KeyTest::Unknown);
        assert!(sys.warnings().iter().any(|w| w.contains("a token of the header holds a key slot")), "{:?}", sys.warnings());
    }

    /// A crypttab line giving a device a key: the record tries nothing
    /// there and keeps it (`crypttab_keyed`, by kernel name, links
    /// followed) for `dracut_key`'s `opens`; a line with no key isn't kept.
    #[test]
    fn crypttab_keyed_devices_are_kept() {
        let t = Tree::new("lukskeys-keyed");
        t.file("/crypto_keyfile.bin", vec![7u8; 2048])
            .file("/dev/vda2", "")
            .symlink("/dev/disk/by-uuid/40c0ffee-0000-4000-8000-000000000002", "../../vda2");
        let r = FakeRunner::default().with(&format!("{TEST} /dev/vda3"), "Key slot 1 unlocked.\n");
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "1", "[]"), luks("vda3", "1", "[]")])];
        record(&sys, &mut [&mut d], &tab(&[("vda2", Some("/etc/keys/root.key")), ("vda3", None)]), &[]);
        assert_eq!(*calls.borrow(), [format!("{TEST} /dev/vda3")]);
        assert!(crypttab_keyed(&sys, "/dev/vda2"));
        assert!(crypttab_keyed(&sys, "/dev/disk/by-uuid/40c0ffee-0000-4000-8000-000000000002"));
        assert!(!crypttab_keyed(&sys, "/dev/vda3"));
        // Not root: nothing kept (and nothing tried).
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        record(&sys, &mut [&mut d], &tab(&[("vda2", Some("/etc/keys/root.key"))]), &[]);
        assert!(!crypttab_keyed(&sys, "/dev/vda2"));
    }

    /// Another container's crypttab key file is a candidate too; with no
    /// "Key slot" line the slot is null.
    #[test]
    fn other_crypttab_key_file_and_unknown_slot() {
        let t = Tree::new("lukskeys-other");
        t.file("/etc/keys/home.key", vec![1u8; 64]);
        let r = FakeRunner::default().with(
            "cryptsetup open --test-passphrase --verbose --key-file=/etc/keys/home.key /dev/vda2",
            "Command successful.\n",
        );
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "2", "[]")])];
        record(&sys, &mut [&mut d], &tab(&[("vda2", None), ("vda3", Some("/etc/keys/home.key"))]), &[]);
        assert_eq!(
            d[0].at(&["partitions", "0", "content", "key_files"]).map(Value::compact).as_deref(),
            Some(r#"[{"key_file":"/etc/keys/home.key","slot":null}]"#)
        );
        // The same file written otherwise (`//`, `/./`): not tried, since
        // the boot stage's check compares the path as text.
        for k in ["//etc/keys/home.key", "/etc/./keys/home.key"] {
            let r = FakeRunner::default().with(&format!("cryptsetup open --test-passphrase --verbose --key-file={k} /dev/vda2"), "Key slot 1 unlocked.\n");
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut d = vec![disk(vec![luks("vda2", "2", "[]")])];
            record(&sys, &mut [&mut d], &tab(&[("vda2", None), ("vda3", Some(k))]), &[]);
            assert_eq!(d[0].at(&["partitions", "0", "content", "key_files"]), None, "{k}");
            assert!(calls.borrow().is_empty(), "{k}: {:?}", calls.borrow());
        }
    }
}
