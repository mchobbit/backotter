//! AV Linux 25.3.1 (docs/design/av-linux.md): MX Linux 25 underneath, with
//! MX's installer (minstall), and here its encrypted default on a UEFI
//! machine with the slider left alone, in small: GPT with p1 the ESP
//! (`EFI-SYSTEM`), p2 a plain ext4 /boot (`boot`) and p3 one LUKS2 volume
//! opened as `luks-UUID`, ext4 / (`rootAVL-MXe25`) on it with /home inside; one
//! crypttab line without a keyscript (minstall adds that for two volumes);
//! the swap file /swap/swap.
//!
//! Its os-release is Debian 13's verbatim (AV Linux says what it is only in
//! /etc/lsb-release and /etc/mx-version), so the Debian 13 row takes it.
//! GRUB and shim are Debian's, in EFI/AVL-MXe, with the boot entry "AVL-MXe":
//! both names, and the root's label, come from AV Linux's own settings for
//! minstall (/etc/gazelle-installer-data/installer.conf), not from MX's.
//! EFI/debian has only the grub.cfg that minstall copies there.  systemd is
//! PID 1.  The kernel is Liquorix's, whose built-in command line comes
//! before GRUB's words in /proc/cmdline, `BOOT_IMAGE=` too.
//!
//! The files' texts are the image's and what minstall's code writes; no
//! installed AV Linux had been dumped when this was written.

use super::{LINUX, MIB, arr, efi_load_option, ext4_with, plan_text, plan_text_of, put, run, s};
use crate::json::Value;
use crate::load::commands::Built;
use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{fat, luks, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// The image's one kernel, and the command line built into it
/// (`CONFIG_CMDLINE`, its closing space too).
const KV: &str = "7.3.6-1-liquorix-amd64";
const BUILT_IN: &str = "audit=0 intel_pstate=disable amd_pstate=disable split_lock_detect=off ";
/// installer.conf's `ShortName` and `Name`: the directory under EFI/ and the
/// boot entry's label.
const DIR: &str = "AVL-MXe";
const NAME: &str = "AVL-MXe";
const ESP_PART: &str = "a51e0000-0000-4000-8000-000000000001";
const ESP_ID: &str = "A51E-0001";
const BOOT: &str = "a51e0022-1415-4617-8819-1a1b1c1d1e1f";
const ROOT: &str = "a51e0011-1415-4617-8819-1a1b1c1d1e1f";
const LUKS: &str = "a51e0033-1b2a-4c3d-8e4f-5a6b7c8d9e0f";
/// The partitions' starts and sizes in sectors, scaled down from 256 MiB,
/// 1024 MiB and the rest.
const P1: (u64, u64) = (2048, 32768);
const P2: (u64, u64) = (34816, 32768);
const P3: (u64, u64) = (67584, 135_168);
/// The image's /usr/lib/os-release, which /etc/os-release links to.
const OS_RELEASE: &str = "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nVERSION=\"13 (trixie)\"\nVERSION_CODENAME=trixie\nDEBIAN_VERSION_FULL=13.8\nID=debian\nHOME_URL=\"https://www.debian.org/\"\nSUPPORT_URL=\"https://www.debian.org/support\"\nBUG_REPORT_URL=\"https://bugs.debian.org/\"\n";
const LSB_RELEASE: &str = "PRETTY_NAME=\"AVL_MXe 25.3.1- Ease\"\nDISTRIB_ID=AVL_MXe\nDISTRIB_RELEASE=25.3.1-\nDISTRIB_CODENAME=Ease\nDISTRIB_DESCRIPTION=\"AVL_MXe 25.3.1- Ease\"\n";
/// The image's /etc/default/grub without its comments.
const DEFAULT_GRUB: &str = "GRUB_DEFAULT=\"0\"\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=\"$(unset PRETTY_NAME; (. /etc/lsb-release; echo ${PRETTY_NAME:?}) 2>/dev/null || echo Debian)\"\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet threadirqs splash\"\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_GFXMODE=1024x768\nGRUB_DISABLE_RECOVERY=\"true\"\nGRUB_DISABLE_OS_PROBER=false\nGRUB_THEME=\"/boot/grub/themes/AVL-MXe/theme.txt\"\n";

fn var(n: &str) -> String {
    format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL)
}

