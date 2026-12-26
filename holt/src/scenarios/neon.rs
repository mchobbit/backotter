//! KDE neon (docs/design/kde-neon.md).

use super::{LINUX, MIB, arr, efi_load_option, kali_plan, put, s};
use crate::json::Value;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat};
use crate::testutil::Tree;

/// KDE neon's running kernel, and the one before it (linux-generic-hwe-24.04).
const NEON_KV: &str = "7.0.0-43-generic";

const NEON_KV_OLD: &str = "7.0.0-38-generic";

/// The ESP's PARTUUID, its vfat volume ID, and the root's UUID (`ext::sample`'s).
const NEON_ESP: &str = "bc000000-0000-4000-8000-000000000002";

const NEON_ESP_ID: &str = "BC00-0001";

const NEON_ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";

/// KDE neon User Edition's /etc/os-release (neon's base-files).
const NEON_OS_RELEASE: &str = "PRETTY_NAME=\"KDE neon User Edition\"\nNAME=\"KDE neon\"\nVERSION_ID=\"24.04\"\nVERSION=\"User Edition\"\nVERSION_CODENAME=noble\nID=neon\nID_LIKE=\"ubuntu debian\"\nUBUNTU_CODENAME=noble\nLOGO=start-here-kde-neon\n";

/// KDE neon 24.04 User Edition as Calamares lays out "Erase disk" on UEFI
/// (the neon24 guest, docs/design/kde-neon.md; its dump is
/// tests/corpus/neon24), in small (the ESP is 300 MiB there): GPT with a
/// vfat ESP "EFI" at /boot/efi and an ext4 root, swap a 512 MiB /swapfile
/// that fstab names; initramfs-tools' /boot/initrd.img-K for two kernels;
/// Ubuntu's shim and signed GRUB in EFI/neon (with Ubuntu's stub grub.cfg,
/// and a copy of it in EFI/ubuntu), shim and fbx64.efi at the fallback
/// path.  Booted from NVRAM's "KDE neon User Edition" entry with Secure
/// Boot on and shim's MOK variables set, as a real PC is.
pub(super) fn neon() -> Tree {
    use crate::efi::{GLOBAL, SHIM};
    let t = Tree::new("scn-neon");
    let (k, old) = (NEON_KV, NEON_KV_OLD);
    let root = NEON_ROOT;
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "bc000000-0000-4000-8000-000000000001",
            parts: vec![
                (ESP, NEON_ESP, 2048, 73727, 0, ""),
                (
                    LINUX,
                    "bc000000-0000-4000-8000-000000000003",
                    73728,
                    204_766,
                    0,
                    "",
                ),
            ],
        },
    );
    put(
        &mut img,
        2048,
        &fat::sample::fat32(71680, 0xbc00_0001, "EFI"),
    );
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let (shim, grub, mm) = (vec![1u8; 300], vec![2u8; 400], vec![3u8; 200]);
    let stub = format!(
        "search.fs_uuid {root} root \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n"
    );
    let entry = |kv: &str| {
        format!(
            "\tlinux\t/boot/vmlinuz-{kv} root=UUID={root} ro quiet splash\n\tinitrd\t/boot/initrd.img-{kv}\n"
        )
    };
    let grub_cfg = format!(
        "insmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {root}\nmenuentry 'KDE neon User Edition GNU/Linux' {{\n{}}}\nsubmenu 'Advanced options for KDE neon User Edition GNU/Linux' {{\n\tmenuentry 'KDE neon User Edition GNU/Linux, with Linux {k}' {{\n{}\t}}\n\tmenuentry 'KDE neon User Edition GNU/Linux, with Linux {old}' {{\n{}\t}}\n}}\n",
        entry(k),
        entry(k),
        entry(old)
    );
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 131_039, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{NEON_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0006"), efi_load_option("KDE neon User Edition", 1, 2048, 71680, NEON_ESP, "\\EFI\\neon\\shimx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 6, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 6, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 1])
        .file(&format!("/sys/firmware/efi/efivars/MokListRT-{SHIM}"), [0u8; 8])
        .file("/proc/self/mountinfo", "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/swapfile                               file\t\t524284\t\t0\t\t-2\n")
        .file("/etc/fstab", format!("UUID={root} / ext4 defaults 0 1\nUUID={NEON_ESP_ID} /boot/efi vfat defaults 0 2\n/swapfile swap swap defaults 0 0\n"))
        .file("/usr/lib/os-release", NEON_OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "trixie/sid\n")
        .symlink("/lib", "usr/lib")
        .symlink("/boot/vmlinuz", &format!("vmlinuz-{k}"))
        .symlink("/boot/initrd.img", &format!("initrd.img-{k}"))
        .file("/boot/grub/grub.cfg", &grub_cfg)
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_TIMEOUT=0\nGRUB_DISTRIBUTOR=\"KDE neon User Edition\"\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_THEME=\"/boot/grub/themes/breeze/theme.txt\"\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .file("/boot/efi/EFI/neon/shimx64.efi", &shim)
        .file("/boot/efi/EFI/neon/grubx64.efi", &grub)
        .file("/boot/efi/EFI/neon/mmx64.efi", &mm)
        .file("/boot/efi/EFI/neon/BOOTX64.CSV", "shimx64.efi,neon,,This is the boot entry for neon\n")
        .file("/boot/efi/EFI/neon/grub.cfg", &stub)
        .file("/boot/efi/EFI/ubuntu/grub.cfg", &stub)
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/fbx64.efi", vec![4u8; 100])
        .file("/boot/efi/EFI/BOOT/mmx64.efi", &mm)
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "neon\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} root=UUID={root} ro quiet splash\n"));
    for kv in [k, old] {
        t.file(&format!("/boot/vmlinuz-{kv}"), "k")
            .file(&format!("/boot/initrd.img-{kv}"), "initramfs-tools")
            .file(&format!("/boot/config-{kv}"), "")
            .file(&format!("/boot/System.map-{kv}"), "")
            .dir(&format!("/usr/lib/modules/{kv}/kernel"));
    }
    let pkgs = [
        ("shim-signed", "1.58+15.8-0ubuntu1"),
        ("grub-efi-amd64-signed", "1.202.5+2.12-1ubuntu7.3"),
        ("grub-efi-amd64-bin", "2.12-1ubuntu7.3"),
        ("grub-pc", "2.12-1ubuntu7.3"),
        ("grub-pc-bin", "2.12-1ubuntu7.3"),
        ("grub-common", "2.12-1ubuntu7.3"),
        ("grub2-common", "2.12-1ubuntu7.3"),
        ("mokutil", "0.6.0-2build3"),
        ("linux-generic-hwe-24.04", "7.0.0-43.43~24.04.1"),
        ("linux-image-7.0.0-43-generic", "7.0.0-43.43~24.04.1"),
        ("linux-image-7.0.0-38-generic", "7.0.0-38.38~24.04.1"),
        ("initramfs-tools", "0.142ubuntu25.8"),
        ("efibootmgr", "18-1build2"),
        ("os-prober", "1.81ubuntu4"),
        ("e2fsprogs", "1.47.0-2.4~exp1ubuntu4.1"),
        ("dosfstools", "4.2-1.1build1"),
    ];
    let status: String = pkgs
        .iter()
        .map(|(n, v)| {
            format!(
                "Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"
            )
        })
        .collect();
    t.file("/var/lib/dpkg/status", status);
    t
}

