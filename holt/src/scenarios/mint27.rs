//! Linux Mint 27 "Adrien" (docs/design/mint27.md): live-installer's
//! automated encrypted install ("Erase disk", "Encrypt the system") on a
//! UEFI machine, as linuxmint-27-xfce-64bit.iso's
//! /usr/lib/live-installer/{installer,partitioning}.py make it, in small:
//! GPT on an NVMe disk with p1 "EFI System Partition" (vfat FAT32, no
//! label, /boot/efi, `umask=0077`), p2 (no name, ext4 /boot) and p3 (no
//! name, LUKS2 by `cryptsetup luksFormat -c aes-xts-plain64 -h sha256 -s
//! 512`, opened as `cryptroot`, ext4 / straight on it: no LVM).  Swap is
//! a /swapfile on /; fstab by UUID with each line's `# DEVICE` comment,
//! crypttab `cryptroot   UUID=…   none   luks,discard,tries=3`.
//! initramfs-tools (cryptroot), not Ubuntu 26.04's dracut; Ubuntu's GRUB
//! 2.14 with grub-pc still installed beside grub-efi-amd64-signed and
//! shim-signed (the installer `dpkg -i`s those from the ISO's pool, not
//! grub-efi-amd64), `GRUB_DISTRIBUTOR="Ubuntu"` (grub.d/50_linuxmint.cfg),
//! so shim and GRUB in EFI/ubuntu and the NVRAM entry "ubuntu"
//! (grub-install lower-cases GRUB_DISTRIBUTOR for its bootloader id and
//! labels the entry with it).
//! grub.d/61_live-installer.cfg puts `cryptdevice=` and `root=` on the
//! command line (initramfs-tools reads neither: crypttab says it all).  On
//! a laptop whose swapfile holds the RAM, grub.d/62_live-installer-resume.cfg
//! adds `resume=UUID=<root fs> resume_offset=<N>`: hibernation into the
//! swapfile.  `BackShot1`'s bs1-adopt (family D) appends its keyscript to
//! the crypttab line and adds its initramfs-tools hook.

use super::{arr, efi_load_option, ext4_with, put, run, s};
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{fat, luks};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
/// The ISO's kernel (linux-image-7.0.0-48-generic 7.0.0-48.48).
const KV: &str = "7.0.0-48-generic";
const ESP_PART: &str = "3a7e2700-0000-4000-8000-000000000001";
const ESP_ID: &str = "1A2B-3C4D";
const ROOT: &str = "3a7e2711-1415-4617-8819-1a1b1c1d1e1f";
const BOOT: &str = "3a7e2722-1415-4617-8819-1a1b1c1d1e1f";
const LUKS_UUID: &str = "3a7e2733-1b2a-4c3d-8e4f-5a6b7c8d9e0f";
/// live-installer's `LUKS_NAME`.
const CRYPT: &str = "cryptroot";
/// The swapfile's first physical block, in 4 KiB pages
/// (`get_resume_arguments`), on a laptop.
const RESUME_OFFSET: &str = "34816";
/// `BackShot1`'s family D keyscript (testvm/realworld/backshot1/bs1-luks).
const KEYSCRIPT: &str = "/usr/local/lib/backshot1/unlock-key";
/// Linux Mint 27's /usr/lib/os-release, the ISO's.
const OS_RELEASE: &str = crate::osrel::tests::MINT27;

/// What the scenario's machine and crypttab are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A desktop's install: the swapfile smaller than the RAM, no resume.
    Desktop,
    /// A laptop's: the swapfile holds the RAM, so the installer's resume
    /// arguments are on the command line (hibernation into /swapfile).
    Laptop,
    /// The desktop's after bs1-adopt (family D): the keyscript on the
    /// crypttab line, its initramfs-tools hook, its record and the
    /// keyscript itself.
    Bs1,
}

