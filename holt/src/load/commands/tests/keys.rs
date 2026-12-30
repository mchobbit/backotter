//! Tests of commands/keys.rs.

use super::{
    ARGON2_SLOT0, DATA_UUID, GRUB_212, PBKDF2_SLOT1, boot_key_adds, built_from, built_pairs,
    data_content, data_crypttab, data_luks, every_command, fakes, grub_luks_layout, luks_format_of,
    root_passphrase, swapped, text, typed_keyslots,
};
use crate::json::Value;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::keys::{
    luks_key_test, luks_key_test_slot, temp_key_gone_text, temp_key_removal,
};
use crate::load::layout::sample;
use crate::load::{RUN_DIR, Stage};

/// The boot key steps' test (`luks_key_test`), run by sh with a
/// `cryptsetup` that exits CODE: 0 runs the "opens" arm, 2 the "doesn't"
/// arm, and anything else (argon2's ENOMEM is 3) runs neither and fails
/// with that status, saying so.
#[test]
fn a_luks_key_test_acts_only_on_its_two_answers() {
    let run = |code: u8| {
        let script = luks_key_test("/k", "/dev/vdb3", "echo opens", "echo not");
        let out = std::process::Command::new("sh")
            .args([
                "-c",
                &format!("cryptsetup() {{ return {code}; }}; {script}"),
            ])
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    assert_eq!(run(0), (Some(0), "opens\n".into(), String::new()));
    assert_eq!(run(2), (Some(0), "not\n".into(), String::new()));
    for code in [1, 3, 5] {
        let (st, out, err) = run(code);
        assert_eq!((st, out.as_str()), (Some(i32::from(code)), ""), "{code}");
        assert!(err.contains(&format!("on /dev/vdb3: exit {code}")), "{err}");
    }
}

/// crypto-2: crypttab names a key file and the source's header had two
/// keyslots no token holds (the install's passphrase and the key file's):
/// the passphrase's must be made again (asked for), or load must say that
/// it isn't.
#[test]
fn a_passphrase_keyslot_beside_a_crypttab_key_file_is_not_dropped_silently() {
    let slots = format!(
        r#", "keyslots": [{ARGON2_SLOT0}, {}], "tokens": []"#,
        ARGON2_SLOT0.replace(r#""id": "0""#, r#""id": "1""#)
    );
    let b = built_from(
        &data_luks(&slots, Some("/etc/keys/data.key"), &["luks"]),
        &[],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let steps = every_command(&b);
    assert!(
        steps.contains(&format!("--key-file={RUN_DIR}/keys/data /dev/vdb2\n"))
            && steps.contains("cryptsetup luksRemoveKey /dev/vdb2"),
        "{steps}"
    );
    let said = b
        .problems
        .iter()
        .chain(&b.notes)
        .any(|m| m.contains("passphrase") || m.contains("keyslot"));
    assert!(
        said || !typed_keyslots(&b, "/dev/vdb2").is_empty(),
        "the source's passphrase keyslot is neither made again nor spoken of: notes {:?}\n{steps}",
        b.notes
    );
}

/// crypto-5: crypttab's `key-slot=` has cryptsetup try that slot alone, so
/// the key file's (or the passphrase's) keyslot must be made in it, or load
/// must refuse.
#[test]
fn crypttab_key_slot_is_the_slot_the_key_gets() {
    let mut wrong = Vec::new();
    for (key, slot) in [(Some("/etc/keys/data.key"), 0), (None, 1)] {
        let option = format!("key-slot={slot}");
        let b = built_from(&data_luks("", key, &["luks", &option]), &[]);
        let cryptsetup: Vec<String> = every_command(&b)
            .lines()
            .filter(|l| l.contains("cryptsetup "))
            .map(str::to_string)
            .collect();
        assert!(
            cryptsetup.iter().any(|l| l.contains("luksFormat")),
            "{cryptsetup:#?}"
        );
        let pinned = cryptsetup.iter().any(|l| {
            [
                format!("key-slot={slot}"),
                format!("key-slot {slot}"),
                format!(" -S {slot}"),
            ]
            .iter()
            .any(|x| l.contains(x.as_str()))
        });
        if !pinned && !b.problems.iter().any(|p| p.contains("key-slot")) {
            wrong.push(format!(
                "{option}, key {key:?}: problems {:?}, {cryptsetup:#?}",
                b.problems
            ));
        }
    }
    assert!(wrong.is_empty(), "key-slot= isn't honoured: {wrong:#?}");
}

/// The temporary key's removal (`temp_key_removal`, both kinds of boot
/// key step that make it) under sh with a fake cryptsetup: with the key
/// gone, no cryptsetup, exit 0 as before, and one `warning:` line naming
/// the device and how to find and remove the leftover keyslot by hand;
/// with the key there (and opening the device), luksRemoveKey and no
/// warning.
#[test]
fn temp_key_removal_warns_when_the_temporary_key_is_gone() {
    let d = crate::testutil::TempDir::new("temp-key-removal");
    let log = d.path().join("log");
    let fake = d.path().join("cryptsetup");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho \"cryptsetup $*\" >> {}\nexit 0\n",
            log.display()
        ),
    )
    .unwrap();
    crate::testutil::executable(&fake);
    let tmp = d
        .path()
        .join("keys/cryptdata")
        .to_string_lossy()
        .into_owned();
    let script = temp_key_removal(
        &tmp,
        "cryptdata",
        "/dev/vdb3",
        "/mnt/bko-target",
        "/crypto_keyfile.bin",
        " --keyfile-offset=512 --keyfile-size=4096",
    );
    let run = || {
        std::process::Command::new("sh")
            .args(["-c", &script])
            .env("PATH", format!("{}:/usr/bin:/bin", d.path().display()))
            .output()
            .unwrap()
    };
    let o = run();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert!(
        !log.exists(),
        "no cryptsetup: {}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );
    let w: Vec<&str> = err.lines().filter(|l| l.contains("warning:")).collect();
    assert_eq!(
        w,
        [temp_key_gone_text(
            &tmp,
            "cryptdata",
            "/dev/vdb3",
            "/mnt/bko-target",
            "/crypto_keyfile.bin",
            " --keyfile-offset=512 --keyfile-size=4096"
        )],
        "{err}"
    );
    // The restored key file's keyslot (GRUB's cryptodisk, the encrypt
    // hook, crypttab unlock with it) and a token's are named to keep, the
    // key file tested with crypttab's slice, so a passphrase-only test
    // can't make either look like the leftover one.
    for part in [
        "warning: cryptdata: the temporary key ",
        "its keyslot on /dev/vdb3, if one is left, was not removed",
        "cryptsetup luksDump /dev/vdb3",
        "cryptsetup open --test-passphrase --key-slot=N /dev/vdb3",
        "cryptsetup open --test-passphrase --key-slot=N --key-file=/mnt/bko-target/crypto_keyfile.bin --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 whether the restored key file /crypto_keyfile.bin does",
        "Keep the keyslot of the restored key file: the restored system unlocks /dev/vdb3 with it.",
        "every keyslot the Tokens section of luksDump names (systemd-tpm2, systemd-fido2, clevis)",
        "cryptsetup luksKillSlot /dev/vdb3 N, giving a key that opens another keyslot (the passphrase it asks for, or --key-file=FILE)",
        "Never remove the last keyslot a key you have opens.",
    ] {
        assert!(w[0].contains(part), "{part}: {}", w[0]);
    }
    std::fs::create_dir_all(d.path().join("keys")).unwrap();
    std::fs::write(&tmp, b"k").unwrap();
    let o = run();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert!(err.is_empty(), "{err}");
    let ran = std::fs::read_to_string(&log).unwrap();
    assert!(
        ran.ends_with(&format!("cryptsetup luksRemoveKey /dev/vdb3 {tmp}\n")),
        "{ran}"
    );
}

/// crypto-5, what each key gets: with a key file, the key file's
/// luksAddKey takes keyslot N (and its test asks that keyslot alone),
/// while luksFormat's key, temporary or --key-file's, takes another; a
/// typed passphrase is luksFormat's, in N.  Both spellings; a keyslot the
/// header can't have, or none at all, leaves the steps as they were.
#[test]
fn crypttab_key_slot_goes_to_the_key_crypttab_opens_with() {
    let key = Some("/etc/keys/data.key");
    let slot_args = |v: &[String]| -> Vec<String> {
        v.iter()
            .filter(|a| a.starts_with("--key-slot"))
            .cloned()
            .collect()
    };
    // The key file, temporary key: keyslot 0 is the key file's.
    for (option, n, other) in [
        ("key-slot=0", 0, 1),
        ("keyslot=2", 2, 0),
        ("key-slot=1", 1, 0),
    ] {
        let b = built_from(&data_luks("", key, &["luks", option]), &[]);
        assert!(b.problems.is_empty(), "{option}: {:?}", b.problems);
        let f = luks_format_of(&b);
        assert_eq!(
            slot_args(&f),
            [format!("--key-slot={other}")],
            "{option}: {f:?}"
        );
        let adds = boot_key_adds(&b);
        assert_eq!(adds.len(), 1, "{option}: {adds:#?}");
        assert!(
            adds[0].contains(&format!(
                "cryptsetup open --test-passphrase --key-slot={n} --key-file="
            )) && adds[0].contains(&format!(
                "cryptsetup luksAddKey --key-file={RUN_DIR}/keys/data --key-slot={n} /dev/vdb2 "
            )),
            "{option}: {}",
            adds[0]
        );
    }
    // --key-file given: its key takes another keyslot, the key file's is
    // added in N beside it.
    let b = built_from(
        &data_luks("", key, &["luks", "key-slot=0"]),
        &["--key-file", "data=/root/pass"],
    );
    assert_eq!(slot_args(&luks_format_of(&b)), ["--key-slot=1"]);
    let adds = boot_key_adds(&b);
    assert_eq!(adds.len(), 1, "{adds:#?}");
    assert!(
        adds[0].contains("--test-passphrase --key-slot=0 ")
            && adds[0].contains("luksAddKey --key-file=/root/pass --key-slot=0 /dev/vdb2 "),
        "{}",
        adds[0]
    );
    // A typed passphrase (no key file): luksFormat's, in N; nothing in boot.
    let b = built_from(&data_luks("", None, &["luks", "key-slot=3"]), &[]);
    assert_eq!(slot_args(&luks_format_of(&b)), ["--key-slot=3"]);
    assert!(boot_key_adds(&b).is_empty());
    // As before: no key-slot=, or one LUKS2 hasn't (a note says so).
    for (opts, noted) in [(&["luks"][..], false), (&["luks", "key-slot=32"][..], true)] {
        for k in [key, None] {
            let b = built_from(&data_luks("", k, opts), &[]);
            // The temporary key's removal says how to test a key against
            // one keyslot (--key-slot=N) should that key be gone
            // (temp_key_gone_text): no keyslot option on any cryptsetup.
            let all = every_command(&b).replace("--key-slot=N ", "");
            assert!(!all.contains("key-slot"), "{opts:?} {k:?}: {all}");
            assert_eq!(
                b.notes.iter().any(|n| n.contains("key-slot=32")),
                noted,
                "{opts:?}: {:?}",
                b.notes
            );
        }
    }
}

/// A link refusal's text with crypttab's key-slot=N names the keyslot
/// the format stage put its key in (luksFormat's --key-slot=M) as the one
/// a temporary key is in (crate::keylink's refused_text works M out
/// on its own): with the temporary key alone (`Kept::Temp`) and beside
/// GRUB's passphrase (`Kept::TempOr`), for N 0 and not 0; and only if the
/// format stage had no --key-file, whose key M would hold instead.
#[test]
fn a_key_slot_refusal_names_the_format_stage_keyslot() {
    let key = Some("/etc/keys/data.key");
    let cryptodisk = |opt: &str| {
        let t = swapped(
            &sample::luks_keyfile(),
            r#""key_file": "/etc/keys/root.key", "options": ["luks"]"#,
            &format!(r#""key_file": "/etc/keys/root.key", "options": ["luks", "{opt}"]"#),
        );
        let t = swapped(
            &t,
            r#",
      {"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"}"#,
            "",
        );
        let t = swapped(
            &t,
            r#""mounts": []"#,
            r#""mounts": [{"target": "/", "source": "/dev/mapper/cryptroot", "device": "dm-1", "fstype": "btrfs", "size_bytes": 14178844672, "used_bytes": 2147483648}]"#,
        );
        swapped(
            &t,
            r#""grub": {"debconf""#,
            r#""grub": {"default_grub": {"GRUB_ENABLE_CRYPTODISK": "y"}, "debconf""#,
        )
    };
    for n in [0u64, 1, 2] {
        let opt = format!("key-slot={n}");
        for (kind, layout, dev, grub) in [
            (
                "temporary key",
                data_luks("", key, &["luks", &opt]),
                "/dev/vdb2",
                false,
            ),
            ("GRUB's cryptodisk", cryptodisk(&opt), "/dev/vdb3", true),
        ] {
            let tag = format!("{kind}, {opt}");
            let b = built_from(&layout, &[]);
            assert!(b.problems.is_empty(), "{tag}: {:?}", b.problems);
            let f = luks_format_of(&b);
            let m: Vec<&String> = f.iter().filter(|a| a.starts_with("--key-slot=")).collect();
            assert_eq!(m.len(), 1, "{tag}: {f:?}");
            let m = m[0].trim_start_matches("--key-slot=");
            assert_ne!(m, n.to_string(), "{tag}: {f:?}");
            let adds = boot_key_adds(&b);
            assert_eq!(adds.len(), 1, "{tag}: {adds:#?}");
            // The temporary key's removal, its own step or the end of the
            // one that adds the key file's keyslot (GRUB's cryptodisk):
            // a key step that `warns`, so the terminal has its warning
            // should the temporary key be gone (temp_key_removal).
            let removals: Vec<&Cmd> = b
                .stage(Stage::Boot)
                .iter()
                .filter(|c| c.argv.last().is_some_and(|s| s.contains("luksRemoveKey")))
                .collect();
            assert_eq!(removals.len(), 1, "{tag}: {removals:#?}");
            assert!(
                removals[0].warns && removals[0].key_step,
                "{tag}: {:?}",
                removals[0]
            );
            assert_eq!(
                adds[0].contains(
                    "else leave --key-file=OLD out and type the passphrase GRUB asks for"
                ),
                grub,
                "{tag}: {}",
                adds[0]
            );
            assert!(
                adds[0].contains(&format!(
                    "; if the format stage had no --key-file, that boot stage also removes its temporary key from keyslot {m} while this run still has the key, else (a reboot since) the key stays in keyslot {m}: remove it then (cryptsetup luksKillSlot --key-file=FILE {dev} {m})"
                )) && adds[0].matches("luksKillSlot --key-file=FILE").count() == 1,
                "{tag}: {}",
                adds[0]
            );
        }
    }
}

/// The boot stage's --key-file key step as the plan writes it, run by sh
/// with a fake bko-holt (`BKO_HOLT`, as exec gives a key step) and
/// cryptsetup (crate::keylink::or_fail, `Kept::Given`).  Crypttab's key
/// file refused with no link on its path (3) fails the step, no key
/// tested, nothing labelled a warning.  Refused with a link (4), it gets
/// no keyslot and a warning once --key-file's key opens the container;
/// with crypttab's key-slot=0 only if it opens keyslot 0, the one the
/// restored boot tries, which the format stage left free for the key file
/// (`crypttab_key_slot_goes_to_the_key_crypttab_opens_with`): an empty
/// keyslot 0 fails the step, nothing changed.  Resolved, the key file's
/// keyslot is added beside --key-file's, in keyslot 0 with key-slot=0.
#[test]
fn a_key_file_key_step_under_sh() {
    let key = Some("/etc/keys/data.key");
    let d = crate::testutil::TempDir::new("load-key-file-step-sh");
    let log = d.path().join("log");
    let bin = fakes(
        d.path(),
        &[
            (
                "cryptsetup",
                format!(
                    "echo \"cryptsetup $*\" >> {}; case \"$*\" in *--test-passphrase*--key-slot=*--key-file=/root/pass*) exit \"${{OPENS#*:}}\" ;; *--test-passphrase*--key-file=/root/pass*) exit \"${{OPENS%%:*}}\" ;; *--test-passphrase*) exit 2 ;; esac; exit 0",
                    log.display()
                ),
            ),
            (
                "holt",
                "[ \"$CODE\" = 0 ] && { echo /t/root/k; exit 0; }; o=2; p=; for a; do case $a in --warn) p='warning: ' ;; --why-on-stdout) o=1 ;; esac; done; echo \"${p}bko-holt key-path: /etc/keys/data.key: $WHY\" >&$o; exit \"$CODE\"".into(),
            ),
        ],
    );
    let holt = format!("{bin}/holt");
    let step = |opts: &[&str]| {
        let b = built_from(
            &data_luks("", key, opts),
            &["--key-file", "data=/root/pass"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let adds: Vec<&Cmd> = b
            .stage(Stage::Boot)
            .iter()
            .filter(|c| c.key_step && c.argv.last().is_some_and(|s| s.contains("luksAddKey")))
            .collect();
        assert_eq!(adds.len(), 1, "{adds:#?}");
        assert!(adds[0].warns, "{:?}", adds[0]);
        adds[0].argv.last().unwrap().clone()
    };
    // OPENS: --key-file's test exits it, or, OPENS being A:B, A, and B
    // when one keyslot alone is asked.
    let sh = |script: &str, code: u8, opens: &str| {
        let _ = std::fs::remove_file(&log);
        let o = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .env("BKO_HOLT", &holt)
            .env("CODE", code.to_string())
            .env(
                "WHY",
                if code == 4 {
                    "leads to /gone, dangling"
                } else {
                    "not in the restored tree"
                },
            )
            .env("OPENS", opens)
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .output()
            .unwrap();
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            std::fs::read_to_string(&log).unwrap_or_default(),
        )
    };
    for (opts, slot) in [
        (&["luks"][..], None),
        (&["luks", "key-slot=0"][..], Some(0)),
    ] {
        let script = step(opts);
        let tag = format!("{opts:?}");
        // No link: fails, no key tested, no `warning`.
        let (code, err, calls) = sh(&script, 3, "0");
        assert_eq!(code, Some(3), "{tag}: {err}");
        assert!(
            err.starts_with("bko-holt key-path: /etc/keys/data.key: not in the restored tree\n")
                && err.contains("put /etc/keys/data.key back in the restored tree")
                && !err.contains("warning"),
            "{tag}: {err}"
        );
        assert_eq!(calls, "", "{tag}");
        // A link, --key-file's key opening it (in keyslot 0 with
        // key-slot=0): a warning, no keyslot added.
        let (code, err, calls) = sh(&script, 4, "0");
        assert_eq!(code, Some(0), "{tag}: {err}");
        let tested = match slot {
            // Any keyslot first, then keyslot N alone.
            Some(n) => format!(
                "cryptsetup open --test-passphrase --key-file=/root/pass /dev/vdb2\ncryptsetup open --test-passphrase --key-slot={n} --key-file=/root/pass /dev/vdb2"
            ),
            None => "cryptsetup open --test-passphrase --key-file=/root/pass /dev/vdb2".into(),
        };
        assert!(
            err.starts_with("warning: bko-holt key-path: /etc/keys/data.key: leads to /gone, dangling\n")
                && err.contains("warning: data: the restored key file /etc/keys/data.key has a symbolic link on its path"),
            "{tag}: {err}"
        );
        assert_eq!(calls.trim_end(), tested, "{tag}");
        // ... not opening it (key-slot=0: it opens another keyslot, and
        // keyslot 0 is empty, exit 1, as the format stage left it): fails,
        // nothing changed, no `warning`.
        let (code, err, calls) = sh(&script, 4, if slot.is_some() { "0:1" } else { "2" });
        assert_eq!(code, Some(4), "{tag}: {err}");
        assert!(
            err.starts_with("bko-holt key-path: /etc/keys/data.key: leads to /gone, dangling\n")
                && !err.contains("warning")
                && !calls.contains("luksAddKey"),
            "{tag}: {err}{calls}"
        );
        if slot.is_some() {
            assert!(
                err.contains("Nor does --key-file's key open keyslot 0 of /dev/vdb2")
                    && err.contains(
                        "cryptsetup luksAddKey --key-slot=0 --key-file=OLD /dev/vdb2 FILE"
                    ),
                "{err}"
            );
            // --key-file unreadable (exit 1 on any keyslot): cryptsetup's
            // own exit, keyslot 0 never asked, not that it doesn't open it.
            let (code, err, calls) = sh(&script, 4, "1");
            assert_eq!(code, Some(1), "{tag}: {err}");
            assert!(
                err.contains("cryptsetup open --test-passphrase on /dev/vdb2: exit 1")
                    && !err.contains("Nor does")
                    && !err.contains("warning")
                    && !calls.contains("--key-slot=")
                    && !calls.contains("luksAddKey"),
                "{tag}: {err}{calls}"
            );
        } else {
            assert!(
                err.contains("Nor does --key-file's key open /dev/vdb2:"),
                "{err}"
            );
        }
        // Resolved: the key file's keyslot beside --key-file's.
        let (code, err, calls) = sh(&script, 0, "0");
        assert_eq!(code, Some(0), "{tag}: {err}");
        let add = calls
            .lines()
            .find(|l| l.contains("luksAddKey"))
            .unwrap_or_default();
        assert!(
            add.starts_with("cryptsetup luksAddKey --key-file=/root/pass ")
                && add.ends_with(" /dev/vdb2 /t/root/k")
                && add.contains("--key-slot=0") == slot.is_some(),
            "{tag}: {calls}"
        );
    }
}

/// The boot stage's --key-file key step after a format stage that had no
/// --key-file (the container made with a temporary key,
/// `RUN_DIR/keys/data`), run by sh with a fake bko-holt and a fake
/// cryptsetup that keeps which keys open the device
/// (commands::given_temp_key_removal).  The temporary key there: once the
/// restored key file's keyslot is in place, and the key file (in keyslot
/// 0 with crypttab's key-slot=0) is shown to open the device right
/// before, its keyslot is removed, and the key file and --key-file's key
/// are then shown to open the device.  Gone (a format stage with
/// --key-file, or a reboot): nothing removed, no word, the cryptsetup
/// commands as before.  Holding --key-file's bytes, or no longer opening
/// the device (a run again): nothing removed.  A key that no longer opens
/// after the removal fails the step, saying so.  The key file refused
/// for a link: the temporary key goes once --key-file's key opens the
/// device, which it must still do after.  Never a removal after a
/// luksAddKey that failed (--key-file's key opening no keyslot, the plain
/// mixed case; crypttab's keyslot N taken): the step ends with its
/// status, the temporary key's keyslot kept.  The key file not opening
/// the device right before: nothing removed, the step fails.  A
/// luksRemoveKey that fails, or a test of the temporary key that fails
/// other than by not opening: the step fails there, nothing after.
#[test]
fn a_key_file_key_step_removes_the_format_stages_temporary_key() {
    let key = Some("/etc/keys/data.key");
    let d = crate::testutil::TempDir::new("load-key-file-step-tmp");
    let dir = d.path().display().to_string();
    let log = format!("{dir}/log");
    let (tmp, given) = (format!("{dir}/tmp"), format!("{dir}/pass"));
    // State: `added` once luksAddKey ran, `removed` once luksRemoveKey did.
    // The temporary key opens until removed; --key-file's key always,
    // unless BREAK=g after the removal, or BREAK=G (never); the key file
    // once added, unless BREAK=k after the removal, or BREAK=K (never).
    // FAILADD=N: luksAddKey exits N, adding nothing; FAILRM: luksRemoveKey
    // exits 1, removing nothing; TMPERR=N: the temporary key's test exits N.
    let bin = fakes(
        d.path(),
        &[
            (
                "cryptsetup",
                format!(
                    "echo \"cryptsetup $*\" >> {log}; case \"$*\" in *luksAddKey*) [ -n \"$FAILADD\" ] && exit \"$FAILADD\"; touch {dir}/added ;; *luksRemoveKey*) [ -n \"$FAILRM\" ] && exit 1; touch {dir}/removed ;; *--test-passphrase*--key-file={tmp}\\ *) [ -n \"$TMPERR\" ] && exit \"$TMPERR\"; [ -e {dir}/removed ] && exit 2; exit 0 ;; *--test-passphrase*--key-file={given}\\ *) [ \"$BREAK\" = G ] && exit 2; [ -e {dir}/removed ] && [ \"$BREAK\" = g ] && exit 2; exit 0 ;; *--test-passphrase*) [ -e {dir}/added ] || exit 2; [ \"$BREAK\" = K ] && exit 2; [ -e {dir}/removed ] && [ \"$BREAK\" = k ] && exit 2; exit 0 ;; esac; exit 0"
                ),
            ),
            (
                "holt",
                "[ \"$CODE\" = 0 ] && { echo /t/root/k; exit 0; }; echo 'bko-holt key-path: /etc/keys/data.key: leads to /gone, dangling'; exit \"$CODE\"".into(),
            ),
            // CMPERR=N: cmp exits N (127: no cmp, 2: a file it can't read).
            ("cmp", "[ -n \"$CMPERR\" ] && exit \"$CMPERR\"; exec /usr/bin/cmp \"$@\"".into()),
        ],
    );
    let holt = format!("{bin}/holt");
    let step = |opts: &[&str]| {
        let b = built_from(
            &data_luks("", key, opts),
            &["--key-file", "data=/root/pass"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let adds: Vec<&Cmd> = b
            .stage(Stage::Boot)
            .iter()
            .filter(|c| c.key_step && c.argv.last().is_some_and(|s| s.contains("luksAddKey")))
            .collect();
        assert_eq!(adds.len(), 1, "{adds:#?}");
        // One step: the temporary key goes inside it, not in a step of
        // its own.
        assert_eq!(
            b.stage(Stage::Boot).iter().filter(|c| c.key_step).count(),
            1
        );
        adds[0]
            .argv
            .last()
            .unwrap()
            .replace(&format!("{RUN_DIR}/keys/data"), &tmp)
            .replace("/root/pass", &given)
    };
    // TMP: the temporary key's bytes, or none; ENV: the fake's switches
    // (FAILADD, FAILRM, TMPERR).
    let sh_env =
        |script: &str, code: u8, tmp_key: Option<&str>, brk: &str, env: &[(&str, &str)]| {
            for f in ["log", "added", "removed", "tmp"] {
                let _ = std::fs::remove_file(format!("{dir}/{f}"));
            }
            std::fs::write(&given, "the passphrase").unwrap();
            if let Some(b) = tmp_key {
                std::fs::write(&tmp, b).unwrap();
            }
            let mut c = std::process::Command::new("/bin/sh");
            c.args(["-c", script])
                .env("BKO_HOLT", &holt)
                .env("CODE", code.to_string())
                .env("BREAK", brk)
                .env("PATH", format!("{bin}:/usr/bin:/bin"));
            for v in ["FAILADD", "FAILRM", "TMPERR", "CMPERR"] {
                c.env_remove(v);
            }
            for (n, v) in env {
                c.env(n, v);
            }
            let o = c.output().unwrap();
            (
                o.status.code(),
                String::from_utf8_lossy(&o.stderr).into_owned(),
                std::fs::read_to_string(&log).unwrap_or_default(),
            )
        };
    let sh = |script: &str, code: u8, tmp_key: Option<&str>, brk: &str| {
        sh_env(script, code, tmp_key, brk, &[])
    };
    for (opts, slot) in [
        (&["luks"][..], ""),
        (&["luks", "key-slot=0"][..], " --key-slot=0"),
    ] {
        let script = step(opts);
        let tag = format!("{opts:?}");
        // The temporary key there: added, the key file tested, removed,
        // both keys still open.
        let (code, err, calls) = sh(&script, 0, Some("random"), "");
        assert_eq!(code, Some(0), "{tag}: {err}");
        assert!(err.is_empty(), "{tag}: {err}");
        let want = [
            format!("cryptsetup open --test-passphrase{slot} --key-file=/t/root/k /dev/vdb2"),
            format!("cryptsetup luksAddKey --key-file={given} "),
            format!("cryptsetup open --test-passphrase --key-file={tmp} /dev/vdb2"),
            format!("cryptsetup open --test-passphrase --key-file={given} /dev/vdb2"),
            format!("cryptsetup open --test-passphrase{slot} --key-file=/t/root/k /dev/vdb2"),
            format!("cryptsetup luksRemoveKey /dev/vdb2 {tmp}"),
            format!("cryptsetup open --test-passphrase{slot} --key-file=/t/root/k /dev/vdb2"),
            format!("cryptsetup open --test-passphrase --key-file={given} /dev/vdb2"),
        ];
        let lines: Vec<&str> = calls.lines().collect();
        assert_eq!(lines.len(), want.len(), "{tag}: {calls}");
        for (l, w) in lines.iter().zip(&want) {
            assert!(
                l.starts_with(w.as_str()),
                "{tag}: {l:?} is not {w:?}: {calls}"
            );
        }
        assert!(
            lines[1].contains(&format!("{slot} /dev/vdb2 /t/root/k")) || slot.is_empty(),
            "{tag}: {calls}"
        );
        // No temporary key (a format stage with --key-file, or a reboot
        // since): the key file's keyslot alone, silent, as before.
        let (code, err, calls) = sh(&script, 0, None, "");
        assert_eq!(code, Some(0), "{tag}: {err}");
        assert!(err.is_empty(), "{tag}: {err}");
        assert_eq!(calls.lines().count(), 2, "{tag}: {calls}");
        assert!(
            calls.contains("luksAddKey")
                && !calls.contains("luksRemoveKey")
                && !calls.contains(&tmp),
            "{tag}: {calls}"
        );
        // --key-file holding the temporary key's bytes: its keyslot is
        // --key-file's, kept.
        let (code, err, calls) = sh(&script, 0, Some("the passphrase"), "");
        assert_eq!(code, Some(0), "{tag}: {err}");
        assert!(
            !calls.contains("luksRemoveKey") && !calls.contains(&tmp),
            "{tag}: {calls}"
        );
        // cmp failing (none on PATH, a file it can't read): nothing
        // proves --key-file's key isn't the temporary key, so its keyslot
        // stays, with a warning, the step going on.  With the temporary
        // key the only keyslot --key-file's key opens, a removal would
        // leave none of its own.
        for (cmp_err, bytes) in [("127", "the passphrase"), ("2", "random")] {
            let (code, err, calls) = sh_env(&script, 0, Some(bytes), "", &[("CMPERR", cmp_err)]);
            assert_eq!(code, Some(0), "{tag}, CMPERR={cmp_err}: {err}");
            assert!(
                !calls.contains("luksRemoveKey") && !calls.contains(&tmp),
                "{tag}, CMPERR={cmp_err}: {calls}"
            );
            assert!(
                err.starts_with(&format!("warning: data: cmp could not compare --key-file's key with the temporary key {tmp} (exit {cmp_err}), so the temporary key's keyslot on /dev/vdb2"))
                    && err.contains("Never remove the last keyslot a key you have opens."),
                "{tag}, CMPERR={cmp_err}: {err}"
            );
        }
        // The key file no longer opening it after the removal: the step
        // fails, saying so.
        let (code, err, calls) = sh(&script, 0, Some("random"), "k");
        assert_eq!(code, Some(1), "{tag}: {err}");
        assert!(
            calls.contains("luksRemoveKey")
                && err.contains(&format!(
                    "data: the temporary key {tmp}'s keyslot on /dev/vdb2 was removed"
                ))
                && err.contains(
                    "but then the restored key file /etc/keys/data.key no longer opened /dev/vdb2"
                )
                && err.contains("cryptsetup luksDump /dev/vdb2"),
            "{tag}: {err}"
        );
        // ... nor --key-file's key, which opened it before.
        let (code, err, _) = sh(&script, 0, Some("random"), "g");
        assert_eq!(code, Some(1), "{tag}: {err}");
        assert!(
            err.contains("but then --key-file's key no longer opened /dev/vdb2"),
            "{tag}: {err}"
        );
        // luksAddKey failing: --key-file's key opening no keyslot (the
        // plain mixed case: the temporary key the only keyslot, exit 2),
        // or crypttab's keyslot N taken (exit 1).  The step ends there,
        // with its status: no luksRemoveKey, after the luksAddKey only a
        // test of --key-file's key, the temporary key's keyslot kept.
        // --key-file's key not opening the device is said in words, and
        // the temporary key's keyslot kept while the run has it (and only
        // then); a key that opens it, cryptsetup's own word alone.
        for (fail, brk, tmp_key) in [
            ("2", "G", Some("random")),
            ("2", "G", None),
            ("1", "", Some("random")),
        ] {
            let (code, err, calls) = sh_env(&script, 0, tmp_key, brk, &[("FAILADD", fail)]);
            let tag = format!(
                "{tag}, FAILADD={fail}, BREAK={brk}, tmp {}",
                tmp_key.is_some()
            );
            assert_eq!(
                code.map(|c| c.to_string()).as_deref(),
                Some(fail),
                "{tag}: {err}"
            );
            assert!(!calls.contains("luksRemoveKey"), "{tag}: {calls}");
            let lines: Vec<&str> = calls.trim_end().lines().collect();
            assert!(
                lines.len() >= 2 && lines[lines.len() - 2].contains("luksAddKey"),
                "{tag}: {calls}"
            );
            assert!(
                lines[lines.len() - 1].starts_with(&format!(
                    "cryptsetup open --test-passphrase --key-file={given} /dev/vdb2"
                )),
                "{tag}: {calls}"
            );
            assert!(
                !std::path::Path::new(&format!("{dir}/removed")).exists(),
                "{tag}"
            );
            let said = "data: --key-file's key does not open /dev/vdb2, so no keyslot of the restored key file /etc/keys/data.key was added and none removed. Give --key-file data=FILE with a key that opens /dev/vdb2, or run the boot stage again without --key-file, before rebooting";
            let kept = format!(
                "data: the temporary key {tmp}'s keyslot on /dev/vdb2 (a format stage without --key-file made /dev/vdb2 with it) stays"
            );
            if brk == "G" {
                assert!(err.contains(said), "{tag}: {err}");
                assert_eq!(err.contains(&kept), tmp_key.is_some(), "{tag}: {err}");
            } else {
                assert!(err.is_empty(), "{tag}: {err}");
            }
        }
        // The key file not opening the device right before the removal
        // (its keyslot "added", or found, but it doesn't open): nothing
        // removed, the step fails, saying so.
        let (code, err, calls) = sh(&script, 0, Some("random"), "K");
        assert_eq!(code, Some(1), "{tag}: {err}");
        assert!(!calls.contains("luksRemoveKey"), "{tag}: {calls}");
        assert!(
            err.contains("data: the restored key file /etc/keys/data.key does not open /dev/vdb2, so no keyslot was removed: the temporary key")
                && err.contains("on /dev/vdb2 (a format stage without --key-file made /dev/vdb2 with it) stays."),
            "{tag}: {err}"
        );
        // luksRemoveKey failing: the step fails with its status, no test
        // after it.
        let (code, err, calls) = sh_env(&script, 0, Some("random"), "", &[("FAILRM", "1")]);
        assert_eq!(code, Some(1), "{tag}: {err}");
        assert!(
            calls
                .trim_end()
                .lines()
                .last()
                .is_some_and(|l| l.contains("luksRemoveKey")),
            "{tag}: {calls}"
        );
        // The temporary key's test failing other than by not opening (no
        // memory for argon2): the step fails with that status, nothing
        // removed.
        let (code, err, calls) = sh_env(&script, 0, Some("random"), "", &[("TMPERR", "5")]);
        assert_eq!(code, Some(5), "{tag}: {err}");
        assert!(
            !calls.contains("luksRemoveKey") && err.contains("exit 5"),
            "{tag}: {calls}\n{err}"
        );
        // The key file refused for a link, --key-file's key opening it
        // (keyslot 0 with key-slot=0): a warning, no keyslot of the key
        // file, the temporary key removed once --key-file's key opens it
        // right before, --key-file's key still opening after.
        let (code, err, calls) = sh(&script, 4, Some("random"), "");
        assert_eq!(code, Some(0), "{tag}: {err}");
        assert!(
            err.contains(
                "warning: data: the restored key file /etc/keys/data.key has a symbolic link"
            ),
            "{tag}: {err}"
        );
        assert!(!calls.contains("luksAddKey"), "{tag}: {calls}");
        let last: Vec<&str> = calls.lines().rev().take(4).collect();
        assert_eq!(
            last,
            [
                format!("cryptsetup open --test-passphrase{slot} --key-file={given} /dev/vdb2"),
                format!("cryptsetup luksRemoveKey /dev/vdb2 {tmp}"),
                format!("cryptsetup open --test-passphrase{slot} --key-file={given} /dev/vdb2"),
                format!("cryptsetup open --test-passphrase --key-file={tmp} /dev/vdb2"),
            ],
            "{tag}: {calls}"
        );
        // ... --key-file's key no longer opening it after: fails loudly.
        let (code, err, _) = sh(&script, 4, Some("random"), "g");
        assert_eq!(code, Some(1), "{tag}: {err}");
        assert!(
            err.contains("but then --key-file's key no longer opened /dev/vdb2"),
            "{tag}: {err}"
        );
        // ... --key-file's key opening nothing: the refusal, nothing
        // removed.
        let (code, _, calls) = sh(&script, 4, Some("random"), "G");
        assert_eq!(code, Some(4), "{tag}");
        assert!(!calls.contains("luksRemoveKey"), "{tag}: {calls}");
        // ... luksRemoveKey failing: the step fails.
        let (code, _, calls) = sh_env(&script, 4, Some("random"), "", &[("FAILRM", "1")]);
        assert_eq!(code, Some(1), "{tag}");
        assert!(
            calls
                .trim_end()
                .lines()
                .last()
                .is_some_and(|l| l.contains("luksRemoveKey")),
            "{tag}: {calls}"
        );
        // ... cmp failing, --key-file's key a copy of the temporary key
        // (its only keyslot): nothing removed, a warning, the step going
        // on.
        let (code, err, calls) =
            sh_env(&script, 4, Some("the passphrase"), "", &[("CMPERR", "127")]);
        assert_eq!(code, Some(0), "{tag}: {err}");
        assert!(
            !calls.contains("luksRemoveKey") && !calls.contains(&tmp),
            "{tag}: {calls}"
        );
        assert!(err.contains(&format!("warning: data: cmp could not compare --key-file's key with the temporary key {tmp} (exit 127)")), "{tag}: {err}");
        // ... no temporary key: the warning, nothing removed.
        let (code, _, calls) = sh(&script, 4, None, "");
        assert_eq!(code, Some(0), "{tag}");
        assert!(
            !calls.contains("luksRemoveKey") && !calls.contains(&tmp),
            "{tag}: {calls}"
        );
    }
    // Run again after the removal (the temporary key's file still there,
    // its keyslot gone): nothing removed twice.
    let script = step(&["luks"]);
    let (code, err, _) = sh(&script, 0, Some("random"), "");
    assert_eq!(code, Some(0), "{err}");
    let _ = std::fs::remove_file(&log);
    let o = std::process::Command::new("/bin/sh")
        .args(["-c", &script])
        .env("BKO_HOLT", &holt)
        .env("CODE", "0")
        .env("BREAK", "")
        .env("PATH", format!("{bin}:/usr/bin:/bin"))
        .output()
        .unwrap();
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(o.status.code(), Some(0));
    assert!(
        !calls.contains("luksRemoveKey")
            && !calls.contains("luksAddKey")
            && calls.contains(&format!("--key-file={tmp} ")),
        "{calls}"
    );
}

/// crypto-keyslot-pbkdf-cost: the restored key file's keyslot costs what
/// the source's did, not what cryptsetup benchmarks on the machine load runs
/// on (a 3 GiB rescuer gave a 1 GiB machine's key file an argon2 keyslot
/// asking for 1 GiB, which it can't open at boot: emergency mode).  Each
/// luksAddKey of the key file: beside the temporary key, beside --key-file's,
/// beside GRUB's passphrase.  crypttab's key-slot=N takes keyslot N's cost;
/// with no key-slot=, the cheapest keyslot no token names.  A header with
/// no PBKDF recorded, or only token keyslots, and LUKS1 (PBKDF2, no memory
/// cost), get no --pbkdf (a benchmark), as before.
#[test]
fn the_restored_key_files_keyslot_costs_what_the_sources_did() {
    const SMALL: &str = r#"{"id": "0", "type": "luks2", "key_bits": 512, "kdf": "argon2id", "kdf_hash": null, "kdf_time": 7, "kdf_memory": 367312, "kdf_cpus": 2, "kdf_iterations": null}"#;
    const COST: &str =
        "--pbkdf=argon2id --pbkdf-memory=367312 --pbkdf-parallel=2 --pbkdf-force-iterations=7";
    let big = ARGON2_SLOT0.replace(r#""id": "0""#, r#""id": "1""#);
    let key = Some("/etc/keys/data.key");
    let header =
        |slots: &str, tokens: &str| format!(r#", "keyslots": [{slots}], "tokens": [{tokens}]"#);
    let one = header(SMALL, "");
    // The temporary key, and --key-file's.
    for extra in [&[][..], &["--key-file", "data=/root/pass"][..]] {
        let b = built_from(&data_luks(&one, key, &["luks"]), extra);
        assert!(b.problems.is_empty(), "{extra:?}: {:?}", b.problems);
        let adds = boot_key_adds(&b);
        assert_eq!(adds.len(), 1, "{extra:?}: {adds:#?}");
        assert!(
            adds[0].contains(&format!(" {COST} /dev/vdb2 \"$k\"")),
            "{extra:?}: {}",
            adds[0]
        );
    }
    // key-slot=1: keyslot 1's own cost; keyslot 0's with key-slot=0.
    let two = header(&format!("{SMALL}, {big}"), "");
    let b = built_from(&data_luks(&two, key, &["luks", "key-slot=1"]), &[]);
    let adds = boot_key_adds(&b);
    assert!(
        adds[0].contains(" --pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations=4 --key-slot=1 /dev/vdb2 "),
        "{}",
        adds[0]
    );
    let b = built_from(&data_luks(&two, key, &["luks", "key-slot=0"]), &[]);
    assert!(
        boot_key_adds(&b)[0].contains(&format!(" {COST} --key-slot=0 /dev/vdb2 ")),
        "{:?}",
        boot_key_adds(&b)
    );
    // No key-slot=: the cheapest of the keyslots no token names, wherever
    // it is (here second, after a dearer one).
    let rev = header(
        &format!(
            "{}, {}",
            ARGON2_SLOT0,
            SMALL.replace(r#""id": "0""#, r#""id": "1""#)
        ),
        "",
    );
    let b = built_from(&data_luks(&rev, key, &["luks"]), &[]);
    assert!(
        boot_key_adds(&b)[0].contains(&format!(" {COST} /dev/vdb2 ")),
        "{:?}",
        boot_key_adds(&b)
    );
    // A token's keyslot (systemd-cryptenroll's minimal PBKDF2) isn't the key file's.
    let tok = header(
        &format!(
            r#"{SMALL}, {{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha512", "kdf_iterations": 1000}}"#
        ),
        r#"{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}"#,
    );
    let b = built_from(&data_luks(&tok, key, &["luks"]), &[]);
    assert!(
        boot_key_adds(&b)[0].contains(&format!(" {COST} /dev/vdb2 ")),
        "{:?}",
        boot_key_adds(&b)
    );
    // Nothing recorded, or only a token's keyslot: no --pbkdf, as before.
    let only_token = header(
        r#"{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha512", "kdf_iterations": 1000}"#,
        r#"{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}"#,
    );
    let bare = header(r#"{"id": "0", "type": "luks2", "key_bits": 512}"#, "");
    for h in ["", bare.as_str(), only_token.as_str()] {
        let b = built_from(&data_luks(h, key, &["luks"]), &[]);
        let adds = boot_key_adds(&b);
        assert!(
            adds.len() == 1
                && adds[0].contains(&format!(
                    "luksAddKey --key-file={RUN_DIR}/keys/data /dev/vdb2 "
                )),
            "{h}: {adds:#?}"
        );
    }
    // LUKS1 (PBKDF2, no memory cost): as before.
    let luks1 = data_luks(r#", "keyslot_iterations": 1075462"#, key, &["luks"])
        .replace(r#""version": "2""#, r#""version": "1""#);
    let b = built_from(&luks1, &[]);
    assert!(
        boot_key_adds(&b)[0].contains(&format!(
            "luksAddKey --key-file={RUN_DIR}/keys/data /dev/vdb2 "
        )),
        "{:?}",
        boot_key_adds(&b)
    );
    // GRUB reads /boot through it: the key file's luksAddKey beside the
    // passphrase, with the temporary key and without (asked).
    let grub = swapped(
        &sample::luks_keyfile(),
        r#""label": null, "version": "2"}, "x""#,
        &format!(r#""label": null, "version": "2"{one}}}, "x""#),
    );
    let grub = swapped(
        &grub,
        r#",
      {"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"}"#,
        "",
    );
    let grub = swapped(
        &grub,
        r#""mounts": []"#,
        r#""mounts": [{"target": "/", "source": "/dev/mapper/cryptroot", "device": "dm-1", "fstype": "btrfs", "size_bytes": 14178844672, "used_bytes": 2147483648}]"#,
    );
    let grub = swapped(
        &grub,
        r#""grub": {"debconf""#,
        r#""grub": {"default_grub": {"GRUB_ENABLE_CRYPTODISK": "y"}, "debconf""#,
    );
    let b = built_from(&grub, &[]);
    let adds = boot_key_adds(&b);
    assert_eq!(adds.len(), 1, "{adds:#?}");
    assert!(
        adds[0].contains(&format!(
            "cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptroot {COST} /dev/vdb3 "
        )) && adds[0].contains(&format!("else cryptsetup luksAddKey {COST} /dev/vdb3 ")),
        "{}",
        adds[0]
    );
}

/// The dump's record of crypttab's key file (`content.crypttab_key_file`):
/// its keyslot goes back with the source's number and cost, in all three
/// luksAddKeys, whatever the cheapest keyslot is; luksFormat's key and the
/// new passphrase keep out of that number, at the cost they had without the
/// record.  A record that doesn't fit (another file, a slot the header
/// hasn't or a token holds, not crypttab's key-slot=, no cost) counts as
/// none: the plan of an older dump.
#[test]
fn crypttabs_key_file_gets_its_recorded_slot_back() {
    const T5: &str = r#"{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "argon2id", "kdf_time": 5, "kdf_memory": 1048576, "kdf_cpus": 4}"#;
    const T5_COST: &str =
        "--pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations=5";
    const PB_COST: &str = "--pbkdf=pbkdf2 --pbkdf-force-iterations=2000000 --hash=sha256";
    let key = Some("/etc/keys/data.key");
    let given = &["--key-file", "data=/root/pass"][..];
    let rec = |slot: &str| {
        format!(r#", "crypttab_key_file": {{"key_file": "/etc/keys/data.key", "slot": {slot}}}"#)
    };
    let header =
        |slots: &str, more: &str| format!(r#", "keyslots": [{slots}], "tokens": []{more}"#);
    let plan = |h: &str, opts: &[&str], extra: &[&str]| {
        let b = built_from(&data_luks(h, key, opts), extra);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let adds = boot_key_adds(&b);
        assert_eq!(adds.len(), 1, "{adds:#?}");
        let format = every_command(&b)
            .lines()
            .find(|l| l.contains("luksFormat"))
            .unwrap()
            .to_string();
        (format, adds[0].clone())
    };
    // The key file in slot 1 (argon2id time 5, or PBKDF2) beside a
    // passphrase's slot 0 (time 4): the temporary key in slot 31.
    for (slot1, cost) in [(T5, T5_COST), (PBKDF2_SLOT1, PB_COST)] {
        let h = header(&format!("{ARGON2_SLOT0}, {slot1}"), &rec("1"));
        let (f, add) = plan(&h, &["luks"], &[]);
        assert!(
            f.contains(" --pbkdf-force-iterations=4 ") && f.contains(" --key-slot=31 --key-file="),
            "{f}"
        );
        assert!(
            add.contains(&format!(
                "luksAddKey --key-file={RUN_DIR}/keys/data {cost} --key-slot=1 /dev/vdb2 "
            )),
            "{add}"
        );
        let (f, add) = plan(&h, &["luks"], given);
        assert!(
            f.contains(" --pbkdf-force-iterations=4 ") && !f.contains("--key-slot"),
            "{f}"
        );
        assert!(
            add.contains(&format!(
                "luksAddKey --key-file=/root/pass {cost} --key-slot=1 /dev/vdb2 "
            )),
            "{add}"
        );
    }
    // In slot 0: --key-file's key goes in slot 1; the source's only slot:
    // its key has it, and the key file cryptsetup's choice.
    let (f, add) = plan(
        &header(&format!("{ARGON2_SLOT0}, {T5}"), &rec("0")),
        &["luks"],
        given,
    );
    assert!(
        f.contains(" --key-slot=1 --key-file=/root/pass ")
            && add.contains("--pbkdf-force-iterations=4 --key-slot=0 "),
        "{f}{add}"
    );
    let alone = header(ARGON2_SLOT0, &rec("0"));
    let (f, add) = plan(&alone, &["luks"], given);
    assert!(
        !f.contains("--key-slot") && add.contains("--pbkdf-force-iterations=4 /dev/vdb2 "),
        "{f}{add}"
    );
    let (f, add) = plan(&alone, &["luks"], &[]);
    assert!(
        f.contains(" --key-slot=31 ") && add.contains("--pbkdf-force-iterations=4 --key-slot=0 "),
        "{f}{add}"
    );
    // LUKS1: the recorded iterations.
    let luks1 = |more: &str| {
        let h = format!(r#", "keyslots_active": 8, "keyslot_iterations": 1075462{more}"#);
        let j = data_luks(&h, key, &["luks"]).replace(r#""version": "2""#, r#""version": "1""#);
        let b = built_from(&j, &[]);
        (every_command(&b), boot_key_adds(&b)[0].clone())
    };
    let (all, add) = luks1(
        r#", "crypttab_key_file": {"key_file": "/etc/keys/data.key", "slot": 7, "iterations": 2000000}"#,
    );
    assert!(
        all.contains(" --key-slot=6 --key-file=")
            && add.contains(" --pbkdf-force-iterations=2000000 --key-slot=7 /dev/vdb2 "),
        "{all}"
    );
    assert_eq!(
        luks1(&rec("7")),
        luks1(""),
        "no iterations: a benchmark, as before"
    );
    let wild = r#", "crypttab_key_file": {"key_file": "/etc/keys/data.key", "slot": 7, "iterations": 4294967296}"#;
    assert_eq!(luks1(wild), luks1(""), "more than a LUKS1 header holds");
    // A fast machine's count, past luks1digest::ITERATIONS_MAX.
    let (_, add) = luks1(&wild.replace("4294967296", "12000000"));
    assert!(
        add.contains(" --pbkdf-force-iterations=12000000 --key-slot=7 "),
        "{add}"
    );
    // An argon2 slot: the source's hash too (the digest's), as without a record.
    let h = header(
        &format!("{ARGON2_SLOT0}, {T5}"),
        &format!(r#", "digest_hashes": ["sha512"]{}"#, rec("1")),
    );
    let (_, add) = plan(&h, &["luks"], given);
    assert!(
        add.contains(&format!("{T5_COST} --hash=sha512 --key-slot=1 /dev/vdb2 ")),
        "{add}"
    );
    // crypttab's key-slot= names it too: as it says, once.
    let two = |more: &str| header(&format!("{ARGON2_SLOT0}, {T5}"), more);
    let (f, add) = plan(&two(&rec("1")), &["luks", "key-slot=1"], &[]);
    assert!(
        f.contains(" --key-slot=0 ") && add.contains(&format!("{T5_COST} --key-slot=1 /dev/vdb2 ")),
        "{f}{add}"
    );
    // Records that don't fit: the plan of a dump without one.
    let other = rec("1").replace("data.key", "old.key");
    for bad in [
        other.as_str(),
        &rec("32"),
        &rec("2"),
        &rec("null"),
        &rec("\"1\""),
        r#", "crypttab_key_file": 5"#,
    ] {
        assert_eq!(
            plan(&two(bad), &["luks"], &[]),
            plan(&two(""), &["luks"], &[]),
            "{bad}"
        );
    }
    let opts = &["luks", "key-slot=0"][..];
    assert_eq!(plan(&two(&rec("1")), opts, &[]), plan(&two(""), opts, &[]));
    let token = |more: &str| {
        two(more).replace(
            r#""tokens": []"#,
            r#""tokens": [{"id": "0", "type": "systemd-recovery", "keyslots": ["1"]}]"#,
        )
    };
    assert_eq!(
        plan(&token(&rec("1")), &["luks"], &[]),
        plan(&token(""), &["luks"], &[])
    );
    // GRUB reads /boot through it: the new passphrase in slot 0, the key
    // file in slot 1, with the temporary key and without.
    let grub = |more: &str| {
        let j = grub_luks_layout(
            &format!("{ARGON2_SLOT0}, {PBKDF2_SLOT1}"),
            Some("/etc/keys/root.key"),
            GRUB_212,
        );
        built_from(
            &swapped(
                &j,
                r#""tokens": []}, "x""#,
                &format!(r#""tokens": []{more}}}, "x""#),
            ),
            &[],
        )
    };
    let b = grub(&rec("1").replace("data.key", "root.key"));
    let add = &boot_key_adds(&b)[0];
    assert!(
        add.contains(&format!(
            "luksAddKey --key-file={RUN_DIR}/keys/cryptroot {PB_COST} --key-slot=1 /dev/vdb3 "
        )) && add.contains(&format!(
            "else cryptsetup luksAddKey {PB_COST} --key-slot=1 /dev/vdb3 "
        )),
        "{add}"
    );
    let ask = root_passphrase(&b);
    assert!(ask.contains(" --key-slot=0 "), "{ask}");
    assert_eq!(ask.replace(" --key-slot=0", ""), root_passphrase(&grub("")));
}

/// The boot key step's test of one keyslot (`luks_key_test_slot`), run by
/// sh with a `cryptsetup` that exits CODE: 0 runs "opens"; 1 (that keyslot
/// is empty) and 2 (it holds another key) run "not"; anything else fails
/// with that status, saying so.
#[test]
fn a_luks_key_test_of_one_keyslot_takes_an_empty_one_as_not_opening() {
    let run = |code: u8| {
        let script = luks_key_test_slot("/k", 0, "/dev/vdb3", "echo opens", "echo not");
        assert!(
            script.contains("--key-slot=0 --key-file=/k /dev/vdb3"),
            "{script}"
        );
        let out = std::process::Command::new("sh")
            .args([
                "-c",
                &format!("cryptsetup() {{ return {code}; }}; {script}"),
            ])
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    assert_eq!(run(0), (Some(0), "opens\n".into(), String::new()));
    assert_eq!(run(1), (Some(0), "not\n".into(), String::new()));
    assert_eq!(run(2), (Some(0), "not\n".into(), String::new()));
    for code in [3, 5] {
        let (st, out, err) = run(code);
        assert_eq!((st, out.as_str()), (Some(i32::from(code)), ""), "{code}");
        assert!(err.contains(&format!("on /dev/vdb3: exit {code}")), "{err}");
    }
}

/// crypto-6: KDE Linux and GNOME OS with a second disk, a LUKS2 data
/// container that crypttab opens with a key file.  It is made with a
/// temporary key, which the boot stage wipes: the key file's keyslot must
/// be added first, or load must refuse.
#[test]
#[ignore = "crypto-6: KDE Linux/GNOME OS crypttab key file gets no keyslot"]
fn a_crypttab_key_file_gets_its_keyslot_on_the_image_based_systems_too() {
    let mut wrong = Vec::new();
    for os in ["kdelinux", "gnomeos51"] {
        let j = std::fs::read_to_string(format!(
            "{}/tests/corpus/{os}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let plain = built_pairs(&j, &[("vda", "vdb")]);
        assert!(plain.problems.is_empty(), "{os}: {:?}", plain.problems);
        let mut v = crate::json::parse(&j).unwrap();
        let mut push = |section: &str, x: String| {
            let Some(Value::Arr(a)) = v.at_mut(&["storage", section]) else {
                panic!("{os}: no storage.{section}")
            };
            a.push(crate::json::parse(&x).unwrap());
        };
        push(
            "disks",
            format!(
                r#"{{"name": "vdc", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512, "partition_table": null, "partitions": [], {}}}"#,
                data_content("")
            ),
        );
        push(
            "dm_devices",
            r#"{"name": "dm-9", "kind": "dm", "size_bytes": 1056964608, "slaves": ["vdc"], "holders": [],
                "content": {"type": "ext4", "usage": "filesystem", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "label": null, "block_size": 4096, "blocks": 258048, "size_bytes": 1056964608, "blocks_per_group": 32768, "inode_size": 256, "free_blocks": 200000, "features": ["has_journal", "extent", "64bit"]},
                "dm": {"dm_name": "data", "mapper_path": "/dev/mapper/data", "target": "crypt", "crypt_type": "LUKS2"}}"#
                .into(),
        );
        let tab = crate::json::parse(&format!(
            "{{{}}}",
            data_crypttab("vdc", Some("/etc/keys/data.key"), &["luks"])
        ))
        .unwrap();
        v.at_mut(&["storage"])
            .unwrap()
            .put("crypttab", tab.get("crypttab").unwrap().clone());
        let b = built_pairs(&v.compact(), &[("vda", "vdb"), ("vdc", "vdd")]);
        let boot = text(b.stage(Stage::Boot));
        assert!(
            every_command(&b).contains(&format!("of={RUN_DIR}/keys/data ")),
            "{os}: {}",
            every_command(&b)
        );
        assert!(
            boot.contains(&format!("rm -rf {RUN_DIR}/keys\n")),
            "{os}: {boot}"
        );
        let added = boot
            .lines()
            .any(|l| l.contains("luksAddKey") && l.contains("/etc/keys/data.key"));
        if !added && b.problems.is_empty() {
            wrong.push(format!(
                "{os}: the temporary key is made and wiped, the key file never added; notes {:?}",
                b.notes
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A LUKS2 header the dump kept is written back with the source's keyslots,
/// its key file's among them: the boot stage adds none.
#[test]
fn boot_stage_adds_no_keyslot_to_a_kept_header() {
    let j = data_luks("", Some("/etc/keys/data.key"), &["luks"]);
    let b = built_from(&j, &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(bt.contains("luksAddKey"), "the sample changed: {bt}");

    let mut v = crate::json::parse(&j).unwrap();
    v.at_mut(&["storage"]).unwrap().put(
        "luks_headers",
        crate::json::parse(&format!(
            r#"[{{"device": "vda2", "uuid": "{DATA_UUID}", "file": "luks2-header-{DATA_UUID}.img", "bytes": 16777216, "sha256": "{}"}}]"#,
            "0".repeat(64)
        ))
        .unwrap(),
    );
    let b = built_from(&v.compact(), &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(!bt.contains("luksAddKey"), "{bt}");
    assert!(!bt.contains("luksRemoveKey"), "{bt}");
}