/// KDE neon read back and planned (docs/design/kde-neon.md): supported by
/// its ID; GRUB through shim in EFI/neon from `BootCurrent`, the fallback
/// shim beside it; the swap file, not a partition; initramfs-tools as the
/// generator.  load runs update-initramfs, Ubuntu's grub-install into
/// EFI/neon with no NVRAM write, update-grub (not grub-mkconfig) with
/// os-prober off, and makes the shim entry again: the boot stage
/// tests/corpus/neon24/plan.txt has.
#[test]
fn neon_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = kali_plan(&neon());
    assert_eq!(s(&v, &["os", "id"]), "neon");
    assert_eq!(s(&v, &["os", "version_id"]), "24.04");
    assert_eq!(s(&v, &["os", "version_codename"]), "noble");
    assert_eq!(s(&v, &["os", "pretty_name"]), "KDE neon User Edition");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(true)));
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(s(l, &["package"]), "grub-efi-amd64-signed");
    assert_eq!(s(l, &["shim_package"]), "shim-signed");
    for (p, ver) in [
        ("grub-efi-amd64-signed", "1.202.5+2.12-1ubuntu7.3"),
        ("shim-signed", "1.58+15.8-0ubuntu1"),
        ("initramfs-tools", "0.142ubuntu25.8"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    let kernels: Vec<&str> = arr(&v, &["boot", "kernels", "installed"])
        .iter()
        .map(|x| s(x, &["version"]))
        .collect();
    assert_eq!(
        kernels,
        vec![NEON_KV_OLD, NEON_KV],
        "{}",
        v.at(&["boot", "kernels"]).unwrap().compact()
    );
    assert_eq!(
        arr(&v, &["boot", "grub", "installed_platforms"])[0].as_str(),
        Some("x86_64-efi")
    );
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp, &["device"]), "vda1");
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let files: Vec<(&str, Option<&str>)> = arr(esp, &["contents", "files"])
        .iter()
        .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
        .collect();
    assert!(
        files.contains(&("EFI/BOOT/BOOTX64.EFI", Some("EFI/neon/shimx64.efi"))),
        "{files:?}"
    );
    for f in [
        "EFI/neon/shimx64.efi",
        "EFI/neon/grubx64.efi",
        "EFI/neon/mmx64.efi",
        "EFI/neon/BOOTX64.CSV",
        "EFI/neon/grub.cfg",
        "EFI/ubuntu/grub.cfg",
        "EFI/BOOT/fbx64.efi",
        "EFI/BOOT/mmx64.efi",
    ] {
        assert!(files.iter().any(|(p, _)| *p == f), "{f}: {files:?}");
    }
    assert_eq!(files.len(), 9, "{files:?}");
    let disk = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(disk, &["partition_table", "type"]), "gpt");
    assert_eq!(arr(disk, &["partitions"]).len(), 2);
    assert_eq!(s(disk, &["partitions", "0", "type_name"]), "EFI System");
    assert_eq!(s(disk, &["partitions", "0", "content", "type"]), "vfat");
    assert_eq!(
        s(disk, &["partitions", "0", "content", "uuid"]),
        NEON_ESP_ID
    );
    assert_eq!(s(disk, &["partitions", "1", "content", "type"]), "ext4");
    let swaps = arr(&v, &["storage", "swaps"]);
    assert_eq!(swaps.len(), 1, "{swaps:?}");
    assert_eq!(s(&swaps[0], &["file"]), "/swapfile");
    assert_eq!(s(&swaps[0], &["type"]), "file");
    let fstab = arr(&v, &["storage", "fstab"]);
    assert_eq!(s(&fstab[0], &["resolves_to"]), "vda2");
    assert_eq!(s(&fstab[1], &["resolves_to"]), "vda1");
    assert_eq!(s(&fstab[2], &["spec"]), "/swapfile");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(
        f.contains("mke2fs ") && f.contains("mkfs.fat ") && !f.contains("mkswap "),
        "{f}"
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    // The corpus plan's boot lines, in its order (/dev/sdq there, /dev/vdb here).
    let lines = [
        "chroot /mnt/bko-target update-initramfs -u -k all\n",
        "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=neon --no-nvram\n",
        "[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober",
        "chroot /mnt/bko-target env LANG=C update-grub\n",
        // (bko-holt by its own path: the test binary's here)
        " efi-dedupe /dev/vdb 1 '\\EFI\\neon\\shimx64.efi'\n",
        "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'KDE neon User Edition' --loader '\\EFI\\neon\\shimx64.efi'\n",
    ];
    let mut at = 0;
    for l in lines {
        let i = bt[at..]
            .find(l)
            .unwrap_or_else(|| panic!("{l} not after {at}: {bt}"))
            + at;
        at = i + l.len();
    }
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub-mkconfig")
            && !bt.contains("--removable")
            && !bt.contains("i386-pc")
            && !bt.contains("dracut"),
        "{bt}"
    );
}

