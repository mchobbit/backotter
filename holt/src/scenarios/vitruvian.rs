//! `VitruvianOS` (V\OS) 0.7.0, the Debian 13 build
//! (docs/design/vitruvian.md): what its installer's defaults ("Erase disk,
//! create ESP and root") lay out, as the QEMU rehearsal of 2026-12-27 found
//! it, in small: GPT without partition names, p1 an empty BIOS boot
//! partition, p2 the ESP (FAT32, "ESP"), p3 ext4 / ("vitruvian-root") with
//! /boot in it, p4 swap ("swap").  Its os-release is Debian 13's verbatim
//! (only the package `vos`, /etc/vos and /system tell it apart), so the
//! Debian 13 row takes it.
//!
//! GRUB is its installer's own, not grub-install's: one `grub-mkstandalone`
//! image, EFI/Vitruvian/grubx64.efi, and a byte copy of it at the fallback
//! path, which is what starts the machine: there is no boot entry for it, no
//! shim and no efibootmgr, and of Debian's GRUB packages neither
//! grub-efi-amd64 nor grub-pc, only the `-bin` ones and grub2-common.
//!
//! Started by BIOS, the installer runs grub-install --target=i386-pc on the
//! disk and leaves the ESP empty; for a removable disk it does both.

use super::{LINUX, MIB, arr, efi_load_option, plan_text, put, run, s, set_at, u};
use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::{Built, Cmd};
use crate::parttable::build::{GptSpec, write_gpt};
use crate::parttable::{BIOS_BOOT, ESP};
use crate::probe::{ext, fat, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const LINUX_SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
const KV: &str = "6.12.121+deb13-amd64";
/// The rehearsal's UUIDs.
const DISK_GUID: &str = "5275ccd8-e9a3-4c8f-838b-6680d249b43e";
const PARTUUIDS: [&str; 4] = [
    "43d7768f-48a3-4977-b668-dad77e49cb4e",
    "dfc8629d-f0c7-48f3-87bb-cae46790a907",
    "a4d2d65d-a12a-42dd-9ab4-f344c707a771",
    "01c90b36-f32f-4f9d-b1ca-a471471628d5",
];
const ROOT: &str = "7356b6f5-81f9-4bde-9fb6-50d374d9e29b";
const SWAP: &str = "258e9778-567a-4d70-88c3-f0cb49656f96";
const ESP_ID: &str = "FDDD-6866";
/// Each partition's start and size in sectors.  p1 and the starts of p1 and
/// p2 are the installer's; the other sizes are scaled down.  As there, the
/// last MiB of the disk is left free.
const GEOM: [(u64, u64); 4] = [(2048, 2048), (4096, 71680), (75776, 65536), (141_312, 8192)];
const DISK_SECTORS: u64 = 141_312 + 8192 + 2048;
/// The ext4's features as `tune2fs -l` had them: Debian 13's defaults
/// without `orphan_file` and `metadata_csum_seed`, which the installer turns
/// off.
const FEATURES: &str = "has_journal ext_attr resize_inode dir_index filetype needs_recovery extent 64bit flex_bg sparse_super large_file huge_file dir_nlink extra_isize metadata_csum";
/// /usr/lib/os-release, which /etc/os-release links to.
const OS_RELEASE: &str = "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nVERSION=\"13 (trixie)\"\nVERSION_CODENAME=trixie\nDEBIAN_VERSION_FULL=13.8\nID=debian\nHOME_URL=\"https://www.debian.org/\"\nSUPPORT_URL=\"https://www.debian.org/support\"\nBUG_REPORT_URL=\"https://bugs.debian.org/\"\n";
/// /etc/default/grub, as the installer copies it.
const DEFAULT_GRUB: &str = "GRUB_DEFAULT=0\nGRUB_TIMEOUT=3\nGRUB_TIMEOUT_STYLE=menu\n# One flat menu in the same order as the image and installer menus.\nGRUB_DISABLE_SUBMENU=y\nGRUB_DISABLE_RECOVERY=true\nGRUB_DISTRIBUTOR=\"Vitruvian\"\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash loglevel=3 systemd.show_status=0 rd.udev.log_priority=3 fsck.mode=auto fsck.repair=preen\"\n# rw: initramfs checkfs still e2fsck-preens root before mount; ro would only move that check.\nGRUB_CMDLINE_LINUX=\"rw\"\nGRUB_DISABLE_OS_PROBER=true\n";
/// The packages that say how it boots, and two of its own, as dpkg has them.
const PACKAGES: &[(&str, &str)] = &[
    ("e2fsprogs", "1.47.2-3+b12"),
    ("dosfstools", "4.2-1.2"),
    ("dkms", "3.2.2-1~deb13u1"),
    ("grub-common", "2.12-9+deb13u4"),
    ("grub-efi-amd64-bin", "2.12-9+deb13u4"),
    ("grub-efi-amd64-unsigned", "2.12-9+deb13u4"),
    ("grub-efi-ia32-bin", "2.12-9+deb13u4"),
    ("grub-efi-ia32-unsigned", "2.12-9+deb13u4"),
    ("grub-pc-bin", "2.12-9+deb13u4"),
    ("grub2-common", "2.12-9+deb13u4"),
    ("initramfs-tools", "0.148.4"),
    ("linux-image-6.12.121+deb13-amd64", "6.12.121-1"),
    ("linux-image-amd64", "6.12.121-1"),
    ("nexus-dkms", "1:0.3.0+git254.52d3af9"),
    ("systemd", "257.13-1~deb13u1"),
    ("vos", "0.7.0+git254.0883605-1"),
];

const GRUB_EFI: &str = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=Vitruvian --no-nvram\n";
const GRUB_BIOS: &str = "chroot /mnt/bko-target grub-install --target=i386-pc /dev/nvme0n1\n";
const FALLBACK_COPY: &str = "cp /mnt/bko-target/boot/efi/EFI/Vitruvian/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n";
const UPDATE_GRUB: &str = "chroot /mnt/bko-target env LANG=C update-grub\n";

/// The firmware the installer ran under, which says where it puts GRUB.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fw {
    Uefi,
    Bios,
    /// A removable disk, installed and running under UEFI: GRUB for BIOS too.
    Both,
}

