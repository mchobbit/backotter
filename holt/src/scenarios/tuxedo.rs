//! TUXEDO OS 24.04 (docs/design/tuxedo.md): tux-install.sh's encrypted
//! default in small, as the ISO's installer and fllclean make it (section
//! "Layout"): GPT on an NVMe disk with p1 `BOOT` (ext3, /boot, label BOOT),
//! p2 `EFI` (vfat ESP at /boot/efi, label EFI, `umask=007`) and p3 `CRYPT`
//! (LUKS2 opened as `crypt_dev_nvme0n1p3`, holding the LVM VG `system` with
//! the one LV `root`, ext4 /); fstab by UUID with `defaults,noatime`,
//! crypttab `crypt_dev_nvme0n1p3\t\tUUID=…\t\tnone    luks,discard`, no
//! swap, no key file.  initramfs-tools (cryptroot, lvm2), Ubuntu's shim and
//! signed GRUB in EFI/tuxedo (`GRUB_DISTRIBUTOR="TUXEDO OS"`), booted from
//! NVRAM's `\EFI\tuxedo\shimx64.efi`, Secure Boot off, and no fallback
//! loader: fllclean's second grub-install (the --removable one) is cut
//! short in the file and fails.  `BackShot1`'s bs1-adopt (family D) appends
//! its keyscript to the crypttab line and adds its initramfs-tools hook.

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
    /// The installer's: no fallback loader, crypttab as fllclean wrote it.
    Stock,
    /// After bs1-adopt (family D): the keyscript on the crypttab line, its
    /// initramfs-tools hook, its record and the keyscript itself.
    Bs1,
    /// The installer's, with a fallback loader (shim at EFI/BOOT, as
    /// Ubuntu's 2.12 grub-install writes by default): should a real install
    /// have one after all, it's renewed by grub-install as on Ubuntu.
    Fallback,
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
    put(&mut img, 106_496, &luks::sample::luks2(LUKS_UUID, ""));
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
        .file(&var("Boot0001"), efi_load_option("TUXEDO OS", 2, 34816, 71680, ESP_PART, "\\EFI\\tuxedo\\shimx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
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
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "tuxtest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-{KV} root=/dev/mapper/system-root ro quiet splash\n"));
    if kind == Kind::Fallback {
        t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
            .file("/boot/efi/EFI/BOOT/fbx64.efi", vec![4u8; 100])
            .file("/boot/efi/EFI/BOOT/mmx64.efi", &mm);
    }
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
        ("tuxedo-grub-theme", "1.0.0"),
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
/// `system` on it, ext3 /boot by its label, the ESP's EFI/tuxedo with no
/// fallback loader, GRUB through shim from `BootCurrent`.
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
    assert!(files.contains(&"EFI/tuxedo/shimx64.efi") && !files.iter().any(|f| f.starts_with("EFI/BOOT")), "{files:?}");
    assert_eq!(s(&v, &["boot", "efi", "entries", "0", "file"]), "\\EFI\\tuxedo\\shimx64.efi");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// The installer's layout planned: LUKS2 made again with its UUID and
/// opened under its own name `crypt_dev_nvme0n1p3` (not the new disk's),
/// the VG `system` restored on it, ext3 /boot with its label; then
/// update-initramfs, Ubuntu's grub-install into EFI/tuxedo with no NVRAM
/// write and, as the source's ESP had no fallback loader, none written
/// (--no-extra-removable when the restored grub-install's --help lists
/// it), update-grub (not grub-mkconfig), and the "TUXEDO OS" entry made
/// again for \EFI\tuxedo\shimx64.efi on partition 2.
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
    let f = text(&b, Stage::Format);
    assert!(f.contains("mkfs.ext3 ") || f.contains("-t ext3 "), "{f}");
    assert!(f.contains(" -L BOOT ") && f.contains(&format!(" -U {BOOT} ")), "{f}");
    assert!(f.contains("/dev/mapper/system-root\n") && f.contains("mkfs.fat ") && !f.contains("mkswap"), "{f}");
    let bt = text(&b, Stage::Boot);
    // No swap, so no resume device to keep: update-initramfs as it is.
    let i = bt.find("chroot /mnt/bko-target update-initramfs -u -k all\n").expect(&bt);
    let probe = format!(
        "sh -c 'case \"$(chroot /mnt/bko-target grub-install --help 2>&1)\" in *--no-extra-removable*) {INSTALL} --no-extra-removable ;; *) {INSTALL} ;; esac'\n"
    );
    let g = bt.find(&probe).expect(&bt);
    let cfg = bt.find("chroot /mnt/bko-target env LANG=C update-grub\n").expect(&bt);
    let nvram = bt
        .find("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 2 --label 'TUXEDO OS' --loader '\\EFI\\tuxedo\\shimx64.efi'\n")
        .expect(&bt);
    assert!(i < g && g < cfg && cfg < nvram, "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert!(
        !bt.contains(&format!("\n{INSTALL}\n"))
            && !bt.contains("grub-mkconfig")
            && !bt.contains("--removable")
            && !bt.contains("--force-extra-removable")
            && !bt.lines().any(|l| !l.starts_with('#') && l.contains("EFI/BOOT"))
            && !bt.contains("dracut"),
        "{bt}"
    );
}