/// Linux Mint 27 as live-installer lays it out on nvme0n1, in small.
fn mint27(kind: Kind) -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new(&format!("scn-mint27-{kind:?}"));
    let mut img = vec![0u8; 100 * MIB];
    // parted --script --align optimal mklabel gpt; mkpart "'EFI System
    // Partition'" 1MiB 514MiB; mkpart "''" 514MiB 2562MiB; mkpart "''"
    // 2562MiB 100%; set 1 boot on (the ESP type on GPT).  In small.
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "3a7e2700-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PART, 2048, 34815, 0, "EFI System Partition"),
                (LINUX, "3a7e2700-0000-4000-8000-000000000002", 34816, 67583, 0, ""),
                (LINUX, "3a7e2700-0000-4000-8000-000000000003", 67584, 204_766, 0, ""),
            ],
        },
    );
    // mkfs.vfat -F 32: no label.
    put(&mut img, 2048, &fat::sample::fat32(32768, 0x1a2b_3c4d, ""));
    put(&mut img, 34816, &ext4_with("", BOOT));
    // cryptsetup 2.8.4's luksFormat with -c aes-xts-plain64 -h sha256 -s
    // 512 and no --type: LUKS2, argon2id, no label, no persistent flags.
    put(&mut img, 67584, &luks::sample::luks2_plain(LUKS_UUID, ""));
    let root_fs = ext4_with("", ROOT);
    let hex = LUKS_UUID.replace('-', "");
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 32768, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 34816, 32768, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, 67584, 137_183, &img)
        .file("/sys/block/nvme0n1/device/model", "SAMSUNG MZVLB256HBHQ-000L7\n")
        .file("/sys/block/nvme0n1/device/serial", "S4ELNX0N000000\n")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../nvme0n1p1")
        .disk("dm-0", "253:0", &root_fs, 512)
        .file("/sys/block/dm-0/dm/name", format!("{CRYPT}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{hex}-{CRYPT}\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{CRYPT}"), "../dm-0");
    // write_crypttab's echo, appended to base-files' header.
    let opts = if kind == Kind::Bs1 {
        format!("luks,discard,tries=3,keyscript={KEYSCRIPT}")
    } else {
        "luks,discard,tries=3".to_string()
    };
    let crypttab = format!(
        "# <target name>\t<source device>\t\t<key file>\t<options>\n{CRYPT}   UUID={LUKS_UUID}   none   {opts}\n"
    );
    let resume = if kind == Kind::Laptop {
        format!(" resume=UUID={ROOT} resume_offset={RESUME_OFFSET}")
    } else {
        String::new()
    };
    let cmdline = format!(
        "root=UUID={ROOT} ro cryptdevice=UUID={LUKS_UUID}:{CRYPT} root=/dev/mapper/{CRYPT} quiet splash{resume}"
    );
    let (shim, grub, mm) = (vec![1u8; 300], vec![2u8; 400], vec![3u8; 200]);
    // update-grub's menu, after Mint's adjust-grub-title (GRUB_TITLE from
    // /etc/linuxmint/info, --class linuxmint).
    let cfg = format!(
        "### BEGIN /etc/grub.d/10_linux ###\ninsmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {BOOT}\nmenuentry 'Linux Mint 27 Xfce' --class linuxmint --class gnu-linux --class gnu --class os {{\n\tlinux\t/vmlinuz-{KV} {cmdline}\n\tinitrd\t/initrd.img-{KV}\n}}\n### END /etc/grub.d/10_linux ###\n"
    );
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        // grub-install --force --target=x86_64-efi /dev/nvme0n1: Ubuntu's
        // shim entry, its label GRUB_DISTRIBUTOR lower-cased.
        .file(&var("Boot0000"), efi_load_option("ubuntu", 1, 2048, 32768, ESP_PART, "\\EFI\\ubuntu\\shimx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 0, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 0, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", "26 1 253:0 / / rw,relatime shared:1 - ext4 /dev/mapper/cryptroot rw,errors=remount-ro\n27 26 259:2 / /boot rw,relatime shared:2 - ext4 /dev/nvme0n1p2 rw,errors=remount-ro\n28 27 259:1 / /boot/efi rw,relatime shared:3 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/swapfile                               file\t\t4194300\t\t0\t\t-2\n")
        // write_fstab, word for word.
        .file("/etc/fstab", format!("#### Static Filesystem Table File\n# /dev/mapper/{CRYPT}\nUUID={ROOT} /  ext4 errors=remount-ro 0 1\n# /dev/nvme0n1p2\nUUID={BOOT} /boot  ext4 errors=remount-ro 0 1\n# /dev/nvme0n1p1\nUUID={ESP_ID} /boot/efi  vfat umask=0077 0 1\n# /swapfile\n/swapfile none   swap sw 0 0\n"))
        .file("/etc/crypttab", crypttab)
        .file("/swapfile", "")
        .file("/usr/lib/os-release", OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/lsb-release", "DISTRIB_ID=LinuxMint\nDISTRIB_RELEASE=27\nDISTRIB_CODENAME=adrien\nDISTRIB_DESCRIPTION=\"Linux Mint 27\"\n")
        .file("/etc/debian_version", "forky/sid\n")
        .file("/etc/linuxmint/info", "RELEASE=27\nCODENAME=adrien\nEDITION=\"Xfce\"\nDESCRIPTION=\"Linux Mint 27 Adrien\"\nGRUB_TITLE=Linux Mint 27 Xfce\n")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{KV}"), "k")
        .file(&format!("/boot/initrd.img-{KV}"), "initramfs-tools")
        .file(&format!("/boot/config-{KV}"), "")
        .file(&format!("/boot/System.map-{KV}"), "")
        .symlink("/boot/vmlinuz", &format!("vmlinuz-{KV}"))
        .symlink("/boot/vmlinuz.old", &format!("vmlinuz-{KV}"))
        .symlink("/boot/initrd.img", &format!("initrd.img-{KV}"))
        .symlink("/boot/initrd.img.old", &format!("initrd.img-{KV}"))
        .file("/boot/grub/grub.cfg", &cfg)
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_TIMEOUT=0\nGRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\nGRUB_CMDLINE_LINUX=\"\"\n")
        .file("/etc/default/grub.d/50_linuxmint.cfg", "#! /bin/sh\nset -e\n\nGRUB_DISTRIBUTOR=\"Ubuntu\"\n\nGRUB_DISABLE_OS_PROBER=false\n")
        .file("/etc/default/grub.d/61_live-installer.cfg", format!("#! /bin/sh\nset -e\n\nGRUB_CMDLINE_LINUX=\"cryptdevice=UUID={LUKS_UUID}:{CRYPT} root=/dev/mapper/{CRYPT}\"\n"))
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\nCOMPRESS=zstd\nDEVICE=\nNFSROOT=auto\nRUNSIZE=10%\nFSTYPE=auto\n")
        .file("/etc/initramfs-tools/conf.d/cryptsetup", "# /etc/initramfs-tools/conf.d/cryptsetup\n\nCRYPTSETUP=yes\nexport CRYPTSETUP\n")
        .file("/etc/initramfs-tools/modules", "aes-i586\naes_x86_64\ndm-crypt\ndm-mod\nxts\ni915\n")
        .file("/etc/tmpfiles.d/encrypted-swap.conf", "w /sys/power/disk - - - - shutdown\n")
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        .file("/boot/efi/EFI/ubuntu/shimx64.efi", &shim)
        .file("/boot/efi/EFI/ubuntu/grubx64.efi", &grub)
        .file("/boot/efi/EFI/ubuntu/mmx64.efi", &mm)
        .file("/boot/efi/EFI/ubuntu/BOOTX64.CSV", "shimx64.efi,ubuntu,,This is the boot entry for ubuntu\n")
        .file("/boot/efi/EFI/ubuntu/grub.cfg", format!("search.fs_uuid {BOOT} root \nset prefix=($root)'/grub'\nconfigfile $prefix/grub.cfg\n"))
        // Ubuntu's grub-install (2.12 on) writes the removable path too:
        // shim as BOOTX64.EFI, fbx64.efi, mmx64.efi.
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/fbx64.efi", vec![4u8; 100])
        .file("/boot/efi/EFI/BOOT/mmx64.efi", &mm)
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "mint27\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-{KV} {cmdline}\n"));
    if kind == Kind::Laptop {
        t.file("/etc/default/grub.d/62_live-installer-resume.cfg", format!("#! /bin/sh\nset -e\n\nGRUB_CMDLINE_LINUX_DEFAULT=\"$GRUB_CMDLINE_LINUX_DEFAULT resume=UUID={ROOT} resume_offset={RESUME_OFFSET}\"\n"));
    }
    if kind == Kind::Bs1 {
        t.file(KEYSCRIPT, "#!/bin/sh\n")
            .file("/etc/initramfs-tools/hooks/backshot1", "#!/bin/sh\n")
            .file("/etc/backshot1/luks-unlock", format!("{CRYPT} D\n"));
    }
    // The squashfs's dpkg status, and the pool's four packages the
    // installer adds on a machine with an ESP (no grub-efi-amd64).
    let pkgs = [
        ("grub-pc", "2.14-2ubuntu2.1"),
        ("grub-pc-bin", "2.14-2ubuntu2.1"),
        ("grub2-common", "2.14-2ubuntu2.1"),
        ("grub-efi-amd64-bin", "2.14-2ubuntu1"),
        ("grub-efi-amd64-signed", "1.215+2.14-2ubuntu1"),
        ("shim-signed", "1.59+15.8-0ubuntu2"),
        ("mokutil", "0.7.2-2"),
        (&format!("linux-image-{KV}") as &str, "7.0.0-48.48"),
        ("initramfs-tools", "0.151ubuntu1"),
        ("cryptsetup", "2:2.8.4-1ubuntu4"),
        ("cryptsetup-bin", "2:2.8.4-1ubuntu4"),
        ("cryptsetup-initramfs", "2:2.8.4-1ubuntu4"),
        ("lvm2", "2.03.31-2ubuntu3"),
        ("efibootmgr", "18-4ubuntu1"),
        ("os-prober", "1.84ubuntu1"),
        ("e2fsprogs", "1.47.2-3ubuntu4"),
        ("dosfstools", "4.2-1.2build1"),
        ("btrfs-progs", "6.17.1-1build1"),
        ("xfsprogs", "6.18.0-3"),
    ]
    .iter()
    .map(|(n, v)| format!("Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"))
    .collect::<String>();
    t.file("/var/lib/dpkg/status", pkgs);
    t
}

