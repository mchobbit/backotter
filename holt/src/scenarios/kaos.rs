//! `KaOS` 2026.11 (docs/design/kaos.md) as its Calamares installs it with
//! "Erase disk" and "Encrypt system", every other choice at its default, as
//! `testvm/realworld/kaos-bootstrap.sh` replays it on the Thinkpad's `NVMe`
//! disk (in small: the ESP is 512 MiB there).

use super::{LINUX, arr, efi_load_option, luks1_header, plan_text_of, put, run_tz, s, u};
use crate::efi::GLOBAL;
use crate::json::Value;
use crate::load::commands::{Built, DRACUT_EACH_KERNEL, KAOS_DRACUT};
use crate::load::{RUN_DIR, Stage, shell_quote};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{fat, xfs};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
/// `uname -r` of `KaOS`'s linux 7.2.15-1: its modules in /lib/modules (`KaOS`
/// isn't usr-merged).
const KV: &str = "7.2.15-1";
const ESP_PARTUUID: &str = "ca05ca05-0000-4000-8000-000000000001";
const LUKS_PARTUUID: &str = "ca05ca05-0000-4000-8000-000000000002";
/// The LUKS1 container's UUID, and so its mapper name `luks-UUID`.
const LUKS: &str = "ca051001-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
/// The ESP's FAT volume id (`fat::sample::fat32`'s `0xca05_0001`).
const ESP_ID: &str = "CA05-0001";
/// The root's XFS (`xfs::sample::image`'s UUID).
const ROOT: &str = "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf";
/// The limine module's `kernel_cmdline`, with kaos-bootstrap.sh's
/// `rd.luks.uuid=luks-U` after `rw` (the user's decision, 2026-12-12).
const CMDLINE: &str = "quiet cryptdevice=UUID=ca051001-6b0a-4d6c-9a2e-8f7e1d2c3b4a:luks-ca051001-6b0a-4d6c-9a2e-8f7e1d2c3b4a root=/dev/mapper/luks-ca051001-6b0a-4d6c-9a2e-8f7e1d2c3b4a resume=/dev/mapper/luks-ca051001-6b0a-4d6c-9a2e-8f7e1d2c3b4a rw rd.luks.uuid=luks-ca051001-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
/// `KaOS`'s os-release as its filesystem package writes it: no `VERSION_ID`,
/// no `ID_LIKE` (osrel.rs's test has the same).
const OS_RELEASE: &str = "NAME=\"KaOS\"\nPRETTY_NAME=\"KaOS\"\nID=kaos\nBUILD_ID=rolling\nANSI_COLOR=\"1;34\"\nHOME_URL=\"https://kaosx.us/\"\nLOGO=kaos\n";
/// Calamares's limine module's entry: its label and loader.
const ENTRY: &str = "KaOS with Limine Bootloader";
const LOADER: &str = "\\limine\\BOOTX64.EFI";

fn mapper() -> String {
    format!("luks-{LUKS}")
}

/// The limine module's `limine.conf` (`create_conf`, `KaOS`/calamares
/// eae8e6e): two entries, the normal image and the fallback.
fn limine_conf() -> String {
    let entry = |title: &str, comment: &str, image: &str| {
        format!("/{title}\n    comment: {comment}\n    protocol: linux\n    kernel_path: boot():/vmlinuz-linux\n    module_path: boot():/{image}\n    kernel_cmdline: {CMDLINE}\n")
    };
    format!(
        "timeout 10\ndefault_entry: 1\ninterface_branding_colour: c6a0f6\ninterface_help_colour: c6a0f6\ninterface_help_colour_bright: c6a0f6\nremember_last_entry: yes\nterm_background: CC000000\nterm_foreground: FFFFFF\nterm_margin: 100\nwallpaper: boot():/limine/wallpaper.jpg\n\n{}\n{}",
        entry("KaOS 2026.11", "KaOS GNU/Linux, with Linux kernel", "initramfs-linux.img"),
        entry(
            "KaOS 2026.11 Fallback",
            "KaOS GNU/Linux, with Linux kernel, fallback",
            "initramfs-linux-fallback.img"
        ),
    )
}

