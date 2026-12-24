//! OpenRC's dmcrypt (/etc/conf.d/dmcrypt) read back and planned
//! (docs/design/gentoo-finish.md GF6a): the volume it opens is found where
//! a crypttab line's is, its key file restored and given a keyslot, and an
//! entry naming what the restore doesn't make is refused.

use super::{elementary, plan_text_of, run, s};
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
