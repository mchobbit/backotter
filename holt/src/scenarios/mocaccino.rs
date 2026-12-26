//! `MocaccinoOS` 26.12 KDE (docs/design/mocaccino.md, "bko-holt"): its
//! Calamares install in small, as the QEMU rehearsal found it (2026-12-12):
//! GPT, the ESP at /boot/efi, a LUKS1 root (`luks-UUID`, the passphrase in
//! slot 0, /crypto_keyfile.bin in slot 1) holding ext4 / with /boot in it,
//! /swapfile; crypttab's key field `none`; calamares-luks.conf's
//! `install_items+=" /etc/crypttab /crypto_keyfile.bin "`; GRUB with
//! `GRUB_ENABLE_CRYPTODISK=y` and `rd.luks.uuid=`, in `EFI/Mocaccino_Linux`
//! with its copy at EFI/boot/bootx64.efi and the NVRAM entry
//! `Mocaccino_Linux`; mocaccino-dracut's
//! /boot/initramfs-vanilla-x86_64-K beside /boot/kernel-vanilla-x86_64-K;
//! /etc/gentoo-release beside os-release's `ID=mocaccinoos`; luet's packages.
//! (The os-release's other lines, grub.cfg's text and the luet versions are
//! modelled, not copied from the ISO.)

use super::{arr, efi_load_option, luks1_header, plan_text_of, put, run, s};
use crate::json::Value;
use crate::load::commands::{Built, MOCACCINO_DRACUT};
use crate::load::{Parsed, RUN_DIR, Stage, commands, layout::Layout, shell_quote, target::Mapping};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;
use std::path::Path;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const ESP_PART: &str = "40c0ffee-0000-4000-8000-000000000001";
const ESP_ID: &str = "40C0-0001";
/// The LUKS1 root's UUID (`rd.luks.uuid=`, crypttab's `luks-UUID`).
const LUKS: &str = "40c0ffee-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
/// ext::sample's UUID: the root's.
const ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
/// The kernel by its /boot name (kernel-vanilla-x86_64-K) and K, `uname -r`.
const KNAME: &str = "vanilla-x86_64-6.18.65-mocaccino";
const KV: &str = "6.18.65-mocaccino";
/// The ISO's os-release: NAME and ID as the rehearsal read them, no
/// `VERSION_ID` (rolling).
const OS_RELEASE: &str = "NAME=\"MocaccinoOS\"\nID=mocaccinoos\nPRETTY_NAME=\"MocaccinoOS\"\nANSI_COLOR=\"1;34\"\nHOME_URL=\"https://www.mocaccino.org/\"\nCPE_NAME=\"cpe:/o:mocaccino:mocaccinoos:rolling\"\n";
/// What `luet search --installed --quiet .` prints (some of it).
const LUET: &str = "apps/grub-2.12+5\nlayers/system-x-20261201\nsys-kernel/dracut-112+1\nkernel/vanilla-full-6.18.65\nsystem/luet-0.36.4\nutils/mocaccino-dracut-0.3.2\nsys-fs/cryptsetup-2.8.1\nINFO: no repositories loaded\n";

fn mapper() -> String {
    format!("luks-{LUKS}")
}

/// The install, the key file there when KEYFILE.
fn mocaccino(keyfile: bool) -> Tree {
    mocaccino_with(keyfile, false)
}

/// A second LUKS1 container (`TWO`, vda3, open as `luks-TWO`, a FAT
/// inside), crypttab's key field `none` and an `rd.luks.uuid=` of its own.
const TWO: &str = "40c0ffee-7c1b-4e5d-8b3f-9a8b7c6d5e4f";

/// The install, the key file there when KEYFILE, and with SECOND a second
/// container (`TWO`) the boot entries name too.
#[allow(clippy::too_many_lines)]
fn mocaccino_with(keyfile: bool, second: bool) -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new(match (keyfile, second) {
        (_, true) => "scn-mocaccino-two",
        (true, false) => "scn-mocaccino",
        (false, false) => "scn-mocaccino-nokey",
    });
    let root_end: u64 = if second { 169_999 } else { 204_766 };
    let m = mapper();
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "40c0ffee-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PART, 2048, 73727, 0, ""),
                (LINUX, "40c0ffee-0000-4000-8000-000000000002", 73728, root_end, 0, ""),
            ]
            .into_iter()
            .chain(second.then_some((LINUX, "40c0ffee-0000-4000-8000-000000000003", 170_000, 204_766, 0, "")))
            .collect(),
        },
    );
    if second {
        put(&mut img, 170_000, &luks1_header(TWO));
    }
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x40c0_0001, ""));
    put(&mut img, 73728, &luks1_header(LUKS));
    let root_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    let hex = LUKS.replace('-', "");
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let grub = vec![2u8; 400];
    let cmdline = if second {
        format!("quiet rd.luks.uuid={LUKS} rd.luks.uuid={TWO} splash rd.udev.log-priority=3")
    } else {
        format!("quiet rd.luks.uuid={LUKS} splash rd.udev.log-priority=3")
    };
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, root_end + 1 - 73728, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../vda1")
        .disk("dm-0", "253:0", &root_fs, 512)
        .file("/sys/block/dm-0/dm/name", format!("{m}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS1-{hex}-{m}\n"))
        .file("/sys/block/dm-0/slaves/vda2", "")
        .file("/sys/block/vda/vda2/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{m}"), "../dm-0")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option("Mocaccino_Linux", 1, 2048, 71680, ESP_PART, "\\EFI\\Mocaccino_Linux\\grubx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            format!("26 1 253:0 / / rw,relatime shared:1 - ext4 /dev/mapper/{m} rw\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022,dmask=0022\n"),
        )
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/swapfile                               file\t\t524284\t\t0\t\t-2\n")
        .file(
            "/etc/fstab",
            format!("# /etc/fstab: static file system information.\nUUID={ESP_ID}  /boot/efi  vfat  defaults  0  2\n/dev/mapper/{m}  /  ext4  defaults  0  1\n/swapfile  swap  swap  defaults  0  0\n"),
        )
        .file("/etc/crypttab", format!("# <name>               <device>                         <password> <options>\n{m} UUID={LUKS} none luks\n"))
        .file("/etc/dracut.conf.d/calamares-luks.conf", "# Configuration file automatically written by the Calamares system installer\n# (This file is written once at install time and should be safe to edit.)\n# Enables support for LUKS full disk encryption with single sign on from GRUB.\n\n# force installing /etc/crypttab even if hostonly=\"no\", install the keyfile\ninstall_items+=\" /etc/crypttab /crypto_keyfile.bin \"\n")
        .file("/etc/dracut.conf.d/99-mocaccino.conf", "omit_dracutmodules+=\" fcoe \"\n")
        .file("/etc/os-release", OS_RELEASE)
        .file("/etc/gentoo-release", "Gentoo Base System release 2.18\n")
        .file("/usr/bin/mocaccino-dracut", "#!/bin/sh\n")
        .file("/usr/bin/luet", "")
        .file("/etc/luet/luet.yaml", "general:\n  debug: false\nsystem:\n  rootfs: /\n  database_path: \"/var/luet/db\"\n  database_engine: \"boltdb\"\n")
        .file("/var/luet/db/luet.db", "bolt")
        .file(&format!("/boot/kernel-{KNAME}"), vec![b'k'; 30])
        .file(&format!("/boot/initramfs-{KNAME}"), vec![b'i'; 20])
        .symlink("/boot/bzImage", &format!("kernel-{KNAME}"))
        .symlink("/boot/Initrd", &format!("initramfs-{KNAME}"))
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("insmod part_gpt\ninsmod cryptodisk\ninsmod luks\ncryptomount -u {hex}\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {ROOT}\nmenuentry 'Mocaccino Linux' {{\n\tlinux\t/boot/kernel-{KNAME} root=UUID={ROOT} ro {cmdline}\n\tinitrd\t/boot/initramfs-{KNAME}\n}}\n"),
        )
        .file("/etc/default/grub", format!("GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR='Mocaccino Linux'\nGRUB_CMDLINE_LINUX_DEFAULT='{cmdline}'\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_ENABLE_CRYPTODISK=y\n"))
        .file("/boot/efi/EFI/Mocaccino_Linux/grubx64.efi", &grub)
        .file("/boot/efi/EFI/boot/bootx64.efi", &grub)
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "thinkpad\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/kernel-{KNAME} root=UUID={ROOT} ro {cmdline}\n"));
    if keyfile {
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
    }
    if second {
        let m2 = format!("luks-{TWO}");
        t.partition("vda", "vda3", "254:3", 3, 170_000, 204_767 - 170_000, &img)
            .disk("dm-1", "253:1", &fat::sample::fat32(32768, 0x40c0_0002, ""), 512)
            .file("/sys/block/dm-1/dm/name", format!("{m2}\n"))
            .file("/sys/block/dm-1/dm/uuid", format!("CRYPT-LUKS1-{}-{m2}\n", TWO.replace('-', "")))
            .file("/sys/block/dm-1/slaves/vda3", "")
            .file("/sys/block/vda/vda3/holders/dm-1", "")
            .symlink(&format!("/dev/mapper/{m2}"), "../dm-1")
            .file("/etc/crypttab", format!("{m} UUID={LUKS} none luks\n{m2} UUID={TWO} none luks\n"));
    }
    t
}

/// luet's database's private copy (`luet_packages`) in T, as luet is
/// pointed at it.
fn luet_copy(t: &Tree) -> String {
    t.p(&format!("/run/bko-holt/luet-db.{}", std::process::id())).display().to_string()
}