/// UUID's 16 bytes, as ext4 and swap store them.
pub(super) fn uuid_bytes(uuid: &str) -> Vec<u8> {
    let hex = uuid.replace('-', "");
    (0..16)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// The boot entry the firmware makes by itself for a whole `NVMe` disk (the
/// rehearsal's Boot0002): no partition and no file in it.
pub(super) fn firmwares_own_entry() -> Vec<u8> {
    let mut path = vec![2u8, 1, 12, 0, 0xd0, 0x41, 0x03, 0x0a, 0, 0, 0, 0];
    path.extend([1u8, 1, 6, 0, 0, 4]);
    path.extend([3u8, 23, 16, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    path.extend([0x7fu8, 0xff, 4, 0]);
    let mut out = vec![7u8, 0, 0, 0, 1, 0, 0, 0];
    out.extend((path.len() as u16).to_le_bytes());
    out.extend(
        "UEFI QEMU NVMe Ctrl BKOVOSTEST 1"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes),
    );
    out.extend(path);
    out
}

/// The machine the installer leaves, running.
fn vitruvian(fw: Fw) -> Tree {
    let t = Tree::new(&format!("scn-vitruvian-{fw:?}"));
    let mut img = vec![0u8; DISK_SECTORS as usize * 512];
    assert_eq!(img.len(), 74 * MIB);
    let part = |i: usize, ty| {
        (
            ty,
            PARTUUIDS[i],
            GEOM[i].0,
            GEOM[i].0 + GEOM[i].1 - 1,
            0,
            "",
        )
    };
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: DISK_GUID,
            parts: vec![
                part(0, BIOS_BOOT),
                part(1, ESP),
                part(2, LINUX),
                part(3, LINUX_SWAP),
            ],
        },
    );
    if fw != Fw::Uefi {
        img[..440].copy_from_slice(&grub::grub2_boot_img(GEOM[0].0)[..440]);
        put(&mut img, GEOM[0].0 as usize, &grub::grub2_diskboot_img());
    }
    put(
        &mut img,
        GEOM[1].0 as usize,
        &fat::sample::fat32(GEOM[1].1 as u32, 0xfddd_6866, "ESP"),
    );
    let mut root = ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20,
        0x2 | 0x4 | 0x40 | 0x80 | 0x200,
        0x1 | 0x2 | 0x8 | 0x20 | 0x40 | 0x400,
        "vitruvian-root",
    );
    root[1024 + 104..1024 + 120].copy_from_slice(&uuid_bytes(ROOT));
    // Extra inode room, required and wanted: 32 bytes each.
    root[1024 + 348..1024 + 352].copy_from_slice(&[32, 0, 32, 0]);
    put(&mut img, GEOM[2].0 as usize, &root);
    let mut swap = misc::sample::swap(1024, "swap");
    swap[1036..1052].copy_from_slice(&uuid_bytes(SWAP));
    put(&mut img, GEOM[3].0 as usize, &swap);

    let cmdline = format!(
        "root=UUID={ROOT} rw quiet splash fsck.mode=auto fsck.repair=preen resume=UUID={SWAP}"
    );
    let entry = |name: &str, args: &str| {
        format!(
            "menuentry \"{name}\" {{\n    linux ($root)/boot/vmlinuz-{KV} root=UUID={ROOT} rw  {args}\n    initrd ($root)/boot/initrd.img-{KV}\n}}\n"
        )
    };
    // The installer's own grub.cfg, its Safe Mode entry left out.
    let cfg = format!(
        "insmod part_gpt\ninsmod part_msdos\ninsmod fat\ninsmod ext2\ninsmod search\ninsmod search_fs_uuid\ninsmod linux\ninsmod normal\ninsmod all_video\ninsmod gfxterm\nsearch --no-floppy --fs-uuid --set=root {ROOT}\nset timeout=3\n{}{}if [ \"$grub_platform\" = \"efi\" ]; then\n    menuentry \"UEFI Firmware Settings\" {{\n        fwsetup\n    }}\nfi\n",
        entry(
            "Vitruvian",
            &format!("quiet splash fsck.mode=auto fsck.repair=preen resume=UUID={SWAP}")
        ),
        entry(
            "Vitruvian (Recovery)",
            "console=tty0 console=ttyS0,115200 vitruvian.recovery systemd.unit=rescue.target noresume"
        ),
    );
    t.disk("nvme0n1", "259:0", &img, 512);
    for (i, (start, n)) in GEOM.iter().enumerate() {
        let i = i as u32 + 1;
        t.partition(
            "nvme0n1",
            &format!("nvme0n1p{i}"),
            &format!("259:{i}"),
            i,
            *start,
            *n,
            &img,
        );
    }
    t.file("/sys/block/nvme0n1/device/model", "QEMU NVMe Ctrl\n")
        .file("/sys/block/nvme0n1/device/serial", "BKOVOSTEST\n")
        .symlink(&format!("/dev/disk/by-partuuid/{}", PARTUUIDS[1]), "../../nvme0n1p2")
        .file("/proc/self/mountinfo", "26 1 259:3 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p3 rw,errors=remount-ro\n27 26 0:40 / /tmp rw,nosuid,nodev,relatime shared:2 - tmpfs tmpfs rw,inode64\n28 26 259:2 / /boot/efi rw,relatime shared:3 - vfat /dev/nvme0n1p2 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/nvme0n1p4                          partition\t4092\t\t0\t\t-2\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=(hd1,gpt3)/boot/vmlinuz-{KV} {cmdline}\n"))
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "vostest\n")
        .file("/usr/lib/os-release", OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "13.8\n")
        .file("/etc/fstab", format!("# /etc/fstab - written by vos-install-helper\nUUID={ROOT}  /  ext4  errors=remount-ro  0  1\ntmpfs               /tmp  tmpfs  defaults,nosuid,nodev  0  0\nUUID={SWAP}  none  swap  sw  0  0\nUUID={ESP_ID}  /boot/efi  vfat  umask=0077,shortname=mixed,nofail  0  2\n"))
        .file("/etc/vos/resume-cmdline", format!("resume=UUID={SWAP}\n"))
        .dir("/system/servers")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\nCOMPRESS=zstd\n")
        .file("/etc/initramfs-tools/conf.d/resume", format!("RESUME=UUID={SWAP}\n"))
        .file("/etc/default/grub", DEFAULT_GRUB)
        .file(&format!("/boot/vmlinuz-{KV}"), "k")
        .file(&format!("/boot/initrd.img-{KV}"), "i")
        .file(&format!("/boot/config-{KV}"), "CONFIG_EXT4_FS=m\n")
        .file(&format!("/boot/System.map-{KV}"), "")
        .symlink("/vmlinuz", &format!("boot/vmlinuz-{KV}"))
        .symlink("/initrd.img", &format!("boot/initrd.img-{KV}"))
        .symlink("/lib", "usr/lib")
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        .file(&format!("/usr/lib/modules/{KV}/updates/dkms/nexus.ko.xz"), "x")
        .file("/boot/grub/grub.cfg", cfg)
        .file("/boot/grub/grubenv", format!("# GRUB Environment Block\n{}", "#".repeat(999)));
    let status: String = PACKAGES
        .iter()
        .map(|(n, v)| {
            format!(
                "Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"
            )
        })
        .collect();
    t.file("/var/lib/dpkg/status", status);
    if fw == Fw::Bios {
        t.dir("/boot/efi");
    } else {
        let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
        t.file("/sys/firmware/efi/fw_platform_size", "64\n")
            .file(&var("Boot0002"), firmwares_own_entry())
            .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
            .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
            .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
            .file("/boot/efi/EFI/Vitruvian/grubx64.efi", vec![2u8; 400])
            .file("/boot/efi/EFI/Vitruvian/installed-by-vos", "")
            .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![2u8; 400]);
    }
    if fw != Fw::Uefi {
        t.file("/boot/grub/i386-pc/normal.mod", "x")
            .file("/boot/grub/i386-pc/core.img", "x");
    }
    t
}

fn dump(fw: Fw) -> Value {
    run(&vitruvian(fw), true, FakeRunner::default())
}

/// The UEFI install dumped (scenarios' `DUMPS`).
pub(super) fn vitruvian_dump() -> Value {
    dump(Fw::Uefi)
}

/// The BIOS install dumped (scenarios' `DUMPS`).
pub(super) fn vitruvian_bios_dump() -> Value {
    dump(Fw::Bios)
}

/// V's plan with EXTRA options, each disk mapped onto itself.
pub(super) fn plan_of(v: &Value, extra: &[&str]) -> Built {
    plan_without(v, extra, "")
}

/// `plan_of`, with no target for the disk LEFT.
fn plan_without(v: &Value, extra: &[&str], left: &str) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mapped = l.disks.iter().filter(|d| d.name != left);
    let pairs = mapped.map(|d| (d.name.clone(), d.name.clone()));
    let args: Vec<String> = ["l.json"]
        .iter()
        .chain(extra)
        .map(ToString::to_string)
        .collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: pairs.collect(),
            ..Mapping::default()
        },
    )
}

pub(super) fn stage(b: &Built, st: Stage) -> String {
    b.stage(st).iter().map(Cmd::shell).collect()
}

