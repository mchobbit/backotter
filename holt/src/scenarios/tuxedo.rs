//! TUXEDO OS 24.04 (docs/design/tuxedo.md): tux-install.sh's encrypted
//! default in small, as the ISO's installer and fllclean make it (section
//! "Layout"): GPT on an NVMe disk with p1 `BOOT` (ext3, /boot, label BOOT),
//! p2 `EFI` (vfat ESP at /boot/efi, label EFI, `umask=007`) and p3 `CRYPT`
//! (LUKS2 opened as `crypt_dev_nvme0n1p3`, holding the LVM VG `system` with
//! the one LV `root`, ext4 /); fstab by UUID with `defaults,noatime`,
//! crypttab `crypt_dev_nvme0n1p3\t\tUUID=…\t\tnone    luks,discard`, no
//! swap, no key file.  initramfs-tools (cryptroot, lvm2), Ubuntu's shim and
//! signed GRUB in EFI/tuxedo (`GRUB_DISTRIBUTOR="TUXEDO OS"`), booted from
//! NVRAM's `\EFI\tuxedo\shimx64.efi`, Secure Boot off.  The ESP has the
//! fallback loader, as the QEMU rehearsal's install shows (its
//! bootstrap.log, 2026-12-11): fllclean's first, plain grub-install writes
//! shim as EFI/BOOT/BOOTX64.EFI with fbx64.efi and mmx64.efi (Ubuntu's 2.12
//! writes the removable path by default); its second, cut-short `--b` line
//! fails.  tuxedo-webfai-grub adds EFI/BOOT/iPXE.efi and its NVRAM entry
//! "iPXE WebFAI (wired LAN required)", tuxedo-grub-theme the ESP's
//! `tuxedo/` theme.  `BackShot1`'s bs1-adopt (family D) appends its
//! keyscript to the crypttab line and adds its initramfs-tools hook.

use super::{arr, efi_load_option, put, run, s, set_at};
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat, luks, lvm};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
/// The ISO's kernel (TUXEDO's own build).
const KV: &str = "7.0.0-113038-tuxedo";
const ESP_PART: &str = "7c3d0e55-0000-4000-8000-000000000002";
const ESP_ID: &str = "7A3C-1E05";
/// tuxedo-webfai-grub's boot entry, beside the installer's "TUXEDO OS".
const IPXE: &str = "iPXE WebFAI (wired LAN required)";
/// The ext4 root (`ext::sample::image`'s UUID); /boot's ext3 differs.
const ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
const BOOT: &str = "b0111213-1415-1617-1819-1a1b1c1d1e1f";
const LUKS_UUID: &str = "7c3d0e55-1b2a-4c3d-8e4f-5a6b7c8d9e0f";
const CRYPT: &str = "crypt_dev_nvme0n1p3";
/// The VG UUID (`lvm::sample::METADATA`'s), as device-mapper writes it.
const VG_UUID: &str = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";
/// `BackShot1`'s family D keyscript (testvm/realworld/backshot1/bs1-luks).
const KEYSCRIPT: &str = "/usr/local/lib/backshot1/unlock-key";
/// TUXEDO OS's /usr/lib/os-release, the ISO's.
const OS_RELEASE: &str = crate::osrel::tests::TUXEDO;

/// What the scenario's ESP and crypttab hold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// The installer's, crypttab as fllclean wrote it.
    Stock,
    /// After bs1-adopt (family D): the keyscript on the crypttab line, its
    /// initramfs-tools hook, its record and the keyscript itself.
    Bs1,
}