/// KDE neon under vm-run, as the neon24 dump has it: OVMF booted the disk
/// from "UEFI Misc Device" (a `PciRoot` path, no file) while NVRAM still
/// lists the installer's entry first in `BootOrder`.  Still EFI/neon (from
/// `BootOrder`), and only the installer's entry, the one with a file, made
/// again.
#[test]
fn neon_fallback_boot() {
    use crate::efi::GLOBAL;
    use crate::efi::real::unhex;
    use crate::load::{Stage, commands::Cmd};
    let t = neon();
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    // Boot0001 of the neon24 dump, its load_option_hex.
    t.file(&var("Boot0001"), unhex("07000000 010000001600550045004600490020004d006900730063002000440065007600690063006500000002010c00d041030a000000000101060000037fff04004eac0881119f594d850ee21a522c59b2"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 6, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
    let (v, b) = kali_plan(&t);
    assert_eq!(s(&v, &["boot", "efi", "boot_current"]), "0001");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(bt.contains("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=neon --no-nvram\n") && bt.contains("env LANG=C update-grub\n"), "{bt}");
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'KDE neon User Edition' --loader '\\EFI\\neon\\shimx64.efi'\n"), "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert!(
        !bt.contains("UEFI Misc Device") && !bt.contains("grub-mkconfig"),
        "{bt}"
    );
}