/// The installer's layout dumped (scenarios' `DUMPS`).
pub(super) fn mint27_dump() -> Value {
    run(&mint27(Kind::Desktop), true, FakeRunner::default())
}

/// The dump of `kind`, and its plan onto nvme1n1 with `extra` options.
fn plan(kind: Kind, extra: &[&str]) -> (Value, Built) {
    let v = run(&mint27(kind), true, FakeRunner::default());
    let b = plan_of(&v, extra).unwrap();
    (v, b)
}

/// `v`'s plan onto nvme1n1 with `extra` options, or why load refuses it.
fn plan_of(v: &Value, extra: &[&str]) -> Result<Built, String> {
    let l = Layout::from_json(v.clone())?;
    let args: Vec<String> = ["l.json"].iter().chain(extra).map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    Ok(commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "nvme1n1".into())],
            ..Mapping::default()
        },
    ))
}

fn text(b: &Built, st: Stage) -> String {
    b.stage(st).iter().map(Cmd::shell).collect()
}

const INSTALL: &str = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram";

/// The installer's layout read back: supported by its own row (ID
/// linuxmint, `VERSION_ID` 27); LUKS2 as `cryptroot` with
/// `luks,discard,tries=3` and key `none`, ext4 / straight on it (no LVM),
/// ext4 /boot, the ESP's EFI/ubuntu and its fallback loader in EFI/BOOT
/// (shim), GRUB through shim from `BootCurrent`, initramfs-tools, and the
/// swapfile.
#[test]
fn mint27_read_back() {
    let v = run(&mint27(Kind::Desktop), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "linuxmint");
    assert_eq!(s(&v, &["os", "version_id"]), "27");
    assert_eq!(s(&v, &["os", "version_codename"]), "adrien");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(false)));
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(s(l, &["package"]), "grub-efi-amd64-signed");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "initramfs-tools");
    assert_eq!(s(&v, &["boot", "kernels", "installed", "0", "version"]), KV);
    let d = v.at(&["storage", "disks", "0"]).unwrap();
    let parts = arr(d, &["partitions"]);
    let got: Vec<(&str, &str)> = parts
        .iter()
        .map(|p| (p.at(&["partlabel"]).and_then(Value::as_str).unwrap_or(""), s(p, &["content", "type"])))
        .collect();
    assert_eq!(
        got,
        [("EFI System Partition", "vfat"), ("", "ext4"), ("", "crypto_LUKS")],
        "{}",
        d.compact()
    );
    let ct = v.at(&["storage", "crypttab", "0"]).unwrap();
    assert_eq!(s(ct, &["name"]), CRYPT);
    assert_eq!(ct.at(&["key_file"]).and_then(Value::as_str), None, "{}", ct.compact());
    assert_eq!(s(ct, &["resolves_to"]), "nvme0n1p3");
    let opts: Vec<&str> = arr(ct, &["options"]).iter().filter_map(Value::as_str).collect();
    assert_eq!(opts, ["luks", "discard", "tries=3"]);
    assert!(
        arr(&v, &["storage", "lvm", "volume_groups"]).is_empty(),
        "{}",
        v.at(&["storage", "lvm"]).unwrap().compact()
    );
    let fstab = arr(&v, &["storage", "fstab"]);
    let at = |f: &str| fstab.iter().find(|e| s(e, &["file"]) == f).unwrap();
    assert_eq!(s(at("/"), &["resolves_to"]), "dm-0");
    assert_eq!(s(at("/boot"), &["resolves_to"]), "nvme0n1p2");
    assert_eq!(s(at("/boot/efi"), &["resolves_to"]), "nvme0n1p1");
    let swaps = arr(&v, &["storage", "swaps"]);
    assert_eq!(swaps.len(), 1, "{swaps:?}");
    assert_eq!(s(&swaps[0], &["file"]), "/swapfile");
    assert_eq!(s(&swaps[0], &["type"]), "file");
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let files: Vec<&str> = arr(esp, &["contents", "files"]).iter().map(|f| s(f, &["path"])).collect();
    for f in [
        "EFI/BOOT/BOOTX64.EFI",
        "EFI/BOOT/fbx64.efi",
        "EFI/BOOT/mmx64.efi",
        "EFI/ubuntu/BOOTX64.CSV",
        "EFI/ubuntu/grub.cfg",
        "EFI/ubuntu/grubx64.efi",
        "EFI/ubuntu/mmx64.efi",
        "EFI/ubuntu/shimx64.efi",
    ] {
        assert!(files.contains(&f), "{f} not in {files:?}");
    }
    let same = |p: &str| arr(esp, &["contents", "files"]).iter().find(|f| s(f, &["path"]) == p).and_then(|f| f.at(&["same_as"])).and_then(Value::as_str);
    assert_eq!(same("EFI/BOOT/BOOTX64.EFI"), Some("EFI/ubuntu/shimx64.efi"), "{}", esp.compact());
    let e: Vec<(&str, &str)> = arr(&v, &["boot", "efi", "entries"]).iter().map(|e| (s(e, &["description"]), s(e, &["file"]))).collect();
    assert_eq!(e, [("ubuntu", "\\EFI\\ubuntu\\shimx64.efi")]);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// The installer's layout planned: LUKS2 made again with its UUID and
