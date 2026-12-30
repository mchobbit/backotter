//! Tests of commands/luks.rs.

use super::{
    ARGON2_SLOT0, BIOS_SWAP, BIOS_SWAP_FSTAB, DATA_UUID, LUKS2_UNREAD, built_from, built_pairs,
    data_content, data_crypttab, data_luks, every_command, every_step, luks_format_of, swapped,
    text, unread_opts,
};
use crate::load::codes::{Note, NoteCode, Problem, ProblemCode};
use crate::load::commands::luks::{LUKS2_PERSISTENT_FLAGS, luks2_persistent_options};
use crate::load::commands::names::num;
use crate::load::commands::{Built, build};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;
use crate::load::{RUN_DIR, Stage};

/// LUKS1, as Guix's installer makes it (Guix's cryptsetup is built
/// --with-default-luks-format=LUKS1, and Guix's GRUB opens it: docs/
/// design/guix.md "guix15-luks"): made again with the dump's cipher, key
/// size, hash, offset and UUID, and the passphrase's keyslot with the
/// source's first active slot's PBKDF2 iterations, not a benchmark in the
/// rescue system, so GRUB's cryptomount costs what it did.  A dump from
/// before `keyslot_iterations` (or with none: 0) gets the benchmark, as
/// before.
#[test]
fn luks1_keeps_cipher_uuid_and_the_keyslot_iterations() {
    let layout = |iters: &str| {
        sample::bios_mbr()
            .replace(
                r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                &format!(
                    r#""content": {{"type": "crypto_LUKS", "usage": "crypto", "uuid": "a8aa9f20-5064-4dfd-b286-07e35e0767b0", "label": null, "version": "1", "cipher": "aes-xts-plain64", "hash": "sha256", "key_bits": 512, "data_offset_bytes": 2097152, "keyslots_active": 1, "mk_iterations": 394795{iters}}}"#
                ),
            )
            .replace(
                r#""dm_devices": []"#,
                r#""dm_devices": [{"name": "dm-0", "kind": "dm", "size_bytes": 1997537280, "slaves": ["vda2"], "holders": [],
                        "content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096},
                        "dm": {"dm_name": "cryptswap", "dm_uuid": "CRYPT-LUKS1-a8aa9f2050644dfdb28607e35e0767b0-cryptswap", "mapper_path": "/dev/mapper/cryptswap", "target": "crypt", "crypt_type": "LUKS1", "luks_uuid": "a8aa9f20-5064-4dfd-b286-07e35e0767b0"}}]"#,
            )
            .replace(
                r#"{"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                r#"{"spec": "/dev/mapper/cryptswap", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "dm-0"}"#,
            )
    };
    let j = layout(r#", "keyslot_iterations": 6297752"#);
    assert!(
        j.contains("crypto_LUKS")
            && j.contains("CRYPT-LUKS1")
            && j.contains("\"resolves_to\": \"dm-0\""),
        "the sample changed: {j}"
    );
    let b = built_from(&j, &["--key-file", "cryptswap=/root/k"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = text(b.stage(Stage::Assemble));
    let vk = format!("{RUN_DIR}/keys/cryptswap.volume-key");
    assert!(
        asm.contains(&format!("cryptsetup luksFormat --batch-mode --type=luks1 --volume-key-file={vk} --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 --offset=4096 --pbkdf-force-iterations=6297752 --uuid=a8aa9f20-5064-4dfd-b286-07e35e0767b0 --key-file=/root/k /dev/vdb2\n")),
        "{asm}"
    );
    assert!(
        asm.contains("cryptsetup open --key-file=/root/k /dev/vdb2 cryptswap\n"),
        "{asm}"
    );
    // The volume key digest's iterations, the source's: a volume key of
    // load's (64 bytes, the key's 512 bits), luksFormat, the digest made
    // again, the key removed, then open.
    let at = |needle: &str| {
        asm.find(needle)
            .unwrap_or_else(|| panic!("{needle} not in {asm}"))
    };
    let dd = at(&format!(
        "dd if=/dev/urandom of={vk} bs=64 count=1 status=none\n"
    ));
    let fmt = at("cryptsetup luksFormat ");
    let dig = at(&format!(" luks1-digest /dev/vdb2 {vk} 394795\n"));
    let rm = at(&format!("rm -f {vk}\n"));
    let open = at("cryptsetup open ");
    assert!(dd < fmt && fmt < dig && dig < rm && rm < open, "{asm}");
    // No figure (an older dump), or 0: cryptsetup's benchmark, as before.
    for none in ["", r#", "keyslot_iterations": 0"#] {
        let b = built_from(&layout(none), &["--key-file", "cryptswap=/root/k"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm = text(b.stage(Stage::Assemble));
        assert!(
            asm.contains("--type=luks1 ") && !asm.contains("--pbkdf-force-iterations"),
            "{asm}"
        );
        assert!(asm.contains(" luks1-digest /dev/vdb2 "), "{asm}");
    }
    // Another hash: cryptsetup's digest count, and a note says so; no
    // mk_iterations (or under cryptsetup's least): nothing to set.
    let sha1 = layout(r#", "keyslot_iterations": 6297752"#)
        .replace(r#""hash": "sha256""#, r#""hash": "sha1""#);
    let b = built_from(&sha1, &["--key-file", "cryptswap=/root/k"]);
    let asm = text(b.stage(Stage::Assemble));
    assert!(
        !asm.contains("luks1-digest") && !asm.contains("--volume-key-file"),
        "{asm}"
    );
    assert!(
        b.notes.iter().any(|n| n
            .contains("volume key digest gets cryptsetup's iterations, not the source's 394795")
            && n.contains("hash is sha1")),
        "{:?}",
        b.notes
    );
    for mk in [r#", "mk_iterations": 394795"#] {
        for to in ["", r#", "mk_iterations": 999"#] {
            let j = layout(r#", "keyslot_iterations": 6297752"#).replace(mk, to);
            let b = built_from(&j, &["--key-file", "cryptswap=/root/k"]);
            let asm = text(b.stage(Stage::Assemble));
            assert!(
                !asm.contains("luks1-digest")
                    && !asm.contains("--volume-key-file")
                    && !asm.contains("dd if="),
                "{asm}"
            );
            assert!(
                !b.notes.iter().any(|n| n.contains("volume key digest")),
                "{:?}",
                b.notes
            );
        }
    }
    // A digest count past luks1digest::ITERATIONS_MAX: the plan refuses
    // it, before luksFormat, with no digest step; at the cap, it's set
    // (ext-audit 013).  Another hash's count isn't used: a note.
    let at_cap = |m: &str| {
        layout(r#", "keyslot_iterations": 6297752"#).replace(
            r#""mk_iterations": 394795"#,
            &format!(r#""mk_iterations": {m}"#),
        )
    };
    for m in ["10000001", "4294967296"] {
        let b = built_from(&at_cap(m), &["--key-file", "cryptswap=/root/k"]);
        assert!(
            b.problems.iter().any(|p| p.contains(&format!(
                "LUKS1 on /dev/vdb2: the dump gives its volume key digest {m} PBKDF2 iterations, more than the 10000000"
            ))),
            "{:?}",
            b.problems
        );
        let asm = text(b.stage(Stage::Assemble));
        assert!(
            !asm.contains("luks1-digest") && !asm.contains("--volume-key-file"),
            "{asm}"
        );
        let sha1 = at_cap(m).replace(r#""hash": "sha256""#, r#""hash": "sha1""#);
        let b = built_from(&sha1, &["--key-file", "cryptswap=/root/k"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            b.notes
                .iter()
                .any(|n| n.contains(&format!("not the source's {m}"))),
            "{:?}",
            b.notes
        );
    }
    let b = built_from(&at_cap("10000000"), &["--key-file", "cryptswap=/root/k"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = text(b.stage(Stage::Assemble));
    assert!(
        asm.contains(&format!(
            " luks1-digest /dev/vdb2 {RUN_DIR}/keys/cryptswap.volume-key 10000000\n"
        )),
        "{asm}"
    );
}

/// LUKS2's persistent flags map to `cryptsetup open`'s options, with
/// --persistent first; none gives none; one bko-holt doesn't know (or
/// dm-integrity's no-journal, or not a string) is an error naming it.
#[test]
fn luks2_persistent_flags_map_to_open_options() {
    let c = |j: &str| crate::json::parse(j).unwrap();
    let all: Vec<&str> = LUKS2_PERSISTENT_FLAGS.iter().map(|(n, _)| *n).collect();
    assert_eq!(
        all,
        [
            "allow-discards",
            "same-cpu-crypt",
            "submit-from-crypt-cpus",
            "no-read-workqueue",
            "no-write-workqueue",
            "high_priority"
        ]
    );
    assert_eq!(
        luks2_persistent_options(&c(r#"{"config_flags":["allow-discards"]}"#)).unwrap(),
        ["--persistent", "--allow-discards"]
    );
    assert_eq!(
        luks2_persistent_options(&c(
            r#"{"config_flags":["allow-discards","same-cpu-crypt","submit-from-crypt-cpus","no-read-workqueue","no-write-workqueue","high_priority","allow-discards"]}"#
        ))
        .unwrap(),
        [
            "--persistent",
            "--allow-discards",
            "--perf-same_cpu_crypt",
            "--perf-submit_from_crypt_cpus",
            "--perf-no_read_workqueue",
            "--perf-no_write_workqueue",
            "--perf-high_priority"
        ]
    );
    for none in [r#"{"config_flags":[]}"#, r#"{"config_flags":null}"#, "{}"] {
        assert!(
            luks2_persistent_options(&c(none)).unwrap().is_empty(),
            "{none}"
        );
    }
    let e = luks2_persistent_options(&c(
        r#"{"config_flags":["allow-discards","no-journal","inline",7]}"#,
    ))
    .unwrap_err();
    assert!(
        e.starts_with(r#"persistent flags "no-journal", "inline", 7 bko-holt can't set (it sets allow-discards, "#),
        "{e}"
    );
    assert!(luks2_persistent_options(&c(r#"{"config_flags":"allow-discards"}"#)).is_err());
}

/// A LUKS2 source whose header has persistent flags (alma1: Anaconda's
/// allow-discards) gets them back by `open --persistent` right after
/// luksFormat, with a why; one with none keeps the plain open; a flag
/// bko-holt can't set is refused with no luksFormat; LUKS1 has none.
#[test]
fn luks2_open_gives_back_persistent_flags() {
    let all = |b: &Built| {
        [Stage::Partition, Stage::Assemble, Stage::Format]
            .iter()
            .map(|st| text(b.stage(*st)))
            .collect::<String>()
    };
    let luks = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/elementary8-luks/src.json"
    ))
    .unwrap();
    assert_eq!(luks.matches(r#""config_flags": []"#).count(), 1);
    let plain = built_from(&luks, &[]);
    assert!(plain.problems.is_empty(), "{:?}", plain.problems);
    let asm = text(plain.stage(Stage::Assemble));
    let open: Vec<&str> = asm
        .lines()
        .filter(|l| l.starts_with("cryptsetup open "))
        .collect();
    assert_eq!(open.len(), 1, "{asm}");
    assert!(!open[0].contains("--persistent"), "{asm}");
    assert!(!asm.contains("persistent flags"), "{asm}");
    // No read-back of the flags after a flagless open.
    assert!(
        plain
            .stage(Stage::Assemble)
            .iter()
            .all(|c| c.check.is_none()),
        "{asm}"
    );

    let j = luks.replace(
        r#""config_flags": []"#,
        r#""config_flags": ["allow-discards"]"#,
    );
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm2 = text(b.stage(Stage::Assemble));
    let open2: Vec<&str> = asm2
        .lines()
        .filter(|l| l.starts_with("cryptsetup open "))
        .collect();
    assert_eq!(
        open2,
        [open[0].replacen(
            "cryptsetup open ",
            "cryptsetup open --persistent --allow-discards ",
            1
        )],
        "{asm2}"
    );
    assert!(asm2.contains("persistent flags (allow-discards)"), "{asm2}");
    // Right after it, the header read back: its config.flags exactly the
    // source's (cryptsetup's open exits 0 when it can't write them).
    let dev = open2[0].rsplit(' ').nth(1).unwrap();
    let after = &asm2[asm2.find(open2[0]).unwrap() + open2[0].len() + 1..];
    assert!(
        after.starts_with(&format!(
            "# LUKS2 on {dev}: cryptsetup open exits 0 even when it can't make the flags persistent\n\
             # check: {dev}'s LUKS2 header has exactly the source's persistent flags (allow-discards) (read back by bko-holt's own probe)\n"
        )),
        "{asm2}"
    );
    let checks: Vec<_> = b
        .stage(Stage::Assemble)
        .iter()
        .filter_map(|c| c.check.as_ref())
        .collect();
    assert_eq!(
        checks,
        [&(
            dev.to_string(),
            crate::load::readback::luks2_flags_want(
                &crate::json::parse(r#"["allow-discards"]"#).unwrap()
            )
        )]
    );
    // Nothing else changes: the same commands with the open's line (and
    // its why) and the read-back apart.
    let strip = |t: &str| {
        t.lines()
            .filter(|l| {
                !l.starts_with("cryptsetup open ")
                    && !l.contains("persistent flags")
                    && !l.contains("make the flags persistent")
            })
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(strip(&asm), strip(&asm2));
    // The reopen of later stages (--only) never writes the header again.
    assert!(
        !b.open.iter().any(|c| c.shell().contains("--persistent")),
        "{:?}",
        b.open
    );

    let j = luks.replace(
        r#""config_flags": []"#,
        r#""config_flags": ["allow-discards", "no-journal"]"#,
    );
    let b = built_from(&j, &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.contains(r#"its header's persistent flag "no-journal" bko-holt can't set"#)),
        "{:?}",
        b.problems
    );
    assert!(!all(&b).contains("cryptsetup luksFormat"), "{}", all(&b));

    // LUKS1: no persistent flags, whatever the dump says.
    let guix = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/guix15-luks/src.json"
    ))
    .unwrap();
    let before = text(built_from(&guix, &[]).stage(Stage::Assemble));
    let j = guix.replace(
        r#""type": "crypto_LUKS","#,
        r#""type": "crypto_LUKS", "config_flags": ["allow-discards", "bogus"],"#,
    );
    let b = built_from(&j, &[]);
    assert!(
        b.problems.is_empty() || before.is_empty(),
        "{:?}",
        b.problems
    );
    assert_eq!(text(b.stage(Stage::Assemble)), before);
    assert!(before.contains("cryptsetup open "), "{before}");
}

/// crypto-1: a LUKS container on a partition or a whole disk that was
/// closed when the dump was made (crypttab `noauto`) gets its partition or
/// disk made anew and nothing on it, and no backup of files has what was in
/// it: load must refuse it or say so.
#[test]
fn a_closed_luks_container_off_lvm_is_not_silently_left_empty() {
    let base = swapped(&sample::bios_mbr(), BIOS_SWAP_FSTAB, "");
    let partition = swapped(&base, BIOS_SWAP, &data_content(""));
    let partition = swapped(
        &partition,
        r#""crypttab": null"#,
        &data_crypttab("vda2", None, &["luks", "noauto"]),
    );
    let whole = swapped(
        &sample::bios_mbr(),
        r#""content": null, "boot_code": {"kind": "grub2"}
    }"#,
        &format!(
            r#""content": null, "boot_code": {{"kind": "grub2"}}
    }}, {{"name": "vdc", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null, "partition_table": null, "partitions": [], {}}}"#,
            data_content("")
        ),
    );
    let whole = swapped(
        &whole,
        r#""crypttab": null"#,
        &data_crypttab("vdc", None, &["luks", "noauto"]),
    );
    let mut silent = Vec::new();
    for (what, json, src, dst, pairs) in [
        (
            "partition",
            &partition,
            "vda2",
            "/dev/vdb",
            &[("vda", "vdb")][..],
        ),
        (
            "whole disk",
            &whole,
            "vdc",
            "/dev/vdd",
            &[("vda", "vdb"), ("vdc", "vdd")][..],
        ),
    ] {
        let b = built_pairs(json, pairs);
        let steps = every_command(&b);
        // The target is written, and nothing makes the container.
        assert!(steps.contains(dst), "{what}: {steps}");
        assert!(!steps.contains("cryptsetup"), "{what}: {steps}");
        if !b.problems.iter().chain(&b.notes).any(|m| m.contains(src)) {
            silent.push(format!(
                "{what} ({src}): problems {:?}, notes {:?}",
                b.problems, b.notes
            ));
        }
    }
    assert!(
        silent.is_empty(),
        "nothing is said of a closed container: {silent:#?}"
    );
}

/// crypto-8: OPAL hardware encryption (cryptsetup luksFormat --hw-opal and
/// --hw-opal-only: the segment's type, the header's requirement `opal`) is
/// either made again as such, or load says it isn't.
#[test]
#[ignore = "crypto-8: an OPAL hardware-encrypted segment is remade as software LUKS unsaid"]
fn an_opal_segment_is_not_remade_as_software_luks_silently() {
    let mut wrong = Vec::new();
    for (kind, cipher) in [
        (
            "hw-opal-crypt",
            r#", "encryption": "aes-xts-plain64", "sector_size": 512"#,
        ),
        ("hw-opal", ""),
    ] {
        let header = format!(
            r#", "segments": [{{"id": "0", "type": "{kind}", "offset": "16777216", "size": "dynamic"{cipher}}}], "config_requirements": {{"mandatory": ["opal"]}}"#
        );
        let b = built_from(&data_luks(&header, None, &["luks"]), &[]);
        let steps = every_command(&b);
        let said = b.problems.iter().chain(&b.notes).any(|m| {
            let m = m.to_lowercase();
            m.contains("opal") || m.contains("hardware encr")
        });
        if !said && !steps.contains("--hw-opal") {
            let format: Vec<&str> = steps.lines().filter(|l| l.contains("luksFormat")).collect();
            wrong.push(format!(
                "{kind}: problems {:?}, notes {:?}, {format:?}",
                b.problems, b.notes
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "OPAL comes back as software LUKS2, unsaid: {wrong:#?}"
    );
}

/// A LUKS2 header's label and subsystem are the source's.
#[test]
fn luks2_keeps_the_headers_label_and_subsystem() {
    let plain = r#""uuid": "a3a3a3a3-0000-4000-8000-000000000003", "label": null, "version": "2""#;
    let named = r#""uuid": "a3a3a3a3-0000-4000-8000-000000000003", "label": "vault", "subsystem": "tagged", "version": "2""#;
    let j = sample::luks_keyfile();
    assert!(j.contains(plain));
    let a = text(built_from(&j.replace(plain, named), &[]).stage(Stage::Assemble));
    let format = a
        .lines()
        .find(|l| l.starts_with("cryptsetup luksFormat "))
        .unwrap();
    assert!(
        format.contains(" --subsystem=tagged ") && format.contains(" --label=vault "),
        "{format}"
    );
}

/// B's problems and notes of the codes `luks_unread` and `luks_defaults`.
fn luks_unread_of(b: &Built) -> (Vec<Problem>, Vec<Note>) {
    (
        b.coded_problems()
            .0
            .into_iter()
            .filter(|p| p.code == ProblemCode::LuksUnread)
            .collect(),
        b.coded_notes()
            .iter()
            .filter(|n| n.code == NoteCode::LuksDefaults)
            .cloned()
            .collect(),
    )
}

/// The user's decision, 2026-12-22: a LUKS2 container load would make anew
/// whose header metadata the dump couldn't read is refused, naming it, why,
/// what would be lost and the flag; --accept-luks-defaults with its name
/// makes it with cryptsetup's defaults, and says what isn't kept.
#[test]
fn luks2_with_unread_metadata_is_refused_unless_the_defaults_are_accepted() {
    let j = data_luks(LUKS2_UNREAD, None, &["luks"]);
    let b = built_from(&j, &[]);
    let (p, n) = luks_unread_of(&b);
    assert_eq!(
        (p.len(), n.len(), b.problems.len()),
        (1, 0, 1),
        "{:?}",
        b.problems
    );
    assert_eq!(
        p[0].text,
        "vda2: the dump couldn't read its LUKS2 header's metadata (unexpected character at 0), so what it was made with isn't known: its cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards); load would make it anew on /dev/vdb2 with cryptsetup's defaults instead (its UUID, label and subsystem are known, and kept; its data offset and sector size are worked out from the opened container's); check that header on the source (cryptsetup luksDump), then dump (with --keep-luks-header vda2 its own header is written back) and back up again, or give --accept-luks-defaults vda2 to restore with cryptsetup's defaults"
    );
    let field = |k: &str| {
        p[0].fields
            .iter()
            .find(|(n, _)| n == k)
            .and_then(|(_, v)| v.as_str())
    };
    assert_eq!(field("dev"), Some("vda2"));
    assert_eq!(field("json_error"), Some("unexpected character at 0"));

    // Accepted: the same commands, no problem, one coded note.
    let a = built_from(&j, &["--accept-luks-defaults", "vda2"]);
    let (p, n) = luks_unread_of(&a);
    assert!(p.is_empty() && a.problems.is_empty(), "{:?}", a.problems);
    assert_eq!(n.len(), 1, "{:?}", a.notes);
    assert_eq!(
        n[0].text,
        "--accept-luks-defaults: vda2 (/dev/vdb2): the dump couldn't read its LUKS2 header's metadata (unexpected character at 0), so it is made with cryptsetup's defaults: the source's cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards) aren't kept; its data offset (16777216 bytes) and sector size (512) are worked out from the opened container's; it has a new volume key and opens only with the keys this restore gives it: its old passphrases and recovery key don't open it, and a TPM2, FIDO2, PKCS#11 or clevis enrolment it had is gone (enrol it again on the restored system, with systemd-cryptenroll or clevis)"
    );
    // crypttab asks for the token: said too.
    let tpm = data_luks(LUKS2_UNREAD, None, &["luks", "tpm2-device=auto"]);
    let (_, n) = luks_unread_of(&built_from(&tpm, &["--accept-luks-defaults", "vda2"]));
    assert!(
        n[0].text
            .ends_with("; crypttab's tpm2-device=auto finds no token on it until then"),
        "{}",
        n[0].text
    );
    assert_eq!(every_step(&a), every_step(&b));
    assert_eq!(a.notes.len(), b.notes.len() + 1);
    assert_eq!(
        luks_format_of(&a),
        [
            "cryptsetup",
            "luksFormat",
            "--batch-mode",
            "--type=luks2",
            "--sector-size=512",
            "--offset=32768",
            "--luks2-metadata-size=16384",
            "--subsystem=tagged",
            &format!("--uuid={DATA_UUID}"),
            "/dev/vdb2",
        ]
    );
    // The filesystem inside made as another type: refused all the same.
    let r = built_from(&j, &["--reformat", "/srv=xfs"]);
    assert_eq!(luks_unread_of(&r).0.len(), 1, "{:?}", r.problems);
}

/// A header size cryptsetup makes no header of ("implausible header size"):
/// left out of luksFormat, which would refuse it after the wipe.
#[test]
fn luks2_unread_for_its_header_size_is_made_with_the_default_one() {
    let j = data_luks(
        r#", "header_size": 999, "json_error": "implausible header size 999""#,
        None,
        &["luks"],
    );
    let b = built_from(&j, &["--accept-luks-defaults", "vda2"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = luks_format_of(&b);
    assert!(
        !f.iter().any(|x| x.starts_with("--luks2-metadata-size")),
        "{f:?}"
    );
    let n = luks_unread_of(&b).1;
    assert!(n[0].text.contains(" aren't kept, nor its header's size (recorded as 999, which cryptsetup makes none of); its data offset (16777216 bytes)"), "{}", n[0].text);
    for (h, ok) in [
        (0, false),
        (8192, false),
        (16384, true),
        (24576, false),
        (4 << 20, true),
        (8 << 20, false),
    ] {
        assert_eq!(crate::load::luksunread::header_size_ok(h), ok, "{h}");
    }
}

/// An LV is named VG/LV, and taken by either name.
#[test]
fn luks2_with_unread_metadata_on_an_lv_is_named_as_the_lv() {
    let j = data_luks(LUKS2_UNREAD, None, &["luks"]).replacen(
        r#""slaves": ["vda2"]"#,
        r#""slaves": ["dm-5"]"#,
        1,
    );
    let c = data_content(LUKS2_UNREAD);
    let j = j.replacen(
        r#""dm_devices": ["#,
        &format!(r#""dm_devices": [{{"name": "dm-5", "kind": "dm", "size_bytes": 1999634432, "slaves": [], "holders": ["dm-0"], {c}, "dm": {{"dm_name": "vg0-data", "vg": "vg0", "lv": "data", "target": "linear"}}}}, "#),
        1,
    );
    let j = swapped(
        &j,
        r#""volume_groups": []"#,
        r#""volume_groups": [{"name": "vg0", "uuid": "x", "physical_volumes": [{"device": "vda3"}], "logical_volumes": [{"name": "data"}]}]"#,
    );
    let (p, _) = luks_unread_of(&built_from(&j, &[]));
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].text.starts_with("vg0/data: ")
            && p[0].text.contains(" --accept-luks-defaults vg0/data "),
        "{}",
        p[0].text
    );
    for name in ["vg0/data", "dm-5"] {
        let b = built_from(&j, &["--accept-luks-defaults", name]);
        let (p, n) = luks_unread_of(&b);
        assert!(p.is_empty() && n.len() == 1, "{name}: {:?}", b.problems);
        assert!(
            !b.problems
                .iter()
                .any(|x| x.starts_with("--accept-luks-defaults")),
            "{:?}",
            b.problems
        );
    }
}

/// What the refusal leaves alone: metadata that was read, and LUKS1.  There
/// the flag names nothing, and says so.
#[test]
fn luks_with_read_metadata_or_luks1_is_not_refused() {
    let read = format!(
        r#", "header_size": 16384, "keyslots_size": 16744448, "segments": [{{"id": "0", "type": "crypt", "offset": "16777216", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 4096}}], "keyslots": [{ARGON2_SLOT0}], "config_flags": ["allow-discards"]"#
    );
    let read = data_luks(&read, None, &["luks"]);
    let null = data_luks(r#", "json_error": null"#, None, &["luks"]);
    let luks1 = data_luks(LUKS2_UNREAD, None, &["luks"]).replacen(
        r#""version": "2""#,
        r#""version": "1""#,
        1,
    );
    for (what, j) in [("read", &read), ("null", &null), ("luks1", &luks1)] {
        assert!(what != "luks1" || j.contains(r#""version": "1""#));
        let v = crate::json::parse(j).unwrap();
        assert!(
            crate::load::luksunread::completed(&v, &unread_opts(&[])).is_none(),
            "{what}"
        );
        let b = built_from(j, &[]);
        let (p, n) = luks_unread_of(&b);
        assert!(
            p.is_empty() && n.is_empty() && b.problems.is_empty(),
            "{what}: {:?} {:?}",
            b.problems,
            b.notes
        );
        let g = built_from(j, &["--accept-luks-defaults", "vda2"]);
        assert_eq!(every_step(&g), every_step(&b), "{what}");
        assert_eq!(
            g.problems,
            [
                "--accept-luks-defaults vda2: not a LUKS2 container load makes anew whose header metadata the dump couldn't read; this layout has none"
            ],
            "{what}"
        );
    }
    // Another name beside one that is: those it can be.
    let b = built_from(
        &data_luks(LUKS2_UNREAD, None, &["luks"]),
        &["--accept-luks-defaults", "vda1"],
    );
    assert!(
        b.problems
            .iter()
            .any(|x| x.starts_with("--accept-luks-defaults vda1: ")
                && x.ends_with("; those are vda2")),
        "{:?}",
        b.problems
    );
}

/// `built_from`, of the layout as `load::run` completes it.
fn built_completed(json: &str, extra: &[&str]) -> Built {
    let v = crate::json::parse(json).unwrap();
    match crate::load::luksunread::completed(&v, &unread_opts(extra)) {
        Some(c) => built_from(&c.compact(), extra),
        None => built_from(json, extra),
    }
}

/// `data_luks` with HEADER, whose LUKS2 header the dump kept: its file, of
/// BYTES, in DIR (none written: MISSING).
fn data_luks_kept(header: &str, dir: &std::path::Path, bytes: &[u8], missing: bool) -> String {
    let file = format!("luks2-header-{DATA_UUID}.img");
    if !missing {
        std::fs::write(dir.join(&file), bytes).unwrap();
    }
    let mut v = crate::json::parse(&data_luks(header, None, &["luks"])).unwrap();
    v.at_mut(&["storage"]).unwrap().put(
        "luks_headers",
        crate::json::parse(&format!(
            r#"[{{"device": "vda2", "luks_uuid": "{DATA_UUID}", "file": "{file}", "bytes": {}, "sha256": "{}"}}]"#,
            bytes.len(),
            crate::bytes::sha256_hex(bytes)
        ))
        .unwrap(),
    );
    v.compact()
}

fn kept_json() -> String {
    crate::luksheader::sample::json(8 << 20, 8355840)
}

/// The adversarial review's S2-1: a kept header whose metadata the dump
/// couldn't read is written back as any other, what its volume key would
/// bring back cleared from where the header's own file says the data
/// starts: the plan is the same as with the metadata read.  The opened
/// container's size isn't asked (here it says 16 MiB, the header 8).
#[test]
fn a_kept_header_of_unread_metadata_is_read_from_its_file() {
    let t = crate::testutil::TempDir::new("kept-unread");
    let dir = t.path().to_str().unwrap().to_string();
    let extra = ["--luks-header-dir", &dir, "--key-file", "data=/k/pw"];
    let read = r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512, "integrity": null}], "keyslots": [], "tokens": [], "config_flags": []"#;
    for first_whole in [true, false] {
        let file = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), first_whole);
        let want = built_completed(&data_luks_kept(read, t.path(), &file, false), &extra);
        assert!(want.problems.is_empty(), "{:?}", want.problems);
        let j = data_luks_kept(LUKS2_UNREAD, t.path(), &file, false);
        let got = built_completed(&j, &extra);
        assert!(got.problems.is_empty(), "{:?}", got.problems);
        assert_eq!(every_step(&got), every_step(&want));
        let c = every_command(&got);
        assert!(
            c.contains("luksHeaderRestore") && !c.contains("luksFormat"),
            "{c}"
        );
        assert!(luks_unread_of(&got).1.is_empty());
        // Nothing to accept.
        let mut flag = extra.to_vec();
        flag.extend(["--accept-luks-defaults", "vda2"]);
        let f = built_completed(&j, &flag);
        assert_eq!(every_step(&f), every_step(&want));
        assert!(
            f.problems.len() == 1 && f.problems[0].ends_with("this layout has none"),
            "{:?}",
            f.problems
        );
    }
}

/// The kept file not there, or not the one the dump kept: that alone is
/// said, with the flag too, which is no answer to it.
#[test]
fn a_kept_header_of_unread_metadata_needs_its_file() {
    let t = crate::testutil::TempDir::new("kept-unread-gone");
    let dir = t.path().to_str().unwrap().to_string();
    let file = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), true);
    let j = data_luks_kept(LUKS2_UNREAD, t.path(), &file, true);
    for flag in [&[][..], &["--accept-luks-defaults", "vda2"]] {
        let mut extra = vec!["--luks-header-dir", &dir, "--key-file", "data=/k/pw"];
        extra.extend(flag);
        let b = built_completed(&j, &extra);
        assert!(
            b.problems.len() == 1
                && b.problems[0].starts_with("vda2: the LUKS2 header the dump kept: "),
            "{:?}",
            b.problems
        );
        assert!(!every_command(&b).contains("luksFormat"));
    }
}

/// J20: a kept header is hashed by the SHA-256 the dump kept, which its
/// file is checked against, not by where the file is.  Planned from two
/// directories (two temp trees, two bko-rescue sessions), the step that
/// runs names the file in each, and `plan_sha256` is the same; another
/// header, another hash.
#[test]
fn a_kept_header_is_hashed_by_its_sha256_not_its_path() {
    let read = r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512, "integrity": null}], "keyslots": [], "tokens": [], "config_flags": []"#;
    let (one, two) = (
        crate::testutil::TempDir::new("kept-hash-1"),
        crate::testutil::TempDir::new("kept-hash-2"),
    );
    let system = crate::load::target::System {
        disks: Vec::new(),
        mounts: Vec::new(),
        pools: Vec::new(),
        pvs: Vec::new(),
        devs: Vec::new(),
        swaps: Vec::new(),
    };
    let sys = crate::sys::Sys::new(
        one.path(),
        Box::new(crate::sys::FakeRunner::default()),
        true,
    );
    // The plan of the header BYTES kept in DIR: its hash, and its
    // luksHeaderRestore.
    let plan = |dir: &std::path::Path, bytes: &[u8]| {
        let d = dir.to_str().unwrap();
        let b = built_completed(
            &data_luks_kept(read, dir, bytes, false),
            &["--luks-header-dir", d, "--key-file", "data=/k/pw"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let restore = b
            .stages
            .iter()
            .flat_map(|(_, c)| c)
            .find(|c| c.argv.get(1).is_some_and(|a| a == "luksHeaderRestore"))
            .cloned()
            .unwrap_or_else(|| panic!("no luksHeaderRestore: {}", every_command(&b)));
        (
            crate::load::jsonout::plan_sha256(&b, &Mapping::default(), &system, &sys),
            restore,
        )
    };
    let file = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), true);
    let (h1, r1) = plan(one.path(), &file);
    let (h2, r2) = plan(two.path(), &file);
    // What runs reads the file where it is.
    for (r, dir) in [(&r1, &one), (&r2, &two)] {
        let at = format!("{}/luks2-header-{DATA_UUID}.img", dir.path().display());
        assert_eq!(
            r.argv,
            [
                "cryptsetup",
                "luksHeaderRestore",
                "--batch-mode",
                "/dev/vdb2",
                "--header-backup-file",
                at.as_str()
            ]
        );
    }
    // The hash takes the header the dump kept.
    let sha = format!("sha256:{}", crate::bytes::sha256_hex(&file));
    assert_eq!(r1.planned_argv.as_ref().and_then(|a| a.last()), Some(&sha));
    assert_eq!(r1.planned_argv, r2.planned_argv);
    assert_eq!(h1, h2);
    // Another header (its first copy's metadata damaged): another hash.
    let other = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), false);
    assert_ne!(plan(two.path(), &other).0, h1);
}

/// The kept file's own metadata can't be read either: the coded refusal,
/// which the flag turns into a container made anew, the header not written
/// back.
#[test]
fn a_kept_header_nothing_can_read_is_made_anew_only_on_the_flag() {
    let t = crate::testutil::TempDir::new("kept-unread-both");
    let dir = t.path().to_str().unwrap().to_string();
    let mut whole = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), false);
    whole[16384 + 4096] ^= 1;
    let odd = crate::luksheader::sample::backup(
        DATA_UUID,
        &crate::luksheader::sample::json(8 << 20 | 1, 1),
        true,
    );
    let other = crate::luksheader::sample::backup(
        "0b0b0b0b-0000-4000-8000-000000000009",
        &kept_json(),
        true,
    );
    for (file, why) in [
        (&whole, "neither copy of the header in its file can be read"),
        (&odd, "doesn't say where its data starts"),
        (&other, "has another UUID"),
    ] {
        let j = data_luks_kept(LUKS2_UNREAD, t.path(), file, false);
        let dir = ["--luks-header-dir", &dir];
        let b = built_completed(&j, &dir);
        let (p, _) = luks_unread_of(&b);
        assert!(p.len() == 1 && b.problems.len() == 1, "{:?}", b.problems);
        assert!(
            p[0].text.contains(why) && p[0].text.contains("isn't written back"),
            "{}",
            p[0].text
        );
        // It was kept: keeping it is no advice.
        assert!(
            p[0].text
                .contains("put a good backup of that header back on the source")
                && !p[0].text.contains("--keep-luks-header"),
            "{}",
            p[0].text
        );
        let c = every_command(&b);
        assert!(
            !c.contains("luksHeaderRestore") && !c.contains("luksFormat"),
            "{c}"
        );
        let a = built_completed(&j, &[dir[0], dir[1], "--accept-luks-defaults", "vda2"]);
        assert!(a.problems.is_empty(), "{:?}", a.problems);
        assert!(luks_unread_of(&a).1[0].text.contains("isn't written back"));
        let f = luks_format_of(&a);
        assert!(
            f.contains(&"--offset=32768".to_string())
                && f.contains(&"--sector-size=512".to_string()),
            "{f:?}"
        );
        assert!(!every_command(&a).contains("luksHeaderRestore"));
    }
}

/// The adversarial review's S2-2: made anew, the container gets the data
/// offset and sector size of the one that was opened, so what was in it
/// fits; and where the dump can't show them, the flag is refused, before
/// anything is wiped.
#[test]
fn luks2_unread_keeps_its_offset_and_sector_size_or_is_refused() {
    let base = data_luks(LUKS2_UNREAD, None, &["luks"]);
    let flag = ["--accept-luks-defaults", "vda2"];
    // A 4 MiB offset, 4096-byte sectors.
    let j = swapped(
        &base,
        r#""size_bytes": 1982857216, "logical_sector_size": 512"#,
        r#""size_bytes": 1995440128, "logical_sector_size": 4096"#,
    );
    for b in [built_from(&j, &flag), built_completed(&j, &flag)] {
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let f = luks_format_of(&b);
        assert!(
            f.contains(&"--offset=8192".to_string())
                && f.contains(&"--sector-size=4096".to_string()),
            "{f:?}"
        );
    }
    let dm = r#""size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"]"#;
    for (what, to) in [
        (
            "no sector size",
            r#""size_bytes": 1982857216, "slaves": ["vda2"]"#,
        ),
        (
            "no size",
            r#""logical_sector_size": 512, "slaves": ["vda2"]"#,
        ),
        (
            "no header room",
            r#""size_bytes": 1999110144, "logical_sector_size": 512, "slaves": ["vda2"]"#,
        ),
        (
            "as big as the device",
            r#""size_bytes": 1999634432, "logical_sector_size": 512, "slaves": ["vda2"]"#,
        ),
        (
            "bigger than it",
            r#""size_bytes": 2999634432, "logical_sector_size": 512, "slaves": ["vda2"]"#,
        ),
        (
            "not whole 4 KiB",
            r#""size_bytes": 1982856704, "logical_sector_size": 512, "slaves": ["vda2"]"#,
        ),
        (
            "another container",
            r#""size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"], "dm": {"dm_name": "data", "mapper_path": "/dev/mapper/data", "target": "crypt", "crypt_type": "LUKS2", "luks_uuid": "0b0b0b0b-0000-4000-8000-000000000009"}"#,
        ),
    ] {
        let j = swapped(&base, dm, to);
        for extra in [&[][..], &flag] {
            let b = built_completed(&j, extra);
            let (p, n) = luks_unread_of(&b);
            assert!(p.len() == 1 && n.is_empty(), "{what}: {:?}", b.problems);
            assert!(
                p[0].text.contains("--accept-luks-defaults can't make it"),
                "{what}: {}",
                p[0].text
            );
            assert!(
                p[0].fields
                    .iter()
                    .any(|(k, v)| k == "accept" && v.as_bool() == Some(false)),
                "{what}"
            );
        }
    }
}

/// The corpus's dumps with a LUKS2 container, by guest.
fn luks2_dumps() -> Vec<(String, crate::json::Value)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let e = e.unwrap();
        let Ok(t) = std::fs::read_to_string(e.path().join("src.json")) else {
            continue;
        };
        if !t.contains("crypto_LUKS") {
            continue;
        }
        out.push((
            e.file_name().to_string_lossy().into_owned(),
            crate::json::parse(&t).unwrap(),
        ));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(out.len() >= 15, "{}", out.len());
    out
}

/// V with the metadata of its LUKS2 containers unread, as probe/luks.rs
/// leaves a JSON area it can't parse; their names and contents before.
fn unread_metadata(
    v: &crate::json::Value,
) -> (crate::json::Value, Vec<(String, crate::json::Value)>) {
    fn go(v: &mut crate::json::Value, was: &mut Vec<(String, crate::json::Value)>) {
        let name = v.get_str("name").unwrap_or_default().to_string();
        if let Some(c) = v.get_mut("content") {
            if c.get_str("type") == Some("crypto_LUKS")
                && c.get_str("version") == Some("2")
                && c.at(&["segments", "0"]).is_some()
            {
                was.push((name, c.clone()));
                if let crate::json::Value::Obj(kv) = c {
                    kv.retain(|(k, _)| {
                        ![
                            "segments",
                            "keyslots",
                            "tokens",
                            "digest_hashes",
                            "json_size",
                            "keyslots_size",
                            "config_flags",
                            "config_requirements",
                        ]
                        .contains(&k.as_str())
                    });
                }
                c.put("json_error", "unexpected character at 0");
            }
        }
        if let crate::json::Value::Obj(kv) = v {
            for (k, x) in kv {
                if k != "content" {
                    go(x, was);
                }
            }
        } else if let crate::json::Value::Arr(a) = v {
            for x in a {
                go(x, was);
            }
        }
    }
    let mut out = v.clone();
    let mut was = Vec::new();
    go(out.at_mut(&["storage"]).unwrap(), &mut was);
    (out, was)
}

/// Every LUKS2 container of the corpus has the data offset and sector size
/// its opened device tells (`luksunread::geometry`).
#[test]
fn the_corpus_containers_geometry_is_what_their_headers_say() {
    let mut n = 0;
    for (guest, v) in luks2_dumps() {
        let (bad, was) = unread_metadata(&v);
        for (dev, c) in was {
            let seg = c.at(&["segments", "0"]).unwrap();
            let want = (
                num(seg, "offset").unwrap(),
                num(seg, "sector_size").unwrap(),
            );
            assert_eq!(
                crate::load::luksunread::geometry(&bad, &dev),
                Ok(want),
                "{guest} {dev}"
            );
            n += 1;
        }
    }
    assert!(n >= 13, "{n}");
}

/// S2-1 on the corpus: with their kept headers' metadata unread by the
/// dump, Ubuntu Core, deepin and GNOME OS plan the same commands as with it.
/// The others' containers, made anew on the flag, keep offset and sector
/// size, and lose only what the note names.
#[test]
fn corpus_containers_of_unread_metadata_plan_as_they_were() {
    let t = crate::testutil::TempDir::new("corpus-unread");
    let dir = t.path().to_str().unwrap();
    let (mut kept, mut made) = (vec![], vec![]);
    for (guest, mut v) in luks2_dumps() {
        let headers = v
            .at(&["storage", "luks_headers"])
            .and_then(crate::json::Value::as_array)
            .map_or(0, |a| a.len());
        let (_, was) = unread_metadata(&v);
        for i in 0..headers {
            let at = i.to_string();
            let h = v.at_mut(&["storage", "luks_headers", &at]).unwrap();
            let (_, c) = was
                .iter()
                .find(|(d, _)| h.get_str("device") == Some(d))
                .unwrap();
            let seg = c.at(&["segments", "0"]).unwrap();
            let json = crate::luksheader::sample::json(
                num(seg, "offset").unwrap(),
                num(c, "keyslots_size").unwrap(),
            );
            let b = crate::luksheader::sample::backup(c.get_str("uuid").unwrap(), &json, false);
            std::fs::write(t.path().join(h.get_str("file").unwrap()), &b).unwrap();
            h.put("sha256", crate::bytes::sha256_hex(&b));
        }
        let (bad, _) = unread_metadata(&v);
        if was.is_empty() {
            continue;
        }
        let mut extra = vec!["--luks-header-dir".to_string(), dir.to_string()];
        for d in Layout::from_json(v.clone())
            .unwrap()
            .arr(&["storage", "dm_devices"])
        {
            if d.at(&["dm", "target"]).and_then(crate::json::Value::as_str) == Some("crypt") {
                extra.extend([
                    "--key-file".into(),
                    format!("{}=/k/pw", d.str_at(&["dm", "dm_name"]).unwrap()),
                ]);
            }
        }
        let mut accept = extra.clone();
        if headers == 0 {
            for (d, _) in &was {
                accept.extend(["--accept-luks-defaults".into(), d.clone()]);
            }
        }
        // Every disk onto one of another name.
        let plan = |v: &crate::json::Value, a: &[String]| {
            let o = unread_opts(&a.iter().map(String::as_str).collect::<Vec<_>>());
            let l = Layout::from_json(
                crate::load::luksunread::completed(v, &o).unwrap_or_else(|| v.clone()),
            )
            .unwrap();
            let pairs = l
                .disks
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    (
                        d.name.clone(),
                        format!("sd{}", char::from(b'k' + u8::try_from(i).unwrap())),
                    )
                })
                .collect();
            build(
                &l,
                &o,
                &Mapping {
                    pairs,
                    ..Mapping::default()
                },
            )
        };
        let (want, got) = (plan(&v, &extra), plan(&bad, &accept));
        if headers > 0 {
            assert_eq!(got.problems, want.problems, "{guest}");
            assert_eq!(every_command(&got), every_command(&want), "{guest}");
            assert!(every_command(&got).contains("luksHeaderRestore"), "{guest}");
            kept.push(guest);
            continue;
        }
        assert_eq!(got.problems, want.problems, "{guest}");
        let formats = |b: &Built| {
            every_command(b)
                .lines()
                .filter(|l| l.contains(" luksFormat ") && l.contains("--type=luks2"))
                .map(|l| {
                    l.split(' ')
                        .filter(|w| {
                            [
                                "--offset=",
                                "--sector-size=",
                                "--uuid=",
                                "--luks2-metadata-size=",
                            ]
                            .iter()
                            .any(|p| w.starts_with(p))
                        })
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(formats(&got), formats(&want), "{guest}");
        assert!(
            formats(&got).iter().all(|f| f.len() == 4),
            "{guest}: {:?}",
            formats(&got)
        );
        made.push(guest);
    }
    for g in ["deepin25", "gnomeos51-tpm", "uc24-fde"] {
        assert!(kept.iter().any(|k| k == g), "{kept:?}");
    }
    assert!(made.len() >= 8, "{made:?}");
}

/// --fit-largest resizes an unread container as it does one that was read:
/// from the same data offset.
#[test]
fn an_unread_container_is_fitted_as_a_read_one() {
    use crate::load::fit::{By, Target, fit_each};
    let mut n = 0;
    for (guest, v) in luks2_dumps() {
        let (bad, was) = unread_metadata(&v);
        if was.is_empty() || v.at(&["storage", "luks_headers"]).is_some() {
            continue;
        }
        let bad = crate::load::luksunread::completed(&bad, &unread_opts(&[])).unwrap();
        let to: Vec<(Target, By)> = Layout::from_json(v.clone())
            .unwrap()
            .disks
            .iter()
            .map(|d| {
                (
                    Target {
                        disk: d.name.clone(),
                        path: format!("/dev/{}", d.name),
                        size_bytes: d.size_bytes + (8 << 30),
                    },
                    By::Fill,
                )
            })
            .collect();
        let (a, b) = (fit_each(&v, &to), fit_each(&bad, &to));
        let texts = |f: &crate::load::fit::Fit| {
            (
                f.problems
                    .iter()
                    .map(|p| p.text.clone())
                    .collect::<Vec<_>>(),
                f.notes.iter().map(|p| p.text.clone()).collect::<Vec<_>>(),
            )
        };
        assert_eq!(texts(&a), texts(&b), "{guest}");
        n += usize::from(b.v.is_some());
    }
    assert!(n >= 5, "{n}");
}

/// GRUB reads /boot through an unread container made anew: its passphrase's
/// keyslot is PBKDF2, the only kind GRUB before 2.14 opens, typed, given or
/// beside a key file's; without that, cryptsetup's default.
#[test]
fn an_unread_container_grub_opens_gets_pbkdf2() {
    let v = luks2_dumps()
        .into_iter()
        .find(|(g, _)| g == "elementary8-luks")
        .unwrap()
        .1;
    let (bad, was) = unread_metadata(&v);
    let mut inside = bad.clone();
    inside
        .at_mut(&["storage", "mounts"])
        .unwrap()
        .as_array_mut()
        .unwrap()
        .retain(|m| m.get_str("target") != Some("/boot"));
    let mut keyed = inside.clone();
    keyed
        .at_mut(&["storage", "crypttab", "0"])
        .unwrap()
        .put("key_file", "/etc/keys/root.key");
    let flag = ["--accept-luks-defaults", was[0].0.as_str()];
    let given = [flag[0], flag[1], "--key-file", "cryptdata=/k/pw"];
    for (what, v, args, pbkdf2) in [
        ("/boot outside", &bad, &flag[..], 0),
        ("typed", &inside, &flag[..], 1),
        ("given", &inside, &given[..], 1),
        ("a key file", &keyed, &flag[..], 2),
    ] {
        let b = built_completed(&v.compact(), args);
        let slots: Vec<String> = every_command(&b)
            .lines()
            .filter(|l| {
                l.contains("--pbkdf=pbkdf2")
                    && (l.contains("luksFormat") || l.contains("luksAddKey"))
            })
            .map(str::to_string)
            .collect();
        assert_eq!(slots.len(), pbkdf2, "{what}: {}", every_command(&b));
        // The unread branch alone adds it: once a line, and with no
        // crypto-3 note (that one says no PBKDF2 keyslot was found, and
        // none was read).
        for l in &slots {
            assert_eq!(l.matches("--pbkdf=pbkdf2").count(), 1, "{what}: {l}");
        }
        let pbkdf_notes: Vec<String> = b
            .coded_notes()
            .iter()
            .filter(|n| n.code == NoteCode::LuksPbkdf)
            .map(|n| n.text.clone())
            .collect();
        assert_eq!(pbkdf_notes.len(), 0, "{what}: {pbkdf_notes:?}");
        let (p, n) = luks_unread_of(&b);
        assert!(p.is_empty(), "{what}: {p:?}");
        assert_eq!(
            n[0].text.contains("GRUB before 2.14 opens no other"),
            pbkdf2 > 0,
            "{what}: {}",
            n[0].text
        );
    }
    // Its metadata read, GRUB reading /boot through it: PBKDF2 (crypto-3),
    // this source having no PBKDF2 keyslot to take the cost of, so
    // benchmarked here, with the one crypto-3 note; the rest as the
    // source's own.  /boot outside it: the source's own PBKDF, as ever.
    let mut read = v.clone();
    read.at_mut(&["storage", "mounts"])
        .unwrap()
        .as_array_mut()
        .unwrap()
        .retain(|m| m.get_str("target") != Some("/boot"));
    let (grub, outside) = (
        built_from(&read.compact(), &[]),
        built_from(&v.compact(), &[]),
    );
    let split = |b: &Built| -> (Vec<String>, Vec<String>) {
        luks_format_of(b)
            .into_iter()
            .partition(|a| a.starts_with("--pbkdf"))
    };
    let ((gp, grest), (op, orest)) = (split(&grub), split(&outside));
    assert_eq!(gp, ["--pbkdf=pbkdf2"], "{:?}", luks_format_of(&grub));
    assert_eq!(grest, orest);
    assert!(op.contains(&"--pbkdf=argon2id".to_string()), "{op:?}");
    let pbkdf_notes = |b: &Built| {
        b.coded_notes()
            .iter()
            .filter(|n| n.code == NoteCode::LuksPbkdf)
            .count()
    };
    assert_eq!((pbkdf_notes(&grub), pbkdf_notes(&outside)), (1, 0));
}

/// Ubuntu Core and GNOME OS, their kept headers' both copies unreadable: the
/// flag can't help (`accept` false: a new volume key would leave the TPM's
/// and the recovery key useless), nothing says no header was kept, or that
/// it comes back.
#[test]
fn a_sealed_systems_unreadable_kept_header_is_refused_with_the_flag_too() {
    let t = crate::testutil::TempDir::new("sealed-unread");
    let dir = t.path().to_str().unwrap();
    for (guest, os) in [("uc24-fde", "Ubuntu Core"), ("gnomeos51-tpm", "GNOME OS")] {
        let mut v = luks2_dumps()
            .into_iter()
            .find(|(g, _)| g == guest)
            .unwrap()
            .1;
        let (_, was) = unread_metadata(&v);
        for h in v
            .at_mut(&["storage", "luks_headers"])
            .unwrap()
            .as_array_mut()
            .unwrap()
        {
            let (_, c) = was
                .iter()
                .find(|(d, _)| h.get_str("device") == Some(d))
                .unwrap();
            let mut b =
                crate::luksheader::sample::backup(c.get_str("uuid").unwrap(), &kept_json(), false);
            b[16384 + 4096] ^= 1;
            std::fs::write(t.path().join(h.get_str("file").unwrap()), &b).unwrap();
            h.put("sha256", crate::bytes::sha256_hex(&b));
        }
        let (bad, _) = unread_metadata(&v);
        for flag in [false, true] {
            let mut args = vec!["--luks-header-dir", dir];
            if flag {
                for (d, _) in &was {
                    args.extend(["--accept-luks-defaults", d.as_str()]);
                }
            }
            let b = built_completed(&bad.compact(), &args);
            let (p, n) = luks_unread_of(&b);
            assert!(
                p.len() == was.len() && n.is_empty(),
                "{guest}: {:?}",
                b.problems
            );
            for p in &p {
                assert!(
                    p.fields
                        .iter()
                        .any(|(k, v)| k == "accept" && v.as_bool() == Some(false)),
                    "{guest}"
                );
                assert!(
                    p.text
                        .contains(&format!("nor the recovery key of {os} open")),
                    "{guest}: {}",
                    p.text
                );
            }
            assert!(
                !b.problems
                    .iter()
                    .any(|x| x.contains("kept no LUKS2 header")),
                "{guest}: {:?}",
                b.problems
            );
            assert!(
                !b.notes
                    .iter()
                    .any(|x| x.contains("byte for byte") && x.contains("LUKS2 header")),
                "{guest}: {:?}",
                b.notes
            );
            let c = every_command(&b);
            assert!(
                !c.contains("luksFormat") && !c.contains("luksHeaderRestore"),
                "{guest}: {c}"
            );
        }
    }
}

/// Another container on such a system, no part of what it seals (a data
/// disk on GNOME OS, its root encrypted or not, and on Ubuntu Core): the
/// flag is offered and makes it, its header kept or not, nothing says a TPM
/// or recovery key opens it, and the system's own notes stay.
#[test]
fn an_unread_data_container_on_a_sealed_system_takes_the_flag() {
    let t = crate::testutil::TempDir::new("sealed-data-unread");
    let dir = t.path().to_str().unwrap();
    let mut whole = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), false);
    whole[16384 + 4096] ^= 1;
    for (guest, own_note) in [
        ("gnomeos51", "GNOME OS (unencrypted)"),
        (
            "gnomeos51-tpm",
            "the root's LUKS2 header comes back byte for byte",
        ),
        ("uc24-fde", "both LUKS2 headers come back byte for byte"),
    ] {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/corpus")
                .join(guest)
                .join("src.json"),
        )
        .unwrap();
        for kept in [false, true] {
            // `data_luks`'s container, on a disk of its own.
            let data =
                crate::json::parse(&data_luks_kept(LUKS2_UNREAD, t.path(), &whole, false)).unwrap();
            let mut disk = data.at(&["storage", "disks", "0"]).unwrap().clone();
            let part = disk
                .get("partitions")
                .and_then(crate::json::Value::as_array)
                .unwrap()
                .iter()
                .find(|p| p.get_str("name") == Some("vda2"))
                .unwrap()
                .clone();
            let mut part = crate::json::parse(&part.compact().replace("vda2", "vdz2")).unwrap();
            part.put("number", 2u64);
            disk = crate::json::parse(&disk.compact().replace("vda", "vdz")).unwrap();
            disk.put("partitions", crate::json::Value::Arr(vec![part]));
            let dm = data.at(&["storage", "dm_devices", "0"]).unwrap().compact();
            let dm =
                crate::json::parse(&dm.replace("dm-0", "dm-99").replace("vda2", "vdz2")).unwrap();
            let mut v = crate::json::parse(&text).unwrap();
            let storage = v.at_mut(&["storage"]).unwrap();
            storage
                .at_mut(&["disks"])
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(disk);
            storage
                .at_mut(&["dm_devices"])
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(dm);
            if kept {
                let h = data
                    .at(&["storage", "luks_headers", "0"])
                    .unwrap()
                    .compact()
                    .replace("vda2", "vdz2");
                let h = crate::json::parse(&h).unwrap();
                match storage
                    .at_mut(&["luks_headers"])
                    .and_then(crate::json::Value::as_array_mut)
                {
                    Some(all) => all.push(h),
                    None => storage.put("luks_headers", crate::json::Value::Arr(vec![h])),
                }
            }
            for flag in [false, true] {
                let what = format!("{guest}, kept {kept}, flag {flag}");
                let mut args = vec!["--luks-header-dir", dir];
                if flag {
                    args.extend(["--accept-luks-defaults", "vdz2"]);
                }
                let opts = unread_opts(&args);
                let l = crate::load::luksunread::completed(&v, &opts).unwrap_or_else(|| v.clone());
                let m = Mapping {
                    pairs: vec![("vda".into(), "vdb".into()), ("vdz".into(), "vdc".into())],
                    ..Mapping::default()
                };
                let b = build(&Layout::from_json(l).unwrap(), &opts, &m);
                let (p, n) = luks_unread_of(&b);
                assert_eq!(
                    (p.len(), n.len()),
                    (usize::from(!flag), usize::from(flag)),
                    "{what}: {:?}",
                    b.problems
                );
                for p in &p {
                    assert!(
                        p.fields
                            .iter()
                            .any(|(k, v)| k == "accept" && v.as_bool() == Some(true)),
                        "{what}: {}",
                        p.text
                    );
                    assert!(
                        !p.text.contains("TPM") && !p.text.contains("recovery key"),
                        "{what}: {}",
                        p.text
                    );
                }
                let made = every_command(&b)
                    .lines()
                    .any(|l| l.contains("luksFormat") && l.contains(DATA_UUID));
                assert!(made || !flag, "{what}: {}", every_command(&b));
                assert!(
                    b.notes.iter().any(|x| x.contains(own_note)),
                    "{what}: {:?}",
                    b.notes
                );
            }
        }
    }
}

/// The next step the `opal` refusal gives is one that works.  hw-opal (the
/// drive's encryption alone): from a dump without the kept header load makes
/// a software-encrypted container, by a luksFormat cryptsetup takes (tried
/// on 2.7.5: --key-size=256, no cipher).  hw-opal-crypt (both): its keyslot's
/// key is the cipher's and the drive's together (768 bits), which luksFormat
/// refuses for the cipher, so only making it anew on the source helps.
#[test]
fn an_opal_kept_headers_refusal_says_what_to_do() {
    let t = crate::testutil::TempDir::new("kept-opal");
    let dir = t.path().to_str().unwrap();
    let file = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), true);
    for (kind, cipher, bits, without) in [
        ("hw-opal", "", 256, true),
        (
            "hw-opal-crypt",
            r#", "encryption": "aes-xts-plain64", "sector_size": 512"#,
            768,
            false,
        ),
        // A 256-bit XTS key and the drive's: 512, which XTS takes.
        (
            "hw-opal-crypt",
            r#", "encryption": "aes-xts-plain64", "sector_size": 512"#,
            512,
            true,
        ),
    ] {
        for req in [r#""opal""#, r#""opal", "offline-reencrypt""#] {
            let header = format!(
                r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{{"id": "0", "type": "{kind}", "offset": "8388608", "size": "1982857216"{cipher}}}], "keyslots": [{{"id": "0", "type": "luks2", "key_bits": {bits}, "cipher": "aes-xts-plain64", "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 1000}}], "tokens": [], "config_flags": [], "config_requirements": {{"mandatory": [{req}]}}"#
            );
            let b = built_completed(
                &data_luks_kept(&header, t.path(), &file, false),
                &["--luks-header-dir", dir, "--key-file", "data=/k/pw"],
            );
            let p: Vec<Problem> = b
                .coded_problems()
                .0
                .into_iter()
                .filter(|p| p.code == ProblemCode::KeptHeaderRequirement)
                .collect();
            assert_eq!(p.len(), 1, "{kind}: {:?}", b.problems);
            let text = &p[0].text;
            assert_eq!(
                text.contains("dump again without --keep-luks-header"),
                without,
                "{kind}: {text}"
            );
            assert_eq!(
                text.contains("without --hw-opal"),
                !without,
                "{kind}: {text}"
            );
            assert_eq!(
                text.contains("finish the reencryption"),
                req.contains("offline"),
                "{kind}: {text}"
            );
            if without {
                let b = built_from(
                    &data_luks(&header, None, &["luks"]),
                    &["--key-file", "data=/k/pw"],
                );
                assert!(b.problems.is_empty(), "{:?}", b.problems);
                let f = luks_format_of(&b).join(" ");
                assert!(
                    f.contains(&format!("--key-size={bits}"))
                        && f.contains("--cipher") == !cipher.is_empty()
                        && !f.contains("opal"),
                    "{f}"
                );
            }
        }
    }
}

/// A LUKS header's UUID is raw text, which cryptsetup checks only when it
/// writes one: where load makes the container, one it would refuse after
/// the wipe is refused in the plan.  A container load doesn't make (closed
/// when the dump was made) or whose kept header is written back passes, and
/// so does a UUID in capitals.
#[test]
fn a_luks_uuid_cryptsetup_refuses_is_refused_at_plan_time() {
    let extra = ["--key-file", "data=/k/pw"];
    let open = data_luks("", None, &["luks"]);
    for bad in ["not-a-uuid", ""] {
        let b = built_from(&open.replace(DATA_UUID, bad), &extra);
        let p = b.coded_problems().0;
        assert_eq!(p.len(), 1, "{bad:?}: {:?}", b.problems);
        assert_eq!(p[0].code.as_str(), "layout_inconsistent", "{}", p[0].text);
        let dev = p[0]
            .fields
            .iter()
            .find(|(k, _)| k == "dev")
            .map(|(_, v)| v.clone());
        assert_eq!(dev.as_ref().and_then(|v| v.as_str()), Some("vda2"));
        for want in [
            "vda2: ",
            &format!("the UUID {bad:?}"),
            "after the disk is wiped",
            "--keep-luks-header vda2",
        ] {
            assert!(p[0].text.contains(want), "{want}: {}", p[0].text);
        }
        assert!(!every_command(&b).contains("--uuid="), "{bad:?}");
    }
    let capitals = built_from(&open.replace(DATA_UUID, &DATA_UUID.to_uppercase()), &extra);
    assert!(capitals.problems.is_empty(), "{:?}", capitals.problems);

    let closed = swapped(&sample::bios_mbr(), BIOS_SWAP_FSTAB, "");
    let closed = swapped(&closed, BIOS_SWAP, &data_content("")).replace(DATA_UUID, "not-a-uuid");
    let b = built_from(&closed, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.iter().any(|n| n.contains("was closed")),
        "{:?}",
        b.notes
    );

    let t = crate::testutil::TempDir::new("kept-odd-uuid");
    let dir = t.path().to_str().unwrap().to_string();
    let file = crate::luksheader::sample::backup("not-a-uuid", &kept_json(), true);
    let read = r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512, "integrity": null}], "keyslots": [], "tokens": [], "config_flags": []"#;
    let kept = data_luks_kept(read, t.path(), &file, false).replace(DATA_UUID, "not-a-uuid");
    std::fs::rename(
        t.path().join(format!("luks2-header-{DATA_UUID}.img")),
        t.path().join("luks2-header-not-a-uuid.img"),
    )
    .unwrap();
    let b = built_completed(
        &kept,
        &["--luks-header-dir", &dir, "--key-file", "data=/k/pw"],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(every_command(&b).contains("luksHeaderRestore"));
}

/// `data_luks`'s container with one segment of type KIND and cipher CIPHER,
/// and one keyslot of BITS (none: no keyslot recorded).
fn opal_luks(kind: &str, cipher: Option<&str>, bits: Option<u64>) -> String {
    let c = cipher.map_or(String::new(), |c| {
        format!(r#", "encryption": "{c}", "sector_size": 512"#)
    });
    let k = bits.map_or(String::new(), |b| {
        format!(r#"{{"id": "0", "type": "luks2", "key_bits": {b}, "cipher": "aes-xts-plain64", "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 1000}}"#)
    });
    let header = format!(
        r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{{"id": "0", "type": "{kind}", "offset": "8388608", "size": "1982857216"{c}}}], "keyslots": [{k}], "tokens": [], "config_flags": [], "config_requirements": {{"mandatory": ["opal"]}}"#
    );
    data_luks(&header, None, &["luks"])
}

/// A hw-opal-crypt container without a kept header: its recorded key is the
/// cipher's and the drive's together.  Where that is more than the cipher
/// takes, luksFormat would refuse it once the disk is wiped (tried on 2.7.5:
/// XTS with 640 and 768 bits, CBC with 384 and 512, adiantum with 512), so
/// the plan does, with a step that works.
#[test]
fn an_opal_crypt_key_past_its_ciphers_is_refused_at_plan_time() {
    for (cipher, bits) in [
        ("aes-xts-plain64", 768),
        ("aes-xts-plain64", 640),
        ("serpent-xts-plain64", 768),
        ("aes-cbc-essiv:sha256", 512),
        ("aes-cbc-essiv:sha256", 384),
        ("xchacha20,aes-adiantum-plain64", 512),
    ] {
        let b = built_from(
            &opal_luks("hw-opal-crypt", Some(cipher), Some(bits)),
            &["--key-file", "data=/k/pw"],
        );
        let p = b.coded_problems().0;
        assert_eq!(p.len(), 1, "{cipher} {bits}: {:?}", b.problems);
        assert_eq!(
            p[0].code.as_str(),
            "opal_key_size",
            "{cipher} {bits}: {}",
            p[0].text
        );
        let field = |f: &str| {
            p[0].fields
                .iter()
                .find(|(k, _)| k == f)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(field("dev").as_ref().and_then(|v| v.as_str()), Some("vda2"));
        assert_eq!(
            field("key_bits").as_ref().and_then(|v| v.as_u64()),
            Some(bits)
        );
        for want in [
            "vda2",
            &format!("{bits} bits"),
            cipher,
            "after the disk is wiped",
            "without --hw-opal",
        ] {
            assert!(p[0].text.contains(want), "{want}: {}", p[0].text);
        }
        assert!(!p[0].text.contains("--keep-luks-header"), "{}", p[0].text);
        assert_eq!(luks_formats(&every_command(&b)), 0, "{cipher} {bits}");
    }
}

/// The OPAL containers load does make, as software ones (hw-opal alone; a
/// hw-opal-crypt key its cipher takes, as XTS's 256 bits and the drive's
/// 256), and any other container: the plan of a `crypt` segment, byte for
/// byte.
#[test]
fn an_opal_container_luksformat_takes_is_planned_as_ever() {
    let plan = |j: &str| {
        let b = built_from(j, &["--key-file", "data=/k/pw"]);
        (
            every_command(&b),
            b.problems.iter().cloned().collect::<Vec<_>>(),
            b.notes.iter().cloned().collect::<Vec<_>>(),
        )
    };
    for (kind, cipher, bits) in [
        ("hw-opal", None, Some(256)),
        ("hw-opal-crypt", Some("aes-xts-plain64"), Some(512)),
        ("hw-opal-crypt", Some("aes-xts-plain64"), None),
        ("hw-opal-crypt", Some("blowfish-cbc-plain64"), Some(384)),
    ] {
        let got = plan(&opal_luks(kind, cipher, bits));
        assert!(got.1.is_empty(), "{kind} {bits:?}: {:?}", got.1);
        assert_eq!(luks_formats(&got.0), 1, "{kind} {bits:?}: {}", got.0);
        assert_eq!(
            got,
            plan(&opal_luks("crypt", cipher, bits)),
            "{kind} {bits:?}"
        );
    }
    // Not OPAL's: an odd key size of another container isn't judged here.
    assert_eq!(
        luks_formats(&plan(&opal_luks("crypt", Some("aes-xts-plain64"), Some(768))).0),
        1
    );
}

/// cipher_null takes any key size (tried: 1024 bits), OPAL's 512 and 768 too.
#[test]
fn an_opal_container_of_cipher_null_is_planned() {
    for bits in [512, 768] {
        let b = built_from(
            &opal_luks("hw-opal-crypt", Some("cipher_null-ecb"), Some(bits)),
            &["--key-file", "data=/k/pw"],
        );
        assert!(b.problems.is_empty(), "{bits}: {:?}", b.problems);
        let f = luks_format_of(&b).join(" ");
        assert!(
            f.contains("--cipher=cipher_null-ecb") && f.contains(&format!("--key-size={bits}")),
            "{f}"
        );
    }
}

/// A container with inline integrity (cryptsetup 2.8's `inline-hw-tags`):
/// where luksFormat without --integrity refuses it, the plan does; one it
/// takes, and any container without that requirement, is planned as ever.
#[test]
fn an_inline_integrity_container_luksformat_refuses_is_refused_at_plan_time() {
    let layout = |cipher: &str, bits: u64, req: &str| {
        opal_luks("crypt", Some(cipher), Some(bits)).replace(
            r#""mandatory": ["opal"]"#,
            &format!(r#""mandatory": [{req}]"#),
        )
    };
    let build = |j: &str| built_from(j, &["--key-file", "data=/k/pw"]);
    let inline = r#""inline-hw-tags""#;
    for (cipher, bits, why) in [
        ("aes-xts-plain64", 768, "768 bits"),
        ("aes-cbc-essiv:sha256", 512, "512 bits"),
        (
            "aes-gcm-random",
            256,
            "aes-gcm-random, works only with integrity",
        ),
        (
            "aes-xts-random",
            768,
            "aes-xts-random, works only with integrity",
        ),
    ] {
        let b = build(&layout(cipher, bits, inline));
        let p = b.coded_problems().0;
        assert_eq!(p.len(), 1, "{cipher} {bits}: {:?}", b.problems);
        assert_eq!(p[0].code.as_str(), "luks_inline_integrity", "{}", p[0].text);
        assert!(
            p[0].fields
                .iter()
                .any(|(k, v)| *k == "dev" && v.as_str() == Some("vda2"))
        );
        for want in [
            "vda2",
            why,
            "after the disk is wiped",
            "without --integrity",
        ] {
            assert!(p[0].text.contains(want), "{want}: {}", p[0].text);
        }
        assert_eq!(luks_formats(&every_command(&b)), 0, "{cipher} {bits}");
        let b = build(&layout(cipher, bits, ""));
        assert!(b.problems.is_empty(), "{cipher} {bits}: {:?}", b.problems);
        assert_eq!(luks_formats(&every_command(&b)), 1);
    }
    let (a, b) = (
        build(&layout("aes-xts-plain64", 512, inline)),
        build(&layout("aes-xts-plain64", 512, "")),
    );
    assert!(a.problems.is_empty(), "{:?}", a.problems);
    assert_eq!(every_command(&a), every_command(&b));
    // Made without its integrity: said, once, and nothing else differs.
    let notes = |b: &Built| b.coded_notes().0;
    let (with, without) = (notes(&a), notes(&b));
    let said: Vec<_> = with
        .iter()
        .filter(|n| n.code.as_str() == "luks_integrity_dropped")
        .collect();
    assert_eq!(said.len(), 1, "{:?}", a.notes);
    assert!(
        said[0]
            .fields
            .iter()
            .any(|(k, v)| *k == "dev" && v.as_str() == Some("vda2"))
    );
    for want in [
        "vda2",
        "inline-hw-tags",
        "comes back without it",
        "--integrity",
    ] {
        assert!(said[0].text.contains(want), "{want}: {}", said[0].text);
    }
    let rest: Vec<&str> = a
        .notes
        .iter()
        .map(String::as_str)
        .filter(|n| *n != said[0].text)
        .collect();
    assert_eq!(rest, b.notes.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(
        !without
            .iter()
            .any(|n| n.code.as_str() == "luks_integrity_dropped")
    );
}

/// A LUKS2 container with dm-integrity under it (`luksFormat --integrity`):
/// its mapping sits on NAME_dif, the integrity device, not on the partition.
/// load makes no such device, so the layout is refused, whichever way the
/// dump tells that device's kind: never made without its integrity.
#[test]
fn a_dm_integrity_container_is_refused() {
    let header = r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512, "integrity": "hmac(sha256)"}], "keyslots": [{"id": "0", "type": "luks2", "key_bits": 768, "cipher": "aes-xts-plain64", "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 1000}], "tokens": [], "config_flags": []"#;
    let j = data_luks(header, None, &["luks"]);
    for dm in [
        r#""target": "crypt", "crypt_type": "SUBDEV""#,
        r#""target": "integrity""#,
    ] {
        let j = swapped(&j, r#""slaves": ["vda2"]"#, r#""slaves": ["dm-1"]"#);
        let j = swapped(
            &j,
            r#""dm_devices": ["#,
            &format!(
                r#""dm_devices": [{{"name": "dm-1", "kind": "dm", "size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"], "holders": ["dm-0"], "content": null, "dm": {{"dm_name": "data_dif", "mapper_path": "/dev/mapper/data_dif", {dm}}}}}, "#
            ),
        );
        let b = built_from(&j, &["--key-file", "data=/k/pw"]);
        let said = |p: &String| {
            p.contains("dm-0 sits on dm-1 (data_dif), a dm-integrity device")
                && p.contains("anew without integrity")
        };
        assert!(b.problems.iter().any(said), "{dm}: {:?}", b.problems);
        assert!(
            !b.coded_notes()
                .0
                .iter()
                .any(|n| n.code.as_str() == "luks_integrity_dropped"),
            "{:?}",
            b.notes
        );
    }
}

/// (The cipher probe's isn't of a disk: `cipher_probes`.)
fn luks_formats(commands: &str) -> usize {
    commands.matches("cryptsetup luksFormat").count()
        - commands
            .matches("bko-holt-probe | cryptsetup luksFormat")
            .count()
}

/// A kept header with a requirement: one no cryptsetup restores is refused
/// before the wipe, another only said; the dump's metadata read or not.
#[test]
fn a_kept_headers_requirements_are_judged_at_plan_time() {
    let t = crate::testutil::TempDir::new("kept-req");
    let dir = t.path().to_str().unwrap();
    for (req, refused, noted) in [
        ("", false, false),
        (r#"{"mandatory":[]}"#, false, false),
        (r#"{"optional":["x"]}"#, false, false),
        (r#"{"mandatory":["opal"]}"#, true, false),
        (r#"{"mandatory":["offline-reencrypt"]}"#, true, false),
        (r#"{"mandatory":["inline-hw-tags"]}"#, false, true),
        (r#"{"mandatory":["online-reencrypt-v2"]}"#, false, false),
        (r#"{"mandatory":["future"]}"#, false, true),
        (r#"{"mandatory":["future","opal"]}"#, true, false),
    ] {
        let json = if req.is_empty() {
            kept_json()
        } else {
            kept_json().replacen(
                r#""config":{"#,
                &format!(r#""config":{{"requirements":{req},"#),
                1,
            )
        };
        let file = crate::luksheader::sample::backup(DATA_UUID, &json, false);
        let read = format!(
            r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "integrity": null}}], "config_requirements": {}"#,
            if req.is_empty() { "null" } else { req }
        );
        for header in [LUKS2_UNREAD, &read] {
            let b = built_completed(
                &data_luks_kept(header, t.path(), &file, false),
                &["--luks-header-dir", dir, "--key-file", "data=/k/pw"],
            );
            let p = b
                .coded_problems()
                .0
                .into_iter()
                .filter(|p| p.code == ProblemCode::KeptHeaderRequirement)
                .count();
            let n = b
                .coded_notes()
                .iter()
                .filter(|n| n.code == NoteCode::KeptHeaderRequirement)
                .count();
            assert_eq!(
                (p, n, b.problems.len()),
                (
                    usize::from(refused),
                    usize::from(noted),
                    usize::from(refused)
                ),
                "{req}: {:?}",
                b.problems
            );
        }
    }
}
