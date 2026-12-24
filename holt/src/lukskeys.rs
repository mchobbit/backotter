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
//! Only containers load would give such a slot are tried: those no
//! crypttab line names a key for (its key field `none`, `-` or empty, or
//! no line).  A crypttab key file is load's already.  The candidates are
//! `/crypto_keyfile.bin`, mkinitcpio's encrypt-hook file
//! (`boot.initramfs.encrypt_key`), and the key files crypttab names for
//! other containers: each an absolute path in the system's tree (not under
//! /dev, /proc, /sys or /run, not systemd's path:device form), a regular
//! file of at most 8 MiB (cryptsetup's default key-file limit), with no
//! symbolic link on its way, written plainly (no `//` or `/./`).  Nothing
//! is tried under --sysroot (no command runs) or without root, nor on a
//! LUKS2 device whose tokens the dump hasn't.  A test that fails other
//! than with cryptsetup's exit 2 ("No key available"), or runs out of
//! time, is a dump warning: unknown, and nothing recorded.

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
/// check of the restored file (`bko-holt key-path --expect`,
/// crate::keylink) compares the path as text with the one it resolves to,
/// so `/./crypto_keyfile.bin` would never match.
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

/// Records `content.key_files` in each LUKS device of SECTIONS (the dump's
/// disks with their partitions, md and dm devices) that no CRYPTTAB line
/// (the dump's `storage.crypttab`) gives a key for: the candidates
/// (`/crypto_keyfile.bin`, HOOK_FILE, crypttab's other key files) that
/// open it, each with the key slot it opened.
pub(crate) fn record(sys: &Sys, sections: &mut [&mut Vec<Value>], crypttab: &Value, hook_file: Option<&str>) {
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
    let mut candidates: Vec<String> = std::iter::once(CALAMARES_KEY_FILE.to_string())
        .chain(hook_file.map(str::to_string))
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
        let held = token_slots(c);
        let node = d
            .get("path")
            .and_then(Value::as_str)
            .map_or_else(|| format!("/dev/{name}"), str::to_string);
        let header = crate::lukscopy::Header::new(sys, &node);
        let mut found = Vec::new();
        for k in &candidates {
            let key = format!("--key-file={k}");
            let mut args = vec!["open", "--test-passphrase", "--verbose", key.as_str()];
            // A token (systemd-tpm2's) could open it by itself, with
            // no word of the key file: external tokens are left out.
            if version != "1" && !held.is_empty() {
                args.push("--disable-external-tokens");
            }
            // Exit 2 is cryptsetup's "No key available with this
            // passphrase": not a key of it.  Any other failure (no memory
            // for an argon2 slot, a cryptsetup without
            // --disable-external-tokens, the time limit) leaves it
            // unknown, and the restore then gives it no slot: said.
            let test = |on: &str| {
                let args: Vec<&str> = args.iter().copied().chain([on]).collect();
                sys.run_code("cryptsetup", &args)
            };
            let tested = match header.run(test, |r| matches!(r, Some((_, c)) if !matches!(c, 0 | 2))) {
                Ok(r) => r,
                Err(why) => {
                    sys.warn(format!("{node}: the key file {k} wasn't tested, so whether it is a key of the container isn't known, and a restore gives it no key slot: {why}"));
                    continue;
                }
            };
            let out = match tested {
                Some((out, 0)) => out,
                Some((_, 2)) => continue,
                r => {
                    sys.warn(format!(
                        "{node}: cryptsetup's test of the key file {k} {}: whether it is a key of the container isn't known, and a restore gives it no key slot",
                        r.map_or_else(|| "didn't finish".to_string(), |(_, c)| format!("failed (exit {c})"))
                    ));
                    continue;
                }
            };
            let slot = unlocked_slot(&out).filter(|&n| n < slots_of(&version));
            if slot.is_some_and(|n| held.contains(&n)) {
                continue;
            }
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
            .with(&format!("{TEST} {}", on("vda2")), "Key slot 1 unlocked.\nCommand successful.\n")
            .with(&format!("{TEST} {}", on("vda3")), "Key slot 1 unlocked.\nCommand successful.\n");
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut disks = vec![disk(vec![luks("vda2", "2", "[]"), luks("vda3", "2", "[]")])];
        record(&sys, &mut [&mut disks], &tab(&[("vda2", None), ("vda3", None)]), None);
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
        let t = tree("lukskeys-none");
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        let opens = "Key slot 0 unlocked.\n";
        let run = |sys: &Sys, d: &mut Vec<Value>, crypttab: &Value| {
            record(sys, &mut [d], crypttab, None);
            d[0].at(&["partitions", "0", "content", "key_files"]).map(Value::compact)
        };
        // crypttab names the key file for it: load's crypttab path; not tried.
        let r = FakeRunner::default().with(&format!("{TEST} {}", on("vda2")), opens);
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
        assert_eq!(run(&sys, &mut d, &tab(&[("vda2", Some("/crypto_keyfile.bin"))])), None);
        assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
        // The key file doesn't open it (cryptsetup exits 2): nothing, and
        // no warning.
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default().exits(&format!("{TEST} {}", on("vda2")), 2)), true);
        let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
        assert_eq!(run(&sys, &mut d, &Value::Null), None);
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // The test fails otherwise (exit 1: no memory for argon2, an old
        // cryptsetup) or doesn't finish: nothing recorded, and a warning.
        for r in [FakeRunner::default().exits(&format!("{TEST} {}", on("vda2")), 1), FakeRunner::default()] {
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
            assert_eq!(run(&sys, &mut d, &Value::Null), None);
            assert!(
                sys.warnings().iter().any(|w| w.starts_with("/dev/vda2: cryptsetup's test of the key file /crypto_keyfile.bin ")),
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
            Sys::new(t.root(), Box::new(FakeRunner::default().with(&format!("{TEST} {}", on("vda2")), opens)), false),
            Sys::sysroot(t.root(), true),
        ] {
            let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
            assert_eq!(run(&sys, &mut d, &Value::Null), None);
        }
        // A token's slot (systemd-tpm2 opened it, not the file): left out;
        // external tokens are kept out of the test.
        let r = FakeRunner::default().with(&format!("{TEST} --disable-external-tokens {}", on("vda2")), opens);
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "2", r#"[{"id":"0","type":"systemd-tpm2","keyslots":["0"]}]"#)])];
        assert_eq!(run(&sys, &mut d, &Value::Null), None);
        // No key file, or a link in its place: nothing tried.
        for (n, setup) in [("lukskeys-nofile", 0), ("lukskeys-link", 1), ("lukskeys-dirlink", 2), ("lukskeys-empty", 3)] {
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
                .with(&format!("cryptsetup open --test-passphrase --verbose --key-file=/keys/k.bin {}", on("vda2")), opens);
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut d = vec![disk(vec![luks("vda2", "1", "[]")])];
            // /keys/k.bin is crypttab's for another container, reached through a link.
            assert_eq!(run(&sys, &mut d, &tab(&[("vda9", Some("/keys/k.bin"))])), None, "{n}");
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
        record(&sys, &mut [&mut d], &Value::Null, None);
        assert_eq!(
            d[0].at(&["partitions", "0", "content", "key_files"]).map(Value::compact).as_deref(),
            Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":1}]"#)
        );
        assert!(std::fs::read(t.p("/dev/vda2")).unwrap() == vec![3u8; 70_000]);
    }

    /// Another container's crypttab key file is a candidate too; with no
    /// "Key slot" line the slot is null.
    #[test]
    fn other_crypttab_key_file_and_unknown_slot() {
        let t = tree("lukskeys-other");
        t.file("/etc/keys/home.key", vec![1u8; 64]);
        let r = FakeRunner::default().with(
            &format!("cryptsetup open --test-passphrase --verbose --key-file=/etc/keys/home.key {}", on("vda2")),
            "Command successful.\n",
        );
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut d = vec![disk(vec![luks("vda2", "2", "[]")])];
        record(&sys, &mut [&mut d], &tab(&[("vda2", None), ("vda3", Some("/etc/keys/home.key"))]), None);
        assert_eq!(
            d[0].at(&["partitions", "0", "content", "key_files"]).map(Value::compact).as_deref(),
            Some(r#"[{"key_file":"/etc/keys/home.key","slot":null}]"#)
        );
        // The same file written otherwise (`//`, `/./`): not tried, since
        // the boot stage's check compares the path as text.
        for k in ["//etc/keys/home.key", "/etc/./keys/home.key"] {
            let r = FakeRunner::default().with(&format!("cryptsetup open --test-passphrase --verbose --key-file={k} {}", on("vda2")), "Key slot 1 unlocked.\n");
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut d = vec![disk(vec![luks("vda2", "2", "[]")])];
            record(&sys, &mut [&mut d], &tab(&[("vda2", None), ("vda3", Some(k))]), None);
            assert_eq!(d[0].at(&["partitions", "0", "content", "key_files"]), None, "{k}");
            assert!(calls.borrow().is_empty(), "{k}: {:?}", calls.borrow());
        }
    }
}
