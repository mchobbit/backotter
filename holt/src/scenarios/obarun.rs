//! Obarun (Arch underneath, 66 as init; docs/design/obarun.md) as
//! `testvm/realworld/obarun-bootstrap.sh` installs it from the JWM ISO
//! 2026.12.01 and `obinstall-cli`, with the user's manual LUKS2 + XFS root
//! (in small: the ESP is 1 GiB there).  Every file's text is the rehearsal's
//! installed disk's (run 2, read 2026-12-15), but the UUIDs where the
//! sample images fix their own.

use super::{LINUX, arr, efi_load_option, plan_text_of, put, run, s};
use crate::efi::GLOBAL;
use crate::json::Value;
use crate::load::commands::Built;
use crate::load::{Stage, codes::ProblemCode};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{fat, luks, xfs};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
/// `uname -r` of Arch's linux 7.3.8.arch1-1 (Obarun takes Arch's kernel).
const KV: &str = "7.3.8-arch1-1";
const ESP_PARTUUID: &str = "0ba70ba7-0000-4000-8000-000000000001";
const LUKS_PARTUUID: &str = "0ba70ba7-0000-4000-8000-000000000002";
/// The LUKS2 container's UUID (the rehearsal's), opened as `cryptroot`.
const LUKS: &str = "248146cd-0312-4dad-bdbb-55b3d44852b5";
/// The ESP's FAT volume id (the rehearsal's: `fat::sample::fat32`'s serial).
const ESP_ID: &str = "E133-C0FE";
/// The root's XFS (`xfs::sample::image`'s UUID).
const ROOT: &str = "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf";
/// Obarun's /usr/lib/os-release (/etc/os-release links to it): no
/// `VERSION_ID`, `ID_LIKE=arch` (osrel.rs's test has the same).
const OS_RELEASE: &str = "NAME=\"Obarun Linux\"\nPRETTY_NAME=\"Obarun Linux\"\nID=obarun\nBUILD_ID=rolling\nANSI_COLOR=\"38;2;23;147;209\"\nHOME_URL=\"https://web.obarun.org/\"\nDOCUMENTATION_URL=\"https://wiki.obarun.org/\"\nSUPPORT_URL=\"https://forum.obarun.org/\"\nBUG_REPORT_URL=\"https://git.obarun.org/groups/pkg/-/issues\"\nID_LIKE=arch\n";
/// The bootstrap's mkinitcpio.conf: `encrypt` before `filesystems`, and
/// `dmsetup` in BINARIES (Obarun's 95-dm-notify.rules names
/// `$env{DM_SBIN_PATH}/dmsetup`, which `add_udev_rule` skips).
const MKINITCPIO_CONF: &str = "# vim:set ft=sh\nMODULES=()\nBINARIES=(dmsetup)\nFILES=()\nHOOKS=(base udev autodetect microcode modconf kms keyboard keymap consolefont block encrypt filesystems fsck)\nCOMPRESSION=\"gzip\"\n";
/// The bootstrap's GRUB command line (the package's was empty).
const CMDLINE_LINUX: &str = "cryptdevice=UUID=248146cd-0312-4dad-bdbb-55b3d44852b5:cryptroot root=/dev/mapper/cryptroot";
/// grub-mkconfig's `linux` line words after the image: its own
/// `root=UUID=` first, then `GRUB_CMDLINE_LINUX` and `_DEFAULT`.
fn kernel_args() -> String {
    format!("root=UUID={ROOT} ro {CMDLINE_LINUX} loglevel=3 quiet")
}

/// /etc/default/grub as the bootstrap leaves it (grub 2:2.16-1's, Obarun's
/// GRUB_DISTRIBUTOR, the cryptdevice= line).
fn default_grub() -> String {
    format!("# GRUB boot loader configuration\n\nGRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=\"Obarun\"\nGRUB_CMDLINE_LINUX_DEFAULT=\"loglevel=3 quiet\"\nGRUB_CMDLINE_LINUX=\"{CMDLINE_LINUX}\"\n\n# Preload both GPT and MBR modules so that they are not missed\nGRUB_PRELOAD_MODULES=\"part_gpt part_msdos\"\nGRUB_TIMEOUT_STYLE=menu\nGRUB_TERMINAL_INPUT=console\nGRUB_GFXMODE=auto\nGRUB_GFXPAYLOAD_LINUX=keep\nGRUB_DISABLE_RECOVERY=true\n")
}