/// The dump: Debian 13 by its os-release; the four partitions, their
/// filesystems' labels and UUIDs and the ext4's own features and 256-byte
/// inodes; GRUB found by its file on the ESP, as the firmware's entry names
/// none, without shim and with no package named (grub-efi-amd64 isn't
/// installed); the fallback loader a byte copy of it; the resume device from
/// initramfs-tools' conf.d.
#[test]
fn vitruvian_dump_is_debian_13_with_its_own_grub() {
    let v = dump(Fw::Uefi);
    assert_eq!(
        (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
        ("debian", "13")
    );
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    let disk = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(disk, &["boot_code", "kind"]), "none");
    let parts = arr(disk, &["partitions"]);
    assert_eq!(parts.len(), 4);
    let content = |i: usize, k: &str| s(&parts[i], &["content", k]);
    assert_eq!(s(&parts[0], &["type"]), BIOS_BOOT);
    let made = |i| (content(i, "type"), content(i, "label"), content(i, "uuid"));
    assert_eq!(made(1), ("vfat", "ESP", ESP_ID));
    assert_eq!(made(2), ("ext4", "vitruvian-root", ROOT));
    assert_eq!(made(3), ("swap", "swap", SWAP));
    let features: Vec<&str> = arr(&parts[2], &["content", "features"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(features.join(" "), FEATURES);
    assert_eq!(u(&parts[2], &["content", "inode_size"]), 256);

    let loader = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(loader, &["name"]), "grub");
    assert_eq!(s(loader, &["evidence", "0"]), "an ESP holds grubx64.efi");
    assert_eq!(loader.get("via_shim"), Some(&Value::Bool(false)));
    assert_eq!(loader.get("package"), Some(&Value::Null));
    let entries = arr(&v, &["boot", "efi", "entries"]);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].get("file"), Some(&Value::Null));
    let files = arr(&v, &["boot", "esps", "0", "contents", "files"]);
    let names: Vec<&str> = files.iter().map(|f| s(f, &["path"])).collect();
    assert_eq!(
        names,
        [
            "EFI/BOOT/BOOTX64.EFI",
            "EFI/Vitruvian/grubx64.efi",
            "EFI/Vitruvian/installed-by-vos"
        ]
    );
    assert_eq!(s(&files[0], &["same_as"]), "EFI/Vitruvian/grubx64.efi");
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    assert_eq!(
        s(&v, &["boot", "initramfs", "resume"]),
        format!("UUID={SWAP}")
    );
}

/// The disk is made as it was: the same table (GUIDs, starts, sizes, no
/// partition names), and each filesystem with its label and UUID, the ext4
/// with the source's features and no other, and its inode size.  Nothing is
/// made in the BIOS boot partition.
#[test]
fn vitruvian_disk_is_made_like_for_like() {
    let b = plan_of(&dump(Fw::Uefi), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let table = stage(&b, Stage::Partition);
    assert!(
        table.contains(&format!("label: gpt\nlabel-id: {DISK_GUID}\n")),
        "{table}"
    );
    for (i, ty) in [BIOS_BOOT, ESP, LINUX, LINUX_SWAP].iter().enumerate() {
        // (The whole line: a partition name would come after the UUID.)
        let want = format!(
            "/dev/nvme0n1p{} : start={}, size={}, type={}, uuid={}\n",
            i + 1,
            GEOM[i].0,
            GEOM[i].1,
            ty.to_uppercase(),
            PARTUUIDS[i].to_uppercase()
        );
        assert!(table.contains(&want), "{want}{table}");
    }
    let f = stage(&b, Stage::Format);
    let line = |tool: &str| {
        f.lines()
            .find(|l| l.starts_with(tool))
            .unwrap_or_else(|| panic!("no {tool}: {f}"))
    };
    let fat = line("mkfs.fat ");
    assert!(
        fat.contains(" -F 32 -i FDDD6866 -n ESP ") && fat.ends_with(" /dev/nvme0n1p2"),
        "{fat}"
    );
    // needs_recovery is the mounted journal's, not the filesystem's.
    let features = FEATURES.replace(" needs_recovery", "").replace(' ', ",");
    let ext4 = line("mke2fs ");
    for want in [
        format!(" -t ext4 -O none,{features} "),
        format!(" -U {ROOT} -L vitruvian-root "),
        " -I 256 ".to_string(),
        " /dev/nvme0n1p3 ".to_string(),
    ] {
        assert!(ext4.contains(&want), "{want}: {ext4}");
    }
    assert_eq!(
        line("mkswap "),
        format!("mkswap -U {SWAP} -L swap --pagesize 4096 /dev/nvme0n1p4")
    );
    assert!(!f.contains("nvme0n1p1"), "{f}");
}

/// Its boot stage is Debian's: update-initramfs, grub-install for UEFI into
/// EFI/Vitruvian without touching NVRAM, the fallback loader made a copy of
/// the new GRUB, update-grub; in that order.  No boot entry is made, as the
/// source had none that names a loader, and no GRUB for BIOS, though there
/// is a BIOS boot partition.
#[test]
fn vitruvian_boot_stage() {
    let b = plan_of(&dump(Fw::Uefi), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = stage(&b, Stage::Boot);
    let mut at = 0;
    for step in [
        "chroot /mnt/bko-target update-initramfs -u -k all\n",
        GRUB_EFI,
        FALLBACK_COPY,
        "# os-prober off",
        UPDATE_GRUB,
    ] {
        at += bt[at..]
            .find(step)
            .unwrap_or_else(|| panic!("no {step}after the steps before it: {bt}"))
            + step.len();
    }
    let p = plan_text(&b);
    assert_eq!(
        p.matches("chroot /mnt/bko-target grub-install").count(),
        1,
        "{p}"
    );
    for never in ["efibootmgr", "i386-pc", "grub-mkstandalone"] {
        assert!(!p.contains(never), "{never}\n{p}");
    }
}

/// What `vitruvian_boot_stage` finds missing or made follows from the
/// source: with a boot entry of its own (the installer's "Register a
/// firmware boot entry", or one made by hand) that entry is made again, and
/// a fallback loader that is another file is left as it was restored.
#[test]
fn vitruvian_entry_and_fallback_follow_the_source() {
    const OWN: &str = "\\EFI\\Vitruvian\\grubx64.efi";
    let t = vitruvian(Fw::Uefi);
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
    t.file(
        &var("Boot0003"),
        efi_load_option("Vitruvian", 2, GEOM[1].0, GEOM[1].1, PARTUUIDS[1], OWN),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 3, 0, 2, 0])
    .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![9u8; 500]);
    let b = plan_of(&run(&t, true, FakeRunner::default()), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = stage(&b, Stage::Boot);
    assert!(bt.contains(GRUB_EFI), "{bt}");
    assert!(!bt.contains("BOOTX64.EFI"), "{bt}");
    let made = format!(
        "efibootmgr --quiet --create --disk /dev/nvme0n1 --part 2 --label Vitruvian --loader '{OWN}'\n"
    );
    assert!(bt.contains(&made), "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
}

/// It is planned as the Debian 13 it says it is: the same machine without
/// the package `vos`, /etc/vos and /system gets the same plan, so nothing in
/// bko-holt tells it apart.
#[test]
fn vitruvian_is_planned_as_debian_13() {
    for fw in [Fw::Uefi, Fw::Bios] {
        let t = vitruvian(fw);
        let b = plan_of(&run(&t, true, FakeRunner::default()), &[]);
        for d in ["/etc/vos", "/system"] {
            std::fs::remove_dir_all(t.p(d)).unwrap();
        }
        let status = std::fs::read_to_string(t.p("/var/lib/dpkg/status")).unwrap();
        let debians: String = status
            .split_inclusive("\n\n")
            .filter(|p| !p.starts_with("Package: vos\n") && !p.starts_with("Package: nexus-dkms\n"))
            .collect();
        assert!(debians.len() < status.len());
        t.file("/var/lib/dpkg/status", debians);
        let plain = plan_of(&run(&t, true, FakeRunner::default()), &[]);
        assert_eq!(plan_text(&b), plan_text(&plain), "{fw:?}");
        assert_eq!(b.notes, plain.notes, "{fw:?}");
    }
}

/// Installed under BIOS: GRUB is in the MBR and the BIOS boot partition,
/// and as there is no grub-pc, debconf names no disk for it.  The disk whose
/// MBR held it gets it again; nothing is written to the empty ESP.
#[test]
fn vitruvian_bios() {
    let v = dump(Fw::Bios);
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    let code = v.at(&["storage", "disks", "0", "boot_code"]).unwrap();
    assert_eq!(s(code, &["kind"]), "grub2");
    assert_eq!(s(code, &["grub_core_in"]), "partition");
    assert_eq!(v.at(&["boot", "grub", "debconf"]), Some(&Value::Null));
    let b = plan_of(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        !b.notes.iter().any(|n| n.contains("debconf")),
        "{:?}",
        b.notes
    );
    let bt = stage(&b, Stage::Boot);
    let g = bt.find(GRUB_BIOS).expect(&bt);
    assert!(g < bt.find(UPDATE_GRUB).expect(&bt), "{bt}");
    for never in ["efibootmgr", "x86_64-efi", "BOOTX64.EFI"] {
        assert!(!bt.contains(never), "{never}\n{bt}");
    }
    // Only the MBR says which disk: without its GRUB, the plan has a problem.
    let mut v = v;
    let mut disk = v.at(&["storage", "disks", "0"]).unwrap().clone();
    set_at(&mut disk, &["boot_code", "kind"], Value::Str("none".into()));
    set_at(&mut v, &["storage", "disks"], Value::Arr(vec![disk]));
    let b = plan_of(&v, &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("BIOS GRUB: no install device")),
        "{:?}",
        b.problems
    );
}

/// A removable disk, which the installer makes start by UEFI and by BIOS:
/// the restore writes the UEFI side only, and the plan says so.
#[test]
fn vitruvian_for_both_firmwares_warns() {
    let b = plan_of(&dump(Fw::Both), &[]);
    let bt = stage(&b, Stage::Boot);
    assert!(bt.contains(GRUB_EFI) && !bt.contains("i386-pc"), "{bt}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("WARNING: nvme0n1 boots by BIOS too")),
        "{:?}",
        b.notes
    );
}

// ---- On an ESP shared with a real Debian -----------------------------------

const DEBIANS: &str = "\\EFI\\debian\\shimx64.efi";
const VITRUVIANS: &str = "\\EFI\\Vitruvian\\grubx64.efi";
/// A loader of the user's own making, which no installer puts there.
const CUSTOM: &str = "\\EFI\\vos\\grubx64.efi";
/// The command the plan gives for an entry of V\OS's own.
const MAKE_ENTRY: &str = "(efibootmgr --create --disk /dev/nvme0n1 --part 2 --label Vitruvian --loader '\\EFI\\Vitruvian\\grubx64.efi')";
/// A filesystem of the other Debian's, on no disk of the backup.
const GONE: &str = "11112222-3333-4444-5555-666677778888";
const PASSED_OVER: &str = "GRUB is written to EFI/Vitruvian, this system's own directory: ";

/// What the shared ESP's fallback loader is a copy of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fallback {
    /// V\OS's GRUB: its installer found the path free.
    Vitruvians,
    /// Debian's shim, there before V\OS.
    Debians,
    /// Nothing else on the ESP.
    Nothings,
}

