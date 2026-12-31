//! OpenRC's dmcrypt (/etc/conf.d/dmcrypt) read back and planned
//! (docs/design/gentoo-finish.md GF6a): the volume it opens is found where
//! a crypttab line's is, its key file restored and given a keyslot, and an
//! entry naming what the restore doesn't make is refused.

use super::{elementary, elementary_with, plan_text_of, run, s};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::sys::FakeRunner;

const UUID: &str = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";

/// elementary's LUKS2 container (`cryptdata`, under vg0) opened by
/// dmcrypt instead of crypttab: crypttab empty, /etc/conf.d/dmcrypt as
/// CONF, and the key file /etc/keys/data.key there when KEY.  The dump,
/// and the plan's problems, notes, assemble and boot stages.
fn plan(conf: &str, key: bool, extra: &[&str]) -> (Value, Vec<String>, Vec<String>, String, String) {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let t = elementary(true);
    t.file("/etc/crypttab", "# none: dmcrypt opens it\n")
        .file("/etc/conf.d/dmcrypt", conf);
    if key {
        t.file("/etc/keys/data.key", "0123456789abcdef");
    }
    let v = run(&t, true, FakeRunner::default());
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
    let mut problems = b.problems.clone();
    problems.extend(b.codes.iter().map(|c| c.text.clone()));
    let asm = plan_text_of(b.stage(Stage::Assemble));
    let bt = plan_text_of(b.stage(Stage::Boot));
    (v, problems, b.notes.clone(), asm, bt)
}

fn conf(source: &str, key: &str) -> String {
    format!("# /etc/conf.d/dmcrypt\ndmcrypt_retries=5\n\ntarget=cryptdata\nsource='{source}'\nkey='{key}'\n")
}

/// The dump reads the entry as crypttab's are, resolved to the partition;
/// load makes the container with a temporary key and swaps it for the
/// restored key file, as for crypttab's.
#[test]
fn dmcrypt_volume_restored_with_its_key_file() {
    let (v, problems, notes, asm, bt) = plan(&conf(&format!("UUID={UUID}"), "/etc/keys/data.key"), true, &[]);
    assert_eq!(s(&v, &["storage", "dmcrypt", "entries", "0", "name"]), "cryptdata");
    assert_eq!(s(&v, &["storage", "dmcrypt", "entries", "0", "resolves_to"]), "vda3");
    assert_eq!(s(&v, &["storage", "dmcrypt", "entries", "0", "key_file"]), "/etc/keys/data.key");
    assert_eq!(
        v.at(&["storage", "dmcrypt", "entries", "0", "key_present"]).and_then(Value::as_bool),
        Some(true)
    );
    assert!(v.at(&["storage", "dmcrypt", "other_lines"]).and_then(Value::as_array).is_some_and(Vec::is_empty));
    assert!(problems.is_empty(), "{problems:?}");
    assert!(!notes.iter().any(|n| n.contains("dmcrypt")), "{notes:?}");
    assert!(
        asm.contains(&format!("dd if=/dev/urandom of={RUN_DIR}/keys/cryptdata bs=64 count=1 status=none\n")),
        "{asm}"
    );
    assert!(
        bt.contains(&format!("# cryptdata: the restored key file /etc/keys/data.key, unless it opens /dev/vdb3 already\nsh -c '{}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 \"$k\" ;;", super::key_or_fail("/etc/keys/data.key", "cryptdata", "/dev/vdb3"))),
        "{bt}"
    );
    assert!(bt.contains("luksRemoveKey /dev/vdb3"), "{bt}");
}