/// The fstab module's /etc/fstab (`print_fstab_line`: Python's
/// "{:41} {:<14} {:<7} {:<10} 0 {}"): the ESP at /boot, the root's XFS by
/// its mapper path, /tmp on a tmpfs (the root's disk is an SSD).
fn fstab() -> String {
    let line = |d: &str, m: &str, t: &str, o: &str, p: u32| format!("{d:41} {m:<14} {t:<7} {o:<10} 0 {p}\n");
    format!(
        "# /etc/fstab: static file system information.\n#\n# <file system>             <mount point>  <type>  <options>  <dump>  <pass>\n{}{}{}",
        line(&format!("UUID={ESP_ID}"), "/boot", "vfat", "defaults,umask=0077", 2),
        line(&format!("/dev/mapper/{}", mapper()), "/", "xfs", "defaults", 1),
        line("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0),
    )
}

/// LUKS1 as kpmcore makes it for Calamares (`luksFormat --type luks1 -s
/// 512`): `luks1_header`'s, with the passphrase's slot 0 alone active (no
/// `/crypto_keyfile.bin`: /boot isn't encrypted).
fn luks_header() -> Vec<u8> {
    let mut h = luks1_header(LUKS);
    h[256..260].copy_from_slice(&0x0000_deadu32.to_be_bytes());
    h
}

/// `KaOS` 2026.11 on its `NVMe` disk: GPT, p1 the ESP (GPT name `KaOS`, FAT32)
/// mounted at /boot with umask=0077 and holding linux's kernel and both
/// dracut images, Limine's BOOTX64.EFI and limine.conf in limine/; p2 LUKS1
/// opened as luks-U, holding / on XFS; no swap.  crypttab names the volume
/// (no key file), dracut's calamares-luks.conf puts it in the images, and
/// linux's pacman hook (99-linux.hook, its dracut-install) is what remakes
/// them.  dinit as init, /lib not a link to usr/lib, os-release with no
/// `VERSION_ID`; booted from the limine module's NVRAM entry, with Europe/Paris's
/// winter offset in the kernel's `sys_tz` (dinit's hwclock --hctosys).
fn kaos() -> Tree {
    let t = Tree::new("scn-kaos");
    let m = mapper();
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "ca05ca05-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PARTUUID, 4096, 69631, 0, "KaOS"),
                (LINUX, LUKS_PARTUUID, 69632, 131_038, 0, ""),
            ],
        },
    );
    put(&mut img, 4096, &fat::sample::fat32(65536, 0xca05_0001, ""));
    put(&mut img, 69632, &luks_header());
    let hex = LUKS.replace('-', "");
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let limine = vec![5u8; 300];
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 4096, 65536, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 69632, 61407, &img)
        .file("/sys/block/nvme0n1/device/model", "Samsung SSD 990 EVO Plus 1TB\n")
        .file("/sys/block/nvme0n1/queue/rotational", "0\n")
        .file("/sys/block/nvme0n1/nvme0n1p2/holders/dm-0", "")
        .disk("dm-0", "253:0", &xfs::sample::image(""), 512)
        .file("/sys/block/dm-0/dm/name", format!("{m}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS1-{hex}-{m}\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p2", "")
        .symlink(&format!("/dev/mapper/{m}"), "../dm-0")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PARTUUID}"), "../../nvme0n1p1")
        .symlink(&format!("/dev/disk/by-partuuid/{LUKS_PARTUUID}"), "../../nvme0n1p2")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0003"), efi_load_option(ENTRY, 1, 4096, 65536, ESP_PARTUUID, LOADER))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 3, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 3, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            format!("26 1 253:0 / / rw,relatime shared:1 - xfs /dev/mapper/{m} rw,attr2,inode64,logbufs=8,logbsize=32k,noquota\n27 26 259:1 / /boot rw,relatime shared:2 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\n28 26 0:31 / /tmp rw,noatime shared:3 - tmpfs tmpfs rw\n"),
        )
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n")
        .file("/etc/fstab", fstab())
        .file(
            "/etc/crypttab",
            format!("# /etc/crypttab: mappings for encrypted partitions.\n#\n# <name>               <device>                         <password> <options>\n{m:21} {:<45} none \n", format!("UUID={LUKS}")),
        )
        .file("/etc/os-release", OS_RELEASE)
        .file("/etc/KaOS-release", "KaOS-2026.11\n")
        .symlink("/sbin/init", "../usr/bin/dinit")
        .file("/usr/bin/dinit", "d")
        .dir("/etc/dinit.d/boot.d")
        .symlink("/etc/dinit.d/boot.d/sshd", "../sshd")
        .file(
            "/etc/dracut.conf.d/calamares-luks.conf",
            "# Configuration file automatically written by the Calamares system installer\n# (This file is written once at install time and should be safe to edit.)\n# Enables support for LUKS full disk encryption with single sign on from GRUB.\n\n# force installing /etc/crypttab even if hostonly=\"no\"\ninstall_items+=\" /etc/crypttab \"\n",
        )
        .file(
            "/usr/share/libalpm/hooks/99-linux.hook",
            "[Trigger]\nType = File\nOperation = Install\nOperation = Upgrade\nTarget = boot/vmlinuz-linux\nTarget = usr/lib/initcpio/*\nTarget = usr/lib/dracut/*\n\n[Action]\nDescription = Updating linux initramfs...\nWhen = PostTransaction\nExec = /usr/share/libalpm/scripts/dracut-install\n",
        )
        .file(
            "/usr/share/libalpm/scripts/dracut-install",
            format!("#!/bin/sh\nKERNEL_VERSION={KV}\nif [ -x /usr/bin/dracut ]; then\n  dracut -f --no-hostonly-cmdline /boot/initramfs-linux.img --kver $KERNEL_VERSION\n  dracut -f --no-hostonly --no-hostonly-cmdline /boot/initramfs-linux-fallback.img --kver $KERNEL_VERSION\nelse\n  mkinitcpio -p linux\nfi\n"),
        )
        .file("/usr/bin/dracut", "d")
        .dir(&format!("/lib/modules/{KV}/kernel/fs/xfs"))
        .file(&format!("/lib/modules/{KV}/modules.builtin"), "kernel/drivers/nvme/host/nvme.ko\n")
        .dir("/lib/modules/extramodules-7.2")
        .file("/boot/vmlinuz-linux", "k")
        .file("/boot/initramfs-linux.img", "host-only")
        .file("/boot/initramfs-linux-fallback.img", "generic, bigger")
        .file("/boot/limine/BOOTX64.EFI", &limine)
        .file("/boot/limine/limine.conf", limine_conf())
        .file("/boot/limine/wallpaper.jpg", "jpg")
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "kaos\n")
        .file("/proc/cmdline", format!("{CMDLINE}\n"));
    for (n, ver) in [
        ("linux", "7.2.15-1"),
        ("dracut", "112-1"),
        ("limine", "10.6.3-1"),
        ("efibootmgr", "18-3"),
        ("cryptsetup", "2.8.4-1"),
        ("xfsprogs", "6.17.0-1"),
        ("dosfstools", "4.2-4"),
        ("dinit", "0.20.0-1"),
    ] {
        t.file(
            &format!("/var/lib/pacman/local/{n}-{ver}/desc"),
            format!("%NAME%\n{n}\n\n%VERSION%\n{ver}\n\n%ARCH%\nx86_64\n"),
        );
    }
    t
}