/// The V\OS machine with a real Debian 13's shim and GRUB on the ESP too.
/// STUB: Debian's EFI/debian/grub.cfg, which names its /boot's filesystem
/// (`GONE`), is there, so load can tell that its menu doesn't come back.
fn beside_debian(fallback: Fallback, stub: bool) -> Tree {
    let t = vitruvian(Fw::Uefi);
    t.file("/boot/efi/EFI/debian/shimx64.efi", vec![5u8; 300])
        .file("/boot/efi/EFI/debian/grubx64.efi", vec![6u8; 400])
        .file("/boot/efi/EFI/debian/mmx64.efi", vec![7u8; 200]);
    if stub {
        t.file("/boot/efi/EFI/debian/grub.cfg", format!("search.fs_uuid {GONE} root \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n"));
    }
    match fallback {
        Fallback::Vitruvians => {}
        Fallback::Debians => {
            t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![5u8; 300]);
        }
        Fallback::Nothings => {
            t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![9u8; 500]);
        }
    }
    t
}

/// T with boot entries: 0002 the firmware's own (`vitruvian`), 0001
/// Debian's, 0003 V\OS's and 0004 `CUSTOM`'s where ORDER or CURRENT or ALSO names them.
fn with_entries(t: &Tree, order: &[u8], current: u8, also: &[u8]) {
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
    for (n, label, file) in [
        (1, "debian", DEBIANS),
        (3, "Vitruvian", VITRUVIANS),
        (4, "vos", CUSTOM),
    ] {
        if order.contains(&n) || current == n || also.contains(&n) {
            t.file(
                &var(&format!("Boot000{n}")),
                efi_load_option(label, 2, GEOM[1].0, GEOM[1].1, PARTUUIDS[1], file),
            );
        }
    }
    let mut o = vec![7u8, 0, 0, 0];
    o.extend(order.iter().flat_map(|n| [*n, 0]));
    t.file(&var("BootOrder"), o)
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, current, 0]);
}

/// The entries `with_entries` is tried with: `BootOrder`, `BootCurrent`, and
/// those there but in neither.
const ENTRIES: [(&[u8], u8, &[u8]); 8] = [
    // No entry that names a loader.
    (&[2], 2, &[]),
    // Debian's: it started the source; first in the order; last in it; only
    // there.
    (&[1, 2], 1, &[]),
    (&[1, 2], 2, &[]),
    (&[2, 1], 2, &[]),
    (&[2], 2, &[1]),
    // V\OS's too, after Debian's and before it.
    (&[1, 3], 1, &[]),
    (&[1, 3], 3, &[]),
    (&[3, 1], 1, &[]),
];

/// BT's `efibootmgr --create` commands, each entry's label and loader,
/// first in the restored boot order first (each new one goes first).
pub(super) fn entries_made(bt: &str) -> Vec<(String, String)> {
    let mut made: Vec<(String, String)> = bt
        .lines()
        .filter(|l| l.starts_with("efibootmgr --quiet --create "))
        .map(|l| {
            let (_, l) = l.split_once(" --label ").unwrap();
            let (label, file) = l.split_once(" --loader ").unwrap();
            (
                label.trim_matches('\'').to_string(),
                file.trim_matches('\'').to_string(),
            )
        })
        .collect();
    made.reverse();
    made
}

/// BT's commands, without the comments.
pub(super) fn commands(bt: &str) -> String {
    bt.lines()
        .filter(|l| !l.starts_with('#'))
        .fold(String::new(), |a, l| a + l + "\n")
}