/// The probe's script, run by sh with a fake chroot over fake grub-installs:
/// Ubuntu's (its --help lists --no-extra-removable, and it writes the
/// fallback path unless told not to) writes none; Debian's (no such
/// option) runs as it is.
#[test]
fn tuxedo_no_extra_removable_script_runs() {
    let (_, b) = plan(Kind::Stock, &[]);
    let cmd = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.len() == 3 && c.argv[2].starts_with("case \"$(chroot"))
        .expect("the script")
        .argv[2]
        .clone();
    let dir = crate::testutil::TempDir::new("tuxrm");
    let root = dir.path().to_str().unwrap().to_string();
    let bin = format!("{root}/bin");
    std::fs::create_dir_all(&bin).unwrap();
    // chroot T CMD ARGS: runs T's fake CMD (only grub-install here).
    std::fs::write(format!("{bin}/chroot"), format!("#!/bin/sh\nshift\nexec \"{root}/$@\"\n")).unwrap();
    let run = |help: &str| -> (String, bool) {
        let t = format!("{root}/mnt/bko-target");
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(format!("{t}/boot/efi")).unwrap();
        let gi = format!("{root}/grub-install");
        std::fs::write(
            &gi,
            format!("#!/bin/sh\nT={t}\nif [ \"$1\" = --help ]; then echo '{help}'; exit 0; fi\necho \"$@\" > {root}/args\nmkdir -p $T/boot/efi/EFI/tuxedo\necho shim > $T/boot/efi/EFI/tuxedo/shimx64.efi\ncase \"$*\" in *--no-extra-removable*) ;; *) mkdir -p $T/boot/efi/EFI/BOOT; cp $T/boot/efi/EFI/tuxedo/shimx64.efi $T/boot/efi/EFI/BOOT/BOOTX64.EFI;; esac\n"),
        )
        .unwrap();
        for f in [&gi, &format!("{bin}/chroot")] {
            std::fs::set_permissions(f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        // The plan's paths are /mnt/bko-target's: run it with them under root.
        let script = cmd.replace("/mnt/bko-target", &t);
        let o = std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .output()
            .unwrap();
        assert!(o.status.success(), "{o:?}");
        (
            std::fs::read_to_string(format!("{root}/args")).unwrap(),
            std::path::Path::new(&format!("{t}/boot/efi/EFI/BOOT/BOOTX64.EFI")).exists(),
        )
    };
    let (args, fallback) = run("      --no-extra-removable   Do not install bootloader code to the removable media path.");
    assert!(args.trim_end().ends_with("--bootloader-id=tuxedo --no-nvram --no-extra-removable") && !fallback, "{args}");
    let (args, _) = run("      --force-extra-removable  force installation to the removable media path also");
    assert!(args.trim_end().ends_with("--bootloader-id=tuxedo --no-nvram"), "{args}");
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

/// With a fallback loader on the source's ESP (shim at EFI/BOOT): Ubuntu's
/// grub-install as on Ubuntu, which renews it; nothing told not to.  With
/// --removable on the stock layout: the fallback asked for, by the
/// restored grub-install's own option (Ubuntu's writes it by default).
#[test]
fn tuxedo_fallback_and_removable() {
    let (_, b) = plan(Kind::Fallback, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(&b, Stage::Boot);
    assert!(bt.contains(&format!("\n{INSTALL}\n")) && !bt.contains("extra-removable"), "{bt}");
    let (_, b) = plan(Kind::Stock, &["--removable"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(&b, Stage::Boot);
    assert!(bt.contains(&format!("*--no-extra-removable*) {INSTALL} ;; ")), "{bt}");
    assert_eq!(bt.matches("grub-install --help").count(), 1, "{bt}");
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