/// `gentoo-luks` (gentoo-finish.md GF6a; HoltTest1, 2026-12-26: the two
/// keyslots' costs came back swapped): crypttab's key file for the root is
/// the passphrase of the data volume too, and dmcrypt's key file has a
/// keyslot of its own.  The dump finds both slots, and each key gets its
/// own again, at its own cost, wherever the key file's is, LUKS2 and
/// LUKS1; without the record (an older dump, or a test the dump couldn't
/// make) the plan is as it was.
#[test]
fn dmcrypts_key_file_and_the_passphrase_keep_their_keyslots() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    use std::io::{Seek, SeekFrom, Write};
    let on = if cfg!(target_os = "linux") { "/proc/PID/fd/N" } else { "/dev/vda3" };
    let test = |k: &str| format!("cryptsetup open --test-passphrase --verbose --key-file=/etc/cryptsetup-keys.d/{k}.key {on}");
    // The dump, dmcrypt's key file opening slot N and the root's the other.
    let dump = |luks1: bool, n: u32| {
        let t = elementary_with(true, luks1);
        if !luks1 {
            let mut f = std::fs::OpenOptions::new().write(true).open(t.p("/dev/vda3")).unwrap();
            f.seek(SeekFrom::Start(0)).unwrap();
            f.write_all(&crate::probe::luks::sample::luks2_two(UUID)[..32768]).unwrap();
        }
        t.file("/etc/crypttab", "cryptroot UUID=0db3efea-1e0c-4083-bc5a-998b55c2d501 /etc/cryptsetup-keys.d/cryptroot.key luks\n")
            .file("/etc/conf.d/dmcrypt", conf(&format!("UUID={UUID}"), "/etc/cryptsetup-keys.d/cryptdata.key"))
            .file("/etc/cryptsetup-keys.d/cryptroot.key", "k3y")
            .file("/etc/cryptsetup-keys.d/cryptdata.key", vec![7u8; 64]);
        let r = FakeRunner::default()
            .with(&test("cryptdata"), &format!("Key slot {n} unlocked.\n"))
            .with(&test("cryptroot"), &format!("Key slot {} unlocked.\n", 1 - n));
        run(&t, true, r)
    };
    let plan = |v: &Value, extra: &[&str]| {
        let l = Layout::from_json(v.clone()).unwrap();
        let args: Vec<String> = ["l.json"].iter().chain(extra).map(ToString::to_string).collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
            unreachable!()
        };
        let b = commands::build(&l, &o, &Mapping { pairs: vec![("vda".into(), "vdb".into())], ..Mapping::default() });
        let line = |st: Stage, w: &str| plan_text_of(b.stage(st)).lines().find(|l| l.contains(w)).unwrap_or_default().to_string();
        (line(Stage::Assemble, "luksFormat --batch-mode"), line(Stage::Boot, "luksAddKey"), b.notes.clone())
    };
    const CONTENT: [&str; 6] = ["storage", "disks", "0", "partitions", "2", "content"];
    let given = &["--key-file", "cryptdata=/root/pass"][..];
    for luks1 in [false, true] {
        for n in [1, 0] {
            let v = dump(luks1, n);
            let c = v.at(&CONTENT).unwrap();
            // The slots' own costs, as the header has them.
            let cost = |i: u32| match (luks1, i) {
                (true, 0) => 7_598_376,
                (true, _) => 1_000_000,
                (false, 0) => 10,
                (false, _) => 9,
            };
            let own = |i: u32, k: &str, more: &str| {
                let its = if luks1 { format!(r#","iterations":{}"#, cost(i)) } else { String::new() };
                format!(r#"{{"key_file":"/etc/cryptsetup-keys.d/{k}.key","slot":{i}{its}{more}}}"#)
            };
            let other = if luks1 && n == 0 { format!(r#","other_iterations":{}"#, cost(1)) } else { String::new() };
            assert_eq!(c.get("crypttab_key_file").map(Value::compact), Some(own(n, "cryptdata", &other)));
            assert_eq!(c.get("key_files").map(Value::compact), Some(format!("[{}]", own(1 - n, "cryptroot", ""))));
            // --key-file, the passphrase: its keyslot is the other one.
            let (format, add, notes) = plan(&v, given);
            let slot = if n == 0 { " --key-slot=1" } else { "" };
            assert!(
                format.contains(&format!(" --pbkdf-force-iterations={} ", cost(1 - n)))
                    && format.ends_with(&format!("{slot} --key-file=/root/pass /dev/vdb3"))
                    && (n == 0 || !format.contains("--key-slot")),
                "{luks1} {n}: {format}"
            );
            let kdf = if luks1 { "" } else { "--pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 " };
            let hash = if luks1 { "" } else { " --hash=sha256" };
            assert!(
                add.contains(&format!("cryptsetup luksAddKey --key-file=/root/pass {kdf}--pbkdf-force-iterations={}{hash} --key-slot={n} /dev/vdb3 ", cost(n))),
                "{luks1} {n}: {add}"
            );
            assert!(!notes.iter().any(|x| x.contains("key file")), "{notes:?}");
            // Without: the temporary key out of the way, and the note says
            // whose key file it is.
            let (format, add, notes) = plan(&v, &[]);
            let last = if luks1 { 7 } else { 31 };
            assert!(format.contains(&format!(" --key-slot={last} --key-file={RUN_DIR}/keys/cryptdata ")), "{format}");
            assert!(add.contains(&format!(" --pbkdf-force-iterations={}{hash} --key-slot={n} /dev/vdb3 ", cost(n))), "{add}");
            assert!(
                notes.iter().any(|x| x.starts_with("cryptdata: the source's LUKS header had 2 keyslots a passphrase or key file opens, but only /etc/conf.d/dmcrypt's key file /etc/cryptsetup-keys.d/cryptdata.key gets one again")),
                "{notes:?}"
            );
            // No record: today's rule, whichever slot it was (LUKS2: the
            // keyslot `key_files` hasn't lends the passphrase its cost, the
            // first the key file's; LUKS1: the first's, and a benchmark).
            let mut old = v.clone();
            if let Some(Value::Obj(o)) = old.at_mut(&CONTENT) {
                o.retain(|(k, _)| k != "crypttab_key_file");
            }
            let (format, add, _) = plan(&old, given);
            let first = if luks1 { cost(0) } else { cost(n) };
            assert!(format.contains(&format!(" --pbkdf-force-iterations={first} ")) && !format.contains("--key-slot"), "{format}");
            let guess = if luks1 { "" } else { "--pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations=10 --hash=sha256 " };
            assert!(add.contains(&format!("cryptsetup luksAddKey --key-file=/root/pass {guess}/dev/vdb3 ")), "{add}");
            // One that doesn't fit is none.
            let mut bad = v.clone();
            bad.at_mut(&CONTENT).unwrap().put("crypttab_key_file", crate::json::parse(r#"{"key_file":"/etc/other.key","slot":1,"iterations":5000,"other_iterations":6000}"#).unwrap());
            assert_eq!(plan(&bad, given), plan(&old, given));
        }
    }
}

/// LUKS1 with a third key nobody knows of, in slot 2 at 1000 iterations:
/// the passphrase (slot 0, whose bytes crypttab's key file for the root has
/// too) gets slot 0's count back, not that key's.
#[test]
fn an_unknown_third_key_lends_the_passphrase_no_cost() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    use std::io::{Seek, SeekFrom, Write};
    let on = if cfg!(target_os = "linux") { "/proc/PID/fd/N" } else { "/dev/vda3" };
    let test = |k: &str| format!("cryptsetup open --test-passphrase --verbose --key-file=/etc/keys/{k}.key {on}");
    let t = elementary_with(true, true);
    let mut f = std::fs::OpenOptions::new().write(true).open(t.p("/dev/vda3")).unwrap();
    f.seek(SeekFrom::Start(208 + 48 * 2)).unwrap();
    f.write_all(&[0x00ac_71f3_u32.to_be_bytes(), 1000_u32.to_be_bytes()].concat()).unwrap();
    drop(f);
    t.file("/etc/crypttab", "cryptroot UUID=0db3efea-1e0c-4083-bc5a-998b55c2d501 /etc/keys/root.key luks\n")
        .file("/etc/conf.d/dmcrypt", conf(&format!("UUID={UUID}"), "/etc/keys/data.key"))
        .file("/etc/keys/root.key", "k3y")
        .file("/etc/keys/data.key", vec![7u8; 64]);
    let r = FakeRunner::default()
        .with(&test("data"), "Key slot 1 unlocked.\n")
        .with(&test("root"), "Key slot 0 unlocked.\n");
    let v = run(&t, true, r);
    let c = v.at(&["storage", "disks", "0", "partitions", "2", "content"]).unwrap();
    assert_eq!(c.get("keyslots_active").and_then(Value::as_u64), Some(3));
    assert_eq!(c.get("key_files").map(Value::compact).as_deref(), Some(r#"[{"key_file":"/etc/keys/root.key","slot":0,"iterations":7598376}]"#));
    assert_eq!(c.get("crypttab_key_file").map(Value::compact).as_deref(), Some(r#"{"key_file":"/etc/keys/data.key","slot":1,"iterations":1000000}"#));
    let l = Layout::from_json(v.clone()).unwrap();
    let args = ["l.json", "--key-file", "cryptdata=/root/pass"].map(String::from);
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    let b = commands::build(&l, &o, &Mapping { pairs: vec![("vda".into(), "vdb".into())], ..Mapping::default() });
    let asm = plan_text_of(b.stage(Stage::Assemble));
    let format = asm.lines().find(|l| l.contains("luksFormat --batch-mode")).unwrap();
    assert!(format.contains(" --pbkdf-force-iterations=7598376 ") && !format.contains("--key-slot"), "{format}");
    let boot = plan_text_of(b.stage(Stage::Boot));
    assert!(boot.contains("cryptsetup luksAddKey --key-file=/root/pass --pbkdf-force-iterations=1000000 --key-slot=1 /dev/vdb3 "), "{boot}");
}

/// A line naming a device the layout lacks is refused, and so is a key
/// file that wasn't there; a line dmcrypt runs as shell is said.
#[test]
fn dmcrypt_line_naming_a_device_the_layout_lacks_is_refused() {
    let (v, problems, _, _, _) = plan(
        &conf("UUID=deadbeef-0000-4000-8000-000000000000", "/etc/keys/data.key"),
        true,
        &[],
    );
    assert!(v.at(&["storage", "dmcrypt", "entries", "0", "resolves_to"]).is_some_and(Value::is_null));
    assert!(
        problems.iter().any(|p| p == "/etc/conf.d/dmcrypt's target=cryptdata opens UUID=deadbeef-0000-4000-8000-000000000000, which is on none of the layout's disks: the restored dmcrypt service would wait for a device the restore doesn't make"),
        "{problems:?}"
    );
    let (_, problems, _, _, _) = plan(&conf(&format!("UUID={UUID}"), "/etc/keys/data.key"), false, &[]);
    assert!(
        problems.iter().any(|p| p.starts_with("/etc/conf.d/dmcrypt's target=cryptdata: its key file /etc/keys/data.key wasn't there when the dump was made")),
        "{problems:?}"
    );
    let mut c = conf(&format!("UUID={UUID}"), "/etc/keys/data.key");
    c.push_str("[ -e /etc/keys/extra ] && key=/etc/keys/extra\n");
    let (_, problems, notes, _, _) = plan(&c, true, &[]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(
        notes.iter().any(|n| n.starts_with("/etc/conf.d/dmcrypt: \"[ -e /etc/keys/extra ] && key=/etc/keys/extra\" isn't a plain setting")),
        "{notes:?}"
    );
}

/// A gpg-encrypted key is no keyslot's bytes: --key-file's key (the
/// decrypted one) makes the container and nothing is added.
#[test]
fn dmcrypt_gpg_key_needs_key_file() {
    let c = conf(&format!("UUID={UUID}"), "/etc/keys/data.key:gpg");
    let (_, problems, _, _, _) = plan(&c, true, &[]);
    assert!(problems.iter().any(|p| p.contains("--key-file cryptdata=FILE")), "{problems:?}");
    let (_, problems, notes, _, bt) = plan(&c, true, &["--key-file", "cryptdata=/root/k"]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(notes.iter().any(|n| n.contains("is gpg-encrypted")), "{notes:?}");
    assert!(!bt.contains("luksAddKey"), "{bt}");
}

/// remdev= puts key='s path on a USB stick (dmcrypt mounts it read-only
/// and reads the key there): no file in the backup, so no keyslot of it
/// and no "wasn't there" refusal; --key-file's key makes the container.
/// `key=PATH:remdev` is a key mode dmcrypt refuses, and so does load.
#[test]
fn dmcrypt_removable_key_and_bad_mode() {
    let mut c = conf(&format!("UUID={UUID}"), "/keys/data.key");
    c.push_str("remdev='LABEL=KEYS'\n");
    let (v, problems, _, _, _) = plan(&c, false, &[]);
    assert_eq!(s(&v, &["storage", "dmcrypt", "entries", "0", "key_file"]), "/keys/data.key:LABEL=KEYS");
    assert_eq!(s(&v, &["storage", "dmcrypt", "entries", "0", "key_mode"]), "reg");
    assert!(v.at(&["storage", "dmcrypt", "entries", "0", "key_present"]).is_some_and(Value::is_null));
    assert!(problems.iter().any(|p| p.contains("--key-file cryptdata=FILE")), "{problems:?}");
    assert!(!problems.iter().any(|p| p.contains("wasn't there")), "{problems:?}");
    let (_, problems, notes, _, bt) = plan(&c, false, &["--key-file", "cryptdata=/root/k"]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(
        notes.iter().any(|n| n == "/etc/conf.d/dmcrypt's target=cryptdata: its key /keys/data.key is read from the removable device LABEL=KEYS (remdev=), which the restore neither reads nor makes: the container is made with --key-file's key, which must be the key that file on LABEL=KEYS holds"),
        "{notes:?}"
    );
    assert!(!bt.contains("luksAddKey"), "{bt}");
    let (v, problems, _, _, _) = plan(&conf(&format!("UUID={UUID}"), "/etc/keys/data.key:remdev"), true, &["--key-file", "cryptdata=/root/k"]);
    assert_eq!(s(&v, &["storage", "dmcrypt", "entries", "0", "key_mode"]), "remdev");
    assert!(
        problems.iter().any(|p| p.starts_with("/etc/conf.d/dmcrypt's target=cryptdata: its key=/etc/keys/data.key:remdev ends in the key mode \"remdev\", which dmcrypt refuses")),
        "{problems:?}"
    );
}

/// The options= that dmcrypt gives cryptsetup may say what bytes of the key
/// file are the key, and its keyslot: the boot stage makes that keyslot, as it
/// does for crypttab's keyfile-size=, keyfile-offset= and key-slot=.
#[test]
fn dmcrypts_options_say_what_the_key_files_keyslot_is() {
    // autorewritten
    let entry = conf(&format!("UUID={UUID}"), "/etc/keys/data.key");
    // options=; the test's options before the key file and after it; luksAddKey's.
    for (options, slot, slice, add) in [
        ("--allow-discards", "", "", ""),
        ("--keyfile-size=32", "", " --keyfile-size=32", " --new-keyfile-size=32"),
        ("--allow-discards -l 32", "", " --keyfile-size=32", " --new-keyfile-size=32"),
        (
            "--keyfile-offset 512 -l32",
            "",
            " --keyfile-offset=512 --keyfile-size=32",
            " --new-keyfile-offset=512 --new-keyfile-size=32",
        ),
        ("-S 1", " --key-slot=1", "", " --key-slot=1"),
        ("--key-slot=1 --readonly", " --key-slot=1", "", " --key-slot=1"),
    ] {
        let (_, problems, _, asm, bt) = plan(&format!("{entry}options='{options}'\n"), true, &[]);
        assert!(problems.is_empty(), "{options}: {problems:?}");
        let test = format!("--test-passphrase{slot} --key-file=\"$k\"{slice} /dev/vdb3 ");
        assert!(bt.contains(&test), "{options}: {bt}");
        let add = format!("luksAddKey --key-file={RUN_DIR}/keys/cryptdata{add} /dev/vdb3 ");
        assert!(bt.contains(&add), "{options}: {bt}");
        // The temporary key keeps out of that keyslot.
        let said = "keyslot 1 is left for the restored key file /etc/keys/data.key, as /etc/conf.d/dmcrypt's key-slot=1 asks";
        assert_eq!(asm.contains(said), !slot.is_empty(), "{options}: {asm}");
        assert_eq!(asm.contains(" --key-slot=0 "), !slot.is_empty(), "{options}: {asm}");
    }
}