/// grub-mkconfig's grub.cfg, its 10_linux part: /boot is the ESP, so
/// GRUB's root is the FAT and the paths are at its top.
fn grub_cfg() -> String {
    let entry = |title: &str, id: &str, tab: &str| {
        format!("{tab}menuentry '{title}' --class obarun --class gnu-linux --class gnu --class os $menuentry_id_option '{id}' {{\n{tab}\tload_video\n{tab}\tset gfxpayload=keep\n{tab}\tinsmod gzio\n{tab}\tinsmod part_gpt\n{tab}\tinsmod fat\n{tab}\tsearch --no-floppy --fs-uuid --set=root {ESP_ID}\n{tab}\techo\t'Loading Linux linux ...'\n{tab}\tlinux\t/vmlinuz-linux {}\n{tab}\techo\t'Loading initial ramdisk ...'\n{tab}\tinitrd\t/amd-ucode.img /initramfs-linux.img\n{tab}}}\n", kernel_args())
    };
    format!(
        "### BEGIN /etc/grub.d/00_header ###\ninsmod part_gpt\ninsmod part_msdos\nset default=\"0\"\n### END /etc/grub.d/00_header ###\n\n### BEGIN /etc/grub.d/10_linux ###\n{}submenu 'Advanced options for Obarun Linux' $menuentry_id_option 'gnulinux-advanced-{ROOT}' {{\n{}}}\n### END /etc/grub.d/10_linux ###\n",
        entry("Obarun Linux", &format!("gnulinux-simple-{ROOT}"), ""),
        entry("Obarun Linux, with Linux linux", &format!("gnulinux-linux-advanced-{ROOT}"), "\t"),
    )
}

/// genfstab -U's /etc/fstab: / by the XFS's UUID, /boot (the ESP) by its id.
fn fstab() -> String {
    format!("# Static information about the filesystems.\n# See fstab(5) for details.\n\n# <file system> <dir> <type> <options> <dump> <pass>\n# /dev/mapper/cryptroot\nUUID={ROOT}\t/         \txfs       \trw,relatime,inode64,logbufs=8,logbsize=32k,noquota\t0 1\n\n# /dev/nvme0n1p1\nUUID={ESP_ID}      \t/boot     \tvfat      \trw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro\t0 2\n\n")
}

/// cryptsetup's /etc/crypttab, comments only: the initramfs opens the root.
const CRYPTTAB: &str = "# Configuration for encrypted block devices.\n# See crypttab(5) for details.\n\n# NOTE: Do not list your root (/) partition here, it must be set up\n#       beforehand by the initramfs (/etc/mkinitcpio.conf).\n\n# <name>       <device>                                     <password>              <options>\n# home         UUID=b8ad5c18-f445-495d-9095-c9ec4f9d2f37    /etc/mypassword1\n# data1        /dev/sda3                                    /etc/mypassword2\n# data2        /dev/sda5                                    /etc/cryptfs.key\n# swap         /dev/sdx4                                    /dev/urandom            swap,cipher=aes-cbc-essiv:sha256,size=256\n# vol          /dev/sdb7                                    none\n";