/// V\OS's GRUB goes to EFI/Vitruvian and nowhere else, though os-release's
/// ID is "debian" and whatever the boot entries say; nothing is written in
/// EFI/debian; and the fallback loader is made anew only where it was a copy
/// of V\OS's GRUB.  Every entry of the source's order is made again as it
/// was, Debian's for Debian's shim and V\OS's for V\OS's GRUB.
#[test]
fn vitruvian_beside_debian_keeps_to_its_own_directory() {
    for fallback in [Fallback::Vitruvians, Fallback::Debians, Fallback::Nothings] {
        for (order, current, also) in ENTRIES {
            let what = format!("{fallback:?} {order:?} {current} {also:?}");
            let t = beside_debian(fallback, false);
            with_entries(&t, order, current, also);
            let v = run(&t, true, FakeRunner::default());
            let b = plan_of(&v, &[]);
            assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
            let bt = commands(&stage(&b, Stage::Boot));
            assert!(bt.contains(GRUB_EFI), "{what}: {bt}");
            assert_eq!(bt.matches("grub-install").count(), 1, "{what}: {bt}");
            assert!(!bt.contains("EFI/debian"), "{what}: {bt}");
            if fallback == Fallback::Vitruvians {
                assert_eq!(bt.matches(FALLBACK_COPY).count(), 1, "{what}: {bt}");
                assert_eq!(bt.matches("BOOTX64.EFI").count(), 1, "{what}: {bt}");
            } else {
                assert!(!bt.contains("BOOTX64.EFI"), "{what}: {bt}");
            }
            let want: Vec<(String, String)> = order
                .iter()
                .filter_map(|n| match n {
                    1 => Some(("debian".into(), DEBIANS.into())),
                    3 => Some(("Vitruvian".into(), VITRUVIANS.into())),
                    _ => None,
                })
                .collect();
            assert_eq!(entries_made(&bt), want, "{what}: {bt}");
            // Said where Debian's entry is the one that would have decided:
            // it started the source, or no other names a directory first.
            let said = b.notes.iter().any(|n| n.starts_with(PASSED_OVER));
            let debians =
                current == 1 || (current != 3 && (order.contains(&1) || also.contains(&1)));
            assert_eq!(said, debians, "{what}: {:?}", b.notes);
        }
    }
}

/// Debian's entry is first and its menu is on a disk that isn't in the
/// backup: its GRUB would stop there with nothing to start.  V\OS's entry is
/// made first then, as for any system beside another (docs/design/sparky.md):
/// its own, or a new one for V\OS's GRUB.  Debian's is still made, for
/// Debian's shim.
#[test]
fn vitruvian_goes_before_a_debian_that_is_not_in_the_backup() {
    let debians = ("debian".to_string(), DEBIANS.to_string());
    let own = ("Vitruvian".to_string(), VITRUVIANS.to_string());
    for (order, current) in [(&[1u8, 2][..], 1), (&[1, 3], 1), (&[1, 3], 3)] {
        let t = beside_debian(Fallback::Debians, true);
        with_entries(&t, order, current, &[]);
        let v = run(&t, true, FakeRunner::default());
        let bt = commands(&stage(&plan_of(&v, &[]), Stage::Boot));
        assert!(bt.contains(GRUB_EFI), "{order:?}: {bt}");
        assert!(!bt.contains("EFI/debian"), "{order:?}: {bt}");
        assert_eq!(
            entries_made(&bt),
            [own.clone(), debians.clone()],
            "{order:?} {current}: {bt}"
        );
        // --no-nvram makes none.
        let bt = stage(&plan_of(&v, &["--no-nvram"]), Stage::Boot);
        assert!(
            bt.contains(GRUB_EFI) && !bt.contains("efibootmgr --q"),
            "{bt}"
        );
    }
}

/// --removable and --reformat beside a Debian: V\OS's directory still, and
/// its GRUB not taken for one behind shim, though Debian's shim started the
/// source: by its boot entry, or by the fallback loader (shim's variables
/// say so).
#[test]
fn vitruvian_beside_debian_with_options() {
    let by_entry = beside_debian(Fallback::Debians, false);
    with_entries(&by_entry, &[1, 2], 1, &[]);
    let by_fallback = beside_debian(Fallback::Debians, false);
    by_fallback.file(
        &format!("/sys/firmware/efi/efivars/MokListRT-{}", crate::efi::SHIM),
        [0u8; 8],
    );
    for t in [by_entry, by_fallback] {
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(
            v.at(&["boot", "loader", "via_shim"]),
            Some(&Value::Bool(true))
        );
        for extra in [&["--removable"][..], &["--reformat", "/=xfs"]] {
            let b = plan_of(&v, extra);
            assert!(b.problems.is_empty(), "{extra:?}: {:?}", b.problems);
            let bt = commands(&stage(&b, Stage::Boot));
            assert!(bt.contains("--bootloader-id=Vitruvian"), "{extra:?}: {bt}");
            assert!(!bt.contains("--bootloader-id=debian"), "{extra:?}: {bt}");
            assert!(!bt.contains("EFI/debian"), "{extra:?}: {bt}");
            assert!(
                !bt.contains("cp /mnt/bko-target/boot/efi/EFI/Vitruvian/shimx64.efi"),
                "{extra:?}: {bt}"
            );
        }
    }
}

/// The other side of it: the real Debian 13 of such an ESP keeps to
/// EFI/debian, V\OS's marker file or not, with no boot entry and with its
/// own; EFI/Vitruvian and a fallback that is V\OS's are left alone.
/// `GRUB_DISTRIBUTOR` is what tells the two apart.
#[test]
fn a_real_debian_beside_vitruvian_keeps_efi_debian() {
    for fallback in [Fallback::Vitruvians, Fallback::Debians] {
        for (order, current) in [(&[2u8][..], 2), (&[1, 2], 1), (&[2, 1], 2), (&[1, 3], 1)] {
            let what = format!("{fallback:?} {order:?} {current}");
            let t = beside_debian(fallback, false);
            with_entries(&t, order, current, &[]);
            t.file(
                "/etc/default/grub",
                DEFAULT_GRUB.replace("\"Vitruvian\"", "`( . /etc/os-release && echo ${NAME} )`"),
            );
            let b = plan_of(&run(&t, true, FakeRunner::default()), &[]);
            assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
            let bt = commands(&stage(&b, Stage::Boot));
            assert!(
                bt.contains(&GRUB_EFI.replace("Vitruvian", "debian")),
                "{what}: {bt}"
            );
            assert!(
                !bt.contains("EFI/Vitruvian") && !bt.contains("=Vitruvian"),
                "{what}: {bt}"
            );
        }
    }
}

/// T's plan with EXTRA, which must have no problem: its boot stage's
/// commands and its notes.
fn planned(t: &Tree, extra: &[&str]) -> (String, Vec<String>) {
    planned_from(&run(t, true, FakeRunner::default()), extra)
}

/// `planned`, of the dump V.
fn planned_from(v: &Value, extra: &[&str]) -> (String, Vec<String>) {
    let b = plan_of(v, extra);
    assert!(b.problems.is_empty(), "{extra:?}: {:?}", b.problems);
    (commands(&stage(&b, Stage::Boot)), b.notes)
}

pub(super) fn warnings(notes: &[String]) -> Vec<&String> {
    notes.iter().filter(|n| n.starts_with("WARNING")).collect()
}

/// The one WARNING of NOTES, which says HAS and gives the command for an
/// entry of V\OS's own, where to run it and how to know the ESP.
fn warns_with_command(notes: &[String], has: &str) {
    let w = warnings(notes);
    assert_eq!(w.len(), 1, "{notes:?}");
    assert!(w[0].contains(has), "{w:?}");
    let how = format!(
        "{MAKE_ENTRY}, in the rescue system before restarting (VitruvianOS is installed without efibootmgr; disk names can change: the ESP is the partition with PARTUUID {}, ",
        PARTUUIDS[1]
    );
    assert!(w[0].contains(&how), "{w:?}");
}

const MAY_NOT_START: &str = "this system may not start by itself";
/// The plain note on a fallback that started the source, whose isn't known.
const NOT_KNOWN: &str = "the loader that started the source, EFI/BOOT/BOOTX64.EFI, is left as restored, so it should start the restored machine the same way. Whose it is isn't known";