/// `KaOS`'s dump of a tree (`sys_tz` -60, Europe/Paris in winter), and its
/// plan, the source disk nvme0n1 going to nvme1n1.
fn kaos_plan(t: &Tree) -> (Value, Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let v = run_tz(t, true, FakeRunner::default(), Some(-60));
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "nvme1n1".into())],
            ..Mapping::default()
        },
    );
    (v, b)
}

/// `KaOS` read back (docs/design/kaos.md): supported with no `VERSION_ID`;
/// UEFI, Limine from `BootCurrent`'s entry at the ESP's top
/// (\limine\BOOTX64.EFI, no EFI/ directory), dracut as the generator (no
/// mkinitcpio installed), linux's images in the ESP at /boot, the LUKS1
/// container under / with crypttab's entry and no key file, XFS on it.
#[test]
fn kaos_dump() {
    let (v, _) = kaos_plan(&kaos());
    assert_eq!(s(&v, &["os", "id"]), "kaos");
    assert!(v.at(&["os", "version_id"]).is_none_or(Value::is_null), "{}", v.get("os").unwrap().compact());
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "limine", "{}", l.compact());
    assert_eq!(s(l, &["package"]), "limine");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    assert_eq!(s(&v, &["boot", "efi", "boot_current"]), "0003");
    let e = &arr(&v, &["boot", "efi", "entries"])[0];
    assert_eq!(s(e, &["description"]), ENTRY);
    assert_eq!(s(e, &["file"]), LOADER);
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    for (p, ver) in [("linux", "7.2.15-1"), ("dracut", "112-1"), ("limine", "10.6.3-1")] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert!(v.at(&["boot", "packages", "mkinitcpio"]).is_none());
    let ev = l.get("evidence").unwrap().compact();
    assert!(ev.contains("firmware booted \\\\limine\\\\BOOTX64.EFI"), "{ev}");
    // The ESP is /boot; its limine/ isn't under EFI/, so not in its
    // inventory (esp_inventory: EFI/ and loader/), but restored with it.
    let esp = &arr(&v, &["boot", "esps"])[0];
    assert_eq!(s(esp, &["mounted_at"]), "/boot");
    // linux's files are named after its package, not its version, so the
    // one kernel is "linux", with no /lib/modules/linux (KAOS_DRACUT finds
    // the version itself, by the hook's KERNEL_VERSION or /lib/modules).
    let k = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(k.len(), 1, "{}", v.at(&["boot", "kernels"]).unwrap().compact());
    assert_eq!(s(&k[0], &["version"]), "linux");
    assert_eq!(u(&k[0], &["initrd_bytes"]), 9);
    assert_eq!(k[0].get("modules_installed"), Some(&Value::Bool(false)));
    // /proc/cmdline's last word keeps the file's newline in the dump
    // (cmdline_json splits on blanks); its readers trim it.
    assert_eq!(
        v.at(&["boot", "cmdline", "storage", "rd.luks.uuid"]).and_then(Value::as_str).map(str::trim_end),
        Some(format!("luks-{LUKS}").as_str())
    );
    let parts = arr(&v, &["storage", "disks", "0", "partitions"]);
    assert_eq!(s(&parts[0], &["partlabel"]), "KaOS");
    assert_eq!(s(&parts[0], &["content", "type"]), "vfat");
    let c = parts[1].get("content").unwrap();
    assert_eq!(s(c, &["type"]), "crypto_LUKS");
    assert_eq!(s(c, &["uuid"]), LUKS);
    assert_eq!(s(c, &["version"]), "1", "{}", c.compact());
    assert_eq!(u(c, &["key_bits"]), 512);
    assert_eq!(u(c, &["keyslots_active"]), 1);
    let dm = &arr(&v, &["storage", "dm_devices"])[0];
    assert_eq!(s(dm, &["dm", "dm_name"]), mapper());
    assert_eq!(s(dm, &["content", "type"]), "xfs");
    assert_eq!(s(dm, &["content", "uuid"]), ROOT);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// `KaOS` planned (docs/design/kaos.md, "`BackShot1` and bko-holt on `KaOS`"):