/// TUXEDO OS as tux-install.sh lays it out on nvme0n1, in small.
fn tuxedo(kind: Kind) -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new(&format!("scn-tuxedo-{kind:?}"));
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "7c3d0e55-0000-4000-8000-00000000d15c",
            parts: vec![
                (LINUX, "7c3d0e55-0000-4000-8000-000000000001", 2048, 34815, 0, "BOOT"),
                (ESP, ESP_PART, 34816, 106_495, 0, "EFI"),
                (LINUX, "7c3d0e55-0000-4000-8000-000000000003", 106_496, 204_766, 0, "CRYPT"),
            ],
        },
    );
    // mkfs.ext3 -L BOOT: has_journal, ext_attr, resize_inode, dir_index;
    // filetype; sparse_super, large_file.
    let mut boot_fs = ext::sample::image(0x4 | 0x8 | 0x10 | 0x20, 0x2, 0x1 | 0x2, "BOOT");
    boot_fs[1024 + 104] = 0xb0;
    put(&mut img, 2048, &boot_fs);
    put(&mut img, 34816, &fat::sample::fat32(71680, 0x7a3c_1e05, "EFI"));
    // tux-install.sh's plain `cryptsetup -q luksFormat` (cryptsetup 2.7):
    // no token, no persistent flags (tux1's dump: config_flags []).
    put(&mut img, 106_496, &luks::sample::luks2_plain(LUKS_UUID, ""));
    // VG `system` with the one LV `root`, all of it (lvcreate -l 100%FREE).
    let mut metadata = lvm::sample::METADATA
        .replacen("vg0 {", "system {", 1)
        .replace("/dev/vda5", &format!("/dev/mapper/{CRYPT}"));
    let (a, b) = (
        metadata.find("\nswap_1 {").unwrap(),
        metadata.find("\n}\n\n}\n# Generated").unwrap(),
    );
    metadata.replace_range(a..b, "");
    let pv = lvm::sample::pv_with(512, 1 << 20, &metadata);
    let root_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    let hex = LUKS_UUID.replace('-', "");
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 32768, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 34816, 71680, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, 106_496, 98271, &img)
        .file("/sys/block/nvme0n1/device/model", "Samsung SSD 990 PRO 1TB\n")
        .file("/sys/block/nvme0n1/device/serial", "S7XMNF0Y000000\n")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../nvme0n1p2")
        .disk("dm-0", "253:0", &pv, 512)
        .file("/sys/block/dm-0/dm/name", format!("{CRYPT}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{hex}-{CRYPT}\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{CRYPT}"), "../dm-0")
        .disk("dm-1", "253:1", &root_fs, 512)
        .file("/sys/block/dm-1/dm/name", "system-root\n")
        .file("/sys/block/dm-1/dm/uuid", format!("LVM-{VG_UUID}r00t00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-1/slaves/dm-0", "")
        .file("/sys/block/dm-0/holders/dm-1", "")
        .symlink("/dev/mapper/system-root", "../dm-1");
    let crypttab = if kind == Kind::Bs1 {
        format!("{CRYPT}\tUUID={LUKS_UUID}\tnone\tluks,discard,keyscript={KEYSCRIPT}\n")
    } else {
        format!("{CRYPT}\t\tUUID={LUKS_UUID}\t\tnone    luks,discard\n")
    };
    let (shim, grub, mm) = (vec![1u8; 300], vec![2u8; 400], vec![3u8; 200]);
    let cfg = format!(
        "insmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {BOOT}\nmenuentry 'TUXEDO OS' {{\n\tlinux\t/vmlinuz-{KV} root=/dev/mapper/system-root ro quiet splash\n\tinitrd\t/initrd.img-{KV}\n}}\n"
    );
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        // The rehearsal's NVRAM, less QEMU's own entries: "TUXEDO OS"
        // first, tuxedo-webfai-grub's iPXE entry last in BootOrder.
        .file(&var("Boot0002"), efi_load_option("TUXEDO OS", 2, 34816, 71680, ESP_PART, "\\EFI\\tuxedo\\shimx64.efi"))
        .file(&var("Boot0003"), efi_load_option(IPXE, 2, 34816, 71680, ESP_PART, "\\EFI\\BOOT\\iPXE.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0, 3, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", "26 1 253:1 / / rw,noatime shared:1 - ext4 /dev/mapper/system-root rw\n27 26 259:1 / /boot rw,noatime shared:2 - ext3 /dev/nvme0n1p1 rw\n28 27 259:2 / /boot/efi rw,relatime shared:3 - vfat /dev/nvme0n1p2 rw,fmask=0007,dmask=0007\n")
        // fllclean's printf lines, its runs of spaces, no header.
        .file("/etc/fstab", format!("UUID={ROOT}         /               ext4            defaults,noatime        0  1\nUUID={BOOT}                /boot           ext3            defaults,noatime        0  2\nUUID={ESP_ID}                 /boot/efi       vfat            umask=007               0  0\n"))
        .file("/etc/crypttab", crypttab)
        .file("/usr/lib/os-release", OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/lsb-release", "DISTRIB_ID=Ubuntu\nDISTRIB_RELEASE=24.04\nDISTRIB_CODENAME=noble\nDISTRIB_DESCRIPTION=\"TUXEDO OS 24.04.5 LTS\"\n")
        .file("/etc/debian_version", "trixie/sid\n")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{KV}"), "k")
        .file(&format!("/boot/initrd.img-{KV}"), "initramfs-tools")
        .file(&format!("/boot/config-{KV}"), "")
        .file(&format!("/boot/System.map-{KV}"), "")
        .symlink("/boot/vmlinuz", &format!("vmlinuz-{KV}"))
        .symlink("/boot/initrd.img", &format!("initrd.img-{KV}"))
        .file("/boot/grub/grub.cfg", &cfg)
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_TIMEOUT=0\nGRUB_DISTRIBUTOR=`( . /etc/os-release; echo ${NAME:-Ubuntu} ) 2>/dev/null || echo Ubuntu`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\nGRUB_CMDLINE_LINUX=\"\"\n")
        .file("/etc/default/grub.d/90-tuxedo.cfg", "GRUB_TERMINAL_OUTPUT=gfxterm\nGRUB_DISTRIBUTOR=\"TUXEDO OS\"\nGRUB_DISABLE_OS_PROBER=false\n#GRUB_DISABLE_SUBMENU=y\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\nCOMPRESS=zstd\nDEVICE=\nNFSROOT=auto\nRUNSIZE=10%\nFSTYPE=auto\n")
        .file("/etc/initramfs-tools/conf.d/01-tuxedo", "COMPRESS=zstd\nCOMPRESSLEVEL=17")
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        .file("/boot/efi/EFI/tuxedo/shimx64.efi", &shim)
        .file("/boot/efi/EFI/tuxedo/grubx64.efi", &grub)
        .file("/boot/efi/EFI/tuxedo/mmx64.efi", &mm)
        .file("/boot/efi/EFI/tuxedo/BOOTX64.CSV", "shimx64.efi,tuxedo,,This is the boot entry for tuxedo\n")
        .file("/boot/efi/EFI/tuxedo/grub.cfg", format!("search.fs_uuid {BOOT} root \nset prefix=($root)'/grub'\nconfigfile $prefix/grub.cfg\n"))
        // The fallback, as fllclean's plain grub-install writes it (shim
        // as BOOTX64.EFI, fallback.efi, MokManager), and iPXE.efi from
        // tuxedo-webfai-grub.
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/fbx64.efi", vec![4u8; 100])
        .file("/boot/efi/EFI/BOOT/mmx64.efi", &mm)
        .file("/boot/efi/EFI/BOOT/iPXE.efi", vec![5u8; 150])
        .file("/boot/efi/tuxedo/theme.txt", "title-text: \"\"\n")
        .file("/boot/efi/tuxedo/background.jpg", vec![6u8; 50])
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "tuxtest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-{KV} root=/dev/mapper/system-root ro quiet splash\n"));
    if kind == Kind::Bs1 {
        t.file(KEYSCRIPT, "#!/bin/sh\n")
            .file("/etc/initramfs-tools/hooks/backshot1", "#!/bin/sh\n")
            .file("/etc/backshot1/luks-unlock", format!("{CRYPT} D\n"));
    }
    let pkgs = [
        ("shim-signed", "1.58+15.8-0ubuntu1"),
        ("grub-efi-amd64-signed", "1.202.5+2.12-1ubuntu7.3"),
        ("grub-efi-amd64", "2.12-1ubuntu7.3"),
        ("grub-efi-amd64-bin", "2.12-1ubuntu7.3"),
        ("grub-common", "2.12-1ubuntu7.3"),
        ("grub2-common", "2.12-1ubuntu7.3"),
        ("tuxedo-grub-theme", "1.2~tux5"),
        ("tuxedo-webfai-grub", "2.4~tux1"),
        (&format!("linux-image-{KV}") as &str, "7.0.0-113038.38tux1"),
        ("initramfs-tools", "0.142ubuntu25.8"),
        ("cryptsetup", "2:2.7.0-1ubuntu4.2"),
        ("cryptsetup-initramfs", "2:2.7.0-1ubuntu4.2"),
        ("lvm2", "2.03.16-3ubuntu3.2"),
        ("efibootmgr", "18-1build2"),
        ("os-prober", "1.81ubuntu4"),
        ("e2fsprogs", "1.47.0-2.4~exp1ubuntu4.1"),
        ("dosfstools", "4.2-1.1build1"),
    ]
    .iter()
    .map(|(n, v)| format!("Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"))
    .collect::<String>();
    t.file("/var/lib/dpkg/status", pkgs);
    t
}

