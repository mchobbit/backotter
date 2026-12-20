// ---- Linux Lite 8.2: the key file's key slot (Calamares's luksbootkeyfile) ----

use super::{elementary_with, plan_text_of, run};
use crate::json::Value;
use crate::load::{Parsed, RUN_DIR, Stage, commands, layout::Layout, target::Mapping};
use crate::sys::FakeRunner;

/// The elementary fixture's LUKS1 container (vda3, `luks1_header`: slot 0
/// at 7598376 PBKDF2 iterations, slot 1 at 1000000).
const UUID: &str = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
const TEST: &str = "cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin /dev/vda3";
const KEY_FILES: [&str; 5] = ["storage", "disks", "0", "partitions", "2"];

/// The source: crypttab's key field `none` (Linux Lite's Calamares), the
/// key file on the disk when KEYFILE, the dump's cryptsetup test opening
/// slot 1 with it when OPENS (else it exits 2, cryptsetup's "no key").  LUKS1
/// (the fixture's header) when LUKS1, else LUKS2 (`luks::sample::luks2`).
fn dump(luks1: bool, keyfile: bool, opens: bool) -> Value {
    let t = elementary_with(true, luks1);
    t.file("/etc/crypttab", format!("cryptdata UUID={UUID} none luks\n"));
    if keyfile {
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
    }
    let r = if opens {
        FakeRunner::default().with(TEST, "Key slot 1 unlocked.\nCommand successful.\n")
    } else {
        FakeRunner::default().exits(TEST, 2)
    };
    run(&t, true, r)
}

/// The content's `key_files`, compact.
fn key_files(v: &Value) -> Option<String> {
    let mut p = KEY_FILES.to_vec();
    p.extend(["content", "key_files"]);
    v.at(&p).map(Value::compact)
}

/// V with its `key_files` set to KF (JSON), or removed when None: an
/// older dump has none.
fn with_key_files(v: &Value, kf: Option<&str>) -> Value {
    let mut v = v.clone();
    let mut p = KEY_FILES.to_vec();
    p.push("content");
    let c = v.at_mut(&p).unwrap();
    if let Value::Obj(o) = c {
        o.retain(|(k, _)| k != "key_files");
    }
    if let Some(kf) = kf {
        c.put("key_files", crate::json::parse(kf).unwrap());
    }
    v
}

struct Plan {
    problems: usize,
    keys: Vec<(String, &'static str, bool)>,
    asm: String,
    boot: String,
    notes: Vec<String>,
}

fn plan(v: &Value, extra: &[&str]) -> Plan {
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = ["l.json"].iter().chain(extra).map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    );
    Plan {
        problems: b.coded_problems().len(),
        keys: b.keys.iter().map(|k| (k.names[0].clone(), k.unlock, k.given)).collect(),
        asm: plan_text_of(b.stage(Stage::Assemble)),
        boot: plan_text_of(b.stage(Stage::Boot)),
        notes: b.notes.clone(),
    }
}