/// V\OS with no GRUB in EFI/Vitruvian (its installer's removable mode puts
/// it at the fallback path alone), the directory there or not, beside a
/// Debian: its GRUB goes to EFI/Vitruvian all the same, never over Debian's.
/// The plan says what becomes of the fallback, and warns, with the command
/// that makes an entry, unless what started the source is made again.
#[test]
fn vitruvian_without_its_grub_still_keeps_off_debians() {
    for marker in [true, false] {
        for (fallback, kept) in [
            (
                Fallback::Debians,
                "it is a copy of EFI/debian's loader, another system's",
            ),
            (Fallback::Nothings, "whose it is isn't known"),
        ] {
            let what = format!("{marker} {fallback:?}");
            let t = beside_debian(fallback, false);
            std::fs::remove_file(t.p("/boot/efi/EFI/Vitruvian/grubx64.efi")).unwrap();
            if !marker {
                std::fs::remove_dir_all(t.p("/boot/efi/EFI/Vitruvian")).unwrap();
            }
            let kept = format!("the fallback EFI/BOOT/BOOTX64.EFI is left as restored: {kept}");
            let said = |notes: &[String], fb: &str| {
                notes.iter().any(|n| {
                    n.starts_with("VitruvianOS: GRUB is written to EFI/Vitruvian, ")
                        && n.contains(fb)
                })
            };
            // Nothing names a loader; then Debian's entry, which started the
            // source and does so again.
            for (order, current) in [(&[2u8][..], 2), (&[1, 2], 1)] {
                with_entries(&t, order, current, &[]);
                let (bt, notes) = planned(&t, &[]);
                assert!(bt.contains(GRUB_EFI), "{what}: {bt}");
                assert!(!bt.contains("EFI/debian"), "{what}: {bt}");
                assert!(!bt.contains("BOOTX64.EFI"), "{what}: {bt}");
                assert!(said(&notes, &kept), "{what}: {notes:?}");
                assert!(warnings(&notes).is_empty(), "{what}: {notes:?}");
                // With no entry the fallback started the source, and does
                // so again, with --no-nvram too.
                let not_known = |notes: &[String]| notes.iter().any(|n| n.starts_with(NOT_KNOWN));
                let plain = current == 2 && fallback == Fallback::Nothings;
                assert_eq!(not_known(&notes), plain, "{what}: {notes:?}");
                let (_, notes) = planned(&t, &["--no-nvram"]);
                if current == 1 {
                    warns_with_command(&notes, "--no-nvram: no boot entry is made");
                } else {
                    assert!(warnings(&notes).is_empty(), "{what}: {notes:?}");
                    assert_eq!(not_known(&notes), plain, "{what}: {notes:?}");
                }
                let (bt, notes) = planned(&t, &["--removable"]);
                assert!(bt.contains("--bootloader-id=Vitruvian"), "{what}: {bt}");
                assert!(!bt.contains("--bootloader-id=debian"), "{what}: {bt}");
                assert!(said(&notes, "is written with it"), "{what}: {notes:?}");
                assert!(warnings(&notes).is_empty(), "{what}: {notes:?}");
            }
        }
    }
    // Alone on the disk there is nothing to say.
    let b = plan_of(&dump(Fw::Uefi), &[]);
    assert!(warnings(&b.notes).is_empty(), "{:?}", b.notes);
    assert!(!b.notes.iter().any(|n| n.contains("VitruvianOS")));
}

/// V\OS started by an entry of its user's own, EFI/vos, beside its
/// installer's EFI/Vitruvian: GRUB goes to EFI/Vitruvian, and EFI/vos is
/// left as restored, as what "may be another system's".  A --reformat that
/// an old GRUB there can't read is warned of, also where V\OS's own entry
/// comes after it: the firmware stops at the first.
#[test]
fn vitruvian_started_by_a_loader_of_its_users() {
    let t = vitruvian(Fw::Uefi);
    t.file("/boot/efi/EFI/vos/grubx64.efi", vec![4u8; 400]);
    for order in [&[4u8, 2][..], &[4, 3]] {
        with_entries(&t, order, 4, &[]);
        let (bt, notes) = planned(&t, &[]);
        assert!(bt.contains(GRUB_EFI) && !bt.contains("EFI/vos"), "{bt}");
        assert_eq!(entries_made(&bt)[0], ("vos".into(), CUSTOM.into()), "{bt}");
        assert!(
            notes.iter().any(|n| n.starts_with(PASSED_OVER)
                && n.contains("names EFI/vos, which may be another system's")),
            "{notes:?}"
        );
        assert!(
            !notes
                .iter()
                .any(|n| n.contains("EFI/vos, another system's")),
            "{notes:?}"
        );
        assert!(warnings(&notes).is_empty(), "{notes:?}");
        let (bt, notes) = planned(&t, &["--reformat", "/=xfs"]);
        assert!(bt.contains(GRUB_EFI) && !bt.contains("EFI/vos"), "{bt}");
        warns_with_command(
            &notes,
            "stops in grub rescue, and the firmware doesn't go on to EFI/Vitruvian's",
        );
    }
}

/// --reformat with no entry and a fallback that is a copy of Debian's GRUB:
/// that is Debian's, which the new filesystem type doesn't break, so the
/// plan isn't refused, and no advice is given to write over it
/// (--removable).
#[test]
fn vitruvian_is_reformatted_beside_debians_fallback() {
    for fallback in [vec![6u8; 400], vec![9u8; 500]] {
        let t = beside_debian(Fallback::Debians, false);
        t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", fallback);
        let (bt, notes) = planned(&t, &["--reformat", "/=xfs"]);
        assert!(bt.contains(GRUB_EFI) && !bt.contains("EFI/debian"), "{bt}");
        warns_with_command(&notes, MAY_NOT_START);
        assert!(
            !notes.iter().any(|n| n.contains("--removable")),
            "{notes:?}"
        );
    }
}

/// No entry in the boot order names a loader, and the fallback is Debian's,
/// whose menu is on a disk that isn't in the backup: the firmware would
/// stop there.  An entry for V\OS's GRUB is made; with --no-nvram a WARNING
/// gives the command.
#[test]
fn vitruvian_gets_an_entry_where_debians_fallback_has_no_menu() {
    for also in [&[][..], &[1]] {
        let t = beside_debian(Fallback::Debians, true);
        with_entries(&t, &[2], 2, also);
        let (bt, notes) = planned(&t, &[]);
        assert!(bt.contains(GRUB_EFI) && !bt.contains("BOOTX64"), "{bt}");
        assert_eq!(
            entries_made(&bt),
            [("Vitruvian".to_string(), VITRUVIANS.to_string())],
            "{bt}"
        );
        assert!(
            notes.iter().any(|n| n.starts_with(
                "nothing in the source's boot order starts anything, so the firmware starts the fallback EFI/BOOT/BOOTX64.EFI, a copy of EFI/debian's loader, and its menu is on the filesystem "
            )),
            "{notes:?}"
        );
        assert!(warnings(&notes).is_empty(), "{notes:?}");
        let (bt, notes) = planned(&t, &["--no-nvram"]);
        assert!(entries_made(&bt).is_empty(), "{bt}");
        warns_with_command(&notes, MAY_NOT_START);
        // Where nothing says that the menu is gone, the fallback starts the
        // machine as it started the source.
        let t = beside_debian(Fallback::Debians, false);
        with_entries(&t, &[2], 2, also);
        let (bt, notes) = planned(&t, &[]);
        assert!(entries_made(&bt).is_empty(), "{bt}");
        assert!(warnings(&notes).is_empty(), "{notes:?}");
    }
}