/// the LUKS1 container made again with its UUID and name, XFS / and the
/// ESP with theirs, the ESP mounted at /boot with the source's `sys_tz`
/// offset; the boot stage runs `KAOS_DRACUT` once (linux's hook remakes
/// both images Limine's entries boot, not dracut's per-kernel names),
/// installs no loader (Limine's EFI binary and limine.conf came back with
/// the ESP) and makes the limine module's NVRAM entry again, after the
/// images.
#[test]
fn kaos_restore() {
    let (_, b) = kaos_plan(&kaos());
    let m = mapper();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let keys: Vec<(String, &str, bool)> = b.keys.iter().map(|k| (k.names[0].clone(), k.unlock, k.given)).collect();
    assert_eq!(keys, [(m.clone(), "passphrase", false)]);
    let asm = plan_text_of(b.stage(Stage::Assemble));
    // luksFormat with the source header's parameters (luks_header's:
    // aes-xts-plain64, 512-bit key, sha256, payload at sector 4096, slot
    // 0's 7598376 iterations), its volume key load's own so that the digest
    // gets the source's 452753 iterations (luks1-digest).  No --key-file:
    // crypttab names none, so luksFormat asks for the new passphrase.
    let vk = format!("{RUN_DIR}/keys/{m}.volume-key");
    let fl: Vec<&str> = asm.lines().filter(|l| l.starts_with("cryptsetup luksFormat")).collect();
    assert_eq!(
        fl,
        [format!(
            "cryptsetup luksFormat --batch-mode --type=luks1 --volume-key-file={vk} --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 --offset=4096 --pbkdf-force-iterations=7598376 --uuid={LUKS} /dev/nvme1n1p2"
        )],
        "{asm}"
    );
    assert!(asm.contains(&format!(" luks1-digest /dev/nvme1n1p2 {vk} 452753\n")), "{asm}");
    assert!(asm.contains(&format!("/dev/nvme1n1p2 {m}\n")), "{asm}");
    assert!(!asm.contains("luksAddKey"), "{asm}");
    let fmt = plan_text_of(b.stage(Stage::Format));
    assert!(fmt.contains("mkfs.xfs") && fmt.contains(ROOT) && fmt.contains(&format!("/dev/mapper/{m}")), "{fmt}");
    assert!(fmt.contains("mkfs.fat") && fmt.contains("CA050001") && fmt.contains("/dev/nvme1n1p1"), "{fmt}");
    let mnt = plan_text_of(b.stage(Stage::Mount));
    let root = mnt.find(&format!("/dev/mapper/{m} /mnt/bko-target\n")).expect(&mnt);
    let boot = mnt.find("/dev/nvme1n1p1 /mnt/bko-target/boot\n").expect(&mnt);
    assert!(root < boot, "{mnt}");
    // The ESP's own mount gets the source's sys_tz offset (Europe/Paris in
    // winter, minuteswest -60), and / doesn't: XFS has no such option.
    let ms: Vec<Vec<String>> = b.stage(Stage::Mount).iter().filter(|c| !c.is_note()).map(|c| c.argv.clone()).collect();
    let esp = ms.iter().find(|a| a[0] == "mount" && a.len() == 7 && a[5] == "/dev/nvme1n1p1").expect(&mnt);
    assert_eq!((esp[2].as_str(), esp[6].as_str()), ("vfat", "/mnt/bko-target/boot"), "{esp:?}");
    assert!(esp[4].split(',').any(|o| o == "time_offset=60"), "{esp:?}");
    let dm = format!("/dev/mapper/{m}");
    let rm: Vec<&Vec<String>> = ms.iter().filter(|a| a[0] == "mount" && a.contains(&dm)).collect();
    assert!(!rm.is_empty() && rm.iter().all(|a| a.iter().all(|x| !x.contains("time_offset="))), "{mnt}");
    let bt = plan_text_of(b.stage(Stage::Boot));
    let remake = format!("chroot /mnt/bko-target sh -c {}\n", shell_quote(KAOS_DRACUT));
    assert_eq!(bt.matches(&remake).count(), 1, "{bt}");
    assert_eq!(b.stage(Stage::Boot).iter().filter(|c| c.shell().contains("dracut -f")).count(), 1, "{bt}");
    assert!(!bt.contains(&shell_quote(DRACUT_EACH_KERNEL)), "{bt}");
    for x in ["mkinitcpio", "--regenerate-all", "grub", "bootctl", "limine bios-install", "limine-install", "limine-entry-tool", "cp /mnt/bko-target/usr/share/limine"] {
        assert!(!bt.contains(x), "{x}: {bt}");
    }
    let nvram = format!("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label '{ENTRY}' --loader '\\limine\\BOOTX64.EFI'\n");
    assert_eq!(bt.matches(&nvram).count(), 1, "{bt}");
    assert!(bt.find(&remake).unwrap() < bt.find(&nvram).unwrap(), "{bt}");
    assert!(b.notes.iter().any(|n| n == "fstab's /tmp (tmpfs) isn't on the layout's disks; not mounted"), "{:?}", b.notes);
    assert!(b.notes.iter().any(|n| n == "Limine: its EFI binary and limine.conf came back with the ESP; nothing to install"), "{:?}", b.notes);
}