/// Linux Lite 8.2's Calamares (docs/design/linuxlite.md, "The key file's
/// key slot"): /crypto_keyfile.bin in key slot 1 of each LUKS1 volume
/// beside the passphrase's slot 0, crypttab's key field `none`.  The dump
/// tries the file read-only and records the slot it opened (with that
/// slot's iterations, read from the header); load puts it back there.
/// Without --key-file: the temporary key in slot 7, the new passphrase in
/// slot 0 at slot 0's cost, the key file in slot 1 at its cost in the boot
/// stage, then the temporary key removed.  With --key-file (BackShot1's):
/// its key in slot 0, the key file in slot 1.  An older dump (no field),
/// or a file that opened nothing: no slot added, the plan as before.
#[test]
fn linuxlite_key_file_slot_back() {
    let v = dump(true, true, true);
    assert_eq!(
        key_files(&v).as_deref(),
        Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":1,"iterations":1000000}]"#)
    );
    let tmp = format!("{RUN_DIR}/keys/cryptdata");
    // The file resolved in the restored tree, with no link on its way
    // (`bko-holt key-path --expect`, crate::keylink), into $k.
    let r = "\"$k\"";
    let skipped = "cryptdata: the restored /crypto_keyfile.bin is not a regular file in the restored tree reached through no link (above): no key slot of it is added";
    let (plain, warn) = super::key_or_warn("/crypto_keyfile.bin", "cryptdata", "", skipped);
    // With --key-file, left out only while --key-file's key opens it (made
    // with the temporary key, the wipe would leave no keyslot anyone has).
    let guard = format!(
        "{}; ",
        crate::load::commands::luks_key_test(
            "/root/disk-passphrase",
            "/dev/vdb3",
            ":",
            "echo 'cryptdata: --key-file'\\''s key doesn'\\''t open /dev/vdb3 either: nothing is changed; give the boot stage the --key-file the format stage had' >&2; exit 1"
        )
    );
    let (plain_g, warn_g) = super::key_or_warn("/crypto_keyfile.bin", "cryptdata", &guard, skipped);
    assert_eq!(plain_g, plain);

    // Without --key-file.
    let p = plan(&v, &[]);
    assert_eq!(p.problems, 0);
    assert_eq!(p.keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(
        p.asm.contains(&format!("of={tmp} bs=64 count=1 status=none\n"))
            && p.asm.contains(&format!(" --pbkdf-force-iterations=7598376 --uuid={UUID} --key-slot=7 --key-file={tmp} /dev/vdb3\n")),
        "{}",
        p.asm
    );
    let ask = p
        .asm
        .find(&format!("cryptsetup luksAddKey --key-file={tmp} --key-slot=0 --pbkdf-force-iterations=7598376 /dev/vdb3\n"))
        .expect(&p.asm);
    let open = p.asm.find(&format!("cryptsetup open --key-file={tmp} /dev/vdb3 cryptdata\n")).expect(&p.asm);
    assert!(ask < open, "{}", p.asm);
    assert!(!p.asm.contains("asks for the new passphrase\ncryptsetup luksFormat"), "{}", p.asm);
    let add = format!(
        "sh -c '{}cryptsetup open --test-passphrase --key-file={r} /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) if [ -e {tmp} ]; then cryptsetup luksAddKey --key-file={tmp} --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb3 {r}; else cryptsetup luksAddKey --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb3 {r}; fi || exit ;; ",
        plain
    );
    let at = p.boot.find(&add).expect(&p.boot);
    // The file check failing warns and goes on: the temporary key is
    // still removed after it.
    let w = p.boot.find(&format!("esac{warn}; [ ! -e {tmp} ] || {{ ")).expect(&p.boot);
    let rm = p.boot.find(&format!("case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {tmp} ;;")).expect(&p.boot);
    assert!(at < w && w < rm, "{}", p.boot);
    assert!(
        p.boot.contains("# cryptdata: the restored key file /crypto_keyfile.bin (which opened the source's key slot 1 though crypttab doesn't name it, as the dump found), a keyslot beside the new passphrase"),
        "{}",
        p.boot
    );
    let i = p.boot.find("update-initramfs").expect(&p.boot);
    assert!(at < i, "the key slot before the initramfs: {}", p.boot);

    // --key-file (BackShot1's typed passphrase): its key in slot 0 as
    // luksFormat puts it, the key file joins it in slot 1, nothing asks.
    for json in [false, true] {
        let mut a = vec!["--key-file", "cryptdata=/root/disk-passphrase"];
        if json {
            a.push("--json");
        }
        let p = plan(&v, &a);
        assert_eq!(p.problems, 0);
        assert_eq!(p.keys, [("cryptdata".to_string(), "passphrase", true)]);
        assert!(!p.asm.contains("luksAddKey") && !p.asm.contains("--key-slot") && !p.asm.contains(&format!("of={tmp} ")), "{}", p.asm);
        assert!(p.asm.contains(" --key-file=/root/disk-passphrase /dev/vdb3\n"), "{}", p.asm);
        assert!(
            p.boot.contains(&format!("cryptsetup luksAddKey --key-file=/root/disk-passphrase --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb3 {r} ;; ")),
            "{}",
            p.boot
        );
        assert!(p.boot.contains(&plain) && p.boot.contains(&format!("esac{warn_g}'\n")), "{}", p.boot);
        assert!(!p.boot.contains("luksRemoveKey"), "{}", p.boot);
    }

    // An older dump (no field) and a dump whose test opened nothing: the
    // same plan, the passphrase only, as before the record existed.
    let none = dump(true, true, false);
    assert_eq!(key_files(&none), None);
    let old = with_key_files(&v, None);
    for extra in [&[][..], &["--key-file", "cryptdata=/root/disk-passphrase"][..]] {
        let (a, b) = (plan(&old, extra), plan(&none, extra));
        assert_eq!((a.asm.clone(), a.boot.clone()), (b.asm, b.boot));
        assert!(!a.asm.contains("luksAddKey") && !a.boot.contains("luksAddKey") && !a.asm.contains("--key-slot"), "{}{}", a.asm, a.boot);
        assert!(!a.asm.contains(&format!("of={tmp} ")), "{}", a.asm);
    }
    assert!(plan(&old, &[]).asm.contains("asks for the new passphrase\ncryptsetup luksFormat"));
    // No key file on the disk: nothing tried, nothing recorded.
    assert_eq!(key_files(&dump(true, false, true)), None);
}

/// The record's refusals: a key file that isn't a path the restore brings
/// back, a slot LUKS1 hasn't, a list that isn't one: no slot added, a note
/// each, the plan otherwise the passphrase's alone.  A slot of 0: the
/// passphrase (or --key-file's key) goes to slot 1.  An unknown slot: the
/// key file added where cryptsetup puts it, at its benchmark cost.
#[test]
fn linuxlite_key_file_record_checked() {
    let v = dump(true, true, true);
    for (kf, says) in [
        (r#"[{"key_file":"../crypto_keyfile.bin","slot":1}]"#, "isn't a file the restore brings back"),
        (r#"[{"key_file":"/dev/sdb","slot":1}]"#, "isn't a file the restore brings back"),
        (r#"[{"key_file":"/./crypto_keyfile.bin","slot":1}]"#, "written plainly"),
        (r#"[{"key_file":"//crypto_keyfile.bin","slot":1}]"#, "written plainly"),
        (r#"[{"key_file":"/crypto_keyfile.bin","slot":8}]"#, "which LUKS1 hasn't"),
        (r#"[{"slot":1}]"#, "names no key file"),
        (r#"{"key_file":"/crypto_keyfile.bin"}"#, "isn't a list"),
    ] {
        let p = plan(&with_key_files(&v, Some(kf)), &[]);
        assert_eq!(p.problems, 0, "{kf}");
        assert!(!p.asm.contains("luksAddKey") && !p.boot.contains("luksAddKey") && !p.asm.contains("--key-slot"), "{kf}: {}{}", p.asm, p.boot);
        assert!(p.notes.iter().any(|n| n.starts_with("cryptdata: ") && n.contains(says)), "{kf}: {:?}", p.notes);
    }
    // Slot 0: the temporary key in 7, the passphrase in 1; with --key-file,
    // luksFormat puts its key in slot 1.
    let zero = with_key_files(&v, Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":0,"iterations":1000000}]"#));
    let p = plan(&zero, &[]);
    assert!(p.asm.contains(" --key-slot=7 --key-file=") && p.asm.contains("luksAddKey --key-file=/run/bko-holt/keys/cryptdata --key-slot=1 "), "{}", p.asm);
    assert!(p.boot.contains("--key-slot=0 --pbkdf-force-iterations=1000000 /dev/vdb3"), "{}", p.boot);
    let p = plan(&zero, &["--key-file", "cryptdata=/root/k"]);
    assert!(p.asm.contains(" --key-slot=1 --key-file=/root/k /dev/vdb3\n"), "{}", p.asm);
    // No slot recorded: the temporary key in 7 and the passphrase in 0
    // still, the key file added without --key-slot (cryptsetup's lowest
    // free, 1) or a forced cost; with --key-file, cryptsetup's own choices.
    let null = with_key_files(&v, Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":null}]"#));
    let p = plan(&null, &[]);
    assert!(p.asm.contains(" --key-slot=7 --key-file=") && p.asm.contains("luksAddKey --key-file=/run/bko-holt/keys/cryptdata --key-slot=0 "), "{}", p.asm);
    assert!(p.boot.contains("then cryptsetup luksAddKey --key-file=/run/bko-holt/keys/cryptdata /dev/vdb3 \"$k\";"), "{}", p.boot);
    let p = plan(&null, &["--key-file", "cryptdata=/root/k"]);
    assert!(!p.asm.contains("--key-slot"), "{}", p.asm);
    // Two recorded: the first gets its slot back, the other a note.
    let p = plan(&with_key_files(&v, Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":1},{"key_file":"/etc/other.key","slot":2}]"#)), &[]);
    assert_eq!(p.boot.matches("luksAddKey --key-file=/run/bko-holt/keys/cryptdata").count(), 1, "{}", p.boot);
    assert!(p.notes.iter().any(|n| n.contains("/etc/other.key opening it too")), "{:?}", p.notes);
    // The source had one keyslot (the key file's alone): no passphrase's
    // beside it, so none is added, and a note; the plan the passphrase's
    // alone, as an older dump's.
    let mut one = v.clone();
    let mut c = KEY_FILES.to_vec();
    c.push("content");
    one.at_mut(&c).unwrap().put("keyslots_active", 1u64);
    let p = plan(&one, &[]);
    assert_eq!(p.problems, 0);
    assert!(!p.asm.contains("luksAddKey") && !p.boot.contains("luksAddKey") && !p.asm.contains("--key-slot"), "{}{}", p.asm, p.boot);
    assert!(p.notes.iter().any(|n| n == "cryptdata: the dump found /crypto_keyfile.bin opening it, but the source's LUKS header had 1 keyslot no token holds, so no passphrase's slot was beside the key file's: no keyslot of it is added, and the container gets the new passphrase alone, one keyslot as the source had"), "{:?}", p.notes);
    assert!(!p.notes.iter().any(|n| n.contains("opening it too")), "{:?}", p.notes);
}

/// LUKS2: the key file's slot at the source keyslot's own KDF (PBKDF2,
/// its hash and iterations, from the header's record), the temporary key
/// in slot 31, the passphrase in slot 1 at its own keyslot's cost (argon2id),
/// never the key file's though that slot comes first.  A slot a token
/// holds (the sample's systemd-tpm2) is refused: a note, nothing added.
#[test]
fn linuxlite_key_file_slot_luks2_cost() {
    // The sample's one keyslot is systemd-tpm2's: refused.
    let tpm = with_key_files(&dump(false, false, false), Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":0}]"#));
    let p = plan(&tpm, &[]);
    assert!(!p.asm.contains("--key-slot") && !p.boot.contains("luksAddKey"), "{}{}", p.asm, p.boot);
    assert!(p.notes.iter().any(|n| n == "cryptdata: the dump found /crypto_keyfile.bin opening its key slot 0, which a token holds (a damaged dump): no keyslot of it is added"), "{:?}", p.notes);
    // No token; slot 0 the key file's (PBKDF2), slot 1 the passphrase's
    // (argon2id).
    let mut v = tpm;
    let mut c = KEY_FILES.to_vec();
    c.push("content");
    let content = v.at_mut(&c).unwrap();
    let k1 = content.at(&["keyslots", "0"]).cloned().unwrap();
    let mut k0 = k1.clone();
    for (f, x) in [("kdf", Value::from("pbkdf2")), ("kdf_hash", Value::from("sha512")), ("kdf_iterations", Value::from(1_000_000u64)), ("kdf_time", Value::Null), ("kdf_memory", Value::Null), ("kdf_cpus", Value::Null)] {
        k0.put(f, x);
    }
    let mut k1 = k1;
    k1.put("id", "1");
    content.put("keyslots", Value::Arr(vec![k0, k1]));
    content.put("tokens", Value::Arr(vec![]));
    let p = plan(&v, &[]);
    assert_eq!(p.problems, 0);
    assert!(p.asm.contains(" --pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations=4 ") && !p.asm.contains("sha512"), "{}", p.asm);
    assert!(p.asm.contains(" --key-slot=31 --key-file="), "{}", p.asm);
    assert!(p.asm.contains("luksAddKey --key-file=/run/bko-holt/keys/cryptdata --key-slot=1 --pbkdf=argon2id "), "{}", p.asm);
    assert!(
        p.boot.contains("luksAddKey --key-file=/run/bko-holt/keys/cryptdata --key-slot=0 --pbkdf=pbkdf2 --hash=sha512 --pbkdf-force-iterations=1000000 /dev/vdb3 \"$k\""),
        "{}",
        p.boot
    );
    // An older dump of the same: the passphrase's cost from the first
    // keyslot, as before.
    let old = plan(&with_key_files(&v, None), &[]);
    assert!(old.asm.contains(" --pbkdf=pbkdf2 ") && old.asm.contains("--hash=sha512"), "{}", old.asm);
}