/// Obarun on its `NVMe` disk: GPT, p1 the ESP (FAT32, no GPT name) mounted
/// at /boot, holding linux's kernel, its one mkinitcpio image (the preset's
/// `default` only) and amd-ucode, GRUB's grub/ and `EFI/obarun/grubx64.efi`
/// with its copy at the fallback path (obinstall's), and syslinux's
/// splash.png (the package is installed; nothing boots it); p2 LUKS2 with
/// cryptsetup's defaults, opened as cryptroot, holding / on XFS.  66 as
/// init (/sbin/init an execline script running `66 boot`, boot@system's
/// settings under /etc/66/conf), root's shell zsh; booted from obinstall's
/// NVRAM entry `obarun`.
fn obarun() -> Tree {
    let t = Tree::new("scn-obarun");
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "0ba70ba7-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PARTUUID, 4096, 69631, 0, ""),
                (LINUX, LUKS_PARTUUID, 69632, 131_038, 0, ""),
            ],
        },
    );
    put(&mut img, 4096, &fat::sample::fat32(65536, 0xe133_c0fe, ""));
    put(&mut img, 69632, &luks::sample::luks2_plain(LUKS, ""));
    let hex = LUKS.replace('-', "");
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let grub_efi = vec![9u8; 400];
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 4096, 65536, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 69632, 61407, &img)
        .file("/sys/block/nvme0n1/device/model", "QEMU NVMe Ctrl\n")
        .file("/sys/block/nvme0n1/queue/rotational", "0\n")
        .file("/sys/block/nvme0n1/nvme0n1p2/holders/dm-0", "")
        .disk("dm-0", "253:0", &xfs::sample::image(""), 512)
        .file("/sys/block/dm-0/dm/name", "cryptroot\n")
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{hex}-cryptroot\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p2", "")
        .symlink("/dev/mapper/cryptroot", "../dm-0")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PARTUUID}"), "../../nvme0n1p1")
        .symlink(&format!("/dev/disk/by-partuuid/{LUKS_PARTUUID}"), "../../nvme0n1p2")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0002"), efi_load_option("obarun", 1, 4096, 65536, ESP_PARTUUID, "\\EFI\\obarun\\grubx64.efi"))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 2, 0, 1, 0, 0, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            "26 1 253:0 / / rw,relatime shared:1 - xfs /dev/mapper/cryptroot rw,attr2,inode64,logbufs=8,logbsize=32k,noquota\n27 26 259:1 / /boot rw,relatime shared:2 - vfat /dev/nvme0n1p1 rw,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,utf8,errors=remount-ro\n28 26 0:31 / /tmp rw,nosuid,nodev,noatime shared:3 - tmpfs tmp rw,inode64,huge=advise\n",
        )
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n")
        .file("/etc/fstab", fstab())
        .file("/etc/crypttab", CRYPTTAB)
        .file("/usr/lib/os-release", OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/mkinitcpio.conf", MKINITCPIO_CONF)
        .file(
            "/etc/mkinitcpio.d/linux.preset",
            "# mkinitcpio preset file for the 'linux' package\n\n#ALL_config=\"/etc/mkinitcpio.conf\"\nALL_kver=\"/boot/vmlinuz-linux\"\n\nPRESETS=('default')\n#PRESETS=('default' 'fallback')\n\n#default_config=\"/etc/mkinitcpio.conf\"\ndefault_image=\"/boot/initramfs-linux.img\"\n",
        )
        .file("/etc/default/grub", default_grub())
        .file("/etc/vconsole.conf", "KEYMAP=us\n")
        .file("/etc/hostname", "obaruntest\n")
        .file("/etc/adjtime", "0.000000 1797320621 0.000000\n1797320621\nUTC\n")
        .symlink("/etc/localtime", "/usr/share/zoneinfo/UTC")
        .file("/etc/locale.conf", "LANG=en_US.UTF-8\n")
        .file("/sbin/init", "#!/usr/bin/execlineb -P\n\n66 boot\n")
        .file("/usr/bin/66", "6")
        .file("/usr/bin/66-scandir", "6")
        .file(
            "/etc/66/conf/boot@system/0.9.2.0/boot@system",
            "CRYPTTAB=!yes\nHOSTNAME=!obaruntest\nKEYMAP=!us\nTZ=UTC\nLVM=!no\nBTRFS=!no\nSWAP=!no\nTTY=!2\nFONT=!lat9w-16\nFSTAB=!yes\nHARDWARECLOCK=UTC\n",
        )
        .file("/usr/lib/modules/7.3.8-arch1-1/pkgbase", "linux\n")
        .file("/usr/lib/modules/7.3.8-arch1-1/vmlinuz", "k")
        .dir("/usr/lib/modules/7.3.8-arch1-1/kernel/fs/xfs")
        .symlink("/lib", "usr/lib")
        .file("/boot/vmlinuz-linux", "k")
        .file("/boot/initramfs-linux.img", "host-only")
        .file("/boot/amd-ucode.img", "ucode")
        .file("/boot/grub/grub.cfg", grub_cfg())
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/syslinux/splash.png", "png")
        .file("/boot/EFI/obarun/grubx64.efi", &grub_efi)
        .file("/boot/EFI/BOOT/BOOTX64.EFI", &grub_efi)
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "obaruntest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-linux {}\n", kernel_args()));
    for (n, ver) in [
        ("linux", "7.3.8.arch1-1"),
        ("grub", "2:2.16-1"),
        ("mkinitcpio", "42.2-1"),
        ("cryptsetup", "2.8.9-1"),
        ("device-mapper", "2.03.44-2"),
        ("eudev", "3.3.0-2"),
        ("xfsprogs", "7.2.1-1"),
        ("dosfstools", "4.2-5"),
        ("efibootmgr", "18-4"),
        ("amd-ucode", "20261124-1"),
        ("syslinux", "6.04.pre3.r3.g05ac953c-9"),
        ("66", "0.9.2.0-1"),
        ("boot@-66serv", "4.0.0-1"),
        ("zsh", "5.9.2-1"),
    ] {
        t.file(
            &format!("/var/lib/pacman/local/{n}-{ver}/desc"),
            format!("%NAME%\n{n}\n\n%VERSION%\n{ver}\n\n%ARCH%\nx86_64\n"),
        );
    }
    t
}

