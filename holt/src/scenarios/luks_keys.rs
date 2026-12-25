//! LUKS key files and temporary keys on load, on elementary OS's fixture:
//! crypttab's and mkinitcpio's key files, LUKS1 and GRUB's cryptodisk,
//! keys the restore can't bring back.

use super::{ELEMENTARY_ESP_ID, elementary, elementary_with, plan_text_of, run, s, set_in};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::probe::{ext, luks};
use crate::sys::FakeRunner;

/// crypttab opening the container with a key file in the restored tree
/// (Manjaro's Calamares "Encrypt system": the passphrase in one keyslot,
/// /`crypto_keyfile.bin` in another, embedded in the initramfs).  Without
/// --key-file: made with a temporary key, which the boot stage swaps for
/// the restored key file.  With it (`BackShot1`'s `layout_keys)`: made with
/// --key-file's key, which keeps its keyslot, and the restored key file
/// added beside it, before the initramfs is made, unless it opens the
/// container already.  A key in systemd's path:device form is on another
/// device: nothing added.
#[test]
fn luks_restored_key_file_with_and_without_key_file() {
    let kf_c = super::key_or_fail("/crypto_keyfile.bin", "cryptdata", "/dev/vdb3");
    let kf_r = super::key_or_fail("/etc/keys/root.key", "cryptdata", "/dev/vdb3");
    let kw_c0 = super::key_or_fail_kept("/crypto_keyfile.bin", "cryptdata", "/dev/vdb3", crate::keylink::Kept::Given("/root/disk-passphrase", None, Some("/run/bko-holt/keys/cryptdata")));
    let kw_r0 = super::key_or_fail_kept("/etc/keys/root.key", "cryptdata", "/dev/vdb3", crate::keylink::Kept::Given("/root/disk-passphrase", None, Some("/run/bko-holt/keys/cryptdata")));
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let plan = |key: &str, opts: &str, extra: &[&str]| {
        let t = elementary(true);
        t.file(
            "/etc/crypttab",
            format!("cryptdata UUID=e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a {key} {opts}\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(s(&v, &["storage", "crypttab", "0", "key_file"]), key);
        let l = Layout::from_json(v).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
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
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm = plan_text_of(b.stage(Stage::Assemble));
        let bt = plan_text_of(b.stage(Stage::Boot));
        (asm, bt)
    };
    let initramfs = format!(
        "chroot /mnt/bko-target sh -c {}\n",
        crate::load::shell_quote(commands::UPDATE_INITRAMFS_RESUME)
    );
    // No --key-file: the temporary key, replaced.
    let (asm, bt) = plan("/crypto_keyfile.bin", "luks", &[]);
    assert!(
        asm.contains(&format!(
            "dd if=/dev/urandom of={RUN_DIR}/keys/cryptdata bs=64 count=1 status=none\n"
        )),
        "{asm}"
    );
    assert!(
        asm.contains(&format!(" --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3\n")),
        "{asm}"
    );
    let gone = super::temp_key_gone(&format!("{RUN_DIR}/keys/cryptdata"), "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin", "");
    let add = bt.find(&format!("# cryptdata: the restored key file /crypto_keyfile.bin, unless it opens /dev/vdb3 already\nsh -c '{kf_c}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 \"$k\" ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n# cryptdata: the temporary key, removed while it still opens /dev/vdb3\nsh -c 'if [ -e {RUN_DIR}/keys/cryptdata ]; then {{ cryptsetup open --test-passphrase --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {RUN_DIR}/keys/cryptdata ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; }}; else echo {gone} >&2; fi'\n")).expect(&bt);
    assert!(add < bt.find(&initramfs).expect(&bt), "{bt}");
    // --key-file: its key made it and stays; the restored key file joins it.
    let (asm, bt) = plan(
        "/crypto_keyfile.bin",
        "luks",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(
        !asm.contains("/dev/urandom") && !asm.contains(&format!("{RUN_DIR}/keys/")),
        "{asm}"
    );
    assert!(
        asm.contains(" --key-file=/root/disk-passphrase /dev/vdb3\n")
            && asm
                .contains("cryptsetup open --key-file=/root/disk-passphrase --persistent --allow-discards /dev/vdb3 cryptdata\n# LUKS2 on /dev/vdb3: cryptsetup open exits 0 even when it can't make the flags persistent\n# check: /dev/vdb3's LUKS2 header has exactly the source's persistent flags (allow-discards) (read back by bko-holt's own probe)\n"),
        "{asm}"
    );
    let af = super::given_add_failed("/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin");
    let add = bt
        .find(&format!(
            "# cryptdata: the restored key file /crypto_keyfile.bin, a keyslot beside --key-file's, unless it opens /dev/vdb3 already; a temporary key a format stage without --key-file left is then removed while this run has it (after a reboot since the format stage, check cryptsetup luksDump /dev/vdb3 for a keyslot of it left)\n\
             sh -c '{kw_c0}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 \"$k\" || {af} ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac{}'\n",
            super::given_temp_removal(&format!("{RUN_DIR}/keys/cryptdata"), "/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin", "", ""),
        ))
        .expect(&bt);
    assert!(add < bt.find(&initramfs).expect(&bt), "{bt}");
    // --key-file's keyslot stays: the only keyslot removed is the
    // temporary key's, which a format stage without --key-file left (after
    // the key file's keyslot, or with the key file refused for a link once
    // --key-file's key opens it; none with one: the removal is then
    // skipped, no cryptsetup run).
    assert!(
        super::removes_only_temp(&bt),
        "--key-file's keyslot stays: {bt}"
    );
    // A key on another device (systemd's path:device): nothing to add.
    let (_, bt) = plan(
        "/backshot1/keys/disk-passphrase:LABEL=BKOBACKUP",
        "luks",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(
        !bt.contains("luksAddKey")
            && !bt.contains("luksRemoveKey")
            && !bt.contains("--test-passphrase"),
        "{bt}"
    );
    // A raw key device (a USB stick's by-id name) isn't in the restored
    // tree either: nothing added, the boot stage doesn't stop on it.
    let (_, bt) = plan(
        "/dev/disk/by-id/usb-Stick_0001-0:0",
        "luks,keyfile-size=4096",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(
        !bt.contains("luksAddKey") && !bt.contains("--test-passphrase"),
        "{bt}"
    );
    // keyfile-offset= and keyfile-size=: the keyslot is those bytes, both ways.
    let (_, bt) = plan(
        "/etc/keys/root.key",
        "luks,keyfile-offset=512,keyfile-size=4096",
        &[],
    );
    assert!(bt.contains(&format!("sh -c '{kf_r}cryptsetup open --test-passphrase --key-file=\"$k\" --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 \"$k\" ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n")), "{bt}");
    let (_, bt) = plan(
        "/etc/keys/root.key",
        "luks,keyfile-offset=512,keyfile-size=4096",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    let af = super::given_add_failed("/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/etc/keys/root.key");
    assert!(
        bt.contains(&format!("sh -c '{kw_r0}cryptsetup open --test-passphrase --key-file=\"$k\" --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 \"$k\" || {af} ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac{}'\n",
            super::given_temp_removal(&format!("{RUN_DIR}/keys/cryptdata"), "/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/etc/keys/root.key", "", " --keyfile-offset=512 --keyfile-size=4096"))),
        "{bt}"
    );
}

/// Audit 2026-12-14 crypto-4: a second disk, a LUKS2 data container that
/// crypttab opens with no key field (`none`) and whose key file systemd
/// finds by name, /etc/cryptsetup-keys.d/data.key: the source unlocks it
/// unattended.  The restore makes a new passphrase's keyslot; the key file
/// must get its keyslot too, or load must say it won't open the container.
#[test]
#[ignore = "crypto-4: a systemd-found key file gets no keyslot"]
fn a_key_file_systemd_finds_by_name_is_not_left_without_its_keyslot_silently() {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let root_uuid = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let data_uuid = "da7ada7a-0000-4000-8000-000000000004";
    let t = elementary(true);
    let fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    t.disk("vdc", "254:32", &luks::sample::luks2_plain(data_uuid, ""), 512)
        .file("/sys/block/vdc/device/model", "")
        .disk("dm-3", "253:3", &fs, 512)
        .file("/sys/block/dm-3/dm/name", "data\n")
        .file(
            "/sys/block/dm-3/dm/uuid",
            format!("CRYPT-LUKS2-{}-data\n", data_uuid.replace('-', "")),
        )
        .file("/sys/block/dm-3/slaves/vdc", "")
        .file("/sys/block/vdc/holders/dm-3", "")
        .symlink("/dev/mapper/data", "../dm-3")
        .file(
            "/etc/crypttab",
            format!("cryptdata UUID={root_uuid} none luks\ndata UUID={data_uuid} none luks\n"),
        )
        .file("/etc/cryptsetup-keys.d/data.key", "0123456789abcdef");
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(s(&v, &["storage", "crypttab", "1", "resolves_to"]), "vdc");
    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into()), ("vdc".into(), "vdd".into())],
            ..Mapping::default()
        },
    );
    let steps: String = b.stages.iter().map(|(_, c)| plan_text_of(c)).collect();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        steps
            .lines()
            .any(|l| l.starts_with("cryptsetup luksFormat ") && l.ends_with(" /dev/vdd")),
        "{steps}"
    );
    let all = format!("{steps}{}", b.notes.join("\n"));
    assert!(
        all.contains("cryptsetup-keys.d") || all.contains("data.key"),
        "no keyslot for /etc/cryptsetup-keys.d/data.key, and nothing said: notes {:?}\n{steps}",
        b.notes
    );
}

/// OG4 C-LOAD: `luks_restored_key_file_with_and_without_key_file` on a
/// LUKS1 container (Manjaro's Calamares pattern: the passphrase in slot 0,
/// /crypto_keyfile.bin in slot 1, the key file in the initramfs, GRUB's
/// cryptodisk), its header as guix15-lvm's dump records one.  luksFormat
/// is LUKS1's (--type=luks1, the source's PBKDF2 iterations, the volume
/// key made with the source's digest iterations), never argon2 (GRUB reads
/// a LUKS1 container's PBKDF2 keyslots only); the restored key file's
/// keyslot is added (and the temporary key removed) before the initramfs
/// is made and before grub-install, and nothing touches the restored
/// /etc/default/grub's GRUB_ENABLE_CRYPTODISK=y.
#[test]
fn luks1_restored_key_file_with_and_without_key_file() {
    let kf_c = super::key_or_fail("/crypto_keyfile.bin", "cryptdata", "/dev/vdb3");
    let kf_r = super::key_or_fail("/etc/keys/root.key", "cryptdata", "/dev/vdb3");
    let kw_c0 = super::key_or_fail_kept("/crypto_keyfile.bin", "cryptdata", "/dev/vdb3", crate::keylink::Kept::Given("/root/disk-passphrase", None, Some("/run/bko-holt/keys/cryptdata")));
    let kw_r0 = super::key_or_fail_kept("/etc/keys/root.key", "cryptdata", "/dev/vdb3", crate::keylink::Kept::Given("/root/disk-passphrase", None, Some("/run/bko-holt/keys/cryptdata")));
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let uuid = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let plan = |key: &str, opts: &str, extra: &[&str]| {
        let t = elementary_with(true, true);
        t.file(
            "/etc/crypttab",
            format!("cryptdata UUID={uuid} {key} {opts}\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(s(&v, &["storage", "crypttab", "0", "key_file"]), key);
        // The header as dump reads it: guix15-lvm's fields.
        let c = v
            .at(&["storage", "disks", "0", "partitions", "2", "content"])
            .cloned()
            .unwrap();
        for (k, want) in [
            ("type", "\"crypto_LUKS\""),
            ("version", "\"1\""),
            ("cipher", "\"aes-xts-plain64\""),
            ("hash", "\"sha256\""),
            ("key_bits", "512"),
            ("data_offset_bytes", "2097152"),
            ("keyslots_active", "2"),
            ("mk_iterations", "452753"),
            ("keyslot_iterations", "7598376"),
        ] {
            assert_eq!(
                c.get(k).map(Value::compact).as_deref(),
                Some(want),
                "{k}: {}",
                c.compact()
            );
        }
        assert_eq!(
            s(
                &v,
                &["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"]
            ),
            "y"
        );
        let l = Layout::from_json(v).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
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
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm = plan_text_of(b.stage(Stage::Assemble));
        let bt = plan_text_of(b.stage(Stage::Boot));
        for t in [&asm, &bt] {
            assert!(
                !t.contains("argon2") && !t.contains("--pbkdf=") && !t.contains("--type=luks2"),
                "LUKS1 is PBKDF2's only: {t}"
            );
            assert!(!t.contains("GRUB_ENABLE_CRYPTODISK"), "{t}");
        }
        (asm, bt)
    };
    let initramfs = format!(
        "chroot /mnt/bko-target sh -c {}\n",
        crate::load::shell_quote(commands::UPDATE_INITRAMFS_RESUME)
    );
    let ordered = |bt: &str, add: usize| {
        let i = bt.find(&initramfs).expect(bt);
        let g = bt.find("grub-install").expect(bt);
        assert!(
            add < i && add < g,
            "the keyslot before the initramfs and GRUB: {bt}"
        );
    };
    let vk = format!("{RUN_DIR}/keys/cryptdata.volume-key");
    let format_luks1 = |key: &str| {
        format!(
            "cryptsetup luksFormat --batch-mode --type=luks1 --volume-key-file={vk} --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 --offset=4096 --pbkdf-force-iterations=7598376 --uuid={uuid} --key-file={key} /dev/vdb3\n"
        )
    };
    let digest = |asm: &str| {
        assert!(
            asm.contains(&format!(
                "dd if=/dev/urandom of={vk} bs=64 count=1 status=none\n"
            )) && asm.contains(&format!(" luks1-digest /dev/vdb3 {vk} 452753\n"))
                && asm.contains(&format!("rm -f {vk}\n")),
            "{asm}"
        );
    };
    // No --key-file: the temporary key, replaced.
    let (asm, bt) = plan("/crypto_keyfile.bin", "luks", &[]);
    assert!(
        asm.contains(&format!(
            "dd if=/dev/urandom of={RUN_DIR}/keys/cryptdata bs=64 count=1 status=none\n"
        )),
        "{asm}"
    );
    assert!(
        asm.contains(&format_luks1(&format!("{RUN_DIR}/keys/cryptdata"))),
        "{asm}"
    );
    digest(&asm);
    let gone = super::temp_key_gone(&format!("{RUN_DIR}/keys/cryptdata"), "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin", "");
    let add = bt.find(&format!("# cryptdata: the restored key file /crypto_keyfile.bin, unless it opens /dev/vdb3 already\nsh -c '{kf_c}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 \"$k\" ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n# cryptdata: the temporary key, removed while it still opens /dev/vdb3\nsh -c 'if [ -e {RUN_DIR}/keys/cryptdata ]; then {{ cryptsetup open --test-passphrase --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {RUN_DIR}/keys/cryptdata ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; }}; else echo {gone} >&2; fi'\n")).expect(&bt);
    ordered(&bt, add);
    // --key-file (the typed passphrase): its key made it and stays; the
    // restored key file joins it.
    let (asm, bt) = plan(
        "/crypto_keyfile.bin",
        "luks",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(
        !asm.contains(&format!("of={RUN_DIR}/keys/cryptdata ")),
        "no temporary key: {asm}"
    );
    assert!(
        asm.contains(&format_luks1("/root/disk-passphrase")),
        "{asm}"
    );
    assert!(
        asm.contains("cryptsetup open --key-file=/root/disk-passphrase /dev/vdb3 cryptdata\n"),
        "{asm}"
    );
    digest(&asm);
    let af = super::given_add_failed("/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin");
    let add = bt
        .find(&format!(
            "# cryptdata: the restored key file /crypto_keyfile.bin, a keyslot beside --key-file's, unless it opens /dev/vdb3 already; a temporary key a format stage without --key-file left is then removed while this run has it (after a reboot since the format stage, check cryptsetup luksDump /dev/vdb3 for a keyslot of it left)\n\
             sh -c '{kw_c0}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 \"$k\" || {af} ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac{}'\n",
            super::given_temp_removal(&format!("{RUN_DIR}/keys/cryptdata"), "/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin", "", ""),
        ))
        .expect(&bt);
    ordered(&bt, add);
    // --key-file's keyslot stays: only the temporary key's is removed,
    // and only if a format stage without --key-file left one.
    assert!(
        super::removes_only_temp(&bt),
        "--key-file's keyslot stays: {bt}"
    );
    // keyfile-offset= and keyfile-size=: the keyslot is those bytes, both ways.
    let (_, bt) = plan(
        "/etc/keys/root.key",
        "luks,keyfile-offset=512,keyfile-size=4096",
        &[],
    );
    // The temporary key's warning names the restored key file, its slice
    // with it: the keyslot to keep (temp_key_gone_text).
    let gone = super::temp_key_gone(&format!("{RUN_DIR}/keys/cryptdata"), "cryptdata", "/dev/vdb3", "/etc/keys/root.key", " --keyfile-offset=512 --keyfile-size=4096");
    assert!(gone.contains("cryptsetup open --test-passphrase --key-slot=N --key-file=/mnt/bko-target/etc/keys/root.key --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 whether the restored key file /etc/keys/root.key does"), "{gone}");
    assert!(gone.contains("Keep the keyslot of the restored key file"), "{gone}");
    let add = bt.find(&format!("sh -c '{kf_r}cryptsetup open --test-passphrase --key-file=\"$k\" --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 \"$k\" ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n# cryptdata: the temporary key, removed while it still opens /dev/vdb3\nsh -c 'if [ -e {RUN_DIR}/keys/cryptdata ]; then {{ cryptsetup open --test-passphrase --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {RUN_DIR}/keys/cryptdata ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; }}; else echo {gone} >&2; fi'\n")).expect(&bt);
    ordered(&bt, add);
    let (_, bt) = plan(
        "/etc/keys/root.key",
        "luks,keyfile-offset=512,keyfile-size=4096",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    // The temporary key's removal tests the restored key file's bytes,
    // the slice, after it.
    let rm = super::given_temp_removal(&format!("{RUN_DIR}/keys/cryptdata"), "/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/etc/keys/root.key", "", " --keyfile-offset=512 --keyfile-size=4096");
    let af = super::given_add_failed("/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/etc/keys/root.key");
    let add = bt.find(&format!("sh -c '{kw_r0}cryptsetup open --test-passphrase --key-file=\"$k\" --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 \"$k\" || {af} ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac{rm}'\n")).expect(&bt);
    ordered(&bt, add);
}

/// OG4 C-LOAD, user item cload-1: Manjaro's Calamares pattern whole, /boot
/// inside the LUKS1 root and `GRUB_ENABLE_CRYPTODISK=y`, restored without
/// --key-file.  GRUB asks for a passphrase to read /boot before any
/// initramfs runs, and it can't use `/crypto_keyfile.bin`, which is inside
/// the container.  load once made the container with a temporary key,
/// added the restored key file and removed the temporary key: the key file
/// was the container's only keyslot, no passphrase opened it, and the
/// restored system stopped at GRUB's prompt.
///
/// Now the temporary key still makes it, and assemble asks for a new
/// passphrase (cryptsetup luksAddKey on the terminal, at the temporary
/// key's cost: the source's first keyslot's), which stays beside the
/// restored key file's keyslot, as the source had both; its key is a
/// `passphrase` to ask for (plan.json's keys, bko-rescue asks for it), and
/// under --json, where nothing prompts, a `key_needed` problem until
/// --key-file gives it.  With --key-file the plan is as before: its keyslot
/// stays and the key file joins it.  Also: /boot on a LUKS1 container of
/// its own (only that one asks; the root's, unlocked by the initramfs,
/// doesn't); /boot on a plain partition with `GRUB_ENABLE_CRYPTODISK=y`
/// (`luks1_restored_key_file_with_and_without_key_file`), and /boot inside
/// without it, are as before.
#[test]
fn luks1_grub_cryptodisk_boot_inside_needs_a_passphrase() {
    use crate::load::{
        Parsed, Stage, codes::ProblemCode, commands, layout::Layout, target::Mapping,
    };
    let uuid = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let boot_uuid = "b0b01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    // The dump: /boot inside the root's container (BOOT_INSIDE), else on
    // vda2 as elementary has it, plain or (SEPARATE) a LUKS1 container of
    // its own, cryptboot, whose key file the restored root holds; without
    // CRYPTODISK, /etc/default/grub's GRUB_ENABLE_CRYPTODISK is n.
    let dump_v = |boot_inside: bool, separate: bool, cryptodisk: bool| {
        let t = elementary_with(true, true);
        t.file(
            "/etc/crypttab",
            format!("cryptdata UUID={uuid} /crypto_keyfile.bin luks\n"),
        );
        if boot_inside {
            t.file(
                "/proc/self/mountinfo",
                "26 1 253:1 / / rw,noatime shared:1 - ext4 /dev/mapper/data-root rw,errors=remount-ro\n28 26 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n",
            )
            .file(
                "/etc/fstab",
                format!("UUID={ELEMENTARY_ESP_ID}  /boot/efi  vfat  umask=0077  0  0\n/dev/mapper/data-root  /  ext4  noatime,errors=remount-ro  0  0\n/dev/mapper/data-swap  none  swap  defaults  0  0\n"),
            );
        }
        let mut v = run(&t, true, FakeRunner::default());
        assert_eq!(
            s(
                &v,
                &["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"]
            ),
            "y"
        );
        let boot_mount = v
            .at(&["storage", "mounts"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .position(|m| m.get("target").and_then(Value::as_str) == Some("/boot"));
        assert_eq!(boot_mount.is_none(), boot_inside, "/boot is the root's");
        if !cryptodisk {
            v.at_mut(&["boot", "grub", "default_grub"])
                .unwrap()
                .put("GRUB_ENABLE_CRYPTODISK", "n");
        }
        if separate {
            // vda2 the LUKS1 container (the root's header, its own UUID),
            // its ext4 on dm-9, cryptboot.
            let parts = ["storage", "disks", "0", "partitions"];
            let mut luks = v
                .at(&[&parts[..], &["2", "content"]].concat())
                .cloned()
                .unwrap();
            luks.put("uuid", boot_uuid);
            let ext = v
                .at(&[&parts[..], &["1", "content"]].concat())
                .cloned()
                .unwrap();
            let mut dm = v.at(&["storage", "dm_devices", "0"]).cloned().unwrap();
            assert_eq!(dm.at(&["dm", "dm_name"]).and_then(Value::as_str), Some("cryptdata"));
            dm.put("name", "dm-9");
            dm.put("path", "/dev/dm-9");
            dm.put("slaves", Value::Arr(vec!["vda2".into()]));
            dm.put("holders", Value::Arr(vec![]));
            dm.put("links", Value::Arr(vec![]));
            dm.put("content", ext);
            let size = v
                .at(&[&parts[..], &["1", "size_bytes"]].concat())
                .and_then(Value::as_u64)
                .unwrap();
            dm.put("size_bytes", size - 2 * 1024 * 1024);
            let d = dm.get_mut("dm").unwrap();
            d.put("dm_name", "cryptboot");
            d.put("mapper_path", "/dev/mapper/cryptboot");
            if d.get("luks_uuid").is_some() {
                d.put("luks_uuid", boot_uuid);
            }
            if d.get("uuid").is_some() {
                d.put("uuid", format!("CRYPT-LUKS1-{}-cryptboot", boot_uuid.replace('-', "")));
            }
            let p1 = v.at_mut(&[&parts[..], &["1"]].concat()).unwrap();
            p1.put("content", luks);
            p1.put("holders", Value::Arr(vec!["dm-9".into()]));
            v.at_mut(&["storage", "dm_devices"])
                .and_then(Value::as_array_mut)
                .unwrap()
                .push(dm);
            let m = &mut v
                .at_mut(&["storage", "mounts"])
                .and_then(Value::as_array_mut)
                .unwrap()[boot_mount.unwrap()];
            m.put("device", "dm-9");
            m.put("source", "/dev/mapper/cryptboot");
            for f in v
                .at_mut(&["storage", "fstab"])
                .and_then(Value::as_array_mut)
                .unwrap()
            {
                if f.get("file").and_then(Value::as_str) == Some("/boot") {
                    f.put("resolves_to", "dm-9");
                }
            }
            let mut tab = v.at(&["storage", "crypttab", "0"]).cloned().unwrap();
            tab.put("name", "cryptboot");
            tab.put("device", format!("UUID={boot_uuid}"));
            tab.put("key_file", "/etc/keys/boot.key");
            tab.put("resolves_to", "vda2");
            v.at_mut(&["storage", "crypttab"])
                .and_then(Value::as_array_mut)
                .unwrap()
                .push(tab);
        }
        v
    };
    let dump = |boot_inside: bool, separate: bool, cryptodisk: bool| {
        Layout::from_json(dump_v(boot_inside, separate, cryptodisk)).unwrap()
    };
    let plan = |l: &Layout, extra: &[&str]| {
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
            unreachable!()
        };
        let b = commands::build(
            l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        );
        let keys: Vec<(String, &str, bool)> = b
            .keys
            .iter()
            .map(|k| (k.names[0].clone(), k.unlock, k.given))
            .collect();
        (
            b.coded_problems(),
            keys,
            plan_text_of(b.stage(Stage::Assemble)),
            plan_text_of(b.stage(Stage::Boot)),
        )
    };
    let tmp = format!("{RUN_DIR}/keys/cryptdata");
    let ask = format!(
        "# cryptdata: GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y) and asks for a passphrase before crypttab's key file /crypto_keyfile.bin can be read: asks for the new passphrase, a keyslot beside the key file's, as the source had\ncryptsetup luksAddKey --key-file={tmp} --pbkdf-force-iterations=7598376 /dev/vdb3\n"
    );
    let kf = super::key_or_fail("/crypto_keyfile.bin", "cryptdata", "/dev/vdb3");
    let gone = super::temp_key_gone(&tmp, "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin", "");
    let replaced = format!(
        "sh -c '{kf}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={tmp} /dev/vdb3 \"$k\" ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n# cryptdata: the temporary key, removed while it still opens /dev/vdb3\nsh -c 'if [ -e {tmp} ]; then {{ cryptsetup open --test-passphrase --key-file={tmp} /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {tmp} ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; }}; else echo {gone} >&2; fi'\n"
    );
    // A container GRUB reads: the same, or, with the temporary key gone
    // (a reboot cleared RUN_DIR), the passphrase asked for instead.
    let fallback = |tmp: &str, dev: &str, k: &str| {
        let gone = super::temp_key_gone(tmp, tmp.rsplit('/').next().unwrap(), dev, k, "");
        format!(
            "cryptsetup open --test-passphrase --key-file=\"$k\" {dev} 2>/dev/null; s=$?; case $s in 0) : ;; 2) if [ -e {tmp} ]; then cryptsetup luksAddKey --key-file={tmp} {dev} \"$k\"; else cryptsetup luksAddKey {dev} \"$k\"; fi || exit ;; *) echo \"cryptsetup open --test-passphrase on {dev}: exit $s\" >&2; exit $s ;; esac; if [ -e {tmp} ]; then {{ cryptsetup open --test-passphrase --key-file={tmp} {dev} 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey {dev} {tmp} ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on {dev}: exit $s\" >&2; exit $s ;; esac; }}; else echo {gone} >&2; fi"
        )
    };
    let l = dump(true, false, true);
    // Text mode: the temporary key makes it, the passphrase is asked for
    // (after the volume key's digest, before open), and boot replaces the
    // temporary key with the key file: the passphrase's keyslot stays.
    let (p, keys, asm, bt) = plan(&l, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(
        asm.contains(&format!("of={tmp} bs=64 count=1 status=none\n"))
            && asm.contains(&format!(" --key-file={tmp} /dev/vdb3\n")),
        "{asm}"
    );
    let at = asm.find(&ask).expect(&asm);
    let digest = asm.find(" luks1-digest /dev/vdb3 ").expect(&asm);
    let open = asm
        .find(&format!("cryptsetup open --key-file={tmp} /dev/vdb3 cryptdata\n"))
        .expect(&asm);
    assert!(digest < at && at < open, "{asm}");
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    assert!(
        bt.contains(&format!("sh -c '{}{}'\n", super::key_or_fail_kept("/crypto_keyfile.bin", "cryptdata", "/dev/vdb3", crate::keylink::Kept::TempOr("the passphrase GRUB asks for", None)), fallback(&tmp, "/dev/vdb3", "/crypto_keyfile.bin"))),
        "{bt}"
    );
    assert!(!bt.contains(&replaced), "{bt}");
    // --json: nothing prompts, so the passphrase is a key_needed problem
    // that says what to give.
    let (p, keys, _, _) = plan(&l, &["--json"]);
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    let k: Vec<_> = p
        .iter()
        .filter(|x| x.code == ProblemCode::KeyNeeded)
        .collect();
    assert_eq!(k.len(), 1, "{p:?}");
    assert_eq!(k[0].str_field("name"), Some("cryptdata"));
    assert!(
        k[0].text.contains("GRUB") && k[0].text.contains("--key-file cryptdata=FILE"),
        "{}",
        k[0].text
    );
    // With --key-file (text or --json) the plan is as before: its key makes
    // it and stays, the key file joins it, nothing asks.
    for json in [false, true] {
        let mut a = vec!["--key-file", "cryptdata=/root/disk-passphrase"];
        if json {
            a.push("--json");
        }
        let (p, keys, asm, bt) = plan(&l, &a);
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(keys, [("cryptdata".to_string(), "passphrase", true)]);
        assert!(!asm.contains("luksAddKey") && !asm.contains(&format!("of={tmp} ")), "{asm}");
        let af = super::given_add_failed("/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin");
        assert!(bt.contains(&format!(" 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 \"$k\" || {af} ;; ")), "{bt}");
        assert!(super::removes_only_temp(&bt), "{bt}");
    }
    // /boot on a plain partition, or GRUB not reading /boot through LUKS:
    // as before, the key file the only key.
    for (inside, cryptodisk) in [(false, true), (true, false)] {
        let (p, keys, asm, bt) = plan(&dump(inside, false, cryptodisk), &[]);
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(keys, [("cryptdata".to_string(), "temporary", false)]);
        assert!(!asm.contains("luksAddKey"), "{asm}");
        assert!(bt.contains(&replaced), "{bt}");
    }
    // /boot on cryptboot, a LUKS1 container of its own: GRUB reads that
    // one, so it asks; the root's is the initramfs's, as before.
    let l = dump(false, true, true);
    let (p, keys, asm, bt) = plan(&l, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(
        keys,
        [
            ("cryptdata".to_string(), "temporary", false),
            ("cryptboot".to_string(), "passphrase", false)
        ]
    );
    let boot_tmp = format!("{RUN_DIR}/keys/cryptboot");
    assert!(
        asm.contains(&format!("# cryptboot: GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y) and asks for a passphrase before crypttab's key file /etc/keys/boot.key can be read: asks for the new passphrase, a keyslot beside the key file's, as the source had\ncryptsetup luksAddKey --key-file={boot_tmp} --pbkdf-force-iterations=7598376 /dev/vdb2\n")),
        "{asm}"
    );
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    assert!(bt.contains(&replaced), "{bt}");
    assert!(
        bt.contains(&fallback(&boot_tmp, "/dev/vdb2", "/etc/keys/boot.key")) && bt.contains("key-path /mnt/bko-target /etc/keys/boot.key) || {"),
        "{bt}"
    );
    let (p, _, _, _) = plan(&l, &["--json"]);
    let k: Vec<_> = p
        .iter()
        .filter(|x| x.code == ProblemCode::KeyNeeded)
        .filter_map(|x| x.str_field("name"))
        .collect();
    assert_eq!(k, ["cryptboot"], "{p:?}");
    // GRUB_ENABLE_CRYPTODISK=y left in /etc/default/grub under another
    // loader (moved to systemd-boot): GRUB reads nothing, as before.
    let mut v = dump_v(true, false, true);
    v.at_mut(&["boot", "loader"]).unwrap().put("name", "systemd-boot");
    let (p, keys, asm, bt) = plan(&Layout::from_json(v).unwrap(), &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "temporary", false)]);
    assert!(!asm.contains("luksAddKey"), "{asm}");
    assert!(bt.contains(&replaced), "{bt}");
    // A /boot mount whose device isn't recorded: not judged by /'s.
    let mut v = dump_v(false, true, true);
    for m in v
        .at_mut(&["storage", "mounts"])
        .and_then(Value::as_array_mut)
        .unwrap()
    {
        if m.get("target").and_then(Value::as_str) == Some("/boot") {
            m.put("device", Value::Null);
        }
    }
    let (_, keys, asm, _) = plan(&Layout::from_json(v).unwrap(), &[]);
    assert!(keys.iter().all(|k| k.1 == "temporary"), "{keys:?}");
    assert!(!asm.contains("luksAddKey"), "{asm}");
    // /boot's btrfs over cryptboot and the root's LV (cryptdata's): GRUB
    // reads both containers, so both ask.
    let mut v = dump_v(false, true, true);
    let root = v
        .at(&["storage", "mounts"])
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|m| m.get("target").and_then(Value::as_str) == Some("/"))
        .and_then(|m| m.get("device").and_then(Value::as_str))
        .unwrap()
        .to_string();
    let fs = crate::json::parse(&format!(
        r#"{{"uuid": "5e5e5e5e-0000-4000-8000-000000000001", "devices": ["dm-9", "{root}"], "subvolumes": []}}"#
    ))
    .unwrap();
    match v.at_mut(&["storage", "btrfs"]) {
        Some(Value::Arr(a)) => a.push(fs),
        _ => v.at_mut(&["storage"]).unwrap().put("btrfs", Value::Arr(vec![fs])),
    }
    let (_, keys, _, _) = plan(&Layout::from_json(v).unwrap(), &[]);
    assert_eq!(
        keys,
        [
            ("cryptdata".to_string(), "passphrase", false),
            ("cryptboot".to_string(), "passphrase", false)
        ]
    );
}

/// pearOS NiceC0re 2026.11 (docs/design/pearos.md, "Real run"): its
/// Calamares makes a LUKS1 root holding /boot (GRUB_ENABLE_CRYPTODISK=y)
/// with the passphrase in slot 0 and /crypto_keyfile.bin in slot 1, but
/// writes crypttab's key field as `none`; mkinitcpio's FILES carries the
/// key file and the stock encrypt hook opens GRUB's `cryptdevice=` with it
/// by itself.  The restore once made the passphrase's keyslot only, and
/// the restored initramfs asked for the passphrase again.
///
/// Now the dump records the hook's key file (`boot.initramfs.encrypt_key`)
/// and load gives it its keyslot back, as for crypttab's (Manjaro's): the
/// temporary key makes the container, assemble asks for the new
/// passphrase beside it, boot adds the restored key file and removes the
/// temporary key; with --key-file its keyslot stays and the key file
/// joins it.  A crypttab key file stays crypttab's, the plan unchanged by
/// the new field; a key file missing at the dump, another container's
/// cryptdevice=, sd-encrypt or an older dump (no field): no keyslot added.
#[test]
fn luks1_mkinitcpio_files_key_file_pearos() {
    use crate::load::{
        Parsed, Stage, codes::ProblemCode, commands, layout::Layout, target::Mapping,
    };
    let uuid = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let pear_conf = "MODULES=()\nBINARIES=()\nFILES=(/crypto_keyfile.bin)\nHOOKS=(base udev autodetect microcode kms modconf block keyboard keymap consolefont plymouth encrypt filesystems fsck)\n";
    // The dump: /boot inside the root's container (BOOT_INSIDE), crypttab's
    // key field KEY, mkinitcpio.conf CONF, GRUB's cryptdevice= CRYPTDEVICE,
    // the key file on the disk when KEYFILE.
    // An empty CRYPTDEVICE: GRUB's line has none, and /proc/cmdline (the
    // running kernel's) has the pearOS one, which the dump doesn't read.
    let dump_with = |luks1: bool, boot_inside: bool, key: &str, conf: &str, cryptdevice: &str, keyfile: bool| {
        let t = elementary_with(true, luks1);
        t.file("/etc/crypttab", format!("cryptdata UUID={uuid} {key} luks\n"))
            .file("/etc/mkinitcpio.conf", conf);
        if boot_inside {
            t.file(
                "/proc/self/mountinfo",
                "26 1 253:1 / / rw,noatime shared:1 - ext4 /dev/mapper/data-root rw,errors=remount-ro\n28 26 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n",
            )
            .file(
                "/etc/fstab",
                format!("UUID={ELEMENTARY_ESP_ID}  /boot/efi  vfat  umask=0077  0  0\n/dev/mapper/data-root  /  ext4  noatime,errors=remount-ro  0  0\n/dev/mapper/data-swap  none  swap  defaults  0  0\n"),
            );
        }
        if keyfile {
            t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        }
        if cryptdevice.is_empty() {
            t.file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-linux cryptdevice=UUID={uuid}:cryptdata root=/dev/mapper/data-root rw\n"));
        } else {
            let grub = std::fs::read_to_string(t.p("/etc/default/grub")).unwrap();
            t.file(
                "/etc/default/grub",
                format!("{grub}GRUB_CMDLINE_LINUX='cryptdevice={cryptdevice} root=/dev/mapper/data-root'\n"),
            );
        }
        let status = std::fs::read_to_string(t.p("/var/lib/dpkg/status")).unwrap();
        t.file(
            "/var/lib/dpkg/status",
            format!("{status}Package: mkinitcpio\nStatus: install ok installed\nArchitecture: amd64\nVersion: 42.2-1\n\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitcpio");
        v
    };
    let dump = |boot_inside: bool, key: &str, conf: &str, cryptdevice: &str, keyfile: bool| {
        dump_with(true, boot_inside, key, conf, cryptdevice, keyfile)
    };
    let pear = |boot_inside: bool| {
        dump(boot_inside, "none", pear_conf, &format!("UUID={uuid}:cryptdata"), true)
    };
    let plan = |v: &Value, extra: &[&str]| {
        let l = Layout::from_json(v.clone()).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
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
        let keys: Vec<(String, &str, bool)> = b
            .keys
            .iter()
            .map(|k| (k.names[0].clone(), k.unlock, k.given))
            .collect();
        (
            b.coded_problems(),
            keys,
            plan_text_of(b.stage(Stage::Assemble)),
            plan_text_of(b.stage(Stage::Boot)),
            b.notes.clone(),
        )
    };
    let without_field = |v: &Value| {
        let mut v = v.clone();
        let i = v.at(&["boot", "initramfs"]).unwrap();
        let mut o = crate::json::Obj::new();
        if let Value::Obj(m) = i {
            for (k, x) in m.iter().filter(|(k, _)| k.as_str() != "encrypt_key") {
                o.put(k, x.clone());
            }
        }
        v.at_mut(&["boot"]).unwrap().put("initramfs", o.build());
        v
    };
    let tmp = format!("{RUN_DIR}/keys/cryptdata");
    let v = pear(true);
    assert_eq!(
        v.at(&["boot", "initramfs", "encrypt_key"]).map(Value::compact).as_deref(),
        Some(format!(r#"{{"file":"/crypto_keyfile.bin","present":true,"cryptdevice":["UUID={uuid}:cryptdata"]}}"#).as_str())
    );
    // Without --key-file: the temporary key makes it, the new passphrase
    // is asked for beside it, and boot replaces the temporary key with the
    // restored key file, before the initramfs and GRUB.
    let (p, keys, asm, bt, _) = plan(&v, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(
        asm.contains(&format!("# cryptdata: mkinitcpio's encrypt hook unlocks it with the key file /crypto_keyfile.bin (FILES=) on the restored system; until that's restored, a temporary key, and a new passphrase beside it\ndd if=/dev/urandom of={tmp} bs=64 count=1 status=none\n")),
        "{asm}"
    );
    assert!(
        asm.contains(&format!(" --pbkdf-force-iterations=7598376 --uuid={uuid} --key-file={tmp} /dev/vdb3\n"))
            && !asm.contains("asks for the new passphrase\ncryptsetup luksFormat"),
        "{asm}"
    );
    let ask = asm
        .find(&format!("# cryptdata: crypttab gives it no key file, and mkinitcpio's encrypt hook opens it with /crypto_keyfile.bin (FILES=): asks for the new passphrase, a keyslot beside the key file's, as the source had\ncryptsetup luksAddKey --key-file={tmp} --pbkdf-force-iterations=7598376 /dev/vdb3\n"))
        .expect(&asm);
    let open = asm
        .find(&format!("cryptsetup open --key-file={tmp} /dev/vdb3 cryptdata\n"))
        .expect(&asm);
    assert!(ask < open, "{asm}");
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    let gone = super::temp_key_gone(&tmp, "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin", "");
    let add = format!(
        "# cryptdata: the restored key file /crypto_keyfile.bin (mkinitcpio's FILES=, which its encrypt hook opens it with), a keyslot beside the new passphrase (unless it opens /dev/vdb3 already), added with the temporary key, which is then removed (or, with it gone, with that passphrase, asked for)\nsh -c '{}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) if [ -e {tmp} ]; then cryptsetup luksAddKey --key-file={tmp} /dev/vdb3 \"$k\"; else cryptsetup luksAddKey /dev/vdb3 \"$k\"; fi || exit ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; if [ -e {tmp} ]; then {{ cryptsetup open --test-passphrase --key-file={tmp} /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {tmp} ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; }}; else echo {gone} >&2; fi'\n", super::key_or_fail_kept("/crypto_keyfile.bin", "cryptdata", "/dev/vdb3", crate::keylink::Kept::TempOr("the new passphrase", None))
    );
    let at = bt.find(&add).expect(&bt);
    assert_eq!(bt.matches("luksAddKey --key-file=").count(), 1, "{bt}");
    let i = bt.find("mkinitcpio -P").expect(&bt);
    let g = bt.find("grub-install").expect(&bt);
    assert!(at < i && at < g, "the keyslot before the initramfs and GRUB: {bt}");
    // The step itself under sh, the hook's key file refused (a fake
    // bko-holt, `BKO_HOLT`, exiting 3): it ends there, with no cryptsetup
    // at all, so the luksRemoveKey of the temporary key in the same script
    // never runs; the text says what still opens it.
    {
        use std::os::unix::fs::PermissionsExt;
        let line = bt[at..].lines().nth(1).unwrap();
        let script = line.strip_prefix("sh -c '").and_then(|l| l.strip_suffix('\'')).unwrap().replace("'\\''", "'");
        assert!(script.contains("luksRemoveKey"), "{script}");
        let d = crate::testutil::TempDir::new("pearos-key-step-sh");
        let log = d.path().join("log");
        let fake = |name: &str, body: &str| {
            let f = d.path().join(name);
            std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
            f
        };
        fake("cryptsetup", &format!("echo \"cryptsetup $*\" >> {}; exit 0", log.display()));
        let holt = fake("holt", "echo 'bko-holt key-path: /crypto_keyfile.bin: dangling' >&2; exit 3");
        let o = std::process::Command::new("sh")
            .args(["-c", &script])
            .env("BKO_HOLT", &holt)
            .env("PATH", format!("{}:/usr/bin:/bin", d.path().display()))
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(3), "{err}");
        assert!(!log.exists(), "no cryptsetup: {}", std::fs::read_to_string(&log).unwrap_or_default());
        assert!(err.contains("/dev/vdb3 still opens with the temporary key while this run has it, else with the new passphrase"), "{err}");
    }
    // --json: nothing prompts; the new passphrase is the one key_needed.
    let (p, _, _, _, _) = plan(&v, &["--json"]);
    let k: Vec<_> = p.iter().filter(|x| x.code == ProblemCode::KeyNeeded).collect();
    assert_eq!(k.len(), 1, "{p:?}");
    assert_eq!(k[0].str_field("name"), Some("cryptdata"));
    // --key-file (text or --json): its key makes it and stays, the key
    // file joins it, nothing asks.
    for json in [false, true] {
        let mut a = vec!["--key-file", "cryptdata=/root/disk-passphrase"];
        if json {
            a.push("--json");
        }
        let (p, keys, asm, bt, _) = plan(&v, &a);
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(keys, [("cryptdata".to_string(), "passphrase", true)]);
        assert!(!asm.contains("luksAddKey") && !asm.contains(&format!("of={tmp} ")), "{asm}");
        let af = super::given_add_failed("/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/crypto_keyfile.bin");
        assert!(
            bt.contains(&format!("# cryptdata: the restored key file /crypto_keyfile.bin (mkinitcpio's FILES=, which its encrypt hook opens it with), a keyslot beside --key-file's, unless it opens /dev/vdb3 already; a temporary key a format stage without --key-file left is then removed while this run has it (after a reboot since the format stage, check cryptsetup luksDump /dev/vdb3 for a keyslot of it left)\nsh -c '{}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 \"$k\" || {af} ;; ", super::key_or_fail_kept("/crypto_keyfile.bin", "cryptdata", "/dev/vdb3", crate::keylink::Kept::Given("/root/disk-passphrase", None, Some("/run/bko-holt/keys/cryptdata"))))),
            "{bt}"
        );
        assert!(super::removes_only_temp(&bt), "{bt}");
    }
    // An older dump (no encrypt_key): as before, the passphrase only.
    let old = plan(&without_field(&v), &[]);
    assert!(old.0.is_empty(), "{:?}", old.0);
    assert_eq!(old.1, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(old.2.contains("asks for the new passphrase\ncryptsetup luksFormat"), "{}", old.2);
    assert!(!old.2.contains("luksAddKey") && !old.3.contains("luksAddKey") && !old.2.contains(&format!("of={tmp} ")), "{}{}", old.2, old.3);
    // /boot outside the container (no GRUB cryptodisk): the same keyslots,
    // the source's passphrase kept beside the key file's.
    let (p, keys, asm, bt, _) = plan(&pear(false), &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert_eq!(asm.matches("luksAddKey --key-file=").count(), 1, "{asm}");
    assert!(bt.contains(&add), "{bt}");
    // cryptdevice= naming it by its UUID under another name: the same.
    let (_, _, _, bt, _) = plan(&dump(true, "none", pear_conf, &format!("UUID={uuid}:luks-{uuid}"), true), &[]);
    assert!(bt.contains(&add), "{bt}");
    // The same container by PARTUUID= beside UUID=: one container, the same.
    let mut two = v.clone();
    two.at_mut(&["boot", "initramfs", "encrypt_key"]).unwrap().put(
        "cryptdevice",
        Value::Arr(vec![format!("UUID={uuid}:cryptdata").into(), "PARTUUID=e1e0e1e0-0000-4000-8000-000000000003:luks".into()]),
    );
    assert!(plan(&two, &[]).3.contains(&add));
    // A stale entry with another UUID and this container's mapper name:
    // the name isn't trusted, nothing is added.
    let stale = dump(true, "none", pear_conf, "UUID=0ddc0ffe-0000-4000-8000-000000000002:cryptdata", true);
    let (_, _, asm, bt, notes) = plan(&stale, &[]);
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(!notes.iter().any(|n| n.contains("mkinitcpio")), "{notes:?}");
    // Only /proc/cmdline (the running kernel's) names it: not read, no field.
    assert!(dump(true, "none", pear_conf, "", true).at(&["boot", "initramfs", "encrypt_key"]).is_none());
    // One keyslot in the source's header (the key file had none there):
    // nothing added, a note.
    let mut one = v.clone();
    one.at_mut(&["storage", "disks", "0", "partitions", "2", "content"]).unwrap().put("keyslots_active", 1u64);
    let (p, keys, asm, bt, notes) = plan(&one, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(asm.contains("asks for the new passphrase\ncryptsetup luksFormat"), "{asm}");
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(notes.iter().any(|n| n == "cryptdata: mkinitcpio's FILES= carries /crypto_keyfile.bin for its encrypt hook, but the source's LUKS header had 1 keyslot no token holds, so the key file had none of its own there: no keyslot of it is added, and the restored initramfs asks for the passphrase, as the source's did"), "{notes:?}");
    // Two containers under / (/'s btrfs over cryptdata's LV and a second
    // LUKS1 container, cryptboot on vda2), each named by a cryptdevice=:
    // the stock hook opens one, so neither gets a keyslot, and a note.
    let uuid2 = "b0b01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let mut w = v.clone();
    let parts = ["storage", "disks", "0", "partitions"];
    let mut luks = w.at(&[&parts[..], &["2", "content"]].concat()).cloned().unwrap();
    luks.put("uuid", uuid2);
    let ext = w.at(&[&parts[..], &["1", "content"]].concat()).cloned().unwrap();
    let mut dm = w.at(&["storage", "dm_devices", "0"]).cloned().unwrap();
    assert_eq!(dm.at(&["dm", "dm_name"]).and_then(Value::as_str), Some("cryptdata"));
    dm.put("name", "dm-9");
    dm.put("path", "/dev/dm-9");
    dm.put("slaves", Value::Arr(vec!["vda2".into()]));
    dm.put("holders", Value::Arr(vec![]));
    dm.put("links", Value::Arr(vec![]));
    dm.put("content", ext);
    let size = w.at(&[&parts[..], &["1", "size_bytes"]].concat()).and_then(Value::as_u64).unwrap();
    dm.put("size_bytes", size - 2 * 1024 * 1024);
    let d = dm.get_mut("dm").unwrap();
    d.put("dm_name", "cryptboot");
    d.put("mapper_path", "/dev/mapper/cryptboot");
    if d.get("luks_uuid").is_some() {
        d.put("luks_uuid", uuid2);
    }
    if d.get("uuid").is_some() {
        d.put("uuid", format!("CRYPT-LUKS1-{}-cryptboot", uuid2.replace('-', "")));
    }
    let p1 = w.at_mut(&[&parts[..], &["1"]].concat()).unwrap();
    p1.put("content", luks);
    p1.put("holders", Value::Arr(vec!["dm-9".into()]));
    w.at_mut(&["storage", "dm_devices"]).and_then(Value::as_array_mut).unwrap().push(dm);
    let root = w
        .at(&["storage", "mounts"])
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|m| m.get("target").and_then(Value::as_str) == Some("/"))
        .and_then(|m| m.get("device").and_then(Value::as_str))
        .unwrap()
        .to_string();
    let fs = crate::json::parse(&format!(
        r#"{{"uuid": "5e5e5e5e-0000-4000-8000-000000000001", "devices": ["dm-9", "{root}"], "subvolumes": []}}"#
    ))
    .unwrap();
    match w.at_mut(&["storage", "btrfs"]) {
        Some(Value::Arr(a)) => a.push(fs),
        _ => w.at_mut(&["storage"]).unwrap().put("btrfs", Value::Arr(vec![fs])),
    }
    // cryptboot alone named: it is the hook's (its own key file record).
    let mut alone = w.clone();
    alone.at_mut(&["boot", "initramfs", "encrypt_key"]).unwrap().put("cryptdevice", Value::Arr(vec![format!("UUID={uuid2}:cryptboot").into()]));
    let (_, _, _, bt, _) = plan(&alone, &[]);
    assert!(bt.contains("# cryptboot: the restored key file /crypto_keyfile.bin (mkinitcpio's FILES=, which its encrypt hook opens it with), a keyslot beside the new passphrase"), "{bt}");
    assert!(!bt.contains("# cryptdata: the restored key file"), "{bt}");
    w.at_mut(&["boot", "initramfs", "encrypt_key"]).unwrap().put(
        "cryptdevice",
        Value::Arr(vec![format!("UUID={uuid}:cryptdata").into(), format!("UUID={uuid2}:cryptboot").into()]),
    );
    let (_, _, asm, bt, notes) = plan(&w, &[]);
    assert!(!bt.contains("key-path /mnt/bko-target /crypto_keyfile.bin") && !asm.contains("(FILES=)"), "{asm}{bt}");
    for n in ["cryptdata", "cryptboot"] {
        let want = format!("{n}: the boot entries name more than one container under / (cryptdevice=UUID={uuid2}:cryptboot, cryptdevice=UUID={uuid}:cryptdata), and mkinitcpio's encrypt hook opens one: no keyslot of its key file /crypto_keyfile.bin (FILES=) is added");
        assert!(notes.contains(&want), "{want}\n{notes:?}");
    }
    // The same two containers, cryptdata's record naming another file
    // first and the hook's after it (the hook's note, not an `Add`): the
    // record's first file gets its slot, as it always has; the hook's file
    // isn't preferred (only dracut's `install_items` file is,
    // `Builder::untabbed_key`).
    let mut first = w.clone();
    first
        .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
        .unwrap()
        .put("key_files", crate::json::parse(r#"[{"key_file":"/boot/k.bin","slot":2},{"key_file":"/crypto_keyfile.bin","slot":1}]"#).unwrap());
    let (_, _, _, bt, notes) = plan(&first, &[]);
    assert!(bt.contains("key-path /mnt/bko-target /boot/k.bin ") && bt.contains(&format!("--key-file={tmp} --key-slot=2 /dev/vdb3 \"$k\";")), "{bt}");
    assert!(!bt.contains("key-path /mnt/bko-target /crypto_keyfile.bin "), "{bt}");
    assert!(notes.iter().any(|n| n.starts_with("cryptdata: the dump found /crypto_keyfile.bin opening it too")), "{notes:?}");
    // LUKS2 (pearOS makes LUKS1; a LUKS2 container the hook opens is the
    // same): the sample header's one keyslot is systemd-tpm2's token's, so
    // no keyslot a passphrase or key file opens besides: a note, nothing
    // added; with two keyslots and no token, the key file's is added.
    let v2 = dump_with(false, true, "none", pear_conf, &format!("UUID={uuid}:cryptdata"), true);
    let (_, _, asm, bt, notes) = plan(&v2, &[]);
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(notes.iter().any(|n| n.contains("the source's LUKS header had 0 keyslots no token holds")), "{notes:?}");
    let mut v2 = v2;
    let c = v2.at_mut(&["storage", "disks", "0", "partitions", "2", "content"]).unwrap();
    let mut k1 = c.at(&["keyslots", "0"]).cloned().unwrap();
    k1.put("id", "1");
    c.get_mut("keyslots").and_then(Value::as_array_mut).unwrap().push(k1);
    c.put("tokens", Value::Arr(vec![]));
    let (p, keys, asm, bt, _) = plan(&v2, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert_eq!(asm.matches("luksAddKey --key-file=").count(), 1, "{asm}");
    // GRUB reads /boot through it, and neither keyslot is PBKDF2: the new
    // passphrase's is PBKDF2 still, which GRUB opens (crypto-3), and a note.
    assert!(asm.contains("--type=luks2") && asm.contains("--pbkdf=pbkdf2") && !asm.contains("argon2"), "{asm}");
    assert!(bt.contains("# cryptdata: the restored key file /crypto_keyfile.bin (mkinitcpio's FILES=, which its encrypt hook opens it with), a keyslot beside the new passphrase"), "{bt}");
    // Another container's cryptdevice=: not this one's key file.
    let other = dump(true, "none", pear_conf, "UUID=0ddc0ffe-0000-4000-8000-000000000001:other", true);
    assert!(other.at(&["boot", "initramfs", "encrypt_key"]).is_some());
    let (_, _, asm, bt, notes) = plan(&other, &[]);
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(!notes.iter().any(|n| n.contains("mkinitcpio")), "{notes:?}");
    // The key file missing when the dump was made: no keyslot, a note.
    let missing = dump(true, "none", pear_conf, &format!("UUID={uuid}:cryptdata"), false);
    assert_eq!(
        missing.at(&["boot", "initramfs", "encrypt_key", "present"]),
        Some(&Value::Bool(false))
    );
    let (p, keys, asm, bt, notes) = plan(&missing, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(notes.iter().any(|n| n == "cryptdata: mkinitcpio's FILES= names /crypto_keyfile.bin for its encrypt hook, but there was no such file when the dump was made: no keyslot of it is added, and the restored initramfs asks for the passphrase, as the source's did"), "{notes:?}");
    // sd-encrypt: systemd's initramfs never uses it by itself; no field.
    let sd = dump(true, "none", "FILES=(/crypto_keyfile.bin)\nHOOKS=(base systemd autodetect block sd-encrypt filesystems fsck)\n", &format!("UUID={uuid}:cryptdata"), true);
    assert!(sd.at(&["boot", "initramfs", "encrypt_key"]).is_none());
    let (_, _, asm, bt, _) = plan(&sd, &[]);
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    // Manjaro's: crypttab names the key file; the encrypt hook's field is
    // there too, and changes nothing in the plan.
    let mj = dump(true, "/crypto_keyfile.bin", pear_conf, &format!("UUID={uuid}:cryptdata"), true);
    assert!(mj.at(&["boot", "initramfs", "encrypt_key"]).is_some());
    for extra in [&[][..], &["--key-file", "cryptdata=/root/disk-passphrase"][..]] {
        let (a, b) = (plan(&mj, extra), plan(&without_field(&mj), extra));
        assert_eq!((&a.1, &a.2, &a.3, &a.4), (&b.1, &b.2, &b.3, &b.4));
        assert!(!a.3.contains("mkinitcpio's FILES="), "{}", a.3);
    }
    // A new dump's record (`content.key_files`, load/lukskeys.rs) beside
    // the hook's file.  The hook's file recorded: its recorded slot (1) and
    // cost, the temporary key in 7, the passphrase in 0, and the boot step's
    // file check.  Another file with the same bytes sorted first (one key,
    // slot 1 for both): the hook's file is the one kept, the other a note.
    let rec = |kf: &str| {
        let mut v = v.clone();
        v.at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
            .unwrap()
            .put("key_files", crate::json::parse(kf).unwrap());
        v
    };
    for kf in [
        r#"[{"key_file":"/crypto_keyfile.bin","slot":1,"iterations":1000000}]"#,
        r#"[{"key_file":"/boot/k.bin","slot":1,"iterations":1000000},{"key_file":"/crypto_keyfile.bin","slot":1,"iterations":1000000}]"#,
    ] {
        let (p, _, asm, bt, notes) = plan(&rec(kf), &[]);
        assert!(p.is_empty(), "{p:?}");
        assert!(asm.contains(" --key-slot=7 --key-file=") && asm.contains(&format!("luksAddKey --key-file={tmp} --key-slot=0 ")), "{kf}: {asm}");
        assert!(
            bt.contains(&format!("then cryptsetup luksAddKey --key-file={tmp} --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb3 \"$k\";")),
            "{kf}: {bt}"
        );
        assert!(bt.contains("(mkinitcpio's FILES=, which its encrypt hook opens it with)") && !bt.contains("/mnt/bko-target/boot/k.bin"), "{kf}: {bt}");
        if kf.contains("/boot/k.bin") {
            assert!(notes.iter().any(|n| n == "cryptdata: the dump found /boot/k.bin opening key slot 1, the same key as /crypto_keyfile.bin: it gets no slot of its own"), "{notes:?}");
        }
    }
    // The record names another file and not the hook's (the dump's test of
    // the hook's file failed): the recorded file gets its slot, the hook's
    // none, and a note says so.
    let (_, _, _, bt, notes) = plan(&rec(r#"[{"key_file":"/etc/other.key","slot":1}]"#), &[]);
    assert!(bt.contains(&format!("--key-file={tmp} --key-slot=1 /dev/vdb3 \"$k\";")), "{bt}");
    assert!(!bt.contains("key-path /mnt/bko-target /crypto_keyfile.bin"), "{bt}");
    assert!(notes.iter().any(|n| n == "cryptdata: mkinitcpio's encrypt hook names /crypto_keyfile.bin (FILES=), but it isn't among the key files the dump found opening it: no keyslot of it is added"), "{notes:?}");
    // crypttab's key-slot=N (crypto-5) beside the record: the new
    // passphrase crypttab asks for in N, the recorded key file in its own
    // slot (1), the temporary key in neither.  key-slot= naming the
    // recorded file's own slot: the dump's slots stand, and a note.
    let pinned = |n: u64| {
        let mut v = rec(r#"[{"key_file":"/crypto_keyfile.bin","slot":1,"iterations":1000000}]"#);
        let e = v.at_mut(&["storage", "crypttab", "0"]).unwrap();
        let mut opts: Vec<Value> = match e.get("options") {
            Some(Value::Arr(a)) => a.clone(),
            Some(Value::Str(o)) => o.split(',').map(Value::from).collect(),
            _ => Vec::new(),
        };
        opts.push(format!("key-slot={n}").into());
        e.put("options", Value::Arr(opts));
        v
    };
    let (p, _, asm, bt, _) = plan(&pinned(0), &[]);
    assert!(p.is_empty(), "{p:?}");
    assert!(asm.contains(" --key-slot=2 --key-file=") && asm.contains(&format!("luksAddKey --key-file={tmp} --key-slot=0 ")), "{asm}");
    assert_eq!(asm.matches("--key-slot=").count(), 2, "{asm}");
    assert!(bt.contains(&format!("then cryptsetup luksAddKey --key-file={tmp} --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb3 \"$k\";")), "{bt}");
    let (p, _, asm, bt, notes) = plan(&pinned(1), &[]);
    assert!(p.is_empty(), "{p:?}");
    assert!(asm.contains(" --key-slot=7 --key-file=") && asm.contains(&format!("luksAddKey --key-file={tmp} --key-slot=0 ")), "{asm}");
    assert!(bt.contains(&format!("then cryptsetup luksAddKey --key-file={tmp} --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb3 \"$k\";")), "{bt}");
    assert!(notes.iter().any(|n| n == "cryptdata: crypttab's key-slot=1 names the keyslot the dump found /crypto_keyfile.bin opening: the key file goes back in it, and the other keys take the keyslots they'd take without key-slot="), "{notes:?}");
}

/// A LUKS name bko-holt can't keep a temporary key under (`..`) and a
/// crypttab key file: `..` can't be a name under /dev/mapper either, so
/// the plan refuses it (ext-audit 002) whether it is the container's own
/// name or crypttab's for it, with or without --key-file, and nothing
/// opens or keys it.  Boot's restored key file still says
/// `key_name_unusable` with the name.
#[test]
fn luks_name_without_a_temporary_key_is_refused() {
    use crate::load::{
        Parsed, Stage, codes::ProblemCode, commands, layout::Layout, target::Mapping,
    };
    let plan = |v: &Value, extra: &[&str]| {
        let l = Layout::from_json(v.clone()).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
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
        (b.coded_problems(), plan_text_of(b.stage(Stage::Assemble)))
    };
    let t = elementary(true);
    t.file(
        "/etc/crypttab",
        "cryptdata UUID=e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a /etc/keys/root.key luks\n",
    );
    let v = run(&t, true, FakeRunner::default());
    let want = "..: a LUKS name bko-holt can't keep a temporary key under: give --key-file ..=FILE";
    let refused = "LUKS device dm-0: \"..\" can't be its name under /dev/mapper (empty, . or .., a / or control character, a leading -, or over 127 bytes)";
    let check = |problems: &[crate::load::codes::Problem]| {
        assert!(problems.iter().any(|p| p.text == refused), "{problems:?}");
        assert!(
            problems
                .iter()
                .any(|p| (p.code, p.text.as_str(), p.str_field("name"))
                    == (ProblemCode::KeyNameUnusable, want, Some(".."))),
            "{problems:?}"
        );
    };
    let unopened = |asm: &str| {
        assert!(
            !asm.contains("cryptsetup ")
                && !asm.contains("/dev/urandom")
                && !asm.contains(&format!("{RUN_DIR}/keys/")),
            "nothing opened, no temporary key: {asm}"
        );
    };
    // The container opened as `..`: the format stage refuses its temporary key.
    let dotdot = crate::json::parse(&v.compact().replace("cryptdata", "..")).unwrap();
    let (problems, asm) = plan(&dotdot, &[]);
    check(&problems);
    unopened(&asm);
    // crypttab's name for it `..` (found by its UUID): boot's restored key
    // file can't be added in the temporary key's place.
    let mut tab = v.clone();
    set_in(
        &mut tab,
        &["storage", "crypttab", "0", "name"],
        Value::from(".."),
    );
    let (problems, asm) = plan(&tab, &[]);
    check(&problems);
    unopened(&asm);
    // --key-file doesn't make `..` a device name: still refused, nothing
    // opened.
    let (problems, asm) = plan(&dotdot, &["--key-file", "..=/root/disk-passphrase"]);
    assert!(problems.iter().any(|p| p.text == refused), "{problems:?}");
    unopened(&asm);
}

/// A crypttab key the restore doesn't bring back (systemd's path:device
/// form, a key device under /dev, Debian keyscript='s name in the key
/// field) and no --key-file: refused at plan time, never a container whose
/// only keyslot is the temporary key.  With --key-file, or Debian's
/// keyscript name beside it, the plan goes ahead as before.
#[test]
fn luks_key_not_restored_needs_key_file() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let plan = |key: &str, opts: &str, extra: &[&str]| {
        let t = elementary(true);
        t.file(
            "/etc/crypttab",
            format!("cryptdata UUID=e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a {key} {opts}\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        let l = Layout::from_json(v).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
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
        (
            b.coded_problems(),
            plan_text_of(b.stage(Stage::Assemble)),
            plan_text_of(b.stage(Stage::Boot)),
        )
    };
    for key in [
        "/backshot1/keys/disk-passphrase:LABEL=BKOBACKUP",
        "/dev/disk/by-id/usb-Stick_0001-0:0",
        "/dev/disk/by-label/KEYSTICK",
        "cryptroot",
    ] {
        let (problems, asm, bt) = plan(key, "luks", &[]);
        assert_eq!(
            problems,
            vec![format!(
                "cryptdata: crypttab's key {key:?} isn't a file the restore brings back (it's on another device, or not a path in the restored tree): give --key-file cryptdata=FILE"
            )],
            "{key}"
        );
        assert_eq!(
            (
                problems[0].code,
                problems[0].str_field("name"),
                problems[0].str_field("key_file")
            ),
            (
                crate::load::codes::ProblemCode::KeyFileUnrestorable,
                Some("cryptdata"),
                Some(key)
            )
        );
        assert!(
            !asm.contains("/dev/urandom") && !asm.contains(&format!("{RUN_DIR}/keys/")),
            "{key}: no temporary key: {asm}"
        );
        assert!(
            !bt.contains("luksAddKey") && !bt.contains("luksRemoveKey"),
            "{bt}"
        );
    }
    // A path that climbs out of the target: refused too.
    let (problems, _, _) = plan("/etc/../../root.key", "luks", &[]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let (problems, _, _) = plan(
        "/etc/../../root.key",
        "luks",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert_eq!(
        problems,
        vec![
            "cryptdata: crypttab key file \"/etc/../../root.key\" isn't a path under the target"
                .to_string()
        ]
    );
    // Debian's keyscript=decrypt_keyctl: a name, not a file; --key-file's
    // keyslot opens it, nothing added, no problem (as before).
    let (problems, _, bt) = plan(
        "cryptroot",
        "luks,keyscript=decrypt_keyctl",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(problems.is_empty(), "{problems:?}");
    assert!(
        !bt.contains("luksAddKey") && !bt.contains("--test-passphrase"),
        "{bt}"
    );
}

/// crypttab's key file behind a symbolic link (docs/design/crypttab-key-link.md).
/// The dump records where the link leads, read as a chroot at the root
/// would read it (crate::keylink); with no link nothing more.  At boot the
/// key file is resolved inside the restored tree (`bko-holt key-path`),
/// before any keyslot is added, and the temporary key is removed only by
/// the step after it.  A link the restored boot can't read (into /run, or
/// dangling) is refused at plan time; with --key-file it is a note.
#[test]
fn luks_key_file_behind_a_link() {
    use crate::load::codes::{Problem, ProblemCode};
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    use std::os::unix::fs::symlink;
    let plan = |key: &str, opts: &str, link: Option<&str>, extra: &[&str]| {
        let t = elementary(true);
        t.file(
            "/etc/crypttab",
            format!("cryptdata UUID=e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a {key} {opts}\n"),
        );
        t.file("/root/disk.key", vec![5u8; 64]);
        std::fs::create_dir_all(t.p("/var/lib/keydir")).unwrap();
        match link {
            Some(to) => {
                std::fs::create_dir_all(t.p(key).parent().unwrap()).unwrap();
                symlink(to, t.p(key)).unwrap();
            }
            None => {
                t.file(key, vec![5u8; 64]);
            }
        }
        let v = run(&t, true, FakeRunner::default());
        let entry = v.at(&["storage", "crypttab", "0"]).cloned().unwrap();
        let l = Layout::from_json(v).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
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
        let problems: Vec<Problem> = b.coded_problems().iter().cloned().collect();
        (
            entry,
            problems,
            b.notes.clone(),
            plan_text_of(b.stage(Stage::Assemble)),
            plan_text_of(b.stage(Stage::Boot)),
        )
    };
    let resolve = super::key_or_fail("/etc/keys/root.key", "cryptdata", "/dev/vdb3");
    // A plain file: nothing recorded; the step resolves it all the same
    // (the dump and the backup are taken apart), and reads the file it is.
    let (entry, problems, _, _, bt) = plan("/etc/keys/root.key", "luks", None, &[]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(entry.get(crate::keylink::RESOLVED), None, "{entry:?}");
    assert_eq!(entry.get(crate::keylink::REGULAR), None, "{entry:?}");
    let plain_bt = bt;
    // An absolute link inside the tree: recorded, planned as a plain file
    // (the plan's text is the same: the link is followed at boot).
    let (entry, problems, notes, asm, bt) = plan("/etc/keys/root.key", "luks", Some("/root/disk.key"), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(entry.get(crate::keylink::RESOLVED).and_then(Value::as_str), Some("/root/disk.key"));
    assert_eq!(entry.get(crate::keylink::REGULAR).and_then(Value::as_bool), Some(true));
    assert!(!notes.iter().any(|n| n.contains("symbolic link")), "{notes:?}");
    assert!(asm.contains(&format!("dd if=/dev/urandom of={RUN_DIR}/keys/cryptdata")), "{asm}");
    assert_eq!(bt, plain_bt);
    let add = bt
        .find(&format!("# cryptdata: the restored key file /etc/keys/root.key, unless it opens /dev/vdb3 already\nsh -c '{resolve}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 \"$k\" ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n"))
        .expect(&bt);
    let remove = bt.find("luksRemoveKey").expect(&bt);
    assert!(add < remove, "{bt}");
    assert!(bt.find("key-path").unwrap() < bt.find("luksAddKey").unwrap(), "{bt}");
    // A relative link, a directory link on the way: recorded as resolved.
    let (entry, problems, ..) = plan("/etc/keys/root.key", "luks", Some("../../../../root/disk.key"), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(entry.get(crate::keylink::RESOLVED).and_then(Value::as_str), Some("/root/disk.key"));
    // A link into /run (a key the running system makes at boot): the
    // restore can't bring it back, so the container can't be made with a
    // temporary key the boot stage would swap for it.
    for (to, why) in [
        ("/run/keys/root.key", "is a symbolic link to /run/keys/root.key, under /dev, /proc, /sys or /run, which the restore doesn't bring back"),
        ("/root/gone", "is a symbolic link to /root/gone, which wasn't a regular file when the dump was made (a dangling link, or a directory, FIFO or device)"),
        ("/var/lib/keydir", "is a symbolic link to /var/lib/keydir, which wasn't a regular file when the dump was made (a dangling link, or a directory, FIFO or device)"),
    ] {
        let (entry, problems, _, asm, bt) = plan("/etc/keys/root.key", "luks", Some(to), &[]);
        assert_eq!(entry.get(crate::keylink::REGULAR).and_then(Value::as_bool), Some(false), "{to}");
        assert_eq!(
            problems.iter().map(|p| p.text.clone()).collect::<Vec<_>>(),
            vec![format!("cryptdata: crypttab's key file /etc/keys/root.key {why}: the restore can't add a keyslot of it: give --key-file cryptdata=FILE")],
            "{to}"
        );
        assert_eq!(
            (problems[0].code, problems[0].str_field("name"), problems[0].str_field("key_file")),
            (ProblemCode::KeyFileUnrestorable, Some("cryptdata"), Some("/etc/keys/root.key")),
        );
        assert!(!asm.contains("/dev/urandom"), "{to}: no temporary key: {asm}");
        assert!(!bt.contains("luksAddKey") && !bt.contains("luksRemoveKey"), "{to}: {bt}");
        // --key-file: its keyslot is the one; a note says the link's gets none.
        let (_, problems, notes, asm, bt) = plan(
            "/etc/keys/root.key",
            "luks",
            Some(to),
            &["--key-file", "cryptdata=/root/disk-passphrase"],
        );
        assert!(problems.is_empty(), "{to}: {problems:?}");
        assert!(
            notes.contains(&format!("cryptdata: crypttab's key file /etc/keys/root.key {why}: the restore can't add a keyslot of it, so none is added; cryptdata opens with --key-file's key")),
            "{to}: {notes:?}"
        );
        assert!(asm.contains(" --key-file=/root/disk-passphrase /dev/vdb3\n"), "{asm}");
        // ... and the boot stage has no step of it: as the note says.
        assert!(!bt.contains("luksRemoveKey") && !bt.contains("luksAddKey") && !bt.contains("key-path"), "{bt}");
        // crypttab's key-slot=1 with it: no keyslot is kept for a key file
        // that gets none; --key-file's key goes there, as key-slot= asks.
        let (_, problems, _, asm, bt) = plan(
            "/etc/keys/root.key",
            "luks,key-slot=1",
            Some(to),
            &["--key-file", "cryptdata=/root/disk-passphrase"],
        );
        assert!(problems.is_empty(), "{to}: {problems:?}");
        assert!(!asm.contains("is left for the restored key file") && asm.contains("in keyslot 1, as crypttab's key-slot=1 asks"), "{to}: {asm}");
        assert!(asm.contains(" --key-slot=1 ") && !bt.contains("key-path"), "{to}: {asm}{bt}");
    }
    // With --key-file and a link that resolves: the step resolves it.  One
    // the restored tree doesn't have after all gets no keyslot and a
    // warning once --key-file's key opens the container (as the note for
    // a link the dump found), else fails the step, nothing changed
    // (keylink's `scripts_under_sh`; the plan's own step under sh, with
    // crypttab's key-slot= too: load's `a_key_file_key_step_under_sh`).
    let (_, problems, _, _, bt) = plan(
        "/etc/keys/root.key",
        "luks",
        Some("/root/disk.key"),
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(problems.is_empty(), "{problems:?}");
    let af = super::given_add_failed("/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/etc/keys/root.key");
    assert!(
        bt.contains(&format!("sh -c '{}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 \"$k\" || {af} ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac{}'\n", super::key_or_fail_kept("/etc/keys/root.key", "cryptdata", "/dev/vdb3", crate::keylink::Kept::Given("/root/disk-passphrase", None, Some("/run/bko-holt/keys/cryptdata"))), super::given_temp_removal(&format!("{RUN_DIR}/keys/cryptdata"), "/root/disk-passphrase", "cryptdata", "/dev/vdb3", "/etc/keys/root.key", "", ""))),
        "{bt}"
    );
}

/// A dump that finds crypttab's key file in slot 1 of a LUKS1 container
/// (`luks1_header`: 1000000 iterations there, 7598376 in the passphrase's
/// slot 0), and its restore: slot 1 again, at its own iterations; the
/// passphrase's as before.  With the key file gone, nothing is tried and
/// the plan is an older dump's.
#[test]
fn a_dump_records_crypttabs_key_file_and_load_puts_it_back() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let on = if cfg!(target_os = "linux") { "/proc/PID/fd/N" } else { "/dev/vda3" };
    let test = format!("cryptsetup open --test-passphrase --verbose --key-file=/etc/keys/root.key {on}");
    let run_with = |there: bool| {
        let t = elementary_with(true, true);
        t.file("/etc/crypttab", "cryptdata UUID=e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a /etc/keys/root.key luks\n");
        if there {
            t.file("/etc/keys/root.key", vec![7u8; 64]);
        }
        let r = FakeRunner::default().with(&test, "Key slot 1 unlocked.\nCommand successful.\n");
        let calls = r.calls.clone();
        let v = run(&t, true, r);
        let tried = calls.borrow().iter().filter(|c| **c == test).count();
        let rec = v.at(&["storage", "disks", "0", "partitions", "2", "content", "crypttab_key_file"]).map(Value::compact);
        let l = Layout::from_json(v).unwrap();
        let args = ["l.json", "--key-file", "cryptdata=/root/disk-passphrase"].map(String::from);
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
            unreachable!()
        };
        let b = commands::build(&l, &o, &Mapping { pairs: vec![("vda".into(), "vdb".into())], ..Mapping::default() });
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        (tried, rec, plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)))
    };
    let (tried, rec, asm, boot) = run_with(true);
    assert_eq!((tried, rec.as_deref()), (1, Some(r#"{"key_file":"/etc/keys/root.key","slot":1,"iterations":1000000}"#)));
    let add = "cryptsetup luksAddKey --key-file=/root/disk-passphrase";
    assert!(boot.contains(&format!("{add} --pbkdf-force-iterations=1000000 --key-slot=1 /dev/vdb3 ")), "{boot}");
    let (tried, rec, asm0, boot0) = run_with(false);
    assert_eq!((tried, rec), (0, None));
    assert_eq!(asm, asm0);
    assert!(boot0.contains(&format!("{add} /dev/vdb3 ")), "{boot0}");
}