/// GRUB's words, which follow the built-in ones in /proc/cmdline.
fn grubs_words() -> String {
    format!("BOOT_IMAGE=/vmlinuz-{KV} root=UUID={ROOT} ro quiet threadirqs splash\n")
}

/// minstall's LUKS2 header (`cryptsetup --key-size=512 --hash=sha512
/// luksFormat`): cryptsetup's defaults, but SHA-512 for the key.
fn luks2_sha512() -> Vec<u8> {
    let mut img = luks::sample::luks2_plain(LUKS, "");
    // Its two JSON areas, each after a 4 KiB binary header.
    for area in [4096..16384, 20480..32768] {
        for i in area {
            if img[i..].starts_with(b"sha256") {
                img[i..i + 6].copy_from_slice(b"sha512");
            }
        }
    }
    luks::sample::seal(&mut img);
    img
}

/// The installed machine on nvme0n1, GRUB in the directory `dir` under EFI/
/// (minstall's is `DIR`).
fn avlinux(dir: &str) -> Tree {
    let t = Tree::new(&format!("scn-avlinux-{dir}"));
    let mut img = vec![0u8; 100 * MIB];
    let last = |(start, size): (u64, u64)| start + size - 1;
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "a51e0000-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PART, P1.0, last(P1), 0, "primary"),
                (
                    LINUX,
                    "a51e0000-0000-4000-8000-000000000002",
                    P2.0,
                    last(P2),
                    0,
                    "primary",
                ),
                (
                    LINUX,
                    "a51e0000-0000-4000-8000-000000000003",
                    P3.0,
                    last(P3),
                    0,
                    "primary",
                ),
            ],
        },
    );
    put(
        &mut img,
        P1.0 as usize,
        &fat::sample::fat32(P1.1 as u32, 0xa51e_0001, "EFI-SYSTEM"),
    );
    put(&mut img, P2.0 as usize, &ext4_with("boot", BOOT));
    put(&mut img, P3.0 as usize, &luks2_sha512());
    let hex = LUKS.replace('-', "");
    let name = format!("luks-{LUKS}");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, P1.0, P1.1, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, P2.0, P2.1, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, P3.0, P3.1, &img)
        .file("/sys/block/nvme0n1/device/model", "QEMU NVMe Ctrl\n")
        .file("/sys/block/nvme0n1/device/serial", "BKOAVLTEST\n")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../nvme0n1p1")
        .disk("dm-0", "253:0", &ext4_with("rootAVL-MXe25", ROOT), 512)
        .file("/sys/block/dm-0/dm/name", format!("{name}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{hex}-{name}\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{name}"), "../dm-0")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option(NAME, 1, P1.0, P1.1, ESP_PART, &format!("\\EFI\\{dir}\\shimx64.efi")))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        // Off: the kernel isn't signed.
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", format!("26 1 253:0 / / rw,noatime shared:1 - ext4 /dev/mapper/{name} rw,lazytime\n27 26 259:2 / /boot rw,noatime shared:2 - ext4 /dev/nvme0n1p2 rw,lazytime\n28 27 259:1 / /boot/efi rw,noatime shared:3 - vfat /dev/nvme0n1p1 rw,lazytime,fmask=0113,dmask=0002,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\n"))
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/swap/swap                              file\t\t1020\t\t0\t\t-2\n")
        .file("/swap/swap", misc::sample::swap(256, ""))
        .file("/proc/cmdline", format!("{BUILT_IN} {}", grubs_words()))
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "avltest\n")
        .file("/usr/lib/os-release", OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "13.8\n")
        .file("/etc/lsb-release", LSB_RELEASE)
        .file("/etc/mx-version", "AVL_MXe-25.3.1-E-XFCE4_x64 Ease December 5, 2026\n")
        // makeFstab's and swapman's lines, and makeCrypttab's for one volume
        // on a disk that doesn't rotate and can discard.
        .file("/etc/fstab", format!("# Pluggable devices are handled by uDev, they are not in fstab\n/dev/mapper/{name} / ext4 noatime,lazytime 1 1\nUUID={BOOT} /boot ext4 noatime,lazytime 1 1\nUUID={ESP_ID} /boot/efi vfat noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8 0 0\n/swap/swap swap swap defaults 0 0\n"))
        .file("/etc/crypttab", format!("{name} UUID={LUKS} none luks,no-read-workqueue,no-write-workqueue,discard\n"))
        .symlink("/lib", "usr/lib")
        .symlink("/sbin", "usr/sbin")
        .symlink("/usr/sbin/init", "../lib/systemd/systemd")
        // The init scripts are there beside systemd's units.
        .file("/etc/init.d/cryptdisks", "#!/bin/sh\n")
        .file("/etc/init.d/cryptdisks-early", "#!/bin/sh\n")
        .file(&format!("/boot/vmlinuz-{KV}"), "k")
        .file(&format!("/boot/initrd.img-{KV}"), "initramfs-tools")
        .file(&format!("/boot/config-{KV}"), format!("CONFIG_CMDLINE_BOOL=y\nCONFIG_CMDLINE=\"{BUILT_IN}\"\nCONFIG_BLK_DEV_NVME=y\nCONFIG_EXT4_FS=y\nCONFIG_DM_CRYPT=m\nCONFIG_MODULE_COMPRESS_ZSTD=y\n"))
        .file(&format!("/boot/System.map-{KV}"), "")
        .symlink("/vmlinuz", &format!("boot/vmlinuz-{KV}"))
        .symlink("/initrd.img", &format!("boot/initrd.img-{KV}"))
        .file(&format!("/usr/lib/modules/{KV}/kernel/drivers/md/dm-crypt.ko.zst"), "x")
        .file("/boot/grub/themes/AVL-MXe/theme.txt", "")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/grub/grub.cfg", format!("insmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {BOOT}\nset theme=($root)/grub/themes/AVL-MXe/theme.txt\nmenuentry 'AVL_MXe 25.3.1- Ease' --class avl_mxe --class gnu-linux --class gnu --class os $menuentry_id_option 'gnulinux-simple-{ROOT}' {{\n\tlinux\t/vmlinuz-{KV} root=UUID={ROOT} ro  quiet threadirqs splash\n\tinitrd\t/initrd.img-{KV}\n}}\n"))
        .file("/etc/default/grub", DEFAULT_GRUB)
        .dir("/etc/default/grub.d")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\nKEYMAP=n\nCOMPRESS=zstd\nDEVICE=\nNFSROOT=auto\nRUNSIZE=10%\nFSTYPE=auto\n")
        .file("/etc/initramfs-tools/modules", "vmd\n");
    // grub-install --force-extra-removable's two places, and the files that
    // minstall copies: fbx64.efi to EFI/BOOT, grub.cfg to EFI/debian.
    let (shim, grub, mm, fb) = (
        vec![1u8; 300],
        vec![2u8; 400],
        vec![3u8; 200],
        vec![4u8; 100],
    );
    let stub = format!(
        "search.fs_uuid {BOOT} root \nset prefix=($root)'/grub'\nconfigfile $prefix/grub.cfg\n"
    );
    let efi = |f: &str| format!("/boot/efi/EFI/{f}");
    t.file(&efi(&format!("{dir}/shimx64.efi")), &shim)
        .file(&efi(&format!("{dir}/grubx64.efi")), &grub)
        .file(&efi(&format!("{dir}/mmx64.efi")), &mm)
        .file(&efi(&format!("{dir}/fbx64.efi")), &fb)
        .file(&efi(&format!("{dir}/grub.cfg")), &stub)
        .file(
            &efi(&format!("{dir}/BOOTX64.CSV")),
            "shimx64.efi,MX Linux,,This is the boot entry for MX Linux\n",
        )
        .file(&efi("BOOT/BOOTX64.EFI"), &shim)
        .file(&efi("BOOT/grubx64.efi"), &grub)
        .file(&efi("BOOT/mmx64.efi"), &mm)
        .file(&efi("BOOT/fbx64.efi"), &fb)
        .file(&efi("debian/grub.cfg"), &stub);
    // The image has grub-pc and not grub-efi-amd64; a part of its packages.
    let status: String = [
        ("grub-pc", "2.12-9+deb13u4"),
        ("grub-efi-amd64-bin", "2.12-9+deb13u4"),
        ("grub-efi-amd64-signed", "1+2.12+9+deb13u4"),
        ("grub-common", "2.12-9+deb13u4"),
        ("grub2-common", "2.12-9+deb13u4"),
        ("shim-signed", "1.51~1+deb13u1+16.1-2~deb13u1"),
        ("linux-image-7.3.6-1-liquorix-amd64", "7.3-8mx25ahs"),
        ("initramfs-tools", "0.148.4"),
        ("cryptsetup", "2:2.7.5-2"),
        ("cryptsetup-initramfs", "2:2.7.5-2"),
        ("systemd-sysv", "257.13-1~deb13u1"),
        ("efibootmgr", "18-2"),
        ("os-prober", "1.83"),
        ("e2fsprogs", "1.47.2-3+b12"),
        ("dosfstools", "4.2-1.2"),
    ]
    .iter()
    .map(|(n, v)| {
        format!("Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n")
    })
    .collect();
    t.file("/var/lib/dpkg/status", status);
    t
}