/// luet's command line as `luet_packages` runs it, on the copy in T (its
/// `--logfile ""` the empty word between two spaces).
fn luet_cmd(t: &Tree) -> String {
    format!("luet search --installed --quiet --logfile  --system-dbpath {} --system-target / .", luet_copy(t))
}

/// luet's listing (of its database's copy), and the key file opening the
/// LUKS1 root (vda2), as `cryptsetup open --test-passphrase --verbose`
/// says: slot 1, as the rehearsal's header has it.  The dump's one test of
/// the key file there (`crate::lukskeys::test_key`): its record
/// (`content.key_files`, Linux Lite's) and `dracut_key.opens` both read it.
fn runner(t: &Tree) -> FakeRunner {
    FakeRunner::default()
        .with(&luet_cmd(t), LUET)
        .with(KEY_FILES_TEST, "Key slot 1 unlocked.\nCommand successful.\n")
}

/// `crate::lukskeys::test_key`'s read-only test of `/crypto_keyfile.bin` on
/// the root's LUKS1 device.
const KEY_FILES_TEST: &str = if cfg!(target_os = "linux") {
    "cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin /proc/PID/fd/N"
} else {
    KEY_FILES_TEST_SOURCE
};

/// It on the source's own device: where no copy could be made, or
/// cryptsetup failed on the copy.
const KEY_FILES_TEST_SOURCE: &str = "cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin /dev/vda2";

/// The same test on the second container's device (vda3).
const KEY_FILES_TEST_TWO: &str = if cfg!(target_os = "linux") {
    KEY_FILES_TEST
} else {
    "cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin /dev/vda3"
};

/// The cryptsetup commands a dump ran, from CALLS.
fn cryptsetup_calls(calls: &std::rc::Rc<std::cell::RefCell<Vec<String>>>) -> Vec<String> {
    calls.borrow().iter().filter(|c| c.starts_with("cryptsetup ")).cloned().collect()
}

/// The path of the root's LUKS content (vda2's) in a dump.
const LUKS_CONTENT: [&str; 6] = ["storage", "disks", "0", "partitions", "1", "content"];

/// V as a dump made before `content.key_files` (os/mocaccino's own
/// bko-holt, approved 2026-12-12): `dracut_key` alone says the key file's
/// keyslot.
fn without_key_files(v: &Value) -> Value {
    without_in(v, &LUKS_CONTENT, "key_files")
}