/// `GRUB_DISTRIBUTOR`'s first word tells V\OS, whatever its case and what
/// follows.  Another literal name, beside a GRUB in both directories, gets
/// a WARNING that says how to tell load; Debian's own, a name only the
/// shell knows, or an ESP with one of the two directories gets none.
#[test]
fn vitruvian_is_told_by_the_first_word_of_its_name() {
    let t = beside_debian(Fallback::Debians, false);
    with_entries(&t, &[1, 2], 1, &[]);
    let named = |name: &str| {
        t.file(
            "/etc/default/grub",
            DEFAULT_GRUB.replace("\"Vitruvian\"", name),
        );
        let (bt, notes) = planned(&t, &[]);
        let warned = notes.iter().any(|n| {
            n.starts_with("WARNING: GRUB is written to EFI/") && n.contains("VitruvianOS")
        });
        (bt.contains(GRUB_EFI), warned)
    };
    for name in [
        "\"Vitruvian OS\"",
        "'Vitruvian GNU/Linux'",
        "vitruvian",
        "\"VITRUVIAN\"",
    ] {
        assert_eq!(named(name), (true, false), "{name}");
    }
    for name in ["\"My BeBox\"", "VitruvianOS"] {
        assert_eq!(named(name), (false, true), "{name}");
    }
    let shell = "`lsb_release -i -s 2> /dev/null || echo Debian`";
    // MX and antiX are known not to be V\OS.
    for name in [
        "Debian",
        "\"Debian GNU/Linux\"",
        shell,
        "\"\"",
        "MX",
        "\"MX 25\"",
        "'antiX'",
    ] {
        assert_eq!(named(name), (false, false), "{name}");
    }
    // V\OS's own entry says where its GRUB goes: right already.
    with_entries(&t, &[3, 1], 3, &[]);
    assert_eq!(named("\"My BeBox\""), (true, false));
    with_entries(&t, &[1, 2], 1, &[]);
    std::fs::remove_file(t.p("/boot/efi/EFI/debian/grubx64.efi")).unwrap();
    assert!(!named("\"My BeBox\"").1);
}

/// FAT has no case: EFI/VITRUVIAN/GRUBX64.EFI is V\OS's own too, and the
/// fallback is known for a copy of it.
#[test]
fn vitruvian_in_upper_case() {
    let t = beside_debian(Fallback::Vitruvians, false);
    std::fs::remove_dir_all(t.p("/boot/efi/EFI/Vitruvian")).unwrap();
    t.file("/boot/efi/EFI/VITRUVIAN/GRUBX64.EFI", vec![2u8; 400]);
    for (order, current) in [(&[2u8][..], 2), (&[1, 2], 1), (&[3, 1], 3)] {
        with_entries(&t, order, current, &[]);
        let (bt, notes) = planned(&t, &[]);
        // (FAT finds the directory by either spelling.)
        let up = |c: &str| c.to_ascii_uppercase();
        assert!(up(&bt).contains(&up(GRUB_EFI)), "{order:?}: {bt}");
        assert!(up(&bt).contains(&up(FALLBACK_COPY)), "{order:?}: {bt}");
        assert!(!bt.contains("EFI/debian"), "{order:?}: {bt}");
        assert!(
            !notes.iter().any(|n| n.starts_with("VitruvianOS")),
            "{notes:?}"
        );
        assert!(warnings(&notes).is_empty(), "{notes:?}");
    }
}

/// Where a boot entry's loader is: partition number, start, size, PARTUUID.
type At = (u32, u64, u64, &'static str);
const ESP1: At = (2, GEOM[1].0, GEOM[1].1, PARTUUIDS[1]);
const ESP2: At = (1, 2048, 71680, "0f0e0d0c-0b0a-4908-8706-050403020100");

/// T with a second disk, nvme1n1, with PARTS: each a size, a type, the
/// filesystem's image and where it is mounted, with its type ("": nowhere).
fn second_disk(t: &Tree, parts: &[(u64, &str, Vec<u8>, &str, &str)]) {
    const IDS: [&str; 2] = [ESP2.3, "0f0e0d0c-0b0a-4908-8706-050403020101"];
    let mut at = 2048;
    let mut spec = Vec::new();
    for (i, (n, ty, ..)) in parts.iter().enumerate() {
        spec.push((*ty, IDS[i], at, at + n - 1, 0, ""));
        at += n;
    }
    let mut img = vec![0u8; (at + 2048) as usize * 512];
    let starts: Vec<u64> = spec.iter().map(|p| p.2).collect();
    let disk_guid = "1f1e1d1c-1b1a-4918-9716-151413121110";
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid,
            parts: spec,
        },
    );
    for (start, (_, _, fs, ..)) in starts.iter().zip(parts) {
        put(&mut img, *start as usize, fs);
    }
    t.disk("nvme1n1", "259:8", &img, 512);
    let mut mounts = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    for (i, (start, (n, _, _, at, ty))) in starts.iter().zip(parts).enumerate() {
        let num = i as u32 + 1;
        let (name, dev) = (format!("nvme1n1p{num}"), format!("259:{}", 8 + num));
        t.partition("nvme1n1", &name, &dev, num, *start, *n, &img);
        if !at.is_empty() {
            mounts += &format!(
                "{} 26 {dev} / {at} rw,relatime shared:{} - {ty} /dev/{name} rw\n",
                29 + i,
                4 + i
            );
        }
    }
    t.file("/proc/self/mountinfo", mounts);
}