/// opened under its own name `cryptroot`, ext4 / on it, ext4 /boot, the
/// ESP; then update-initramfs as it is (the swap is a file: no resume
/// device to keep), Ubuntu's grub-install into EFI/ubuntu (Mint's
/// `EFI_UBUNTU_IDS`, and the NVRAM entry's directory) with no NVRAM write
/// and nothing for BIOS (grub-pc is installed, but the machine is UEFI),
/// update-grub (not grub-mkconfig), and the "ubuntu" entry made again.
/// Nothing in the plan is Mint 27's own: the same dump read as Ubuntu
/// 26.04 plans the same assembly and boot.
#[test]
fn mint27_plan() {
    let (v, b) = plan(Kind::Desktop, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = text(&b, Stage::Assemble);
    let order = [
        format!(" --uuid={LUKS_UUID} /dev/nvme1n1p3\n"),
        format!("cryptsetup open /dev/nvme1n1p3 {CRYPT}\n"),
    ];
    let mut at = 0;
    for l in &order {
        at += asm[at..].find(l.as_str()).unwrap_or_else(|| panic!("{l} not after {at}: {asm}")) + l.len();
    }
    assert!(asm.contains("cryptsetup luksFormat ") && asm.contains(" --type=luks2 "), "{asm}");
    assert!(!asm.contains("--persistent") && !asm.contains("--allow-discards"), "{asm}");
    assert!(!asm.contains("pvcreate") && !asm.contains("vgcfgrestore"), "{asm}");
    let f = text(&b, Stage::Format);
    assert!(f.contains(&format!("/dev/mapper/{CRYPT}\n")) && f.contains("mkfs.fat ") && f.contains(BOOT) && f.contains(ROOT), "{f}");
    let bt = text(&b, Stage::Boot);
    let i = bt.find("chroot /mnt/bko-target update-initramfs -u -k all\n").expect(&bt);
    let g = bt.find(&format!("\n{INSTALL}\n")).expect(&bt);
    let cfg = bt.find("chroot /mnt/bko-target env LANG=C update-grub\n").expect(&bt);
    let nvram = bt
        .find("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label ubuntu --loader '\\EFI\\ubuntu\\shimx64.efi'\n")
        .or_else(|| bt.find("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label 'ubuntu' --loader '\\EFI\\ubuntu\\shimx64.efi'\n"))
        .expect(&bt);
    assert!(i < g && g < cfg && cfg < nvram, "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub-mkconfig")
            && !bt.contains("i386-pc")
            && !bt.contains("--removable")
            && !bt.contains("extra-removable")
            && !bt.contains("dracut"),
        "{bt}"
    );
    // No resume_offset on the desktop's command line: no hibernation note.
    let n = b.notes.join("\n");
    assert!(!n.contains("hibernat"), "{n}");
    // As Ubuntu 26.04 (whose own tools these are): the same plan.
    let mut u = v.clone();
    super::set_at(&mut u, &["os", "id"], Value::Str("ubuntu".into()));
    super::set_at(&mut u, &["os", "version_id"], Value::Str("26.04".into()));
    let ub = plan_of(&u, &[]).unwrap();
    assert!(ub.problems.is_empty(), "{:?}", ub.problems);
    for st in [Stage::Assemble, Stage::Format, Stage::Boot] {
        assert_eq!(text(&b, st), text(&ub, st), "{st:?}");
    }
}

