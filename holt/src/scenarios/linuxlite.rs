// ---- Linux Lite 8.2: the key file's key slot (Calamares's luksbootkeyfile) ----

use super::{elementary_with, plan_text_of, run};
use crate::json::Value;
use crate::load::{Parsed, RUN_DIR, Stage, commands, layout::Layout, target::Mapping};
use crate::sys::FakeRunner;

/// The elementary fixture's LUKS1 container (vda3, `luks1_header`: slot 0
/// at 7598376 PBKDF2 iterations, slot 1 at 1000000).
const UUID: &str = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
/// (On Linux on a private copy of the header, `crate::lukscopy`.)
const TEST: &str = if cfg!(target_os = "linux") {
    "cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin /proc/PID/fd/N"
} else {
    "cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin /dev/vda3"
};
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
/// tries the file and records the slot it opened (with that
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
    // With --key-file or without: another keyslot opens it (--key-file's,
    // or the new passphrase asked for beside the temporary key), so it is
    // left out with a warning either way, as before the link check.
    let (plain, warn) = super::key_or_warn("/crypto_keyfile.bin", "cryptdata", skipped);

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
    let w = p.boot.find(&format!("esac{warn}; if [ -e {tmp} ]; then {{ ")).expect(&p.boot);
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
        let af = super::given_add_failed("/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin");
        assert!(
            p.boot.contains(&format!("cryptsetup luksAddKey --key-file=/root/disk-passphrase --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb3 {r} || {af} ;; ")),
            "{}",
            p.boot
        );
        // After the key file's keyslot, the temporary key a format stage
        // without --key-file left is removed (none here: no cryptsetup
        // runs for it); --key-file's keyslot stays.
        // The key file refused: its warning, then the temporary key
        // removed once --key-file's key opens the device.
        let rm = super::given_temp_removal(&tmp, "/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin", "", "");
        let (_, warn) = super::key_or_warn_else("/crypto_keyfile.bin", "cryptdata", skipped, &super::given_refused_removal(&tmp, "/root/disk-passphrase", "cryptdata", "/dev/vdb3"));
        assert!(p.boot.contains(&plain) && p.boot.contains(&format!("esac{rm}{warn}'\n")), "{}", p.boot);
        assert!(super::removes_only_temp(&p.boot), "{}", p.boot);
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

