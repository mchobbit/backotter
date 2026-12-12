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
    use crate::efi::GLOBAL;
    let t = Tree::new(if keyfile { "scn-mocaccino" } else { "scn-mocaccino-nokey" });
    let m = mapper();
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "40c0ffee-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PART, 2048, 73727, 0, ""),
                (LINUX, "40c0ffee-0000-4000-8000-000000000002", 73728, 204_766, 0, ""),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x40c0_0001, ""));
    put(&mut img, 73728, &luks1_header(LUKS));
    let root_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    let hex = LUKS.replace('-', "");
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let grub = vec![2u8; 400];
    let cmdline = format!("quiet rd.luks.uuid={LUKS} splash rd.udev.log-priority=3");
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 204_767 - 73728, &img)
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
    t
}

fn runner() -> FakeRunner {
    FakeRunner::default().with("luet search --installed --quiet .", LUET)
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
    // Not by Gentoo's row, nor Gentoo by its.
    assert!(check_supported(Some(&parse("NAME=\"Mocaccino\"\nID=mocaccino\n"))).is_err());
    let t = mocaccino(true);
    let sys = crate::sys::Sys::new(t.root(), Box::new(runner()), true);
    assert!(crate::boot::is_mocaccino(&sys));
    assert!(!crate::boot::is_gentoo(&sys));
    t.file("/etc/os-release", "NAME='Gentoo'\nID='gentoo'\nVERSION_ID='2.18'\n");
    let sys = crate::sys::Sys::new(t.root(), Box::new(runner()), true);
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
    let v = run(&mocaccino(true), true, runner());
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
        Some(format!(r#"{{"file":"/crypto_keyfile.bin","present":true,"luks_uuid":["{LUKS}"]}}"#).as_str())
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
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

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
    let bt = plan_text_of(b.stage(Stage::Boot));
    let add = bt
        .find(&format!("# {m}: the restored key file /crypto_keyfile.bin (dracut's install_items, which carries it into the initramfs), a keyslot beside the new passphrase (unless it opens /dev/vdb2 already), added with the temporary key, which is then removed"))
        .expect(&bt);
    assert!(bt.contains(&format!("cryptsetup luksRemoveKey /dev/vdb2 {tmp}")), "{bt}");
    let dracut = bt
        .find(&format!("chroot /mnt/bko-target sh -c {} sh /etc/crypttab /crypto_keyfile.bin\n", shell_quote(MOCACCINO_DRACUT)))
        .expect(&bt);
    assert!(bt.contains(&format!("# MocaccinoOS: /boot/initramfs-{KNAME} remade by mocaccino-dracut --rebuild-all --force")), "{bt}");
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
    assert!(bt.contains("cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb2 /mnt/bko-target/crypto_keyfile.bin"), "{bt}");
}

/// The key file's keyslot, and the image step, where the record differs:
/// an older dump without `dracut_key` (the passphrase alone, as before),
/// a key file missing at the dump or a header with one keyslot (a note,
/// nothing added), crypttab naming the key file (crypttab's, the field
/// changes nothing), and a dump with no mocaccino-dracut or no image (a
/// plan problem).  As Gentoo (os-release's ID=gentoo), the same disk is
/// Gentoo's: installkernel's name, no mocaccino-dracut.
#[test]
fn mocaccino_key_slot_and_image_cases() {
    let m = mapper();
    let tmp = format!("{RUN_DIR}/keys/{m}");
    let v = run(&mocaccino(true), true, runner());
    let without = |v: &Value, field: &str| {
        let mut v = v.clone();
        let i = v.at(&["boot", "initramfs"]).unwrap();
        let mut o = crate::json::Obj::new();
        if let Value::Obj(x) = i {
            for (k, y) in x.iter().filter(|(k, _)| k.as_str() != field) {
                o.put(k, y.clone());
            }
        }
        v.at_mut(&["boot"]).unwrap().put("initramfs", o.build());
        v
    };
    // An older dump: no keyslot of the key file, the passphrase only.
    let b = plan(&without(&v, "dracut_key"), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(asm.contains("asks for the new passphrase\ncryptsetup luksFormat"), "{asm}");
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey") && !asm.contains(&format!("of={tmp} ")), "{asm}{bt}");
    // The image step's checks then leave the key file out.
    assert!(bt.contains(&format!("sh -c {} sh /etc/crypttab\n", shell_quote(MOCACCINO_DRACUT))), "{bt}");
    // The key file missing at the dump.
    let nokey = run(&mocaccino(false), true, runner());
    assert_eq!(nokey.at(&["boot", "initramfs", "dracut_key", "present"]), Some(&Value::Bool(false)));
    let b = plan(&nokey, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    let want = format!("{m}: dracut's install_items names /crypto_keyfile.bin, but there was no such file when the dump was made: no keyslot of it is added");
    assert!(b.notes.contains(&want), "{:?}", b.notes);
    // One keyslot in the source's header.
    let mut one = v.clone();
    one.at_mut(&["storage", "disks", "0", "partitions", "1", "content"]).unwrap().put("keyslots_active", 1u64);
    let b = plan(&one, &[]);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    let want = format!("{m}: dracut's install_items carries /crypto_keyfile.bin, but the source's LUKS header had 1 keyslot no token holds, so the key file had none of its own there: no keyslot of it is added");
    assert!(b.notes.contains(&want), "{:?}", b.notes);
    // Another container's rd.luks.uuid=: not this one's.
    let mut other = v.clone();
    other.at_mut(&["boot", "initramfs", "dracut_key"]).unwrap().put("luks_uuid", Value::Arr(vec!["0ddc0ffe-0000-4000-8000-000000000001".into()]));
    let b = plan(&other, &[]);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(!b.notes.iter().any(|n| n.contains("install_items")), "{:?}", b.notes);
    // crypttab naming the key file: crypttab's (GRUB cryptodisk's), the
    // field changes nothing.
    let t = mocaccino(true);
    t.file("/etc/crypttab", format!("{m} UUID={LUKS} /crypto_keyfile.bin luks\n"));
    let tab = run(&t, true, runner());
    assert!(tab.at(&["boot", "initramfs", "dracut_key"]).is_some());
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
    let b = plan(&run(&t, true, runner()), &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("MocaccinoOS: no kernel in /boot")), "{:?}", b.problems);
    // The same disk saying ID=gentoo: Gentoo's arm (Portage, which it
    // hasn't), never mocaccino-dracut.
    let t = mocaccino(true);
    t.file("/etc/os-release", "NAME='Gentoo'\nID='gentoo'\nPRETTY_NAME='Gentoo Linux'\nVERSION_ID='2.18'\n");
    let g = run(&t, true, runner());
    assert_eq!(s(&g, &["os", "id"]), "gentoo");
    assert!(g.at(&["boot", "initramfs", "mocaccino_dracut"]).is_none());
    assert!(g.at(&["boot", "packages", "grub"]).is_none());
    let bt = plan_text_of(plan(&g, &[]).stage(Stage::Boot));
    assert!(!bt.contains("mocaccino-dracut"), "{bt}");
}