/// T dumped (which checks that bko-holt accepts it) and planned onto a
/// second disk.
fn planned(t: &Tree) -> (Value, Built) {
    let v = run(t, true, FakeRunner::default());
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
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    (v, b)
}

fn grub_install(dir: &str) -> String {
    format!(
        "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={dir} --no-nvram\n"
    )
}

/// The dump: Debian 13 by its os-release, GRUB through shim, the three
/// partitions, crypttab's one line, the swap file, the Liquorix kernel; and
/// of /proc/cmdline what GRUB gave, behind the kernel's own words.
#[test]
fn avlinux_dump() {
    let (v, _) = planned(&avlinux(DIR));
    assert_eq!(
        (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
        ("debian", "13")
    );
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(
        v.at(&["boot", "loader", "via_shim"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    let parts: Vec<&str> = arr(&v, &["storage", "disks", "0", "partitions"])
        .iter()
        .map(|p| s(p, &["content", "type"]))
        .collect();
    assert_eq!(parts, ["vfat", "ext4", "crypto_LUKS"]);
    assert_eq!(arr(&v, &["storage", "crypttab"]).len(), 1);
    let ct = v.at(&["storage", "crypttab", "0"]).unwrap();
    assert_eq!(s(ct, &["name"]), format!("luks-{LUKS}"));
    assert_eq!(s(ct, &["resolves_to"]), "nvme0n1p3");
    let opts: Vec<&str> = arr(ct, &["options"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        opts,
        ["luks", "no-read-workqueue", "no-write-workqueue", "discard"]
    );
    let swap = v.at(&["storage", "swaps", "0"]).unwrap();
    assert_eq!(
        (s(swap, &["type"]), s(swap, &["file"])),
        ("file", "/swap/swap")
    );
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(kernels.len(), 1);
    assert_eq!(s(&kernels[0], &["version"]), KV);
    for k in ["running", "modules_installed"] {
        assert_eq!(kernels[0].get(k), Some(&Value::Bool(true)), "{k}");
    }
    let words: Vec<&str> = arr(&v, &["boot", "cmdline", "words"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let want = format!("{BUILT_IN}{}", grubs_words());
    assert_eq!(words, want.split_whitespace().collect::<Vec<_>>());
    let picked = v.at(&["boot", "cmdline", "storage"]).unwrap();
    assert_eq!(
        picked.compact(),
        format!(r#"{{"BOOT_IMAGE":"/vmlinuz-{KV}","root":"UUID={ROOT}","ro":""}}"#)
    );
}

/// The plan: the LUKS2 volume and the filesystems as they were, then the
/// initramfs of every kernel there is, GRUB in EFI/AVL-MXe alone, its menu, and
/// the entry "AVL-MXe" for the shim.
#[test]
fn avlinux_plan() {
    let (_, b) = planned(&avlinux(DIR));
    let p = plan_text(&b);
    let map = format!("/dev/mapper/luks-{LUKS}");
    for want in [
        " --type=luks2 --cipher=aes-xts-plain64 --key-size=512 ".to_string(),
        format!(" --hash=sha512 --luks2-metadata-size=16384 --luks2-keyslots-size=16744448 --uuid={LUKS} /dev/nvme1n1p3\n"),
        format!("cryptsetup open /dev/nvme1n1p3 luks-{LUKS}\n"),
        " -n EFI-SYSTEM ".to_string(),
        format!(" -U {BOOT} -L boot "),
        format!(" -U {ROOT} -L rootAVL-MXe25 "),
        format!("mount -t ext4 -o noatime,lazytime {map} /mnt/bko-target\n"),
        "mount -t vfat -o noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8 /dev/nvme1n1p1 /mnt/bko-target/boot/efi\n".to_string(),
    ] {
        assert!(p.contains(&want), "{want}\n{p}");
    }
    assert_eq!(p.matches("cryptsetup luksFormat").count(), 1, "{p}");
    let bt = plan_text_of(b.stage(Stage::Boot));
    let mut at = 0;
    for step in [
        "chroot /mnt/bko-target update-initramfs -u -k all\n",
        &grub_install(DIR),
        "chroot /mnt/bko-target env LANG=C update-grub\n",
        "efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label AVL-MXe --loader '\\EFI\\AVL-MXe\\shimx64.efi'\n",
    ] {
        at += bt[at..]
            .find(step)
            .unwrap_or_else(|| panic!("no {step}in its place: {bt}"));
    }
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(!p.contains("EFI/debian") && !p.contains("=debian"), "{p}");
}

/// Nothing in bko-holt tells AV Linux from Debian 13, nor looks at where
/// GRUB's words are in /proc/cmdline: without the built-in ones, and without
/// AV Linux's name, the plan is the same.
#[test]
fn avlinux_is_planned_as_debian_13() {
    let t = avlinux(DIR);
    let (_, b) = planned(&t);
    for f in ["/etc/lsb-release", "/etc/mx-version"] {
        std::fs::remove_file(t.p(f)).unwrap();
    }
    t.file("/proc/cmdline", grubs_words());
    let (_, plain) = planned(&t);
    assert_eq!(plan_text(&b), plan_text(&plain));
    assert_eq!(b.notes, plain.notes);
}

/// A Debian 13 whose loader is in a directory by a name nobody knows (an MX
/// respin with its own installer.conf) keeps it, with its boot entry and
/// without: it is the one directory with a loader (EFI/debian has none).
#[test]
fn a_debian_13_keeps_a_made_up_efi_directory() {
    let t = avlinux("Studio");
    for entry in [true, false] {
        if !entry {
            for n in ["Boot0001", "BootOrder", "BootCurrent"] {
                std::fs::remove_file(t.p(&var(n))).unwrap();
            }
        }
        let (_, b) = planned(&t);
        let bt = plan_text_of(b.stage(Stage::Boot));
        assert!(bt.contains(&grub_install("Studio")), "{entry}: {bt}");
        assert_eq!(bt.matches("grub-install").count(), 1, "{entry}: {bt}");
        assert_eq!(
            bt.contains("--loader '\\EFI\\Studio\\shimx64.efi'\n"),
            entry,
            "{bt}"
        );
        assert!(!bt.contains("debian"), "{entry}: {bt}");
    }
}