/// The plan of dump V, vda going to vdb, with EXTRA arguments.
fn plan(v: &Value, extra: &[&str]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = ["l.json"].iter().chain(extra).map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

/// V without FIELD in the object at PATH.
pub(super) fn without_in(v: &Value, path: &[&str], field: &str) -> Value {
    let mut v = v.clone();
    if let Some(Value::Obj(x)) = v.at_mut(path) {
        x.retain(|(k, _)| k != field);
    }
    v
}

/// The `luet search --installed --quiet` line split as Portage's PF is.
#[test]
fn luet_lines() {
    use crate::boot::split_luet;
    assert_eq!(split_luet("apps/grub-2.12+5"), Some(("grub", "2.12+5")));
    assert_eq!(split_luet("kernel/mocaccino-lts-initramfs-6.12.1"), Some(("mocaccino-lts-initramfs", "6.12.1")));
    assert_eq!(split_luet("layers/system-x-20261201"), Some(("system-x", "20261201")));
    assert_eq!(split_luet("dev-lang/python-3.12.1-r2"), Some(("python", "3.12.1-r2")));
    for bad in ["", "grub-2.12", "apps/grub", "apps/-1.0", "/grub-1.0", "INFO: no repositories loaded", "a b/c-1"] {
        assert_eq!(split_luet(bad), None, "{bad}");
    }
}

/// os-release's `ID=mocaccinoos` is supported, with no `VERSION_ID` or any;
/// its /etc/gentoo-release doesn't make it Gentoo (Portage's packages,
/// installkernel's generator), and Gentoo is still Gentoo.
#[test]
fn mocaccino_is_its_own_os() {
    use crate::osrel::{check_supported, parse, supported};
    assert!(check_supported(Some(&parse(OS_RELEASE))).is_ok());
    assert!(supported("mocaccinoos", ""));
    assert!(supported("mocaccinoos", "26.12"));
    // Named in the supported list (as a member: the list's order and
    // neighbours are no OS branch's to pin, docs/os-branches.md).
    assert!(crate::osrel::SUPPORTED.iter().any(|s| s.2 == "MocaccinoOS"));
    assert!(crate::osrel::supported_names().contains("MocaccinoOS"));
    // Not by Gentoo's row, nor Gentoo by its.
    assert!(check_supported(Some(&parse("NAME=\"Mocaccino\"\nID=mocaccino\n"))).is_err());
    let t = mocaccino(true);
    let sys = crate::sys::Sys::new(t.root(), Box::new(runner(&t)), true);
    assert!(crate::boot::is_mocaccino(&sys));
    assert!(!crate::boot::is_gentoo(&sys));
    t.file("/etc/os-release", "NAME='Gentoo'\nID='gentoo'\nVERSION_ID='2.18'\n");
    let sys = crate::sys::Sys::new(t.root(), Box::new(runner(&t)), true);
    assert!(!crate::boot::is_mocaccino(&sys));
    assert!(crate::boot::is_gentoo(&sys));
}

/// `MocaccinoOS` read back: its own os id, luet's packages, dracut as the
/// generator with mocaccino-dracut there and no Gentoo fields,
/// `install_items`' key file for the `rd.luks.uuid=` container, the kernel
/// by its /boot name, GRUB in `EFI/Mocaccino_Linux` with its fallback copy,
/// the LUKS1 header's two keyslots.
///
/// Planned: the container made again with its UUID (GRUB's `cryptomount
/// -u` and `rd.luks.uuid=` stay true) by a temporary key and a new
/// passphrase beside it; boot adds the restored /crypto_keyfile.bin's
/// keyslot (as the source had: passphrase and key file) and takes the
/// temporary key away, then mocaccino-dracut remakes the image under its
/// own name (`MOCACCINO_DRACUT`, checking crypt, crypttab and the key file
/// after), grub-install writes `EFI/Mocaccino_Linux` again with no NVRAM
/// write, the fallback copy is renewed, grub-mkconfig with os-prober off,
/// and the `Mocaccino_Linux` entry is made.
#[test]
fn mocaccino_guest() {
    let t = mocaccino(true);
    let v = run(&t, true, runner(&t));
    // luet read its database's copy, which is gone; the source's is as it was.
    assert!(!Path::new(&luet_copy(&t)).exists());
    assert_eq!(std::fs::read(t.p("/var/luet/db/luet.db")).unwrap(), b"bolt");
    assert_eq!(s(&v, &["os", "id"]), "mocaccinoos");
    assert!(v.at(&["os", "version_id"]).is_none_or(Value::is_null), "{}", v.at(&["os"]).unwrap().compact());
    assert_eq!(s(&v, &["boot", "packages", "dracut"]), "112+1");
    assert_eq!(s(&v, &["boot", "packages", "grub"]), "2.12+5");
    assert_eq!(s(&v, &["boot", "packages", "cryptsetup"]), "2.8.1");
    let i = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(i, &["generator"]), "dracut");
    assert_eq!(i.get("mocaccino_dracut"), Some(&Value::Bool(true)));
    for gentoo in ["installkernel", "evidence", "lib_modules_initrd"] {
        assert!(i.get(gentoo).is_none(), "{gentoo}: {}", i.compact());
    }
    assert!(i.get("encrypt_key").is_none());
    assert_eq!(
        i.get("dracut_key").map(Value::compact).as_deref(),
        Some(format!(r#"{{"file":"/crypto_keyfile.bin","present":true,"luks_uuid":["{LUKS}"],"opens":{{"{LUKS}":true}}}}"#).as_str())
    );
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(kernels.len(), 1, "{}", v.at(&["boot", "kernels"]).unwrap().compact());
    assert_eq!(s(&kernels[0], &["version"]), KNAME);
    assert_eq!(kernels[0].get("initrd_bytes").and_then(Value::as_u64), Some(20));
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(s(&v, &["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"]), "y");
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let files: Vec<(&str, Option<&str>)> = arr(esp, &["contents", "files"])
        .iter()
        .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
        .collect();
    assert!(files.contains(&("EFI/boot/bootx64.efi", Some("EFI/Mocaccino_Linux/grubx64.efi"))), "{files:?}");
    let luks = v.at(&["storage", "disks", "0", "partitions", "1", "content"]).unwrap();
    assert_eq!((s(luks, &["type"]), s(luks, &["version"]), s(luks, &["uuid"])), ("crypto_LUKS", "1", LUKS));
    assert_eq!(luks.get("keyslots_active").and_then(Value::as_u64), Some(2));
    // Linux Lite's record too: the same file, its slot and iterations.
    assert_eq!(
        luks.get("key_files").map(Value::compact).as_deref(),
        Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":1,"iterations":1000000}]"#)
    );
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    // The plan of a dump without that record (os/mocaccino's own, as
    // approved 2026-12-12): `dracut_key`'s path alone, cryptsetup's own
    // slots and cost.  With the record: mocaccino_key_files_one_slot.
    let v = without_key_files(&v);
    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = mapper();
    let keys: Vec<(String, &str, bool)> = b.keys.iter().map(|k| (k.names[0].clone(), k.unlock, k.given)).collect();
    assert_eq!(keys, [(m.clone(), "passphrase", false)]);
    let tmp = format!("{RUN_DIR}/keys/{m}");
    let asm = plan_text_of(b.stage(Stage::Assemble));
    assert!(
        asm.contains(&format!("# {m}: the source had a keyslot of the key file /crypto_keyfile.bin, which dracut's install_items carries into the initramfs; until that's restored, a temporary key, and a new passphrase beside it\ndd if=/dev/urandom of={tmp} bs=64 count=1 status=none\n")),
        "{asm}"
    );
    assert!(asm.contains(&format!(" --uuid={LUKS} --key-file={tmp} /dev/vdb2\n")), "{asm}");
    assert!(
        asm.contains(&format!("# {m}: crypttab gives it no key file, and dracut's install_items carries /crypto_keyfile.bin, whose keyslot the source had: asks for the new passphrase, a keyslot beside the key file's, as the source had\ncryptsetup luksAddKey --key-file={tmp} ")),
        "{asm}"
    );
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    // No slot named, no cost from a record: luksFormat's slot 0 for the
    // temporary key, the passphrase in the next free one.
    assert!(asm.contains(&format!("cryptsetup luksAddKey --key-file={tmp} --pbkdf-force-iterations=7598376 /dev/vdb2\n")), "{asm}");
    assert!(!asm.contains("--key-slot="), "{asm}");
    let bt = plan_text_of(b.stage(Stage::Boot));
    let add = bt
        .find(&format!("# {m}: the restored key file /crypto_keyfile.bin (dracut's install_items, which carries it into the initramfs), a keyslot beside the new passphrase (unless it opens /dev/vdb2 already), added with the temporary key, which is then removed"))
        .expect(&bt);
    // One command adds it, in the lowest free slot (no --key-slot).
    let adds: Vec<&str> = bt.lines().filter(|l| !l.starts_with('#') && l.contains("luksAddKey")).collect();
    assert_eq!(adds.len(), 1, "{bt}");
    assert!(adds[0].contains(&format!("then cryptsetup luksAddKey --key-file={tmp} /dev/vdb2 \"$k\"; else cryptsetup luksAddKey /dev/vdb2 \"$k\"; fi")), "{bt}");
    assert!(!adds[0].contains("luksAddKey --key-slot="), "{bt}");
    assert!(bt.contains(&format!("cryptsetup luksRemoveKey /dev/vdb2 {tmp}")), "{bt}");
    let dracut = bt
        .find(&format!("chroot /mnt/bko-target sh -c {} sh /etc/crypttab /crypto_keyfile.bin\n", shell_quote(MOCACCINO_DRACUT)))
        .expect(&bt);
    assert!(bt.contains(&format!("# MocaccinoOS: /boot/initramfs-{KNAME} remade by mocaccino-dracut --rebuild-all (each kernel with an image, under its own type; none made for a kernel without one)")), "{bt}");
    assert!(!bt.contains("--force"), "{bt}");
    let g = bt
        .find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=Mocaccino_Linux --no-nvram\n")
        .expect(&bt);
    let fb = bt
        .find("cp /mnt/bko-target/boot/efi/EFI/Mocaccino_Linux/grubx64.efi /mnt/bko-target/boot/efi/")
        .expect(&bt);
    let cfg = bt.find("grub-mkconfig -o /boot/grub/grub.cfg").expect(&bt);
    let nvram = bt
        .find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label Mocaccino_Linux --loader '\\EFI\\Mocaccino_Linux\\grubx64.efi'\n")
        .expect(&bt);
    assert!(add < dracut && dracut < g && g < fb && fb < cfg && cfg < nvram, "{bt}");
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    // Not Gentoo's or plain dracut's image name, nor its tools.
    assert!(!bt.contains(&format!("initramfs-{KV}.img")) && !bt.contains("dracut --force") && !bt.contains("dracut --regenerate-all"), "{bt}");
    assert!(!bt.contains("i386-pc") && !bt.contains("--removable"), "{bt}");
    assert!(b.notes.iter().any(|n| n.starts_with("MocaccinoOS: the initramfs is remade by its own mocaccino-dracut")), "{:?}", b.notes);

    // --key-file: its keyslot stays, the key file joins it, nothing asks.
    let b = plan(&v, &["--key-file", &format!("{m}=/root/disk-passphrase")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !asm.contains(&format!("of={tmp} ")), "{asm}");
    assert!(bt.contains(&format!("# {m}: the restored key file /crypto_keyfile.bin (dracut's install_items, which carries it into the initramfs), a keyslot beside --key-file's")), "{bt}");
    assert!(bt.contains("cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb2 \"$k\""), "{bt}");
}

/// A dump with both records of the key file's keyslot (merge of
/// os/linuxlite's fix, 2026-12-20): `dracut_key` (os/mocaccino's: dracut's
/// `install_items` carries /crypto_keyfile.bin, and it opened the root's
/// container) and `content.key_files` (Linux Lite's: it opened slot 1, at
/// 1000000 iterations).  One key file, one keyslot: `untabbed_key` takes
/// dracut's file with the record's slot and cost, so luksFormat's
/// temporary key goes to slot 7, the new passphrase to slot 0 (at slot
/// 0's cost), and boot adds the key file once, in slot 1 at the source's
/// iterations, then removes the temporary key.  With --key-file, its key
/// in slot 0 and the key file in slot 1 the same way.  A `dracut_key`
/// that doesn't apply (no `opens`) leaves the record's own path: still one
/// keyslot, in slot 1.
#[test]
fn mocaccino_key_files_one_slot() {
    let m = mapper();
    let tmp = format!("{RUN_DIR}/keys/{m}");
    let t = mocaccino(true);
    let v = run(&t, true, runner(&t));
    assert_eq!(v.at(&["boot", "initramfs", "dracut_key", "opens"]).map(Value::compact), Some(format!(r#"{{"{LUKS}":true}}"#)));
    assert!(v.at(&LUKS_CONTENT).and_then(|c| c.get("key_files")).is_some());
    let adds = |bt: &str| -> Vec<String> { bt.lines().filter(|l| !l.starts_with('#') && l.contains("luksAddKey")).map(str::to_string).collect() };

    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let keys: Vec<(String, &str, bool)> = b.keys.iter().map(|k| (k.names[0].clone(), k.unlock, k.given)).collect();
    assert_eq!(keys, [(m.clone(), "passphrase", false)]);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(
        asm.contains(&format!("# {m}: the source had a keyslot of the key file /crypto_keyfile.bin, which dracut's install_items carries into the initramfs; until that's restored, a temporary key, and a new passphrase beside it\ndd if=/dev/urandom of={tmp} bs=64 count=1 status=none\n")),
        "{asm}"
    );
    assert!(asm.contains(&format!(" --uuid={LUKS} --key-slot=7 --key-file={tmp} /dev/vdb2\n")), "{asm}");
    assert!(
        asm.contains(&format!("# {m}: crypttab gives it no key file, and dracut's install_items carries /crypto_keyfile.bin, whose keyslot the source had: asks for the new passphrase, a keyslot beside the key file's, as the source had\ncryptsetup luksAddKey --key-file={tmp} --key-slot=0 --pbkdf-force-iterations=7598376 /dev/vdb2\n")),
        "{asm}"
    );
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    // Boot: one command adds the key file, in the source's slot at its
    // iterations (each branch: with the temporary key, or the passphrase
    // asked for), then the temporary key goes.
    assert!(bt.contains(&format!("# {m}: the restored key file /crypto_keyfile.bin (dracut's install_items, which carries it into the initramfs), a keyslot beside the new passphrase (unless it opens /dev/vdb2 already), added with the temporary key, which is then removed")), "{bt}");
    let a = adds(&bt);
    assert_eq!(a.len(), 1, "{bt}");
    assert!(
        a[0].contains(&format!("then cryptsetup luksAddKey --key-file={tmp} --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb2 \"$k\"; else cryptsetup luksAddKey --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb2 \"$k\"; fi")),
        "{bt}"
    );
    assert_eq!(a[0].matches("luksAddKey").count(), 2, "{bt}");
    assert!(bt.contains(&format!("cryptsetup luksRemoveKey /dev/vdb2 {tmp}")), "{bt}");
    assert!(!b.notes.iter().any(|n| n.contains("one key file per container") || n.contains("isn't among the key files")), "{:?}", b.notes);

    // --key-file: its key in slot 0 (luksFormat's own), nothing asked,
    // the key file in slot 1 at its iterations.
    let b = plan(&v, &["--key-file", &format!("{m}=/root/disk-passphrase")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !asm.contains("--key-slot="), "{asm}");
    let a = adds(&bt);
    assert_eq!(a.len(), 1, "{bt}");
    assert!(a[0].contains(&format!("cryptsetup luksAddKey --key-file=/root/disk-passphrase --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb2 \"$k\"")), "{bt}");
    assert!(bt.contains(&format!("# {m}: the restored key file /crypto_keyfile.bin (dracut's install_items, which carries it into the initramfs), a keyslot beside --key-file's")), "{bt}");

    // `dracut_key` without `opens` (it gives a note): the record's own
    // path, one keyslot still, in slot 1.
    let b = plan(&without_in(&v, &["boot", "initramfs", "dracut_key"], "opens"), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    assert!(asm.contains(&format!("cryptsetup luksAddKey --key-file={tmp} --key-slot=0 --pbkdf-force-iterations=7598376 /dev/vdb2\n")), "{asm}");
    let a = adds(&bt);
    assert_eq!(a.len(), 1, "{bt}");
    assert!(a[0].contains(&format!("cryptsetup luksAddKey --key-file={tmp} --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb2 \"$k\"")), "{bt}");
    assert!(bt.contains(&format!("# {m}: the restored key file /crypto_keyfile.bin (which opened the source's key slot 1 though crypttab doesn't name it, as the dump found)")), "{bt}");
}

/// The key file's keyslot, and the image step, where the record differs:
/// an older dump without `dracut_key` (the passphrase alone, as before),
/// a key file missing at the dump (a note, nothing added, and the image
/// check leaves it out), a key file that didn't open the container or a
/// dump that didn't try (a note, nothing added: no keyslot count stands
/// in for the evidence), crypttab naming the key file (crypttab's, the
/// field changes nothing), a key path the image check can't take, and a
/// dump with no mocaccino-dracut or no image (a plan problem).  As Gentoo
/// (os-release's ID=gentoo), the same disk is Gentoo's: installkernel's
/// name, no mocaccino-dracut.
#[test]
fn mocaccino_key_slot_and_image_cases() {
    let m = mapper();
    let tmp = format!("{RUN_DIR}/keys/{m}");
    let t = mocaccino(true);
    let v = run(&t, true, runner(&t));
    // os/mocaccino's cases are of `dracut_key`'s path: dumps without Linux
    // Lite's record (`content.key_files`), which mocaccino_key_files_one_slot
    // covers.
    let v = without_key_files(&v);
    let without = |v: &Value, field: &str| without_in(v, &["boot", "initramfs"], field);
    // An older dump: no keyslot of the key file, the passphrase only.
    let b = plan(&without(&v, "dracut_key"), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(asm.contains("asks for the new passphrase\ncryptsetup luksFormat"), "{asm}");
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey") && !asm.contains(&format!("of={tmp} ")), "{asm}{bt}");
    // The image step's checks then leave the key file out.
    assert!(bt.contains(&format!("sh -c {} sh /etc/crypttab\n", shell_quote(MOCACCINO_DRACUT))), "{bt}");
    // The key file missing at the dump.
    let t = mocaccino(false);
    let nokey = run(&t, true, runner(&t));
    assert!(nokey.at(&["boot", "initramfs", "dracut_key", "opens"]).is_none());
    assert_eq!(nokey.at(&["boot", "initramfs", "dracut_key", "present"]), Some(&Value::Bool(false)));
    let b = plan(&nokey, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    let want = format!("{m}: dracut's install_items names /crypto_keyfile.bin, but there was no such file when the dump was made: no keyslot of it is added");
    assert!(b.notes.contains(&want), "{:?}", b.notes);
    // Nor is it in the image check: the restore has no such file.
    assert!(bt.contains(&format!("sh -c {} sh /etc/crypttab\n", shell_quote(MOCACCINO_DRACUT))), "{bt}");
    // The key file didn't open the container when the dump tried it (two
    // keyslots in the header all the same): nothing added, a note.
    let t = mocaccino(true);
    let r = FakeRunner::default().with(&luet_cmd(&t), LUET).exits(KEY_FILES_TEST, 2);
    let no = run(&t, true, r);
    assert_eq!(no.at(&["boot", "initramfs", "dracut_key", "opens"]).map(Value::compact), Some(format!(r#"{{"{LUKS}":false}}"#)));
    assert_eq!(no.at(&["storage", "disks", "0", "partitions", "1", "content", "keyslots_active"]).and_then(Value::as_u64), Some(2));
    let b = plan(&no, &[]);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    let want = format!("{m}: dracut's install_items carries /crypto_keyfile.bin, but it didn't open the source's container when the dump tried it (cryptsetup open --test-passphrase), so the key file had no keyslot there: no keyslot of it is added");
    assert!(b.notes.contains(&want), "{:?}", b.notes);
    // A dump that didn't try (made before `opens`, or without root): the
    // conservative way, a note and nothing added, two keyslots or not.
    let b = plan(&without_in(&v, &["boot", "initramfs", "dracut_key"], "opens"), &[]);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    let want = format!("{m}: dracut's install_items carries /crypto_keyfile.bin, but the dump didn't try whether it opens the source's container (a dump made before it did, or without root or cryptsetup): no keyslot of it is added, as the source may have had none");
    assert!(b.notes.contains(&want), "{:?}", b.notes);
    let t = mocaccino(true);
    let unpriv = run(&t, false, runner(&t));
    assert!(unpriv.at(&["boot", "initramfs", "dracut_key", "opens"]).is_none(), "{}", unpriv.at(&["boot", "initramfs"]).unwrap().compact());
    // A key path with white space or glob bytes: the image check can't
    // take it, the plan says so.
    for bad in ["/crypto keyfile.bin", "/crypto*.bin", "/k[1].bin", "/a|b", "/a\\b"] {
        let mut k = v.clone();
        k.at_mut(&["boot", "initramfs", "dracut_key"]).unwrap().put("file", bad);
        let b = plan(&k, &[]);
        assert!(b.problems.iter().any(|p| p.starts_with("MocaccinoOS: the key file dracut's install_items carries") && p.contains("can't take as it is")), "{bad}: {:?}", b.problems);
    }
    // Another container's rd.luks.uuid=: not this one's.
    let mut other = v.clone();
    other.at_mut(&["boot", "initramfs", "dracut_key"]).unwrap().put("luks_uuid", Value::Arr(vec!["0ddc0ffe-0000-4000-8000-000000000001".into()]));
    let b = plan(&other, &[]);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(!b.notes.iter().any(|n| n.contains("install_items")), "{:?}", b.notes);
    // crypttab naming the key file: crypttab's (GRUB cryptodisk's), the
    // field changes nothing.  The record tries it once, for its keyslot
    // (`content.crypttab_key_file`), and `opens` doesn't: the container is
    // left out of it, load's crypttab steps cover it.
    let t = mocaccino(true);
    t.file("/etc/crypttab", format!("{m} UUID={LUKS} /crypto_keyfile.bin luks\n"));
    let r = runner(&t);
    let calls = r.calls.clone();
    let tab = run(&t, true, r);
    assert_eq!(cryptsetup_calls(&calls), [KEY_FILES_TEST]);
    assert_eq!(tab.at(&["boot", "initramfs", "dracut_key", "opens"]).map(Value::compact).as_deref(), Some("{}"));
    let c = tab.at(&LUKS_CONTENT).unwrap();
    assert!(c.get("key_files").is_none() && c.at(&["crypttab_key_file", "slot"]).and_then(Value::as_u64) == Some(1));
    let (a, b) = (plan(&tab, &[]), plan(&without(&tab, "dracut_key"), &[]));
    assert_eq!(plan_text_of(a.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Assemble)));
    assert!(!plan_text_of(a.stage(Stage::Boot)).contains("install_items"));
    // No mocaccino-dracut at the dump, or no image: refused at plan time.
    let mut gone = v.clone();
    gone.at_mut(&["boot", "initramfs"]).unwrap().put("mocaccino_dracut", false);
    let b = plan(&gone, &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("MocaccinoOS: the dump found no /usr/bin/mocaccino-dracut")), "{:?}", b.problems);
    let t = mocaccino(true);
    std::fs::remove_file(t.p(&format!("/boot/initramfs-{KNAME}"))).unwrap();
    std::fs::remove_file(t.p("/boot/Initrd")).unwrap();
    let b = plan(&run(&t, true, runner(&t)), &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("MocaccinoOS: no kernel in /boot")), "{:?}", b.problems);
    // The same disk saying ID=gentoo: Gentoo's arm (Portage, which it
    // hasn't), never mocaccino-dracut.
    let t = mocaccino(true);
    t.file("/etc/os-release", "NAME='Gentoo'\nID='gentoo'\nPRETTY_NAME='Gentoo Linux'\nVERSION_ID='2.18'\n");
    let g = run(&t, true, runner(&t));
    assert_eq!(s(&g, &["os", "id"]), "gentoo");
    assert!(g.at(&["boot", "initramfs", "mocaccino_dracut"]).is_none());
    assert!(g.at(&["boot", "packages", "grub"]).is_none());
    let bt = plan_text_of(plan(&g, &[]).stage(Stage::Boot));
    assert!(!bt.contains("mocaccino-dracut"), "{bt}");
}

/// crypttab naming the root by its device path, with a key file
/// (`cryptroot /dev/vda2 /etc/keys/root.key luks`), while it runs as
/// `luks-UUID`: not the line load takes for it (`Layout::crypttab_entry`:
/// the open name or `UUID=`), so load gives it no crypttab key and the
/// key file's keyslot comes from `dracut_key.opens`.  The dump reads
/// crypttab by load's rule there (`crate::load::layout::crypttab_line`):
/// the record (by the line's resolved device) tries nothing on vda2, but
/// `opens` does, once, and says true; the plan adds the key file's
/// keyslot in assemble (beside the new passphrase) and boot (the restored
/// file guarded as a recorded one is), with no note that the dump didn't
/// try.
#[test]
fn mocaccino_crypttab_by_path() {
    let m = mapper();
    let tmp = format!("{RUN_DIR}/keys/{m}");
    let t = mocaccino(true);
    t.file("/etc/crypttab", "cryptroot /dev/vda2 /etc/keys/root.key luks\n");
    let fake = runner(&t);
    let calls = fake.calls.clone();
    let v = run(&t, true, fake);
    assert_eq!(cryptsetup_calls(&calls), [KEY_FILES_TEST]);
    assert_eq!(v.at(&["boot", "initramfs", "dracut_key", "opens"]).map(Value::compact), Some(format!(r#"{{"{LUKS}":true}}"#)));
    assert!(v.at(&LUKS_CONTENT).and_then(|c| c.get("key_files")).is_none());
    let b = plan(&v, &[]);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(asm.contains(&format!(" --uuid={LUKS} --key-file={tmp} /dev/vdb2\n")), "{asm}");
    assert!(
        asm.contains(&format!("# {m}: crypttab gives it no key file, and dracut's install_items carries /crypto_keyfile.bin, whose keyslot the source had: asks for the new passphrase, a keyslot beside the key file's, as the source had\ncryptsetup luksAddKey --key-file={tmp} ")),
        "{asm}"
    );
    let adds: Vec<&str> = bt.lines().filter(|l| !l.starts_with('#') && l.contains("luksAddKey")).collect();
    assert_eq!(adds.len(), 1, "{bt}");
    assert!(adds[0].contains(&format!("then cryptsetup luksAddKey --key-file={tmp} /dev/vdb2 \"$k\"; else cryptsetup luksAddKey /dev/vdb2 \"$k\"; fi")), "{bt}");
    // Not recorded, but guarded all the same: added only as a regular
    // file of the restored tree, reached through no link (key-path's
    // --expect), a warning else.
    assert!(adds[0].contains("key-path /mnt/bko-target /crypto_keyfile.bin --expect /crypto_keyfile.bin --warn"), "{bt}");
    assert!(!b.notes.iter().any(|n| n.contains("didn't try")), "{:?}", b.notes);
}

/// dracut's key file not a plain file (a link, here an absolute one to
/// another file of the system): the dump tries it nowhere, as its record
/// doesn't (`crate::lukskeys::plain_file`): no cryptsetup run, `opens`
/// null with a warning saying why, no `content.key_files`; the plan adds
/// no keyslot of it and says the dump's answer isn't known.  And an
/// `opens` without the container (the dump didn't find its device): a
/// note saying so, not that the dump was older or without root.
#[test]
fn mocaccino_key_file_not_plain() {
    let m = mapper();
    let t = mocaccino(true);
    std::fs::remove_file(t.p("/crypto_keyfile.bin")).unwrap();
    t.file("/etc/keys/real.bin", vec![7u8; 2048])
        .symlink("/crypto_keyfile.bin", &t.p("/etc/keys/real.bin").display().to_string());
    let fake = runner(&t);
    let calls = fake.calls.clone();
    let v = run(&t, true, fake);
    assert!(cryptsetup_calls(&calls).is_empty(), "{:?}", calls.borrow());
    assert_eq!(v.at(&["boot", "initramfs", "dracut_key", "present"]), Some(&Value::Bool(true)));
    assert_eq!(v.at(&["boot", "initramfs", "dracut_key", "opens"]).map(Value::compact), Some(format!(r#"{{"{LUKS}":null}}"#)));
    assert!(arr(&v, &["warnings"]).iter().filter_map(Value::as_str).any(|w| w.contains("dracut's key file /crypto_keyfile.bin isn't a plain file")), "{:?}", v.at(&["warnings"]));
    assert!(v.at(&LUKS_CONTENT).and_then(|c| c.get("key_files")).is_none());
    let b = plan(&v, &[]);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    let want = format!("{m}: dracut's install_items carries /crypto_keyfile.bin, and the dump tried whether it opens the source's container (cryptsetup open --test-passphrase), but the answer isn't known (the dump's warnings say why): no keyslot of it is added, as the source may have had none");
    assert!(b.notes.contains(&want), "{:?}", b.notes);

    // `opens` without this container: its device wasn't found.
    let t = mocaccino(true);
    let mut v = run(&t, true, runner(&t));
    v = without_key_files(&v);
    v.at_mut(&["boot", "initramfs", "dracut_key"]).unwrap().put("opens", Value::Obj(Vec::new()));
    let b = plan(&v, &[]);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    let want = format!("{m}: dracut's install_items carries /crypto_keyfile.bin, but the dump didn't try whether it opens the source's container (it didn't find the container's device): no keyslot of it is added, as the source may have had none");
    assert!(b.notes.contains(&want), "{:?}", b.notes);
}

/// A second kernel in /boot without an image: the dump lists it with no
/// initrd, and the plan remakes only the image there is (mocaccino-dracut
/// without `--force`, which would make one for it: the script's check
/// after fails the step should any new /boot/initramfs-* appear,
/// `load::mocaccino`'s script test).
#[test]
fn mocaccino_kernel_without_image() {
    let t = mocaccino(true);
    let lts = "lts-x86_64-6.12.60-mocaccino";
    t.file(&format!("/boot/kernel-{lts}"), vec![b'k'; 30]).dir("/usr/lib/modules/6.12.60-mocaccino/kernel");
    let v = run(&t, true, runner(&t));
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(kernels.len(), 2, "{}", v.at(&["boot", "kernels"]).unwrap().compact());
    let k = kernels.iter().find(|k| k.get("version").and_then(Value::as_str) == Some(lts)).unwrap();
    assert!(k.get("initrd_bytes").is_none_or(Value::is_null), "{}", k.compact());
    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = plan_text_of(b.stage(Stage::Boot));
    assert!(bt.contains(&format!("# MocaccinoOS: /boot/initramfs-{KNAME} remade by mocaccino-dracut --rebuild-all (each kernel with an image, under its own type; none made for a kernel without one)")), "{bt}");
    assert!(!bt.contains(&format!("initramfs-{lts}")) && !bt.contains("initramfs-vanilla-x86_64-6.12.60") && !bt.contains("--force"), "{bt}");
    assert_eq!(bt.matches("\n# MocaccinoOS: /boot/initramfs-").count(), 1, "{bt}");
}

/// /etc/mocaccino-dracut.conf: the dump lists which of mocaccino-dracut's
/// variables it names; the plan refuses one that can move or rename the
/// images (or sources another file), notes dracut's arguments, and takes
/// a file of comments alone, or none, as no change.
#[test]
fn mocaccino_dracut_conf_cases() {
    let t = mocaccino(true);
    let v = run(&t, true, runner(&t));
    assert!(v.at(&["boot", "initramfs", "mocaccino_dracut_conf"]).is_none());
    for (conf, field, refused) in [
        ("# MOCACCINO_INITRD_DIR=/boot/x\n", "[]", false),
        ("MOCACCINO_INITRD_DIR=/boot/initrds\n", r#"["MOCACCINO_INITRD_DIR"]"#, true),
        ("export MOC_DEFAULT_KTYPE=lts  # LTS\n", r#"["MOC_DEFAULT_KTYPE"]"#, true),
        ("MOCACCINO_INITRD_SUFFIX=moc; MOC_ARCH=x86_64\n", r#"["MOCACCINO_INITRD_SUFFIX","MOC_ARCH"]"#, true),
        ("MOCACCINO_DRACUT_COMMON_ARGS=\"-H -q -f -o systemd\"\n", r#"["MOCACCINO_DRACUT_COMMON_ARGS"]"#, false),
        (". /etc/mocaccino-dracut.local\n", r#"["source"]"#, true),
        ("[ -f /x ] && source /x\n", r#"["source"]"#, true),
    ] {
        t.file("/etc/mocaccino-dracut.conf", conf);
        let v = run(&t, true, runner(&t));
        assert_eq!(v.at(&["boot", "initramfs", "mocaccino_dracut_conf"]).map(Value::compact).as_deref(), Some(field), "{conf}");
        let b = plan(&v, &[]);
        let bt = plan_text_of(b.stage(Stage::Boot));
        if refused {
            assert!(b.problems.iter().any(|p| p.starts_with("MocaccinoOS: /etc/mocaccino-dracut.conf sets ")), "{conf}: {:?}", b.problems);
            assert!(!bt.contains("mocaccino-dracut --rebuild-all"), "{bt}");
        } else {
            assert!(b.problems.is_empty(), "{conf}: {:?}", b.problems);
            assert!(bt.contains("mocaccino-dracut --rebuild-all"), "{bt}");
        }
        assert_eq!(b.notes.iter().any(|n| n.contains("sets MOCACCINO_DRACUT_COMMON_ARGS")), conf.starts_with("MOCACCINO_DRACUT_COMMON_ARGS"), "{:?}", b.notes);
    }
    // Unreadable at the dump: refused too.
    let mut u = v.clone();
    u.at_mut(&["boot", "initramfs"]).unwrap().put("mocaccino_dracut_conf", Value::Null);
    let b = plan(&u, &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("MocaccinoOS: the dump couldn't read /etc/mocaccino-dracut.conf")), "{:?}", b.problems);
}

/// Two containers under / (a btrfs over the root's container and a
/// second one, `TWO`), each named by an `rd.luks.uuid=`: dracut opens
/// both, so there is no one-container rule; each gets the key file's
/// keyslot back where the dump found the key file opens it, and a note
/// where it didn't.
#[test]
fn mocaccino_two_containers() {
    let t = mocaccino_with(true, true);
    let both = runner(&t).with(KEY_FILES_TEST_TWO, "Key slot 1 unlocked.\nCommand successful.\n");
    let calls = both.calls.clone();
    let v = run(&t, true, both);
    let k = v.at(&["boot", "initramfs", "dracut_key"]).unwrap();
    assert_eq!(k.get("luks_uuid").map(Value::compact), Some(format!(r#"["{LUKS}","{TWO}"]"#)));
    assert_eq!(k.get("opens").map(Value::compact), Some(format!(r#"{{"{LUKS}":true,"{TWO}":true}}"#)));
    // One test of the key file on each device, which the record and
    // `opens` share.
    assert_eq!(cryptsetup_calls(&calls), [KEY_FILES_TEST, KEY_FILES_TEST_TWO]);
    // The mixed case below: TWO's (vda3) record left out, as in a dump
    // whose `opens` came from a test of its own (os/mocaccino's before
    // 2026-12-20, when the record's test of vda3 had no answer).
    let v = without_in(&v, &["storage", "disks", "0", "partitions", "2", "content"], "key_files");
    let under_root = |v: &Value| {
        let mut w = v.clone();
        let root = w
            .at(&["storage", "mounts"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .find(|m| m.get("target").and_then(Value::as_str) == Some("/"))
            .and_then(|m| m.get("device").and_then(Value::as_str))
            .unwrap()
            .to_string();
        let fs = crate::json::parse(&format!(r#"{{"uuid": "5e5e5e5e-0000-4000-8000-000000000002", "devices": ["dm-1", "{root}"], "subvolumes": []}}"#)).unwrap();
        match w.at_mut(&["storage", "btrfs"]) {
            Some(Value::Arr(a)) => a.push(fs),
            _ => w.at_mut(&["storage"]).unwrap().put("btrfs", Value::Arr(vec![fs])),
        }
        w
    };
    let m = mapper();
    let m2 = format!("luks-{TWO}");
    let b = plan(&under_root(&v), &[]);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    for n in [&m, &m2] {
        assert!(asm.contains(&format!("# {n}: the source had a keyslot of the key file /crypto_keyfile.bin, which dracut's install_items carries into the initramfs; until that's restored, a temporary key, and a new passphrase beside it\n")), "{n}\n{asm}");
        assert!(bt.contains(&format!("# {n}: the restored key file /crypto_keyfile.bin (dracut's install_items, which carries it into the initramfs), a keyslot beside the new passphrase")), "{n}\n{bt}");
    }
    // The mixed case: the root's container (vdb2) has Linux Lite's record
    // too (`content.key_files`: slot 1 at 1000000 iterations), TWO's
    // (vdb3) only `dracut_key`.  vdb2: the temporary key in slot 7, the passphrase in 0 at
    // slot 0's cost, the key file back in slot 1 at its iterations.
    // vdb3: no slot named (luksFormat's own for the temporary key), the
    // passphrase at the source's slot 0 cost, and the key file in the
    // lowest free slot at cryptsetup's own cost.  One boot luksAddKey each.
    assert!(v.at(&LUKS_CONTENT).and_then(|c| c.get("key_files")).is_some());
    assert!(v.at(&["storage", "disks", "0", "partitions", "2", "content", "key_files"]).is_none());
    let (tmp, tmp2) = (format!("{RUN_DIR}/keys/{m}"), format!("{RUN_DIR}/keys/{m2}"));
    assert!(asm.contains(&format!(" --uuid={LUKS} --key-slot=7 --key-file={tmp} /dev/vdb2\n")), "{asm}");
    assert!(asm.contains(&format!("\ncryptsetup luksAddKey --key-file={tmp} --key-slot=0 --pbkdf-force-iterations=7598376 /dev/vdb2\n")), "{asm}");
    assert!(asm.contains(&format!(" --uuid={TWO} --key-file={tmp2} /dev/vdb3\n")), "{asm}");
    assert!(asm.contains(&format!("\ncryptsetup luksAddKey --key-file={tmp2} --pbkdf-force-iterations=7598376 /dev/vdb3\n")), "{asm}");
    assert_eq!(asm.matches("luksAddKey").count(), 2, "{asm}");
    let adds: Vec<&str> = bt.lines().filter(|l| !l.starts_with('#') && l.contains("luksAddKey")).collect();
    assert_eq!(adds.iter().filter(|l| l.contains("/dev/vdb2")).count(), 1, "{bt}");
    assert_eq!(adds.iter().filter(|l| l.contains("/dev/vdb3")).count(), 1, "{bt}");
    assert_eq!(adds.len(), 2, "{bt}");
    assert!(
        bt.contains(&format!("then cryptsetup luksAddKey --key-file={tmp} --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb2 \"$k\"; else cryptsetup luksAddKey --key-slot=1 --pbkdf-force-iterations=1000000 /dev/vdb2 \"$k\"; fi")),
        "{bt}"
    );
    assert!(bt.contains(&format!("then cryptsetup luksAddKey --key-file={tmp2} /dev/vdb3 \"$k\"; else cryptsetup luksAddKey /dev/vdb3 \"$k\"; fi")), "{bt}");
    assert!(!b.notes.iter().any(|n| n.contains("more than one container")), "{:?}", b.notes);
    // The key file opens the root's container only (vda3's test exited 2;
    // the fake runner can't tell the two headers' private copies apart, so
    // the dump is made to say it): TWO gets a note.
    let mut v = v;
    v.at_mut(&["boot", "initramfs", "dracut_key", "opens"]).unwrap().put(TWO, false);
    let b = plan(&under_root(&v), &[]);
    let bt = plan_text_of(b.stage(Stage::Boot));
    assert!(bt.contains(&format!("# {m}: the restored key file /crypto_keyfile.bin (dracut's install_items")), "{bt}");
    assert!(!bt.contains(&format!("# {m2}: the restored key file")), "{bt}");
    let want = format!("{m2}: dracut's install_items carries /crypto_keyfile.bin, but it didn't open the source's container when the dump tried it (cryptsetup open --test-passphrase), so the key file had no keyslot there: no keyslot of it is added");
    assert!(b.notes.contains(&want), "{:?}", b.notes);
    // TWO not under / (no btrfs over both): its rd.luks.uuid= is left out.
    let b = plan(&v, &[]);
    assert!(!b.notes.iter().any(|n| n.starts_with(&format!("{m2}: dracut's"))), "{:?}", b.notes);
}

/// luet's database: copied, never opened in place (luet opens its bolt
/// file read-write); without root, nothing is read and luet isn't run.
#[test]
fn mocaccino_luet_copy() {
    let t = mocaccino(true);
    let r = runner(&t);
    let calls = r.calls.clone();
    let v = run(&t, false, r);
    assert!(v.at(&["boot", "packages", "grub"]).is_none(), "{}", v.at(&["boot", "packages"]).map(Value::compact).unwrap_or_default());
    assert!(!calls.borrow().iter().any(|c| c.starts_with("luet ")), "{:?}", calls.borrow());
    // database_path elsewhere: luet.yaml's is the one copied.
    let t = mocaccino(true);
    std::fs::remove_file(t.p("/var/luet/db/luet.db")).unwrap();
    t.file("/etc/luet/luet.yaml", "system:\n  # elsewhere\n  database_path: '/srv/luet'\n").file("/srv/luet/luet.db", "bolt2");
    let sys = crate::sys::Sys::new(t.root(), Box::new(runner(&t)), true);
    assert_eq!(crate::boot::luet_db(&sys).as_deref(), Some("/srv/luet/luet.db"));
    let p = crate::boot::luet_packages(&sys);
    assert!(p.iter().any(|p| p.name == "grub"), "{p:?}");
    assert!(!Path::new(&luet_copy(&t)).exists());
    assert_eq!(std::fs::read(t.p("/srv/luet/luet.db")).unwrap(), b"bolt2");
    // luet's other writes stay in the copy's directory too.
    luet_writes_private();
    // No database: luet isn't run.
    std::fs::remove_file(t.p("/srv/luet/luet.db")).unwrap();
    let r = runner(&t);
    let calls = r.calls.clone();
    let sys = crate::sys::Sys::new(t.root(), Box::new(r), true);
    assert!(crate::boot::luet_packages(&sys).is_empty());
    assert!(!calls.borrow().iter().any(|c| c.starts_with("luet ")), "{:?}", calls.borrow());
    // Without luet installed, nothing is copied.
    let t = mocaccino(true);
    let r = runner(&t).without("luet");
    let sys = crate::sys::Sys::new(t.root(), Box::new(r), true);
    assert!(crate::boot::luet_packages(&sys).is_empty());
    assert!(!t.p("/run/bko-holt").exists());
    // An earlier dump's directory left behind (killed) goes; a running
    // one's, a link and one not named so stay.
    let t = mocaccino(true);
    let stale = t.p("/run/bko-holt/luet-db.99999999");
    t.file("/run/bko-holt/luet-db.99999999/luet.db", "old").file("/run/bko-holt/luet-db.1/luet.db", "init's").file("/run/bko-holt/luet-dbx/k", "k");
    std::os::unix::fs::symlink(t.p("/var/luet"), t.p("/run/bko-holt/luet-db.99999998")).unwrap();
    let sys = crate::sys::Sys::new(t.root(), Box::new(runner(&t)), true);
    assert!(crate::boot::luet_packages(&sys).iter().any(|p| p.name == "grub"));
    assert!(!stale.exists());
    assert!(t.p("/run/bko-holt/luet-db.1/luet.db").exists() && t.p("/run/bko-holt/luet-dbx/k").exists());
    assert!(std::fs::symlink_metadata(t.p("/run/bko-holt/luet-db.99999998")).is_ok());
    assert_eq!(std::fs::read(t.p("/var/luet/db/luet.db")).unwrap(), b"bolt");
    // A panic while luet runs: the directory goes all the same.
    let t = mocaccino(true);
    let mut r = runner(&t);
    r.act = Some(std::rc::Rc::new(|cmd: &str, _: &[(&str, &str)]| assert!(!cmd.starts_with("luet "), "luet panics")));
    let sys = crate::sys::Sys::new(t.root(), Box::new(r), true);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::boot::luet_packages(&sys))).is_err());
    assert!(!Path::new(&luet_copy(&t)).exists());
    assert_eq!(std::fs::read_dir(t.p("/run/bko-holt")).unwrap().count(), 0);
}

/// A --sysroot dump (`Sys::sysroot`, as root) runs no command, so it lists
/// no luet packages and makes nothing in the tree for luet: no copy of its
/// database, no /run/bko-holt.  The whole dump leaves the tree as it was.
#[test]
fn mocaccino_sysroot_untouched() {
    let t = mocaccino(true);
    let none = t.p("/nonexistent");
    let before = tree_state(t.root(), &none);
    let sys = crate::sys::Sys::sysroot(t.root(), true);
    assert!(crate::boot::luet_packages(&sys).is_empty());
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    assert!(v.at(&["boot", "packages", "grub"]).is_none());
    assert!(!t.p("/run/bko-holt").exists());
    let after = tree_state(t.root(), &none);
    let changed: Vec<_> = before.iter().filter(|l| !after.contains(l)).chain(after.iter().filter(|l| !before.contains(l))).collect();
    assert!(changed.is_empty(), "{changed:#?}");
}

/// Every file, directory and link under DIR, but SKIP, with its mode, size,
/// mtime and (a small file's) bytes or (a link's) target: what a command
/// that wrote nothing there leaves as it was.
fn tree_state(dir: &Path, skip: &Path) -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p == skip {
                continue;
            }
            let m = std::fs::symlink_metadata(&p).unwrap();
            let what = if m.is_dir() {
                todo.push(p.clone());
                String::new()
            } else if m.is_symlink() {
                std::fs::read_link(&p).unwrap().display().to_string()
            } else if m.size() <= 1 << 16 {
                format!("{:?}", std::fs::read(&p).unwrap())
            } else {
                String::new()
            };
            out.push(format!("{} {:o} {} {}.{} {what}", p.display(), m.mode(), m.size(), m.mtime(), m.mtime_nsec()));
        }
    }
    out.sort();
    out
}

/// luet run on the copy gets its temporary directories, package cache and
/// log file pointed into the copy's directory (log off, no lock), as
/// bs1-common's `luet_packages` does: a fake luet that writes where luet's
/// master would (`system.tmpdir_base`, `$TMPDIR/tmpluet` by default, made
/// and removed at its end; its cache, the setting joined to the database
/// path as master's setCachePath does, so AT/AT/cache; a line in
/// /var/log/luet.log) changes nothing of the source outside that
/// directory, its /tmp/tmpluet and luet.log among it, and the directory,
/// with all luet made in it, is gone after.  It acts in `run` as well, so
/// luet run without its env (`sys.run`) would change the source.
fn luet_writes_private() {
    let t = mocaccino(true);
    t.file("/tmp/tmpluet/source-keeps", "mine").file("/var/log/luet.log", "old log\n").dir("/var/cache/luet/packages");
    // bko-holt's run directory, its own, there before (not compared).
    t.dir("/run/bko-holt");
    let at = luet_copy(&t);
    let (tmp, log) = (t.p("/tmp").display().to_string(), t.p("/var/log/luet.log").display().to_string());
    let cache_default = t.p("/var/cache/luet").display().to_string();
    let seen_tmpdir = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = seen_tmpdir.clone();
    let mut r = runner(&t);
    let envs = r.envs.clone();
    r.act = Some(std::rc::Rc::new(move |cmd: &str, env: &[(&str, &str)]| {
        if !cmd.starts_with("luet ") {
            return;
        }
        let get = |k: &str| env.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_string());
        // Go's os.MkdirTemp needs TMPDIR there.
        let tmpdir = get("TMPDIR").unwrap_or_else(|| tmp.clone());
        seen.set(Path::new(&tmpdir).is_dir());
        let base = get("LUET_SYSTEM__TMPDIR_BASE").unwrap_or_else(|| format!("{tmpdir}/tmpluet"));
        std::fs::create_dir_all(format!("{base}/luet-gc")).unwrap();
        std::fs::write(format!("{base}/luet-gc/x"), "tmp").unwrap();
        let words: Vec<&str> = cmd.split(' ').collect();
        let dbpath = words.iter().position(|w| *w == "--system-dbpath").map_or(cache_default.clone(), |i| words[i + 1].to_string());
        let cache = get("LUET_SYSTEM__PKGS_CACHE_PATH").map_or_else(|| format!("{dbpath}/packages"), |c| format!("{dbpath}{c}"));
        std::fs::create_dir_all(format!("{cache}/new")).unwrap();
        let logfile = get("LUET_LOGGING__PATH").unwrap_or_else(|| log.clone());
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&logfile).unwrap();
        std::io::Write::write_all(&mut f, b"luet search --installed\n").unwrap();
        // luet's end: its tmpdir_base removed.
        std::fs::remove_dir_all(&base).unwrap();
    }));
    let sys = crate::sys::Sys::new(t.root(), Box::new(r), true);
    let skip = t.p("/run/bko-holt");
    let before = tree_state(t.root(), &skip);
    let p = crate::boot::luet_packages(&sys);
    assert!(p.iter().any(|p| p.name == "grub"), "{p:?}");
    assert!(seen_tmpdir.get(), "TMPDIR wasn't there when luet ran");
    let after = tree_state(t.root(), &skip);
    let changed: Vec<_> = before.iter().filter(|l| !after.contains(l)).chain(after.iter().filter(|l| !before.contains(l))).collect();
    assert!(changed.is_empty(), "{changed:#?}");
    assert_eq!(std::fs::read(t.p("/tmp/tmpluet/source-keeps")).unwrap(), b"mine");
    let envs = envs.borrow();
    let luet: Vec<_> = envs.iter().filter(|(c, _)| c.starts_with("luet ")).collect();
    assert_eq!(luet.len(), 1, "{envs:?}");
    let want: Vec<(String, String)> = [
        ("TMPDIR", format!("{at}/tmp")),
        ("LUET_SYSTEM__TMPDIR_BASE", format!("{at}/tmp/tmpluet")),
        ("LUET_SYSTEM__PKGS_CACHE_PATH", format!("{at}/cache")),
        ("LUET_LOGGING__ENABLE_LOGFILE", "false".into()),
        ("LUET_LOGGING__PATH", format!("{at}/luet.log")),
        ("LUET_NOLOCK", "true".into()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    assert_eq!(luet[0].1, want);
    assert!(!Path::new(&at).exists());
    // /run/bko-holt itself is bko-holt's: nothing else left in it.
    assert_eq!(std::fs::read_dir(&skip).unwrap().count(), 0);
}

/// Writes BYTES at OFF of the root's LUKS1 device in T, as both the
/// partition (/dev/vda2) and the disk (/dev/vda) show it.
fn patch_root(t: &Tree, off: usize, bytes: &[u8]) {
    for (dev, base) in [("/dev/vda2", 0usize), ("/dev/vda", 73728 * 512)] {
        let p = t.p(dev);
        let mut b = std::fs::read(&p).unwrap();
        b[base + off..base + off + bytes.len()].copy_from_slice(bytes);
        std::fs::write(&p, b).unwrap();
    }
}

/// An `rd.luks.key=` file (/etc/keys/root.key, in `install_items`, key
/// slot 2 at 2000000 iterations) beside a /crypto_keyfile.bin that opens
/// the root's container too (slot 1): the dump's record tries dracut's
/// file as well and holds both with their slots, and load gives dracut's
/// file (the one the initramfs opens it with) its recorded slot and cost,
/// once; /crypto_keyfile.bin gets a note, never the initramfs's slot, and
/// no note says dracut's file didn't open it (review of the merge,
/// 2026-12-20).
#[test]
fn mocaccino_rd_luks_key_file_gets_its_slot() {
    let m = mapper();
    let tmp = format!("{RUN_DIR}/keys/{m}");
    let kf = "/etc/keys/root.key";
    let t = mocaccino(true);
    t.file(kf, vec![9u8; 512])
        .file("/etc/dracut.conf.d/90-root-key.conf", format!("install_items+=\" {kf} \"\n"))
        .file("/etc/default/grub.d/key.cfg", format!("GRUB_CMDLINE_LINUX=\"rd.luks.key={kf}\"\n"));
    let slot2: Vec<u8> = 0x00ac_71f3u32.to_be_bytes().into_iter().chain(2_000_000u32.to_be_bytes()).collect();
    patch_root(&t, 208 + 48 * 2, &slot2);
    let kf_test = format!("cryptsetup open --test-passphrase --verbose --key-file={kf} {}", crate::lukscopy::fake_node("/dev/vda2"));
    let r = runner(&t).with(&kf_test, "Key slot 2 unlocked.\nCommand successful.\n");
    let calls = r.calls.clone();
    let v = run(&t, true, r);
    // One test per key file on the device: `opens` is the record's answer
    // for dracut's file, never a run of its own.
    assert_eq!(cryptsetup_calls(&calls), [KEY_FILES_TEST.to_string(), kf_test]);
    assert_eq!(
        v.at(&["boot", "initramfs", "dracut_key"]).map(Value::compact),
        Some(format!(r#"{{"file":"{kf}","present":true,"luks_uuid":["{LUKS}"],"opens":{{"{LUKS}":true}}}}"#))
    );
    assert_eq!(
        v.at(&LUKS_CONTENT).and_then(|c| c.get("key_files")).map(Value::compact).as_deref(),
        Some(r#"[{"key_file":"/crypto_keyfile.bin","slot":1,"iterations":1000000},{"key_file":"/etc/keys/root.key","slot":2,"iterations":2000000}]"#)
    );
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(asm.contains(&format!(" --uuid={LUKS} --key-slot=7 --key-file={tmp} /dev/vdb2\n")), "{asm}");
    assert!(asm.contains(&format!("\ncryptsetup luksAddKey --key-file={tmp} --key-slot=0 --pbkdf-force-iterations=7598376 /dev/vdb2\n")), "{asm}");
    assert!(asm.contains(&format!("the key file {kf}, which dracut's install_items carries")), "{asm}");
    let adds: Vec<&str> = bt.lines().filter(|l| !l.starts_with('#') && l.contains("luksAddKey")).collect();
    assert_eq!(adds.len(), 1, "{bt}");
    assert!(
        adds[0].contains(&format!("then cryptsetup luksAddKey --key-file={tmp} --key-slot=2 --pbkdf-force-iterations=2000000 /dev/vdb2 \"$k\"; else cryptsetup luksAddKey --key-slot=2 --pbkdf-force-iterations=2000000 /dev/vdb2 \"$k\"; fi")),
        "{bt}"
    );
    assert!(!adds[0].contains("crypto_keyfile.bin"), "{bt}");
    let want = format!("{m}: the dump found /crypto_keyfile.bin opening it too, and load gives one key file per container its slot back: add it by hand if it's wanted (cryptsetup luksAddKey DEVICE /crypto_keyfile.bin)");
    assert!(b.notes.contains(&want), "{:?}", b.notes);
    assert!(!b.notes.iter().any(|n| n.contains("isn't among the key files")), "{:?}", b.notes);
}

/// dracut's `rd.luks.key=` file refused (`dracut_key.opens` false: the
/// dump's test said it doesn't open the container) while the record names
/// another file opening it (`/crypto_keyfile.bin`, slot 1): that one gets
/// its slot back, and the plan says why dracut's file has none (the
/// refusal's note), never asking to add it by hand.  So too where the
/// record doesn't name dracut's file at all.
#[test]
fn mocaccino_refused_key_beside_another_recorded() {
    let m = mapper();
    let kf = "/etc/keys/root.key";
    let t = mocaccino(true);
    t.file(kf, vec![9u8; 512])
        .file("/etc/dracut.conf.d/90-root-key.conf", format!("install_items+=\" {kf} \"\n"))
        .file("/etc/default/grub.d/key.cfg", format!("GRUB_CMDLINE_LINUX=\"rd.luks.key={kf}\"\n"));
    let slot2: Vec<u8> = 0x00ac_71f3u32.to_be_bytes().into_iter().chain(2_000_000u32.to_be_bytes()).collect();
    patch_root(&t, 208 + 48 * 2, &slot2);
    let kf_test = format!("cryptsetup open --test-passphrase --verbose --key-file={kf} {}", crate::lukscopy::fake_node("/dev/vda2"));
    let v = run(&t, true, runner(&t).with(&kf_test, "Key slot 2 unlocked.\nCommand successful.\n"));
    let refused = format!("{m}: dracut's install_items carries {kf}, but it didn't open the source's container when the dump tried it (cryptsetup open --test-passphrase), so the key file had no keyslot there: no keyslot of it is added");
    let by_hand = format!("cryptsetup luksAddKey DEVICE {kf}");
    let mut no = v.clone();
    no.at_mut(&["boot", "initramfs", "dracut_key", "opens"]).unwrap().put(LUKS, false);
    let mut only_other = no.clone();
    let first = no.at(&LUKS_CONTENT).and_then(|c| c.at(&["key_files", "0"])).unwrap().clone();
    only_other.at_mut(&LUKS_CONTENT).unwrap().put("key_files", Value::Arr(vec![first]));
    for (d, what) in [(&no, "both recorded"), (&only_other, "the other recorded")] {
        let b = plan(d, &[]);
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        let bt = plan_text_of(b.stage(Stage::Boot));
        let adds: Vec<&str> = bt.lines().filter(|l| !l.starts_with('#') && l.contains("luksAddKey")).collect();
        assert_eq!(adds.len(), 1, "{what}: {bt}");
        assert!(adds[0].contains("--key-slot=1 ") && adds[0].contains("/mnt/bko-target/crypto_keyfile.bin"), "{what}: {bt}");
        assert!(!adds[0].contains(kf), "{what}: {bt}");
        assert_eq!(b.notes.iter().filter(|n| **n == refused).count(), 1, "{what}: {:?}", b.notes);
        assert!(!b.notes.iter().any(|n| n.contains(&by_hand)), "{what}: {:?}", b.notes);
    }
}

/// A LUKS2 root with a token (systemd-tpm2's, holding key slot 0) that
/// opens it by itself: neither the record nor `dracut_key.opens` takes
/// that for the key file's.  The dump's one test (`--disable-external-tokens`)
/// opens the token's slot: unknown, a warning says why, `opens` gives the
/// container null (tried, the answer unknown), `content.key_files` has
/// nothing, and the plan adds no keyslot of the key file, its note saying
/// the dump tried and the answer isn't known.
#[test]
fn mocaccino_token_is_no_evidence() {
    let m = mapper();
    let t = mocaccino(true);
    patch_root(&t, 0, &crate::probe::luks::sample::luks2(LUKS, ""));
    let rec = format!("cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin --disable-external-tokens {}", crate::lukscopy::fake_node("/dev/vda2"));
    let r = runner(&t).with(&rec, "Key slot 0 unlocked.\nCommand successful.\n");
    let calls = r.calls.clone();
    let v = run(&t, true, r);
    let luks = v.at(&LUKS_CONTENT).unwrap();
    assert_eq!(s(luks, &["version"]), "2");
    assert!(luks.get("key_files").is_none(), "{}", luks.compact());
    assert_eq!(v.at(&["boot", "initramfs", "dracut_key", "opens"]).map(Value::compact), Some(format!(r#"{{"{LUKS}":null}}"#)));
    assert_eq!(cryptsetup_calls(&calls), [rec]);
    assert!(arr(&v, &["warnings"]).iter().any(|w| w.as_str().is_some_and(|w| w.contains("opened key slot 0, which a token holds"))), "{:?}", v.get("warnings"));
    let b = plan(&v, &[]);
    let all: String = b.stages.iter().map(|(_, c)| plan_text_of(c)).collect();
    assert!(!all.lines().any(|l| !l.starts_with('#') && l.contains("luksAddKey") && l.contains("crypto_keyfile.bin")), "{all}");
    assert!(b.notes.contains(&unknown_note(&m)), "{:?}", b.notes);
}

/// The plan's note on M's container where the dump tried dracut's key file
/// and the answer isn't known (`dracut_key.opens` null).
fn unknown_note(m: &str) -> String {
    format!("{m}: dracut's install_items carries /crypto_keyfile.bin, and the dump tried whether it opens the source's container (cryptsetup open --test-passphrase), but the answer isn't known (the dump's warnings say why): no keyslot of it is added, as the source may have had none")
}

/// `MocaccinoOS`'s LUKS1 root where the dump's test of the key file fails
/// other than with exit 2 (exit 1: no memory, say) or doesn't finish:
/// unknown, never false and never true.  `opens` gives null, the record
/// has nothing, a warning says why, and the plan adds no keyslot of the
/// key file: its note says the dump tried and the answer isn't known, not
/// that it didn't try.  A record that names the key file (a dump's own
/// that disagrees, damaged) doesn't stand in for `opens`' answer: no
/// keyslot by the record's keyslot count either.
#[test]
fn mocaccino_unknown_is_no_keyslot() {
    let m = mapper();
    let t = mocaccino(true);
    let good = run(&t, true, runner(&t));
    for (r, why) in [
        (FakeRunner::default().with(&luet_cmd(&t), LUET).exits(KEY_FILES_TEST, 1).exits(KEY_FILES_TEST_SOURCE, 1), "failed (exit 1)"),
        (FakeRunner::default().with(&luet_cmd(&t), LUET), "didn't finish"),
    ] {
        let calls = r.calls.clone();
        let v = run(&t, true, r);
        // (Exit 1 on the copy of the header: tried on the source, whole.)
        assert_eq!(cryptsetup_calls(&calls)[0], KEY_FILES_TEST, "{why}");
        assert_eq!(v.at(&["boot", "initramfs", "dracut_key", "opens"]).map(Value::compact), Some(format!(r#"{{"{LUKS}":null}}"#)), "{why}");
        assert!(v.at(&LUKS_CONTENT).and_then(|c| c.get("key_files")).is_none(), "{why}");
        let warn = format!("/dev/vda2: cryptsetup's test of the key file /crypto_keyfile.bin {why}: whether it is a key of the container isn't known, and a restore gives it no key slot");
        assert!(arr(&v, &["warnings"]).iter().any(|w| w.as_str() == Some(warn.as_str())), "{why}: {:?}", v.get("warnings"));
        let b = plan(&v, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
        assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{why}: {asm}{bt}");
        assert!(b.notes.contains(&unknown_note(&m)), "{why}: {:?}", b.notes);
        assert!(!b.notes.iter().any(|n| n.contains("didn't try")), "{why}: {:?}", b.notes);
        // A record naming the key file beside that null (the good dump's,
        // slot 1, two keyslots in the header): still no keyslot of it.
        let mut odd = v.clone();
        let kf = good.at(&LUKS_CONTENT).and_then(|c| c.get("key_files")).unwrap().clone();
        odd.at_mut(&LUKS_CONTENT).unwrap().put("key_files", kf);
        let b = plan(&odd, &[]);
        let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
        assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{why}: {asm}{bt}");
        assert!(b.notes.contains(&unknown_note(&m)), "{why}: {:?}", b.notes);
    }
    // And where the test exits 2 (false), a record naming the file doesn't
    // add it either.
    let mut odd = run(&t, true, FakeRunner::default().with(&luet_cmd(&t), LUET).exits(KEY_FILES_TEST, 2));
    let kf = good.at(&LUKS_CONTENT).and_then(|c| c.get("key_files")).unwrap().clone();
    odd.at_mut(&LUKS_CONTENT).unwrap().put("key_files", kf);
    let bt = plan_text_of(plan(&odd, &[]).stage(Stage::Boot));
    assert!(!bt.contains("luksAddKey"), "{bt}");
}