/// T with the one boot entry LABEL for FILE at AT, which started it.
fn started_by(t: &Tree, label: &str, file: &str, at: At) {
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
    t.file(
        &var("Boot0001"),
        efi_load_option(label, at.0, at.1, at.2, at.3, file),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0, 2, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
}

/// V\OS with a second ESP, nvme1n1p1 at /boot/efi2.  SWAPPED: its own at
/// /boot/efi has nothing, and EFI/Vitruvian is on the second.
fn two_esps(swapped: bool) -> Tree {
    let t = vitruvian(Fw::Uefi);
    let fs = fat::sample::fat32(ESP2.2 as u32, 0x1234_5678, "ESP2");
    second_disk(&t, &[(ESP2.2, ESP, fs, "/boot/efi2", "vfat")]);
    if swapped {
        std::fs::remove_dir_all(t.p("/boot/efi/EFI")).unwrap();
        t.file("/boot/efi2/EFI/Vitruvian/grubx64.efi", vec![2u8; 400]);
    }
    t
}

/// Two ESPs: V\OS's at /boot/efi, and a second disk's at /boot/efi2, in
/// either order in the dump.  GRUB goes to EFI/Vitruvian on V\OS's,
/// whichever of the two has EFI/debian and Debian's entry, and whether or
/// not V\OS's has a GRUB there already.
#[test]
fn vitruvian_with_a_second_esp() {
    for swapped in [false, true] {
        let t = two_esps(swapped);
        let (debians, at) = if swapped {
            ("/boot/efi", ESP1)
        } else {
            ("/boot/efi2", ESP2)
        };
        t.file(&format!("{debians}/EFI/debian/shimx64.efi"), vec![5u8; 300])
            .file(&format!("{debians}/EFI/debian/grubx64.efi"), vec![6u8; 400]);
        for entry in [false, true] {
            if entry {
                started_by(&t, "debian", DEBIANS, at);
            }
            let mut v = run(&t, true, FakeRunner::default());
            for second_first in [false, true] {
                let mut esps = arr(&v, &["boot", "esps"]).to_vec();
                assert_eq!(esps.len(), 2);
                esps.sort_by_key(|e| (s(e, &["mounted_at"]) == "/boot/efi") == second_first);
                set_at(&mut v, &["boot", "esps"], Value::Arr(esps));
                let (bt, notes) = planned_from(&v, &[]);
                let what = format!("{swapped} {entry} {second_first}");
                assert!(bt.contains(GRUB_EFI), "{what}: {bt}");
                assert_eq!(bt.matches("grub-install").count(), 1, "{what}: {bt}");
                assert!(!bt.contains("EFI/debian"), "{what}: {bt}");
                assert_eq!(bt.contains(FALLBACK_COPY), !swapped, "{what}: {bt}");
                assert_eq!(entries_made(&bt).len(), usize::from(entry), "{what}: {bt}");
                if swapped && !entry {
                    warns_with_command(
                        &notes,
                        "the dump lists no fallback loader, EFI/BOOT/BOOTX64.EFI, on the ESP",
                    );
                } else {
                    assert!(warnings(&notes).is_empty(), "{what}: {notes:?}");
                }
            }
        }
    }
}

/// An entry in the source's order counts as V\OS's own only where it starts
/// a GRUB that load writes, or a file that is on V\OS's ESP.  One for an old
/// GRUB on another ESP may stop after a --reformat of its filesystem; one
/// for a file that isn't there starts nothing.  With a disk that has no
/// target (the mapping refuses that) nothing is said of what starts.
#[test]
fn vitruvian_entry_for_another_file_does_not_count() {
    let t = two_esps(true);
    started_by(&t, "Vitruvian", VITRUVIANS, ESP2);
    let (_, notes) = planned(&t, &[]);
    assert!(warnings(&notes).is_empty(), "{notes:?}");
    let v = run(&t, true, FakeRunner::default());
    let (_, notes) = planned_from(&v, &["--reformat", "/=xfs"]);
    warns_with_command(&notes, "stops in grub rescue");
    let b = plan_without(&v, &["--reformat", "/=xfs"], "nvme1n1");
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains("efibootmgr --create --disk")),
        "{:?}",
        b.notes
    );

    // Made first, Debian's menu not being in the backup, it is still one
    // for an old GRUB.
    t.file("/boot/efi/EFI/debian/shimx64.efi", vec![5u8; 300])
        .file(
            "/boot/efi/EFI/debian/grub.cfg",
            format!("search.fs_uuid {GONE} root \nset prefix=($root)'/boot/grub'\n"),
        );
    started_by(&t, "debian", DEBIANS, ESP1);
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
    let (part, start, n, id) = ESP2;
    t.file(
        &var("Boot0003"),
        efi_load_option("Vitruvian", part, start, n, id, VITRUVIANS),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0, 3, 0]);
    let (bt, notes) = planned(&t, &[]);
    assert_eq!(entries_made(&bt)[0].0, "Vitruvian", "{bt}");
    assert!(warnings(&notes).is_empty(), "{notes:?}");
    let (_, notes) = planned(&t, &["--reformat", "/=xfs"]);
    warns_with_command(&notes, "stops in grub rescue");

    let t = beside_debian(Fallback::Debians, false);
    started_by(&t, "Vitruvian", "\\EFI\\Vitruvian\\gone.efi", ESP1);
    let (_, notes) = planned(&t, &[]);
    warns_with_command(&notes, "no boot entry that starts EFI/Vitruvian's loader");
    // GRUB's own is written there, on the source or not.
    started_by(&t, "Vitruvian", VITRUVIANS, ESP1);
    std::fs::remove_file(t.p("/boot/efi/EFI/Vitruvian/grubx64.efi")).unwrap();
    let (_, notes) = planned(&t, &[]);
    assert!(warnings(&notes).is_empty(), "{notes:?}");
}

/// An ext4 with UUID, for `second_disk`.
fn ext4(uuid: &str) -> Vec<u8> {
    let mut fs = ext::sample::image(0x4 | 0x8 | 0x10 | 0x20, 0x2 | 0x40, 0x1 | 0x2 | 0x8, "");
    fs[1024 + 104..1024 + 120].copy_from_slice(&uuid_bytes(uuid));
    fs
}

const DATA: &str = "aaaa2222-3333-4444-5555-666677778888";
const DEBIANS_ROOT: &str = "bbbb2222-3333-4444-5555-666677778888";

/// Debian's entry is first, and its menu may be on a filesystem that wasn't
/// mounted, so isn't in the backup: a WARNING, whether V\OS's own entry
/// comes after it or none does, and whatever the fallback is.
#[test]
fn vitruvian_after_a_debian_whose_menu_may_be_gone() {
    for fallback in [Fallback::Vitruvians, Fallback::Debians] {
        let t = beside_debian(fallback, false);
        second_disk(&t, &[(65536, LINUX, ext4(DEBIANS_ROOT), "", "")]);
        for (order, current) in [(&[1u8, 3][..], 3), (&[1, 3], 1), (&[1, 2], 1)] {
            with_entries(&t, order, current, &[]);
            let (_, notes) = planned(&t, &[]);
            warns_with_command(
                &notes,
                "EFI/debian's loader is the first in the boot order that starts anything, by the entry for \\EFI\\debian\\shimx64.efi, and its menu or system may have been on nvme1n1p1",
            );
        }
        // With --no-nvram none is made, but the source's may still be there,
        // ahead of V\OS's fallback.
        with_entries(&t, &[1, 3], 3, &[]);
        let (_, notes) = planned(&t, &["--no-nvram"]);
        warns_with_command(
            &notes,
            if fallback == Fallback::Vitruvians {
                "--no-nvram: if the firmware still has the source's entries, EFI/debian's loader is the first in the boot order"
            } else {
                MAY_NOT_START
            },
        );
        // V\OS's own first: nothing stops before it.
        with_entries(&t, &[3, 1], 3, &[]);
        let (_, notes) = planned(&t, &[]);
        assert!(warnings(&notes).is_empty(), "{notes:?}");
    }
}

/// --reformat of a filesystem that has neither GRUB's files nor Debian's
/// menu changes nothing of what starts V\OS from Debian's menu: no WARNING.
/// Of the one that has the menu there is one, also where V\OS's own entry
/// or fallback comes after Debian's entry, and where the dump doesn't say
/// which has it, a plain note.
#[test]
fn vitruvian_and_a_reformat_elsewhere() {
    let (own, debians) = (Fallback::Vitruvians, Fallback::Debians);
    for (order, current, fallback) in [
        (&[1u8, 2][..], 1, debians),
        (&[2], 2, debians),
        (&[1, 3], 3, debians),
        (&[1, 2], 1, own),
    ] {
        for stub in [Some(DEBIANS_ROOT), Some(DATA), None] {
            let t = beside_debian(fallback, false);
            with_entries(&t, order, current, &[]);
            second_disk(
                &t,
                &[
                    (65536, LINUX, ext4(DATA), "/data", "ext4"),
                    (65536, LINUX, ext4(DEBIANS_ROOT), "/mnt/debian", "ext4"),
                ],
            );
            let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
            t.file("/etc/fstab", format!("{fstab}UUID={DATA} /data ext4 defaults 0 2\nUUID={DEBIANS_ROOT} /mnt/debian ext4 defaults 0 2\n"));
            if let Some(u) = stub {
                t.file("/boot/efi/EFI/debian/grub.cfg", format!("search.fs_uuid {u} root \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n"));
            }
            let what = format!("{order:?} {fallback:?} {stub:?}");
            let (_, notes) = planned(&t, &["--reformat", "/data=xfs"]);
            if stub == Some(DATA) {
                let first = order[0] == 1;
                let why = "and its menu may be on a filesystem that --reformat makes again: it can stop there";
                warns_with_command(&notes, if first { why } else { MAY_NOT_START });
            } else {
                assert!(warnings(&notes).is_empty(), "{what}: {notes:?}");
            }
            let said = notes
                .iter()
                .any(|n| n.contains("the dump doesn't say which filesystem its menu is on"));
            let known = order.contains(&3) || fallback == own;
            assert_eq!(said, stub.is_none() && !known, "{what}: {notes:?}");
        }
    }
}