/// The plan of a dump, the source disk nvme0n1 going to nvme1n1, with
/// load's EXTRA arguments.
fn plan(v: &Value, extra: &[&str]) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = ["l.json"].iter().chain(extra).map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "nvme1n1".into())],
            ..Mapping::default()
        },
    )
}

/// Obarun read back (docs/design/obarun.md, "What bko-holt's restore
/// meets"): supported by its ID with no `VERSION_ID`; UEFI, GRUB from
/// `BootCurrent`'s entry (\EFI\obarun\grubx64.efi), not syslinux, whose
/// package is installed too; mkinitcpio as the generator; the ESP at /boot;
/// the LUKS2 container under / with no crypttab line, the encrypt hook's
/// `cryptdevice=` in /etc/default/grub; the passphrase typed under
/// vconsole.conf's keymap (the keymap hook comes before encrypt).
#[test]
fn obarun_dump() {
    let v = run(&obarun(), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "obarun");
    assert!(v.at(&["os", "version_id"]).is_none_or(Value::is_null), "{}", v.get("os").unwrap().compact());
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub", "{}", l.compact());
    // Arch's one `grub` package is both platforms' GRUB, so it names no
    // EFI package, as on Arch.
    assert!(l.get("package").is_none_or(Value::is_null), "{}", l.compact());
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    assert_eq!(s(&v, &["boot", "efi", "boot_current"]), "0002");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitcpio");
    assert_eq!(s(&v, &["boot", "packages", "mkinitcpio"]), "42.2-1");
    assert_eq!(
        s(&v, &["boot", "grub", "default_grub", "GRUB_CMDLINE_LINUX"]),
        CMDLINE_LINUX
    );
    assert_eq!(s(&arr(&v, &["boot", "esps"])[0], &["mounted_at"]), "/boot");
    assert!(arr(&v, &["storage", "crypttab"]).is_empty());
    let parts = arr(&v, &["storage", "disks", "0", "partitions"]);
    assert_eq!(s(&parts[0], &["content", "type"]), "vfat");
    let c = parts[1].get("content").unwrap();
    assert_eq!(s(c, &["type"]), "crypto_LUKS");
    assert_eq!(s(c, &["uuid"]), LUKS);
    assert_eq!(s(c, &["version"]), "2", "{}", c.compact());
    let dm = &arr(&v, &["storage", "dm_devices"])[0];
    assert_eq!(s(dm, &["dm", "dm_name"]), "cryptroot");
    assert_eq!(s(dm, &["content", "type"]), "xfs");
    assert_eq!(s(dm, &["content", "uuid"]), ROOT);
    // The console keymap from vconsole.conf (boot@system's KEYMAP=!us says
    // the same; mkinitcpio's keymap hook reads vconsole.conf).
    let kb = v.get("keyboard").unwrap().compact();
    assert!(kb.contains("/etc/vconsole.conf") && kb.contains("mkinitcpio HOOKS has keymap"), "{kb}");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// Obarun planned: the LUKS2 container made again with its UUID and name
/// (so GRUB's `cryptdevice=UUID=` and grub.cfg stay right: load doesn't
/// touch /etc/default/grub), XFS / and the ESP with theirs (fstab's
/// UUIDs); the boot stage runs `mkinitcpio -P` from the restored
/// mkinitcpio.conf (its BINARIES=(dmsetup) as restored: load doesn't edit
/// it), grub-install to EFI/obarun on the ESP at /boot, the fallback copy
/// renewed, grub-mkconfig, then obinstall's NVRAM entry again.  Nothing of
/// syslinux.
#[test]
fn obarun_restore() {
    let v = run(&obarun(), true, FakeRunner::default());
    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let keys: Vec<(String, &str, bool)> = b.keys.iter().map(|k| (k.names[0].clone(), k.unlock, k.given)).collect();
    assert_eq!(keys, [("cryptroot".to_string(), "passphrase", false)]);
    let asm = plan_text_of(b.stage(Stage::Assemble));
    let fl: Vec<&str> = asm.lines().filter(|l| l.starts_with("cryptsetup luksFormat")).collect();
    assert_eq!(fl.len(), 1, "{asm}");
    assert!(fl[0].contains("--type=luks2") && fl[0].ends_with(&format!(" --uuid={LUKS} /dev/nvme1n1p2")), "{asm}");
    assert!(asm.contains("/dev/nvme1n1p2 cryptroot\n"), "{asm}");
    let fmt = plan_text_of(b.stage(Stage::Format));
    assert!(fmt.contains("mkfs.xfs") && fmt.contains(ROOT) && fmt.contains("/dev/mapper/cryptroot"), "{fmt}");
    assert!(fmt.contains("mkfs.fat") && fmt.contains("E133C0FE") && fmt.contains("/dev/nvme1n1p1"), "{fmt}");
    let mnt = plan_text_of(b.stage(Stage::Mount));
    let root = mnt.find("/dev/mapper/cryptroot /mnt/bko-target\n").expect(&mnt);
    let boot = mnt.find("/dev/nvme1n1p1 /mnt/bko-target/boot\n").expect(&mnt);
    assert!(root < boot, "{mnt}");
    let bt = plan_text_of(b.stage(Stage::Boot));
    let mk = "chroot /mnt/bko-target mkinitcpio -P\n";
    assert_eq!(bt.matches(mk).count(), 1, "{bt}");
    let install = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot --bootloader-id=obarun --no-nvram\n";
    let fallback = "cp /mnt/bko-target/boot/EFI/obarun/grubx64.efi /mnt/bko-target/boot/EFI/BOOT/BOOTX64.EFI\n";
    let cfg = "chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n";
    let nvram = "efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label obarun --loader '\\EFI\\obarun\\grubx64.efi'\n";
    let at = |x: &str| bt.find(x).unwrap_or_else(|| panic!("{x}: {bt}"));
    assert!(at(mk) < at(install) && at(install) < at(fallback) && at(fallback) < at(cfg) && at(cfg) < at(nvram), "{bt}");
    for x in ["syslinux", "extlinux", "dracut", "update-initramfs"] {
        assert!(!bt.contains(x), "{x}: {bt}");
    }
    // Neither the GRUB settings nor mkinitcpio.conf are edited anywhere: the
    // restored files are the source's.
    let all: String = [Stage::Partition, Stage::Assemble, Stage::Format, Stage::Mount, Stage::Restore, Stage::Boot, Stage::Close]
        .iter()
        .map(|st| plan_text_of(b.stage(*st)))
        .collect();
    for x in ["/etc/default/grub", "mkinitcpio.conf", "/etc/crypttab"] {
        assert!(!all.contains(x), "{x}: {all}");
    }
}

/// --new-uuids is refused, so a restore never makes the LUKS2 container
/// under another UUID that GRUB's `cryptdevice=UUID=` wouldn't follow.
#[test]
fn obarun_new_uuids_refused() {
    let v = run(&obarun(), true, FakeRunner::default());
    let b = plan(&v, &["--new-uuids"]);
    assert!(
        b.coded_problems().iter().any(|p| p.code == ProblemCode::Unsupported && p.str_field("what") == Some("--new-uuids")),
        "{:?}",
        b.coded_problems()
    );
}