/// The installer's layout dumped (scenarios' `DUMPS`).
pub(super) fn tuxedo_dump() -> Value {
    run(&tuxedo(Kind::Stock), true, FakeRunner::default())
}

/// The dump of `kind`, and its plan onto nvme1n1 with `extra` options.
fn plan(kind: Kind, extra: &[&str]) -> (Value, Built) {
    let v = run(&tuxedo(kind), true, FakeRunner::default());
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

const INSTALL: &str = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=tuxedo --no-nvram";

/// The installer's layout read back: supported by its own ID; LUKS2 as
/// `crypt_dev_nvme0n1p3` with `luks,discard` and key `none`, the VG
/// `system` on it, ext3 /boot by its label, the ESP's EFI/tuxedo and its
/// fallback loader in EFI/BOOT (shim, not a copy of GRUB) beside iPXE.efi,
/// GRUB through shim from `BootCurrent`, and both boot entries.
#[test]
fn tuxedo_read_back() {
    let v = run(&tuxedo(Kind::Stock), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "tuxedo");
    assert_eq!(s(&v, &["os", "version_id"]), "24.04");
    assert_eq!(s(&v, &["os", "version_codename"]), "noble");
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
    let got: Vec<(&str, &str, &str)> = parts
        .iter()
        .map(|p| (s(p, &["partlabel"]), s(p, &["content", "type"]), p.at(&["content", "label"]).and_then(Value::as_str).unwrap_or("")))
        .collect();
    assert_eq!(
        got,
        [("BOOT", "ext3", "BOOT"), ("EFI", "vfat", "EFI"), ("CRYPT", "crypto_LUKS", "")],
        "{}",
        d.compact()
    );
    let ct = v.at(&["storage", "crypttab", "0"]).unwrap();
    assert_eq!(s(ct, &["name"]), CRYPT);
    // Key `none`: no key file.
    assert_eq!(ct.at(&["key_file"]).and_then(Value::as_str), None, "{}", ct.compact());
    assert_eq!(s(ct, &["resolves_to"]), "nvme0n1p3");
    let opts: Vec<&str> = arr(ct, &["options"]).iter().filter_map(Value::as_str).collect();
    assert_eq!(opts, ["luks", "discard"]);
    let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
    assert_eq!(s(vg, &["name"]), "system");
    assert_eq!(s(vg, &["physical_volumes", "0", "device"]), "dm-0");
    assert_eq!(arr(vg, &["logical_volumes"]).len(), 1);
    assert_eq!(s(vg, &["logical_volumes", "0", "name"]), "root");
    let fstab = arr(&v, &["storage", "fstab"]);
    let at = |f: &str| fstab.iter().find(|e| s(e, &["file"]) == f).unwrap();
    assert_eq!(s(at("/"), &["resolves_to"]), "dm-1");
    assert_eq!(s(at("/boot"), &["resolves_to"]), "nvme0n1p1");
    assert_eq!(s(at("/boot"), &["type"]), "ext3");
    assert_eq!(s(at("/boot/efi"), &["resolves_to"]), "nvme0n1p2");
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let files: Vec<&str> = arr(esp, &["contents", "files"]).iter().map(|f| s(f, &["path"])).collect();
    for f in [
        "EFI/BOOT/BOOTX64.EFI",
        "EFI/BOOT/fbx64.efi",
        "EFI/BOOT/iPXE.efi",
        "EFI/BOOT/mmx64.efi",
        "EFI/tuxedo/BOOTX64.CSV",
        "EFI/tuxedo/grub.cfg",
        "EFI/tuxedo/grubx64.efi",
        "EFI/tuxedo/mmx64.efi",
        "EFI/tuxedo/shimx64.efi",
    ] {
        assert!(files.contains(&f), "{f} not in {files:?}");
    }
    // Shim is the fallback, not a copy of GRUB (nothing to renew by hand).
    let same = |p: &str| arr(esp, &["contents", "files"]).iter().find(|f| s(f, &["path"]) == p).and_then(|f| f.at(&["same_as"])).and_then(Value::as_str);
    assert_eq!(same("EFI/BOOT/BOOTX64.EFI"), Some("EFI/tuxedo/shimx64.efi"), "{}", esp.compact());
    let e: Vec<(&str, &str)> = arr(&v, &["boot", "efi", "entries"]).iter().map(|e| (s(e, &["description"]), s(e, &["file"]))).collect();
    assert_eq!(e, [("TUXEDO OS", "\\EFI\\tuxedo\\shimx64.efi"), (IPXE, "\\EFI\\BOOT\\iPXE.efi")]);
    assert_eq!(s(&v, &["boot", "efi", "boot_current"]), "0002");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// The installer's layout planned: LUKS2 made again with its UUID and
/// opened under its own name `crypt_dev_nvme0n1p3` (not the new disk's),
/// the VG `system` restored on it, ext3 /boot with its label; then
/// update-initramfs, Ubuntu's grub-install into EFI/tuxedo with no NVRAM
/// write and no removable-path option (Ubuntu's 2.12 renews the fallback
/// itself, by default, as on the source), no copy of GRUB over the
/// fallback (it's shim), update-grub (not grub-mkconfig), and both boot
/// entries made again on partition 2, "TUXEDO OS" last so it's first.
#[test]
fn tuxedo_plan() {
    let (_, b) = plan(Kind::Stock, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = text(&b, Stage::Assemble);
    let lvm = |rest: &str| format!("--devicesfile '' --devices /dev/mapper/{CRYPT} {rest}\n");
    let order = [
        format!(" --uuid={LUKS_UUID} /dev/nvme1n1p3\n"),
        format!("cryptsetup open /dev/nvme1n1p3 {CRYPT}\n"),
        format!("pvcreate {}", lvm(&format!("--uuid Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff --restorefile {}/lvm/system.vg /dev/mapper/{CRYPT}", crate::load::RUN_DIR))),
        format!("vgcfgrestore {}", lvm(&format!("--file {}/lvm/system.vg system", crate::load::RUN_DIR))),
        format!("vgchange {}", lvm("--activate y system")),
    ];
    let mut at = 0;
    for l in &order {
        at += asm[at..].find(l.as_str()).unwrap_or_else(|| panic!("{l} not after {at}: {asm}")) + l.len();
    }
    assert!(asm.contains("cryptsetup luksFormat ") && asm.contains(" --type=luks2 "), "{asm}");
    // The source header has no persistent flags (crypttab's `discard` is
    // not one), so none are written: the open is plain, as on the source.
    assert!(!asm.contains("--persistent") && !asm.contains("--allow-discards"), "{asm}");
    let f = text(&b, Stage::Format);
    assert!(f.contains("mkfs.ext3 ") || f.contains("-t ext3 "), "{f}");
    assert!(f.contains(" -L BOOT ") && f.contains(&format!(" -U {BOOT} ")), "{f}");
    assert!(f.contains("/dev/mapper/system-root\n") && f.contains("mkfs.fat ") && !f.contains("mkswap"), "{f}");
    let bt = text(&b, Stage::Boot);
    // No swap, so no resume device to keep: update-initramfs as it is.
    let i = bt.find("chroot /mnt/bko-target update-initramfs -u -k all\n").expect(&bt);
    let g = bt.find(&format!("\n{INSTALL}\n")).expect(&bt);
    let cfg = bt.find("chroot /mnt/bko-target env LANG=C update-grub\n").expect(&bt);
    let ipxe = bt
        .find(&format!("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 2 --label '{IPXE}' --loader '\\EFI\\BOOT\\iPXE.efi'\n"))
        .expect(&bt);
    let nvram = bt
        .find("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 2 --label 'TUXEDO OS' --loader '\\EFI\\tuxedo\\shimx64.efi'\n")
        .expect(&bt);
    assert!(i < g && g < cfg && cfg < ipxe && ipxe < nvram, "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 2, "{bt}");
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub-mkconfig")
            && !bt.contains("--removable")
            && !bt.contains("extra-removable")
            && !bt.lines().any(|l| !l.starts_with('#') && l.contains("EFI/BOOT"))
            && !bt.contains("dracut"),
        "{bt}"
    );
}

/// After `BackShot1`'s bs1-adopt (family D): the keyscript on the crypttab
/// line is read as an option and changes nothing in the plan, the key
/// field `none` asks for no key file's keyslot; with `BackShot1`'s
/// --key-file (its typed passphrase), LUKS is made and opened with it and
/// keeps that keyslot.  The keyscript, its hook and record come back with
/// /, and update-initramfs puts the keyscript in the image as cryptroot's
/// hook does on the source.
#[test]
fn tuxedo_backshot1_keyscript() {
    let (v, b) = plan(Kind::Bs1, &[]);
    let opts: Vec<&str> = arr(&v, &["storage", "crypttab", "0", "options"]).iter().filter_map(Value::as_str).collect();
    assert_eq!(opts, ["luks", "discard", &format!("keyscript={KEYSCRIPT}")]);
    assert_eq!(v.at(&["storage", "crypttab", "0", "key_file"]).and_then(Value::as_str), None);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (_, stock) = plan(Kind::Stock, &[]);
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

/// The fallback is kept and renewed exactly as on Ubuntu's own sources
/// with one: the same dump read as Ubuntu 24.04 plans the same boot stage
/// (the bootloader ID comes from NVRAM either way).  With --removable: the
/// fallback asked for by the restored grub-install's own option (Ubuntu's
/// --no-extra-removable in its --help: written by default), as on Ubuntu.
#[test]
fn tuxedo_fallback_as_ubuntu() {
    let (v, b) = plan(Kind::Stock, &[]);
    let mut u = v.clone();
    set_at(&mut u, &["os", "id"], Value::Str("ubuntu".into()));
    let ub = plan_of(&u, &[]).unwrap();
    assert!(ub.problems.is_empty(), "{:?}", ub.problems);
    assert_eq!(text(&b, Stage::Boot), text(&ub, Stage::Boot));
    let (_, b) = plan(Kind::Stock, &["--removable"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(&b, Stage::Boot);
    assert!(bt.contains(&format!("*--no-extra-removable*) {INSTALL} ;; ")), "{bt}");
    assert_eq!(bt.matches("grub-install --help").count(), 1, "{bt}");
    let ub = plan_of(&u, &["--removable"]).unwrap();
    assert_eq!(bt, text(&ub, Stage::Boot));
}

/// On an ESP shared with Arch, the fallback a copy of Arch's GRUB: GRUB
/// goes to EFI/tuxedo, and TUXEDO's grub-install (Ubuntu's 2.12), which
/// writes the fallback by default, is told to leave it
/// (--no-extra-removable), with the NVRAM entry and without; without, the
/// plan says that it is not renewed, as Debian's does.
#[test]
fn tuxedo_fallback_of_another_system() {
    let (mut v, _) = plan(Kind::Stock, &[]);
    let mut esp = arr(&v, &["boot", "esps"])[0].clone();
    let files = crate::json::parse(
        r#"[{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/arch/grubx64.efi"},
            {"path": "EFI/arch/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
            {"path": "EFI/tuxedo/grubx64.efi"},
            {"path": "EFI/tuxedo/shimx64.efi"}]"#,
    )
    .unwrap();
    set_at(&mut esp, &["contents", "files"], files);
    set_at(&mut v, &["boot", "esps"], Value::Arr(vec![esp]));
    for entry in [true, false] {
        if !entry {
            set_at(&mut v, &["boot", "efi", "entries"], Value::Arr(vec![]));
        }
        let b = plan_of(&v, &[]).unwrap();
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let bt = text(&b, Stage::Boot);
        let args = INSTALL.split_once(" grub-install ").unwrap().1;
        assert!(
            !bt.contains(&format!("\n{INSTALL}\n"))
                && bt.contains("*--no-extra-removable*) set -- ")
                && bt.contains(&format!(" sh grub-install {args}\n")),
            "{bt}"
        );
        let n = b.notes.join("\n");
        assert_eq!(
            n.contains("is a copy of EFI/arch's loader, not renewed: GRUB is written to EFI/tuxedo"),
            !entry,
            "{n}"
        );
        assert!(!n.contains("overwritten"), "{n}");
    }
}

/// Another system's shim and GRUB in EFI/DIR on the ESP, its boot entry
/// first in `BootOrder`, and TUXEDO OS started from its GRUB menu
/// (`BootCurrent` is that entry).  Debian's: GRUB goes to EFI/tuxedo, the
/// other's loader is left as restored, the plan says so, and both entries
/// are made again, the other's first (user, 2026-12-14;
/// docs/design/sparky.md).  Ubuntu's, TUXEDO's parent: a derivative's own
/// directory can be that one, so GRUB goes where the entry says, as ever.
#[test]
fn tuxedo_started_from_another_systems_entry() {
    use crate::efi::GLOBAL;
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    for (dir, want) in [("debian", "tuxedo"), ("ubuntu", "ubuntu")] {
        let t = tuxedo(Kind::Stock);
        let file = format!("\\EFI\\{dir}\\shimx64.efi");
        let entry = efi_load_option(dir, 2, 34816, 71680, ESP_PART, &file);
        t.file(&var("Boot0004"), entry)
            .file(&var("BootOrder"), [7u8, 0, 0, 0, 4, 0, 2, 0, 3, 0])
            .file(&var("BootCurrent"), [6u8, 0, 0, 0, 4, 0])
            .file(&format!("/boot/efi/EFI/{dir}/shimx64.efi"), vec![7u8; 300])
            .file(&format!("/boot/efi/EFI/{dir}/grubx64.efi"), vec![8u8; 400]);
        let b = plan_of(&run(&t, true, FakeRunner::default()), &[]).unwrap();
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let bt = text(&b, Stage::Boot);
        // Plain grub-install: the fallback is a copy of EFI/tuxedo's shim.
        let install = INSTALL.replace("=tuxedo", &format!("={want}"));
        assert!(bt.contains(&format!("\n{install}\n")), "{bt}");
        assert_eq!(bt.matches("--bootloader-id=").count(), 1, "{bt}");
        assert!(!bt.contains(&format!("EFI/{dir}")), "{bt}");
        let at = |l: &str| bt.find(&format!("--loader '{l}'\n")).expect(&bt);
        assert!(at("\\EFI\\tuxedo\\shimx64.efi") < at(&file), "{bt}");
        let n = b.notes.join("\n");
        assert_eq!(
            n.contains("GRUB is written to EFI/tuxedo, this system's own directory: the boot entry that started the source names EFI/debian, another system's, whose loader is left as restored"),
            want == "tuxedo",
            "{n}"
        );
        assert!(!n.contains("boot order"), "{n}");
    }
}

/// TUXEDO OS started by its own entry from the firmware's boot menu, with
/// Debian's entry first in `BootOrder` and Debian's root on a disk that
/// isn't the source's (its EFI/debian/grub.cfg searches for a filesystem
/// load doesn't make): Debian's GRUB would stop at its prompt on the
/// restored machine, so TUXEDO's entry is made first, Debian's after it,
/// its files left as they are (user, 2026-12-15; docs/design/sparky.md).
/// With --no-nvram the plan says so.  With Debian's grub.cfg not read
/// (no menu to lose that the dump shows), the source's order.
#[test]
fn tuxedo_first_where_debians_entry_has_nothing_to_start() {
    use crate::efi::GLOBAL;
    const GONE: &str = "d1a0d1a0-0000-4000-8000-00000000dead";
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let (deb, own) = ("\\EFI\\debian\\shimx64.efi", "\\EFI\\tuxedo\\shimx64.efi");
    for (cfg, extra) in [(true, &[][..]), (true, &["--no-nvram"]), (false, &[])] {
        let t = tuxedo(Kind::Stock);
        let entry = efi_load_option("debian", 2, 34816, 71680, ESP_PART, deb);
        t.file(&var("Boot0004"), entry)
            .file(&var("BootOrder"), [7u8, 0, 0, 0, 4, 0, 2, 0, 3, 0])
            .file("/boot/efi/EFI/debian/shimx64.efi", vec![7u8; 300])
            .file("/boot/efi/EFI/debian/grubx64.efi", vec![8u8; 400]);
        if cfg {
            t.file(
                "/boot/efi/EFI/debian/grub.cfg",
                format!("search.fs_uuid {GONE} root hd0,gpt2\nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n").into_bytes(),
            );
        }
        let b = plan_of(&run(&t, true, FakeRunner::default()), extra).unwrap();
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let bt = text(&b, Stage::Boot);
        // GRUB to TUXEDO's own directory, as ever; Debian's untouched.
        assert!(bt.contains(&format!("\n{INSTALL}\n")), "{bt}");
        assert!(!bt.lines().any(|l| !l.starts_with('#') && l.contains("EFI/debian")), "{bt}");
        let n = b.notes.join("\n");
        assert!(!n.contains("GRUB is written to") && !n.contains("WARNING"), "{n}");
        let head = format!("EFI/debian's loader is the first in the source's boot order that starts anything, by the entry for {deb}, and its menu is on the filesystem {GONE}, which load doesn't make: it can stop there with nothing to start, and not go on to this system's");
        let mine = format!("this system's entry for {own} (\"TUXEDO OS\")");
        let at = |l: &str| bt.find(&format!("--loader '{l}'\n"));
        if !cfg {
            assert!(!n.contains("EFI/debian's loader"), "{n}");
            assert!(at(own).expect(&bt) < at(deb).expect(&bt), "{bt}");
        } else if extra.is_empty() {
            assert!(n.contains(&format!("{head}, so {mine} is made first, the source's others after it in their order, EFI/debian's files left as they are")), "{n}");
            // Made last, so first in the restored BootOrder.
            assert!(at(deb).expect(&bt) < at(own).expect(&bt), "{bt}");
            assert!(bt.contains(&format!("# {mine}, first: {head}\n")), "{bt}");
        } else {
            assert!(n.contains(&format!("--no-nvram: no boot entry is made. With the source's: {head}; load would make {mine} first, the source's others after it in their order: put it first (efibootmgr --bootorder)")), "{n}");
            assert!(!bt.contains("efibootmgr"), "{bt}");
        }
    }
}

/// Refused: a TUXEDO OS that isn't 24.04 (22.04's TUXEDO OS 2/3, a 26.04),
/// at dump and at load, and another system calling itself Ubuntu-like.
#[test]
fn tuxedo_refusals() {
    for ver in ["22.04", "26.04"] {
        let o = crate::osrel::parse(&OS_RELEASE.replace("24.04", ver));
        let e = crate::osrel::check_supported(Some(&o)).unwrap_err();
        assert!(e.contains(&format!("(ID=tuxedo, VERSION_ID={ver})")), "{e}");
        let mut v = run(&tuxedo(Kind::Stock), true, FakeRunner::default());
        set_at(&mut v, &["os", "version_id"], Value::Str(ver.into()));
        let e = plan_of(&v, &[]).err().expect("refused");
        assert!(e.contains(&format!("the source system is tuxedo {ver}; bko-holt load supports only")), "{e}");
    }
    let o = crate::osrel::parse(&OS_RELEASE.replace("ID=tuxedo", "ID=tuxedo-remix"));
    assert!(crate::osrel::check_supported(Some(&o)).is_err());
}