/// Linux Lite's recorded key file (/crypto_keyfile.bin, key slot 1) with
/// --key-file, its boot key step run by sh with a fake bko-holt and a fake
/// cryptsetup, after a format stage without --key-file: the container made
/// with the temporary key (slot 7) beside the new passphrase (slot 0),
/// which --key-file gives back (commands::given_temp_key_removal, through
/// keylink::or_warn_else).  The key file's keyslot added, then the
/// temporary key's removed once the key file opens the device right
/// before; the passphrase's keyslot kept (no luksRemoveKey but the
/// temporary key's, and --key-file's key still opening after).  The key
/// file refused (`--expect`): the warning, then the temporary key removed
/// once --key-file's key opens the device; that key opening nothing, a
/// warning that the temporary key's keyslot stays, the step going on.  A
/// luksAddKey that fails: the step ends with its status, nothing removed.
/// No temporary key: no cryptsetup command for it.
#[test]
fn linuxlite_key_file_step_removes_the_temporary_key_under_sh() {
    let v = dump(true, true, true);
    let p = plan(&v, &["--key-file", "cryptdata=/root/disk-passphrase"]);
    assert_eq!(p.problems, 0);
    let d = crate::testutil::TempDir::new("linuxlite-key-step-sh");
    let dir = d.path().display().to_string();
    let log = format!("{dir}/log");
    let (tmp, given) = (format!("{dir}/tmp"), format!("{dir}/pass"));
    let line = p
        .boot
        .lines()
        .find(|l| l.starts_with("sh -c '") && l.contains("luksAddKey --key-file=/root/disk-passphrase"))
        .expect(&p.boot)
        .replace(&format!("{RUN_DIR}/keys/cryptdata"), &tmp)
        .replace("/root/disk-passphrase", &given);
    // As in commands' a_key_file_key_step_removes_the_format_stages_temporary_key:
    // the temporary key opens until removed; --key-file's key always,
    // unless BREAK=G; the key file once added; FAILADD=N: luksAddKey
    // exits N.
    let bin = commands::tests::fakes(
        d.path(),
        &[
            (
                "cryptsetup",
                format!(
                    "echo \"cryptsetup $*\" >> {log}; case \"$*\" in *luksAddKey*) [ -n \"$FAILADD\" ] && exit \"$FAILADD\"; touch {dir}/added ;; *luksRemoveKey*) touch {dir}/removed ;; *--test-passphrase*--key-file={tmp}\\ *) [ -e {dir}/removed ] && exit 2; exit 0 ;; *--test-passphrase*--key-file={given}\\ *) [ \"$BREAK\" = G ] && exit 2; exit 0 ;; *--test-passphrase*) [ -e {dir}/added ] || exit 2; exit 0 ;; esac; exit 0"
                ),
            ),
            (
                "holt",
                "[ \"$CODE\" = 0 ] && { echo /t/crypto_keyfile.bin; exit 0; }; echo 'bko-holt key-path: /crypto_keyfile.bin: not a regular file' >&2; exit \"$CODE\"".into(),
            ),
        ],
    );
    let holt = format!("{bin}/holt");
    let sh = |code: u8, tmp_key: bool, brk: &str, failadd: &str| {
        for f in ["log", "added", "removed", "tmp"] {
            let _ = std::fs::remove_file(format!("{dir}/{f}"));
        }
        std::fs::write(&given, "the passphrase").unwrap();
        if tmp_key {
            std::fs::write(&tmp, "random").unwrap();
        }
        let o = std::process::Command::new("/bin/sh")
            .args(["-c", &line])
            .env("BKO_HOLT", &holt)
            .env("CODE", code.to_string())
            .env("BREAK", brk)
            .env("FAILADD", failadd)
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .output()
            .unwrap();
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        let removed: Vec<String> = calls
            .lines()
            .filter(|l| l.contains("luksRemoveKey"))
            .map(str::to_string)
            .collect();
        (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned(), calls, removed)
    };
    let only_tmp = [format!("cryptsetup luksRemoveKey /dev/vdb3 {tmp}")];
    // The key file read: its keyslot (slot 1) added, the key file tested,
    // the temporary key removed, the passphrase's keyslot kept.
    let (code, err, calls, removed) = sh(0, true, "", "");
    assert_eq!(code, Some(0), "{err}");
    assert!(err.is_empty(), "{err}");
    assert_eq!(removed, only_tmp, "{calls}");
    let lines: Vec<&str> = calls.lines().collect();
    let add = lines.iter().position(|l| l.contains("luksAddKey")).expect(&calls);
    assert!(lines[add].contains("--key-slot=1 ") && lines[add].ends_with("/dev/vdb3 /t/crypto_keyfile.bin"), "{calls}");
    let rm = lines.iter().position(|l| l.contains("luksRemoveKey")).unwrap();
    assert!(add < rm, "{calls}");
    // Right before the removal, the key file shown to open the device
    // (any keyslot: a recorded key's is the dump's); after it, the key
    // file and --key-file's key both.
    assert_eq!(lines[rm - 1], "cryptsetup open --test-passphrase --key-file=/t/crypto_keyfile.bin /dev/vdb3", "{calls}");
    assert_eq!(
        &lines[rm + 1..],
        [
            "cryptsetup open --test-passphrase --key-file=/t/crypto_keyfile.bin /dev/vdb3".to_string(),
            format!("cryptsetup open --test-passphrase --key-file={given} /dev/vdb3"),
        ],
        "{calls}"
    );
    // luksAddKey failing: the step ends with its status, nothing removed,
    // after it only a test of --key-file's key (which opens the device
    // here, so cryptsetup's word alone: commands::given_add_failed).
    let (code, err, calls, removed) = sh(0, true, "", "2");
    assert_eq!(code, Some(2), "{calls}");
    let lines: Vec<&str> = calls.trim_end().lines().collect();
    assert!(removed.is_empty() && lines.len() >= 2 && lines[lines.len() - 2].contains("luksAddKey"), "{calls}");
    assert_eq!(lines[lines.len() - 1], format!("cryptsetup open --test-passphrase --key-file={given} /dev/vdb3"), "{calls}");
    assert!(err.is_empty(), "{err}");
    // The key file refused: the warning, then the temporary key removed
    // once --key-file's key opens the device; it still opens after.
    let (code, err, calls, removed) = sh(3, true, "", "");
    assert_eq!(code, Some(0), "{err}");
    assert!(err.contains("warning: cryptdata: the restored /crypto_keyfile.bin is not a regular file"), "{err}");
    assert!(!calls.contains("luksAddKey"), "{calls}");
    assert_eq!(removed, only_tmp, "{calls}");
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        [
            format!("cryptsetup open --test-passphrase --key-file={tmp} /dev/vdb3"),
            format!("cryptsetup open --test-passphrase --key-file={given} /dev/vdb3"),
            format!("cryptsetup luksRemoveKey /dev/vdb3 {tmp}"),
            format!("cryptsetup open --test-passphrase --key-file={given} /dev/vdb3"),
        ],
        "{calls}"
    );
    // ... --key-file's key opening nothing: a warning that the temporary
    // key's keyslot stays, the step going on, nothing removed.
    let (code, err, calls, removed) = sh(3, true, "G", "");
    assert_eq!(code, Some(0), "{err}");
    assert!(removed.is_empty(), "{calls}");
    assert!(
        err.contains(&format!("warning: cryptdata: --key-file's key does not open /dev/vdb3, so the temporary key {tmp}'s keyslot on /dev/vdb3"))
            && err.contains("stays, and holds a random key nobody has"),
        "{err}"
    );
    // ... no temporary key: the warning alone, no cryptsetup command.
    let (code, err, calls, _) = sh(3, false, "", "");
    assert_eq!(code, Some(0), "{err}");
    assert!(calls.is_empty(), "{calls}");
    // The key file read, no temporary key: its keyslot alone, silent.
    let (code, err, calls, removed) = sh(0, false, "", "");
    assert_eq!(code, Some(0), "{err}");
    assert!(err.is_empty() && removed.is_empty() && !calls.contains(&tmp), "{err}\n{calls}");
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