/// A laptop's install, hibernating into /swapfile (the installer's
/// `resume=UUID=<root> resume_offset=<N>` on the command line): the plain
/// restore is planned as the desktop's, with the note that the swapfile is
/// written anew and the restored system won't hibernate until
/// `resume_offset=` is set again; `--reformat /=btrfs` (`BackShot1`'s third
/// round) is refused, as for any source that hibernates into a swap file on
/// the file system being changed.
#[test]
fn mint27_laptop_hibernation() {
    let (v, b) = plan(Kind::Laptop, &[]);
    // (Trimmed: the dump keeps /proc/cmdline's final newline in its last
    // word, here resume_offset's value; docs/design/mint27.md, open points.)
    assert_eq!(
        v.at(&["boot", "cmdline", "storage", "resume_offset"]).and_then(Value::as_str).map(str::trim),
        Some(RESUME_OFFSET),
        "{}",
        v.at(&["boot", "cmdline"]).unwrap().compact()
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let n = b.notes.join("\n");
    assert!(
        n.contains(&format!("hibernation: the source hibernates into its swap file (/swapfile; resume_offset={RESUME_OFFSET}")),
        "{n}"
    );
    let (_, desk) = plan(Kind::Desktop, &[]);
    for st in [Stage::Assemble, Stage::Boot] {
        assert_eq!(text(&b, st), text(&desk, st), "{st:?}");
    }
    let btrfs = [("/".to_string(), "btrfs".to_string())];
    let problems = crate::load::reformat::work_out(&v, &btrfs).problems.texts().join("\n");
    assert!(
        problems.contains("the system hibernates into the swap file /swapfile on it"),
        "{problems}"
    );
    // The desktop's, with no resume_offset, takes it.
    let (dv, _) = plan(Kind::Desktop, &[]);
    let r = crate::load::reformat::work_out(&dv, &btrfs);
    assert!(r.problems.is_empty(), "{:?}", r.problems.texts());
}

/// After `BackShot1`'s bs1-adopt (family D): the keyscript on the crypttab
/// line is read as an option and changes nothing in the plan; with
/// `BackShot1`'s --key-file (its typed passphrase), LUKS is made and opened
/// with it and keeps that keyslot.  The keyscript, its hook and record come
/// back with /, and update-initramfs puts the keyscript in the image as
/// cryptroot's hook does on the source.
#[test]
fn mint27_backshot1_keyscript() {
    let (v, b) = plan(Kind::Bs1, &[]);
    let opts: Vec<&str> = arr(&v, &["storage", "crypttab", "0", "options"]).iter().filter_map(Value::as_str).collect();
    assert_eq!(opts, ["luks", "discard", "tries=3", &format!("keyscript={KEYSCRIPT}")]);
    assert_eq!(v.at(&["storage", "crypttab", "0", "key_file"]).and_then(Value::as_str), None);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (_, stock) = plan(Kind::Desktop, &[]);
    for st in [Stage::Assemble, Stage::Boot] {
        assert_eq!(text(&b, st), text(&stock, st), "{st:?}");
    }
    let (_, b) = plan(Kind::Bs1, &["--key-file", &format!("{CRYPT}=/root/disk-passphrase")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = text(&b, Stage::Assemble);
    assert!(
        asm.contains(" --key-file=/root/disk-passphrase /dev/nvme1n1p3\n")
            && asm.contains(&format!("cryptsetup open --key-file=/root/disk-passphrase /dev/nvme1n1p3 {CRYPT}\n")),
        "{asm}"
    );
    let bt = text(&b, Stage::Boot);
    assert!(!bt.contains("luksAddKey") && !bt.contains("luksRemoveKey") && !bt.contains(KEYSCRIPT), "{bt}");
}

/// Refused: a Linux Mint other than 22 or 27 (23 to 26 and 28 don't exist
/// yet, or aren't checked), at dump and at load, and LMDE (ID linuxmint,
/// its own `VERSION_ID`).
#[test]
fn mint27_refusals() {
    for ver in ["26", "28", "7"] {
        let o = crate::osrel::parse(&OS_RELEASE.replace("VERSION_ID=\"27\"", &format!("VERSION_ID=\"{ver}\"")));
        let e = crate::osrel::check_supported(Some(&o)).unwrap_err();
        assert!(e.contains(&format!("(ID=linuxmint, VERSION_ID={ver})")), "{e}");
        let mut v = run(&mint27(Kind::Desktop), true, FakeRunner::default());
        super::set_at(&mut v, &["os", "version_id"], Value::Str(ver.into()));
        let e = plan_of(&v, &[]).err().expect("refused");
        assert!(e.contains(&format!("the source system is linuxmint {ver}; bko-holt load supports only")), "{e}");
    }
}
