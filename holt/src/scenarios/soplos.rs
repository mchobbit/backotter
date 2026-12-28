//! Soplos Linux (docs/design/soplos-support.md, `crate::boot::soplos`): what
//! its installer leaves for each of its boot loaders, in small, from its
//! sources (no installed Soplos has been seen).  `machine` makes the disk
//! and the system on it, with nothing of a loader; `grub_uefi`, `sd_boot`,
//! `limine_uefi`, `grub_bios` and `limine_bios` make the five cases with it, and
//! a test changes one of those with the tree's own `file` and `remove`.

use super::{LINUX, MIB, arr, efi_load_option, put, refusals, run, s, set_at, warning_texts};
use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::{
    Built, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB,
    DRACUT_ONE_IMAGE_TAB,
};
use crate::load::soplos::LIMINE_BIOS;
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::parttable::{BIOS_BOOT, ESP};
use crate::probe::{btrfs, ext, fat, luks, misc};
use crate::sys::{FakeRunner, SourceChroot, Sys};
use crate::testutil::Tree;

const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
/// The kernel, and an older one that some tests add.
const KV: &str = "7.4.1-soplos-v1";
const OLD_KV: &str = "7.3.9-soplos-v1";
const MACHINE_ID: &str = "50910500000040008000000000000a01";
const LUKS: &str = "50910500-0001-4000-8000-0000000000a1";
/// `btrfs::sample`'s, `ext::sample`'s and `misc::sample::swap`'s UUIDs.
const ROOT: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
const BOOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
const SWAP_UUID: &str = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
const CONF: &str = "/etc/limine-soplos/install.conf";
const DPKG: &str = "/var/lib/dpkg/status";

/// A partition's sectors: the first one starts at 2048.
const FAT_SECTORS: u64 = 71680;
const BOOT_SECTORS: u64 = 16384;
const ROOT_SECTORS: u64 = 81920;
const SWAP_SECTORS: u64 = 8192;

/// A partition of `machine`'s disk, in the disk's order.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    BiosBoot,
    /// A vfat mounted at this path; of the ESP type by UEFI.
    Fat(&'static str),
    /// ext4 at /boot.
    Boot,
    /// btrfs with @ and @home, in LUKS2 as `soplos-root` where `Disk::luks`.
    Root,
    /// Swap; where `Disk::luks`, with a random key at each start.
    Swap,
}

/// The disk of `machine`.
#[derive(Clone, Copy)]
struct Disk {
    name: &'static str,
    uefi: bool,
    gpt: bool,
    luks: bool,
    parts: &'static [Part],
}

/// `Disk::parts` as "Erase disk" makes them.
const UEFI_PARTS: &[Part] = &[Part::Fat("/boot/efi"), Part::Boot, Part::Root, Part::Swap];

fn uefi_disk(luks: bool) -> Disk {
    Disk {
        name: "sda",
        uefi: true,
        gpt: true,
        luks,
        parts: UEFI_PARTS,
    }
}

fn var(n: &str) -> String {
    format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL)
}

/// PACKAGES added to dpkg's list.
fn install(t: &Tree, packages: &[&str]) {
    let mut all = std::fs::read_to_string(t.p(DPKG)).unwrap_or_default();
    for p in packages {
        all.push_str(&format!(
            "Package: {p}\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.0-1\n\n"
        ));
    }
    t.file(DPKG, all);
}

/// PACKAGE taken off dpkg's list.
fn uninstall(t: &Tree, package: &str) {
    let all = std::fs::read_to_string(t.p(DPKG)).unwrap();
    let head = format!("Package: {package}\n");
    let kept: Vec<&str> = all
        .split_inclusive("\n\n")
        .filter(|p| !p.starts_with(&head))
        .collect();
    assert!(kept.concat().len() < all.len(), "{package}");
    t.file(DPKG, kept.concat());
}

fn remove(t: &Tree, path: &str) {
    std::fs::remove_file(t.p(path)).unwrap();
}

/// A kernel in /boot with its modules, and dracut's image, made of BYTES.
fn kernel(t: &Tree, k: &str, image: &str) {
    t.file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/initrd.img-{k}"), image)
        .dir(&format!("/usr/lib/modules/{k}/kernel"));
}

/// The entry of the last start, FILE on sda's or vda's first partition; with
/// FILE empty, NVRAM without an entry for the disk.
fn started(t: &Tree, label: &str, file: &str) {
    if file.is_empty() {
        for v in ["Boot0001", "BootOrder", "BootCurrent"] {
            remove(t, &var(v));
        }
        return;
    }
    t.file(&var("Boot0001"), load_option(label, 1, file))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
}

/// NVRAM's entry LABEL on the disk's FAT PART, 1 or 2, for FILE: a loader,
/// and after a space its optional data, if any.
fn load_option(label: &str, part: u32, file: &str) -> Vec<u8> {
    let (file, data) = file.split_once(' ').unwrap_or((file, ""));
    let (start, uuid) = (
        2048 + u64::from(part - 1) * FAT_SECTORS,
        part_uuid(part as usize),
    );
    let mut o = efi_load_option(label, part, start, FAT_SECTORS, &uuid, file);
    o.extend(data.encode_utf16().flat_map(u16::to_le_bytes));
    o
}

/// The `LoaderInfo` that the loader left.
fn loader_info(t: &Tree, info: &str) {
    let mut v = vec![6u8, 0, 0, 0];
    v.extend(info.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    t.file(
        &format!(
            "/sys/firmware/efi/efivars/LoaderInfo-{}",
            crate::efi::LOADER
        ),
        v,
    );
}

fn part_uuid(n: usize) -> String {
    format!("50910500-0000-4000-8000-00000000000{n}")
}

/// Soplos Tyron on D, with one kernel, dracut and no boot loader.
fn machine(tag: &str, d: Disk) -> Tree {
    let t = Tree::new(tag);
    let mut img = vec![0u8; 120 * MIB];
    let mut at = 2048u64;
    let uuids: Vec<String> = (1..=d.parts.len()).map(part_uuid).collect();
    let (mut table, mut devs) = (Vec::new(), Vec::new());
    let (mut mounts, mut fstab, mut swaps) = (String::new(), String::new(), String::new());
    for (i, p) in d.parts.iter().enumerate() {
        let n = i + 1;
        let (dev, no) = (format!("{}{n}", d.name), format!("8:{n}"));
        let (sectors, guid, mbr) = match p {
            Part::BiosBoot => (2048, BIOS_BOOT, 0),
            Part::Fat(_) if d.uefi => (FAT_SECTORS, ESP, 0xef),
            Part::Fat(_) => (FAT_SECTORS, LINUX, 0x0c),
            Part::Boot => (BOOT_SECTORS, LINUX, 0x83),
            Part::Root => (ROOT_SECTORS, LINUX, 0x83),
            Part::Swap => (SWAP_SECTORS, SWAP, 0x82),
        };
        let sector = at as usize;
        match p {
            Part::BiosBoot => {}
            Part::Fat(on) => {
                put(
                    &mut img,
                    sector,
                    &fat::sample::fat32(FAT_SECTORS as u32, 0x5091_0000 + n as u32, ""),
                );
                let (id, under) = match d.parts.iter().position(|p| *p == Part::Fat("/boot")) {
                    _ if *on == "/boot" => (30, 26),
                    Some(_) => (40 + n, 30),
                    None if d.parts.contains(&Part::Boot) => (40 + n, 30),
                    None => (40 + n, 26),
                };
                let line = format!(
                    "{id} {under} {no} / {on} rw,relatime shared:{n} - vfat /dev/{dev} rw,fmask=0077,dmask=0077\n"
                );
                // (/boot before what is mounted below it.)
                let at = if id == 30 { 0 } else { mounts.len() };
                mounts.insert_str(at, &line);
                fstab.push_str(&format!("UUID=5091-000{n} {on} vfat umask=0077 0 1\n"));
                t.dir(on);
            }
            Part::Boot => {
                put(
                    &mut img,
                    sector,
                    &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
                );
                // (Before the FATs, which are below it.)
                mounts.insert_str(
                    0,
                    &format!("30 26 {no} / /boot rw,relatime shared:9 - ext4 /dev/{dev} rw\n"),
                );
                fstab.push_str(&format!("UUID={BOOT} /boot ext4 defaults,noatime 0 2\n"));
            }
            Part::Root => {
                let fs = btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
                let mut source = format!("/dev/{dev}");
                if d.luks {
                    put(&mut img, sector, &luks::sample::luks2_plain(LUKS, ""));
                    mapped(
                        &t,
                        0,
                        "soplos-root",
                        &format!("CRYPT-LUKS2-{}-soplos-root", LUKS.replace('-', "")),
                        &fs,
                        d.name,
                        &dev,
                    );
                    source = "/dev/mapper/soplos-root".into();
                    t.file(
                        "/etc/crypttab",
                        format!("soplos-root UUID={LUKS} none luks,discard\n"),
                    );
                } else {
                    put(&mut img, sector, &fs);
                }
                let opts = "rw,noatime,compress=zstd:1,space_cache=v2";
                mounts.insert_str(0, &format!("26 1 0:25 /@ / rw,noatime shared:1 - btrfs {source} {opts},subvolid=256,subvol=/@\n27 26 0:25 /@home /home rw,noatime shared:2 - btrfs {source} {opts},subvolid=257,subvol=/@home\n"));
                for (on, sv) in [("/", "@"), ("/home", "@home")] {
                    let what = if d.luks {
                        source.clone()
                    } else {
                        format!("UUID={ROOT}")
                    };
                    fstab.push_str(&format!(
                        "{what} {on} btrfs subvol={sv},noatime,compress=zstd:1 0 0\n"
                    ));
                }
            }
            Part::Swap if d.luks => {
                mapped(
                    &t,
                    1,
                    "soplos-swap",
                    "CRYPT-PLAIN-soplos-swap",
                    &misc::sample::swap(1024, ""),
                    d.name,
                    &dev,
                );
                swaps = "/dev/dm-1 partition 4096 0 -2\n".into();
                fstab.push_str("/dev/mapper/soplos-swap none swap sw 0 0\n");
                let root = std::fs::read_to_string(t.p("/etc/crypttab")).unwrap();
                t.file("/etc/crypttab", format!("{root}soplos-swap PARTUUID={} /dev/urandom swap,cipher=aes-xts-plain64,size=512\n", uuids[i]));
            }
            Part::Swap => {
                put(&mut img, sector, &misc::sample::swap(1024, ""));
                swaps = format!("/dev/{dev} partition 4096 0 -2\n");
                fstab.push_str(&format!("UUID={SWAP_UUID} none swap sw 0 0\n"));
            }
        }
        table.push((guid, uuids[i].as_str(), at, at + sectors - 1, 0, ""));
        if !d.gpt {
            mbr_entry(&mut img[..512], i, 0, mbr, at as u32, sectors as u32);
        }
        devs.push((dev, no, n as u32, at, sectors));
        at += sectors;
    }
    if d.gpt {
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "50910500-0000-4000-8000-00000000d15c",
                parts: table,
            },
        );
    } else {
        img[440..444].copy_from_slice(&0x5091_05aau32.to_le_bytes());
    }
    t.disk(d.name, "8:0", &img, 512)
        .file(&format!("/sys/block/{}/device/model", d.name), "");
    for (i, (dev, no, n, start, sectors)) in devs.iter().enumerate() {
        t.partition(d.name, dev, no, *n, *start, *sectors, &img)
            .symlink(
                &format!("/dev/disk/by-partuuid/{}", uuids[i]),
                &format!("../../{dev}"),
            );
    }
    if d.uefi {
        t.file("/sys/firmware/efi/fw_platform_size", "64\n")
            .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0]);
    }
    let root = if d.luks {
        "/dev/mapper/soplos-root".into()
    } else {
        format!("UUID={ROOT}")
    };
    t.file("/etc/os-release", crate::osrel::tests::SOPLOS)
        .file("/etc/debian_version", "forky/sid\n")
        .file("/etc/machine-id", format!("{MACHINE_ID}\n"))
        .symlink("/lib", "usr/lib")
        .file("/etc/fstab", fstab)
        .file("/proc/self/mountinfo", mounts)
        .file(
            "/proc/swaps",
            format!("Filename\tType\tSize\tUsed\tPriority\n{swaps}"),
        )
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "soplos-pc\n")
        .file(
            "/proc/cmdline",
            format!("root={root} ro rootflags=subvol=@ quiet splash\n"),
        );
    kernel(&t, KV, "dracut's image");
    install(
        &t,
        &[
            "dracut",
            "efibootmgr",
            "btrfs-progs",
            "cryptsetup",
            "dosfstools",
            "e2fsprogs",
        ],
    );
    t
}

/// dm-N, the mapping NAME of DEV on DISK, open.
fn mapped(t: &Tree, n: u32, name: &str, uuid: &str, image: &[u8], disk: &str, dev: &str) {
    let b = format!("/sys/block/dm-{n}");
    t.disk(&format!("dm-{n}"), &format!("253:{n}"), image, 512)
        .file(&format!("{b}/dm/name"), format!("{name}\n"))
        .file(&format!("{b}/dm/uuid"), format!("{uuid}\n"))
        .file(&format!("{b}/slaves/{dev}"), "")
        .file(&format!("/sys/block/{disk}/{dev}/holders/dm-{n}"), "")
        .symlink(&format!("/dev/mapper/{name}"), &format!("../dm-{n}"));
}

/// GRUB's files in EFI/FOLDER, all alike.
fn grub_in(t: &Tree, folder: &str) {
    t.file(
        &format!("/boot/efi/EFI/{folder}/grubx64.efi"),
        vec![2u8; 400],
    );
}

/// The image's own GRUB packages: both `-bin`, and one firmware's main one.
const GRUB: &[&str] = &[
    "grub-common",
    "grub2-common",
    "grub-efi-amd64",
    "grub-efi-amd64-bin",
    "grub-pc-bin",
];

fn grub_menu(t: &Tree) {
    install(t, GRUB);
    t.file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=\"Soplos\"\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\nGRUB_DISABLE_OS_PROBER=true\n")
        .file("/boot/grub/grub.cfg", format!("search --no-floppy --fs-uuid --set=root {BOOT}\nmenuentry 'Soplos Linux' {{\n\tlinux\t/vmlinuz-{KV} root=UUID={ROOT} ro rootflags=subvol=@ quiet splash\n\tinitrd\t/initrd.img-{KV}\n}}\n"));
}

/// GRUB on UEFI: `EFI/tyron`, and its copy at the fallback path.
fn grub_uefi(luks: bool) -> Tree {
    let t = machine("scn-soplos-grub", uefi_disk(luks));
    grub_menu(&t);
    t.file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![2u8; 400]);
    grub_in(&t, "tyron");
    started(&t, "tyron", "\\EFI\\tyron\\grubx64.efi");
    t
}

/// systemd-boot on UEFI: the kernel and an image in /tyron/K on the ESP and
/// the entry naming them.  COPIED: the image is /boot's own, `initrd.img-K`,
/// as after an `update-initramfs`; else `initrd`, a dracut run's of its own, as
/// after the installer.
fn sd_boot(luks: bool, copied: bool) -> Tree {
    let t = machine("scn-soplos-sdboot", uefi_disk(luks));
    sd_boot_files(&t, "/boot/efi");
    sd_boot_entry(&t, "/boot/efi", "tyron", KV, copied);
    t.file("/etc/kernel/entry-token", "tyron\n");
    started(
        &t,
        "Linux Boot Manager",
        "\\EFI\\systemd\\systemd-bootx64.efi",
    );
    loader_info(&t, "systemd-boot 263-1");
    t
}

fn sd_boot_files(t: &Tree, esp: &str) {
    install(t, &["systemd-boot", "systemd-boot-efi"]);
    t.file(
        &format!("{esp}/EFI/systemd/systemd-bootx64.efi"),
        vec![7u8; 300],
    )
    .file(&format!("{esp}/EFI/BOOT/BOOTX64.EFI"), vec![7u8; 300])
    .file(
        &format!("{esp}/loader/loader.conf"),
        "timeout 5\nconsole-mode keep\n",
    );
}

/// kernel-install's files and entry for kernel K under TOKEN on the FAT AT.
fn sd_boot_entry(t: &Tree, at: &str, token: &str, k: &str, copied: bool) {
    let (name, image) = if copied {
        (
            format!("initrd.img-{k}"),
            std::fs::read(t.p(&format!("/boot/initrd.img-{k}"))).unwrap(),
        )
    } else {
        ("initrd".into(), b"another dracut run's".to_vec())
    };
    let dir = format!("/{token}/{k}");
    t.file(&format!("{at}{dir}/linux"), "k")
        .file(&format!("{at}{dir}/{name}"), image)
        .file(
            &format!("{at}/loader/entries/{token}-{k}.conf"),
            format!("title Soplos Linux Tyron\nversion {k}\nmachine-id {MACHINE_ID}\nsort-key soplos\noptions root=UUID={ROOT} ro rootflags=subvol=@ quiet splash\nlinux {dir}/linux\ninitrd {dir}/{name}\n"),
        );
}

/// Limine's kernels, images and menu for each of KERNELS in FAT's folder tyron.
fn limine_files(t: &Tree, fat: &str, conf: &str, kernels: &[&str]) {
    install(t, &["limine", "limine-soplos", "soplos-limine-theme"]);
    let mut menu = String::from("timeout: 5\n\n/Soplos Linux Tyron\n");
    for k in kernels {
        let image = std::fs::read(t.p(&format!("/boot/initrd.img-{k}"))).unwrap();
        t.file(&format!("{fat}/tyron/vmlinuz-{k}"), "k")
            .file(&format!("{fat}/tyron/initrd.img-{k}"), image);
        menu.push_str(&format!("//{k}\n    protocol: linux\n    path: boot():/tyron/vmlinuz-{k}\n    module_path: boot():/tyron/initrd.img-{k}\n    cmdline: root=UUID={ROOT} ro rootflags=subvol=@ quiet splash\n"));
    }
    t.file(conf, menu)
        .file("/usr/share/limine/limine-bios.sys", "limine-bios.sys");
}

/// Limine on UEFI, on the disk D, whose FAT is at /boot/efi.
fn limine_uefi(d: Disk) -> Tree {
    let t = machine("scn-soplos-limine", d);
    limine_files(&t, "/boot/efi", "/boot/efi/EFI/tyron/limine.conf", &[KV]);
    t.file("/boot/efi/EFI/tyron/BOOTX64.EFI", vec![5u8; 300])
        .file(
            CONF,
            "FIRMWARE=uefi\nFAT_DIR=/boot/efi\nNAME=tyron\nEFI_FILE=BOOTX64.EFI\nDISK=''\n",
        );
    started(&t, "Soplos Linux", "\\EFI\\tyron\\BOOTX64.EFI");
    loader_info(&t, "Limine 12.11.1");
    t
}

/// GRUB on BIOS, on a GPT: `boot.img` in the MBR.
fn grub_bios() -> Tree {
    let parts = &[Part::BiosBoot, Part::Boot, Part::Root, Part::Swap];
    let d = Disk {
        name: "sda",
        uefi: false,
        gpt: true,
        luks: false,
        parts,
    };
    let t = machine("scn-soplos-bios", d);
    grub_menu(&t);
    mbr_code(&t, "sda", &grub::grub2_boot_img(2048));
    t.file("/boot/grub/i386-pc/normal.mod", "x")
        .file("/boot/grub/i386-pc/core.img", "x");
    t
}

/// Limine on BIOS: on a GPT with a BIOS boot partition, or on an MBR.
fn limine_bios(gpt: bool) -> Tree {
    let parts: &[Part] = if gpt {
        &[
            Part::BiosBoot,
            Part::Fat("/boot/limine"),
            Part::Boot,
            Part::Root,
            Part::Swap,
        ]
    } else {
        &[
            Part::Fat("/boot/limine"),
            Part::Boot,
            Part::Root,
            Part::Swap,
        ]
    };
    let d = Disk {
        name: "sda",
        uefi: false,
        gpt,
        luks: false,
        parts,
    };
    let t = machine("scn-soplos-limine-bios", d);
    limine_files(&t, "/boot/limine", "/boot/limine/limine.conf", &[KV]);
    mbr_code(&t, "sda", &limine_mbr());
    t.file("/boot/limine/limine-bios.sys", "limine-bios.sys")
        .file(
            CONF,
            "FIRMWARE=bios\nFAT_DIR=/boot/limine\nNAME=tyron\nEFI_FILE=''\nDISK=/dev/sda\n",
        );
    t
}

/// Boot code that `bootcode` doesn't know, for Limine's.
fn limine_mbr() -> Vec<u8> {
    let mut code = vec![0u8; 440];
    code[..14].copy_from_slice(b"not known here");
    code
}

/// CODE's first 440 bytes in DISK's MBR.
fn mbr_code(t: &Tree, disk: &str, code: &[u8]) {
    use std::os::unix::fs::FileExt;
    let f = std::fs::File::options()
        .write(true)
        .open(t.p(&format!("/dev/{disk}")))
        .unwrap();
    f.write_all_at(&code[..440], 0).unwrap();
}

/// A second disk, sdb, with another system's GRUB in its MBR.
fn grub_on_a_second_disk(t: &Tree) {
    let mut img = vec![0u8; 16 * MIB];
    img[..440].copy_from_slice(&grub::grub2_boot_img(1)[..440]);
    img[440..444].copy_from_slice(&0x5091_05bbu32.to_le_bytes());
    mbr_entry(&mut img[..512], 0, 0x80, 0x83, 2048, BOOT_SECTORS as u32);
    t.disk("sdb", "8:16", &img, 512)
        .file("/sys/block/sdb/device/model", "")
        .partition("sdb", "sdb1", "8:17", 1, 2048, BOOT_SECTORS, &img);
}

/// A Debian beside Soplos, whose menu started it: its root on a second disk,
/// sdb, not mounted; its GRUB on Soplos's ESP, with the grub.cfg that names
/// that root where STUB; and ENTRIES in NVRAM's order, each a label and file.
fn debian_beside(t: &Tree, stub: bool, entries: &[(&str, &str)]) {
    let mut img = vec![0u8; 16 * MIB];
    img[440..444].copy_from_slice(&0x5091_05ccu32.to_le_bytes());
    mbr_entry(&mut img[..512], 0, 0, 0x83, 2048, BOOT_SECTORS as u32);
    let mut root = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    root[1024 + 104] = 0xde;
    put(&mut img, 2048, &root);
    t.disk("sdb", "8:16", &img, 512)
        .file("/sys/block/sdb/device/model", "")
        .partition("sdb", "sdb1", "8:17", 1, 2048, BOOT_SECTORS, &img);
    grub_in(t, "debian");
    if stub {
        t.file("/boot/efi/EFI/debian/grub.cfg", format!("search.fs_uuid de{} root \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n", &BOOT[2..]));
    }
    let (mut order, mut current) = (vec![7u8, 0, 0, 0], 0);
    for (n, (label, file)) in (1u8..).zip(entries) {
        t.file(&var(&format!("Boot000{n}")), load_option(label, 1, file));
        order.extend([n, 0]);
        if *label == "debian" {
            current = n;
        }
    }
    t.file(&var("BootOrder"), order)
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, current, 0]);
    loader_info(t, "GRUB 2.12-9+deb13u1");
}

/// What btrfs answers: @ and @home.
fn runner() -> FakeRunner {
    let mut r = FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /", "ID 256 gen 99 parent 5 top level 5 parent_uuid - uuid 50910500-0000-4000-8000-0000000000b1 path <FS_TREE>/@\nID 257 gen 98 parent 5 top level 5 parent_uuid - uuid 50910500-0000-4000-8000-0000000000b2 path <FS_TREE>/@home\n")
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "");
    for at in ["/", "/home"] {
        r = r
            .with(&format!("btrfs property get -t s {at}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {at}"), "");
    }
    r
}

fn dump(t: &Tree) -> Value {
    run(t, true, runner())
}

fn loader(v: &Value) -> &str {
    s(v, &["boot", "loader", "name"])
}

/// `boot.soplos.images` in short: path, whether it is on a FAT, has modules,
/// and what it is a copy of.
fn images(v: &Value) -> Vec<(&str, bool, bool, Option<&str>)> {
    arr(v, &["boot", "soplos", "images"])
        .iter()
        .map(|i| {
            assert!(
                i.get_str("path")
                    .unwrap()
                    .contains(i.get_str("version").unwrap()),
                "{i:?}"
            );
            (
                i.get_str("path").unwrap(),
                i.get_bool("fat").unwrap(),
                i.get_bool("modules").unwrap(),
                i.get_str("copy_of"),
            )
        })
        .collect()
}

/// V isn't refused, and its loader is LOADER.
fn accepted(v: &Value, name: &str) {
    assert_eq!(refusals(v), [], "{:?}", v.at(&["boot", "loader"]));
    assert_eq!(v.at(&["boot", "soplos", "refused"]), Some(&Value::Null));
    assert_eq!(loader(v), name);
}

/// The text of V's one refusal, which `boot.soplos` has too.
fn refused(v: &Value) -> String {
    let r = refusals(v);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(s(v, &["boot", "soplos", "refused"]), r[0].0);
    assert_eq!(r[0].1, None);
    assert!(warning_texts(v).contains(&r[0].0));
    r[0].0.clone()
}

/// The five cases read back: the loader, the images and Limine's setup.
#[test]
fn soplos_dumps() {
    let boot = format!("/boot/initrd.img-{KV}");
    let of_boot = Some(boot.as_str());
    for luks in [false, true] {
        let v = dump(&grub_uefi(luks));
        accepted(&v, "grub");
        assert_eq!(s(&v, &["boot", "loader", "package"]), "grub-efi-amd64");
        assert_eq!(images(&v), [(&*boot, false, true, None)]);
        assert_eq!(v.at(&["boot", "soplos", "limine"]), Some(&Value::Null));
    }
    // With grub-efi-amd64 and both -bin packages, but no grub-pc.
    let v = dump(&grub_bios());
    accepted(&v, "grub");
    assert_eq!(s(&v, &["boot", "loader", "firmware"]), "bios");
    assert_eq!(images(&v), [(&*boot, false, true, None)]);

    let own = format!("/boot/efi/tyron/{KV}/initrd");
    let v = dump(&sd_boot(false, false));
    accepted(&v, "systemd-boot");
    assert_eq!(
        images(&v),
        [(&*boot, false, true, None), (&own, true, true, None)]
    );
    let copy = format!("/boot/efi/tyron/{KV}/initrd.img-{KV}");
    let v = dump(&sd_boot(true, true));
    accepted(&v, "systemd-boot");
    assert_eq!(
        images(&v),
        [(&*boot, false, true, None), (&copy, true, true, of_boot)]
    );

    let copy = format!("/boot/efi/tyron/initrd.img-{KV}");
    let v = dump(&limine_uefi(uefi_disk(true)));
    accepted(&v, "limine");
    assert_eq!(s(&v, &["boot", "loader", "package"]), "limine");
    assert_eq!(
        images(&v),
        [(&*boot, false, true, None), (&copy, true, true, of_boot)]
    );
    assert_eq!(
        v.at(&["boot", "soplos", "limine"]).unwrap().compact(),
        r#"{"fat":"/boot/efi","name":"tyron","conf":"/boot/efi/EFI/tyron/limine.conf","disk":null,"bios_part":null,"conf_disk":null}"#
    );
    for (gpt, part) in [(true, "1"), (false, "null")] {
        let t = limine_bios(gpt);
        // What the installer couldn't purge; and a name the disk had once.
        install(&t, &["grub-pc", "grub-pc-bin"]);
        let conf = std::fs::read_to_string(t.p(CONF)).unwrap();
        t.file(CONF, conf.replace("/dev/sda", "/dev/sdc"));
        let v = dump(&t);
        accepted(&v, "limine");
        assert_eq!(s(&v, &["boot", "loader", "package"]), "limine");
        let copy = format!("/boot/limine/tyron/initrd.img-{KV}");
        assert_eq!(
            images(&v),
            [(&*boot, false, true, None), (&copy, true, true, of_boot)]
        );
        assert_eq!(
            v.at(&["boot", "soplos", "limine"]).unwrap().compact(),
            format!(
                r#"{{"fat":"/boot/limine","name":"tyron","conf":"/boot/limine/limine.conf","disk":"sda","bios_part":{part},"conf_disk":"/dev/sdc"}}"#
            )
        );
    }
}

/// systemd-boot's images: only those that this system's entries name, on the
/// FAT that has the entries.
#[test]
fn sd_boot_images_of_this_system() {
    let own = format!("/boot/efi/tyron/{KV}/initrd");
    let fat = |v: &Value| -> Vec<String> {
        images(v)
            .iter()
            .filter(|i| i.1)
            .map(|i| i.0.to_string())
            .collect()
    };
    // An unused image beside the one named, another system's entry, one
    // that names a file which isn't there, and a snapshot's.
    let t = sd_boot(false, false);
    t.file(&format!("/boot/efi/tyron/{KV}/initrd.img-{KV}"), "unused");
    sd_boot_entry(&t, "/boot/efi", "debian", KV, false);
    kernel(&t, OLD_KV, "older");
    sd_boot_entry(&t, "/boot/efi", "tyron", OLD_KV, false);
    remove(&t, &format!("/boot/efi/tyron/{OLD_KV}/initrd"));
    t.file(
        "/boot/efi/loader/entries/tyron-snapshot-1.conf",
        "title Soplos Linux snapshot 1\nlinux /tyron/snapshots/1/vmlinuz\ninitrd /tyron/snapshots/1/initrd\n",
    );
    let v = dump(&t);
    accepted(&v, "systemd-boot");
    assert_eq!(fat(&v), [&*own]);
    // No token file: the machine ID's.
    let t = sd_boot(false, false);
    remove(&t, "/etc/kernel/entry-token");
    sd_boot_entry(&t, "/boot/efi", MACHINE_ID, KV, false);
    let v = dump(&t);
    accepted(&v, "systemd-boot");
    assert_eq!(fat(&v), [format!("/boot/efi/{MACHINE_ID}/{KV}/initrd")]);
    // /boot is the ESP: its own images are on a FAT too.
    let t = machine(
        "scn-soplos-fatboot",
        Disk {
            parts: &[Part::Fat("/boot"), Part::Root, Part::Swap],
            ..uefi_disk(false)
        },
    );
    sd_boot_files(&t, "/boot");
    sd_boot_entry(&t, "/boot", "tyron", KV, true);
    t.file("/etc/kernel/entry-token", "tyron\n");
    started(
        &t,
        "Linux Boot Manager",
        "\\EFI\\systemd\\systemd-bootx64.efi",
    );
    let v = dump(&t);
    accepted(&v, "systemd-boot");
    let boot = format!("/boot/initrd.img-{KV}");
    assert_eq!(
        fat(&v),
        [boot.clone(), format!("/boot/tyron/{KV}/initrd.img-{KV}")]
    );
    assert_eq!(images(&v)[1].3, Some(&*boot));
    // An ESP without entries, and a FAT /boot that has them.
    let parts = &[Part::Fat("/boot/efi"), Part::Fat("/boot"), Part::Root];
    let t = machine(
        "scn-soplos-xbootldr",
        Disk {
            parts,
            ..uefi_disk(false)
        },
    );
    sd_boot_files(&t, "/boot/efi");
    sd_boot_entry(&t, "/boot", "tyron", KV, false);
    t.file("/etc/kernel/entry-token", "tyron\n");
    started(
        &t,
        "Linux Boot Manager",
        "\\EFI\\systemd\\systemd-bootx64.efi",
    );
    let v = dump(&t);
    accepted(&v, "systemd-boot");
    let want = [boot, format!("/boot/tyron/{KV}/initrd")];
    assert_eq!(fat(&v), want);
    // So too where the ESP has another system's.
    sd_boot_entry(&t, "/boot/efi", "debian", KV, false);
    let v = dump(&t);
    accepted(&v, "systemd-boot");
    assert_eq!(fat(&v), want);
}

/// Limine beside another system: an ESP too small for the second kernel's
/// image, the unused FAT at /boot/limine; an image without /boot's or
/// without modules; and little room on the ESP, which is said.
#[test]
fn limine_images_and_a_small_esp() {
    let parts = &[
        Part::Fat("/boot/efi"),
        Part::Fat("/boot/limine"),
        Part::Root,
    ];
    let t = limine_uefi(Disk {
        parts,
        ..uefi_disk(false)
    });
    kernel(&t, OLD_KV, "older");
    t.file("/boot/efi/tyron/initrd.img-7.0.1-soplos-v1", "alone")
        .file(
            &format!("/boot/efi/tyron/snapshots/1/initrd.img-{KV}"),
            "a snapshot's",
        );
    let mut v = dump(&t);
    accepted(&v, "limine");
    let boot = format!("/boot/initrd.img-{KV}");
    assert_eq!(
        images(&v),
        [
            (&*format!("/boot/initrd.img-{OLD_KV}"), false, true, None),
            (&*boot, false, true, None),
            (
                "/boot/efi/tyron/initrd.img-7.0.1-soplos-v1",
                true,
                false,
                None
            ),
            (
                &*format!("/boot/efi/tyron/initrd.img-{KV}"),
                true,
                true,
                Some(&*boot)
            ),
        ]
    );
    // (The tree's mounts have the test host's free space.)
    let sys = Sys::new(t.root(), Box::new(runner()), true);
    for (mib, said) in [(64, 0), (63, 1)] {
        let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) else {
            unreachable!()
        };
        let esp = mounts
            .iter_mut()
            .find(|m| m.get_str("target") == Some("/boot/efi"))
            .unwrap();
        esp.put("available_bytes", (mib as u64) << 20);
        crate::boot::soplos::settle(&sys, &mut v);
        assert_eq!(sys.warnings().len(), said, "{:?}", sys.warnings());
    }
    assert!(sys.warnings()[0].starts_with("Soplos Linux: /boot/efi has only 63 MiB free, "));
}

/// systemd-boot behind shim, in a source that the stick opened: NVRAM's entry
/// names shim, with no GRUB beside it, and nothing says `LoaderInfo`.
#[test]
fn sd_boot_behind_shim_offline() {
    let t = sd_boot(false, true);
    install(&t, &["shim-signed"]);
    t.file("/boot/efi/EFI/soplos/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![1u8; 300]);
    started(&t, "Soplos Linux", "\\EFI\\soplos\\shimx64.efi");
    // The stick's own.
    loader_info(&t, "GRUB 2.14");
    let source = SourceChroot {
        altroot: "/mnt/bko-src".into(),
        etc_upper: None,
        ..Default::default()
    };
    let sys = Sys::new(t.root(), Box::new(runner()), true).with_source(Some(source));
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-12-28T00:00:00Z");
    assert_eq!(loader(&v), "systemd-boot");
    assert_eq!(v.bool_at(&["boot", "loader", "via_shim"]), Some(true));
    assert_eq!(v.at(&["boot", "soplos", "refused"]), Some(&Value::Null));
    assert_eq!(s(&v, &["boot", "loader", "shim_package"]), "shim-signed");
}

/// Which loader starts Soplos (the spec's table): the files, then the last
/// start, and no guess where they don't agree on one.
#[test]
fn which_loader() {
    let debian = "\\EFI\\debian\\grubx64.efi";
    // Started from Debian's menu, its GRUB in EFI/debian: with GRUB's packages
    // left on Soplos, and without.
    for leftover in [false, true] {
        for (t, want) in [
            (sd_boot(false, false), "systemd-boot"),
            (limine_uefi(uefi_disk(false)), "limine"),
        ] {
            grub_in(&t, "debian");
            started(&t, "debian", debian);
            loader_info(&t, "GRUB 2.12-9+deb13u1");
            if leftover {
                install(&t, GRUB);
            }
            let v = dump(&t);
            accepted(&v, want);
            assert_eq!(v.bool_at(&["boot", "loader", "via_shim"]), Some(false));
            let why = arr(&v, &["boot", "loader", "evidence"]);
            assert!(
                why.last()
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .starts_with("Soplos: "),
                "{why:?}"
            );
        }
    }
    // An install.conf from before, Limine's files gone or not.
    for files in [false, true] {
        for (t, want) in [
            (grub_uefi(false), "grub"),
            (sd_boot(false, false), "systemd-boot"),
        ] {
            if files {
                limine_files(&t, "/boot/efi", "/boot/efi/EFI/tyron/limine.conf", &[KV]);
                t.file("/boot/efi/EFI/tyron/BOOTX64.EFI", vec![5u8; 300]);
            }
            t.file(
                CONF,
                "FIRMWARE=uefi\nFAT_DIR=/boot/efi\nNAME=tyron\nEFI_FILE=BOOTX64.EFI\n",
            );
            accepted(&dump(&t), want);
        }
    }
    let t = grub_bios();
    t.file(
        CONF,
        "FIRMWARE=bios\nFAT_DIR=/boot/limine\nNAME=tyron\nDISK=/dev/sda\n",
    );
    accepted(&dump(&t), "grub");
    // No NVRAM entry: what the fallback is a copy of.
    let t = grub_uefi(false);
    sd_boot_files(&t, "/boot/efi");
    sd_boot_entry(&t, "/boot/efi", "tyron", KV, false);
    t.file("/etc/kernel/entry-token", "tyron\n");
    started(&t, "", "");
    accepted(&dump(&t), "systemd-boot");
    // Limine by its path alone, without LoaderInfo.
    let t = limine_uefi(uefi_disk(false));
    remove(
        &t,
        &format!(
            "/sys/firmware/efi/efivars/LoaderInfo-{}",
            crate::efi::LOADER
        ),
    );
    accepted(&dump(&t), "limine");
    // GRUB where Soplos doesn't put it, and an edition's folder after a
    // change of editions: as detect_loader says.
    let t = grub_uefi(false);
    remove(&t, "/boot/efi/EFI/tyron/grubx64.efi");
    grub_in(&t, "debian");
    started(&t, "debian", debian);
    accepted(&dump(&t), "grub");
    let t = grub_uefi(false);
    t.file(
        "/etc/os-release",
        crate::osrel::tests::SOPLOS.replace("=tyron", "=tyson"),
    );
    accepted(&dump(&t), "grub");
    // With systemd-boot's files too, that GRUB may be the one in use, or
    // another Soplos's: only a start of systemd-boot's own says.
    sd_boot_files(&t, "/boot/efi");
    sd_boot_entry(&t, "/boot/efi", "tyron", KV, false);
    t.file("/etc/kernel/entry-token", "tyron\n");
    loader_info(&t, "GRUB 2.14");
    let why = refused(&dump(&t));
    assert!(
        why.contains(" the files of GRUB and systemd-boot, and it isn't certain "),
        "{why}"
    );
    started(&t, "Linux Boot Manager", SD_BOOT_FILE);
    loader_info(&t, "systemd-boot 263-1");
    accepted(&dump(&t), "systemd-boot");

    // Two loaders' files, and a start that says neither.
    let t = grub_uefi(false);
    sd_boot_files(&t, "/boot/efi");
    grub_in(&t, "debian");
    started(&t, "debian", debian);
    let why = refused(&dump(&t));
    assert!(
        why.starts_with("Soplos Linux: it has the files of GRUB and systemd-boot, and it isn't certain which of them starts it (firmware booted \\EFI\\debian\\grubx64.efi; "),
        "{why}"
    );
    // One loader's files, and a start that says another.
    let t = grub_uefi(false);
    loader_info(&t, "Limine 12.11.1");
    let why = refused(&dump(&t));
    assert!(
        why.contains(" the files of GRUB, and it isn't certain "),
        "{why}"
    );
    // By BIOS nothing says which disk was started.
    let t = limine_bios(true);
    grub_on_a_second_disk(&t);
    let why = refused(&dump(&t));
    assert!(
        why.contains(" the files of GRUB and Limine, and it isn't certain "),
        "{why}"
    );
    assert!(why.contains("sdb's MBR holds GRUB 2's boot.img"), "{why}");
    // Nor with a Limine that isn't as limine-install sets it up.
    remove(&t, CONF);
    install(&t, &["grub-pc-bin"]);
    let why = refused(&dump(&t));
    assert!(
        why.contains(" the files of GRUB and Limine, and it isn't certain "),
        "{why}"
    );
}

/// Every row of what dump refuses, but the second (`which_loader`), each with
/// its tree and what its text has to say.
fn refused_trees() -> Vec<(Tree, String)> {
    let mut all: Vec<(Tree, String)> = Vec::new();
    // 1: none of the three.
    let t = machine("scn-soplos-refind", uefi_disk(false));
    t.file("/boot/efi/EFI/refind/refind_x64.efi", vec![9u8; 300]);
    started(&t, "rEFInd", "\\EFI\\refind\\refind_x64.efi");
    all.push((
        t,
        "its boot loader is refind (UEFI), and bko-holt load restores Soplos only with ".into(),
    ));
    let t = grub_bios();
    install(&t, &["grub-pc"]);
    mbr_code(&t, "sda", &[0; 440]);
    all.push((t, "its boot loader is unknown (BIOS), and ".into()));
    // 3: a GRUB that load couldn't install.
    for (t, package) in [
        (grub_uefi(false), "grub-efi-amd64-bin"),
        (grub_bios(), "grub-pc-bin"),
    ] {
        uninstall(&t, package);
        all.push((
            t,
            format!("a GRUB was found, but {package} isn't installed, "),
        ));
    }
    // 4: GRUB opens LUKS.
    let t = grub_uefi(true);
    t.file("/etc/default/grub", "GRUB_ENABLE_CRYPTODISK=y\n");
    all.push((
        t,
        "GRUB opens the encryption itself (GRUB_ENABLE_CRYPTODISK=y), ".into(),
    ));
    // 5: Limine not as limine-install sets it up.
    let limine = |change: &dyn Fn(&Tree), why: &str| {
        let t = limine_uefi(uefi_disk(false));
        change(&t);
        (
            t,
            format!(
                "Limine is the boot loader, but {why}: bko-holt load refuses this layout; run \"sudo limine-install\", "
            ),
        )
    };
    let conf = |from: &'static str, to: &'static str| {
        move |t: &Tree| {
            let c = std::fs::read_to_string(t.p(CONF)).unwrap();
            assert!(c.contains(from));
            t.file(CONF, c.replace(from, to));
        }
    };
    all.extend([
        limine(
            &|t| remove(t, CONF),
            &format!("{CONF} is missing or can't be read"),
        ),
        limine(
            &conf("=uefi", "=bios"),
            &format!("{CONF} is for the other firmware (UEFI or BIOS)"),
        ),
        limine(
            &conf("=tyron", "='my os'"),
            &format!("{CONF} has no NAME that bko-holt can read"),
        ),
        limine(
            &conf("=/boot/efi", "=/boot/../efi"),
            &format!("{CONF} has no FAT_DIR that bko-holt can read"),
        ),
        limine(
            &conf("BOOTX64", "BOOTIA32"),
            "its EFI_FILE is BOOTIA32.EFI, not 64-bit x86's BOOTX64.EFI",
        ),
        limine(
            &conf("=/boot/efi", "=/boot/limine"),
            "no FAT is mounted at /boot/limine",
        ),
        limine(
            &|t| remove(t, "/boot/efi/EFI/tyron/limine.conf"),
            "/boot/efi/EFI/tyron/limine.conf is missing",
        ),
        limine(
            &|t| uninstall(t, "limine"),
            "the package limine isn't installed",
        ),
    ]);
    let d = Disk {
        name: "sda",
        uefi: false,
        gpt: true,
        luks: false,
        parts: &[Part::Fat("/boot/limine"), Part::Root],
    };
    let t = machine("scn-soplos-nobiosboot", d);
    limine_files(&t, "/boot/limine", "/boot/limine/limine.conf", &[KV]);
    mbr_code(&t, "sda", &limine_mbr());
    t.file("/boot/limine/limine-bios.sys", "x").file(
        CONF,
        "FIRMWARE=bios\nFAT_DIR=/boot/limine\nNAME=tyron\nDISK=/dev/sda\n",
    );
    all.push((
        t,
        "Limine is the boot loader, but sda has a GPT without a BIOS boot partition: ".into(),
    ));
    let t = limine_bios(false);
    mbr_code(&t, "sda", &[0; 440]);
    all.push((
        t,
        "Limine is the boot loader, but the MBR of sda doesn't have Limine's boot code: ".into(),
    ));
    // By BIOS the package alone says Limine.
    let t = limine_bios(true);
    remove(&t, CONF);
    all.push((
        t,
        format!("Limine is the boot loader, but {CONF} is missing or can't be read: "),
    ));
    // 6: hashes.
    let t = limine_uefi(uefi_disk(false));
    t.file("/etc/soplos-kernel-installer/limine-enrolled", "ab\n");
    all.push((t, "Limine's files carry hashes ".into()));
    let t = limine_uefi(uefi_disk(false));
    let hash = "0a".repeat(64);
    t.file(
        "/boot/efi/EFI/tyron/limine.conf",
        format!("/Soplos\n    path: boot():/tyron/vmlinuz#{hash}\n"),
    );
    all.push((t, "Limine's files carry hashes ".into()));
    // 7: another generator, or none.
    let t = limine_uefi(uefi_disk(false));
    uninstall(&t, "dracut");
    install(&t, &["initramfs-tools"]);
    all.push((t, "the initramfs generator is initramfs-tools, and with Limine bko-holt load remakes only dracut's: ".into()));
    let t = sd_boot(false, false);
    uninstall(&t, "dracut");
    all.push((
        t,
        "the initramfs generator is not found, and with systemd-boot ".into(),
    ));
    // 8: no kernel with its modules and an image.
    let none = "no kernel in /lib/modules has an initramfs at";
    let t = grub_uefi(false);
    remove(&t, &format!("/boot/initrd.img-{KV}"));
    all.push((t, format!("{none} /boot/initrd.img-K: ")));
    let t = sd_boot(false, false);
    remove(&t, &format!("/boot/efi/tyron/{KV}/initrd"));
    all.push((t, format!("{none} /boot/efi/tyron/K/: ")));
    let t = limine_uefi(uefi_disk(false));
    std::fs::rename(
        t.p(&format!("/usr/lib/modules/{KV}")),
        t.p("/usr/lib/modules/other"),
    )
    .unwrap();
    all.push((t, format!("{none} /boot/efi/tyron/initrd.img-K: ")));
    // What a removed kernel can leave has no kernel/.
    let t = limine_uefi(uefi_disk(false));
    std::fs::remove_dir(t.p(&format!("/usr/lib/modules/{KV}/kernel"))).unwrap();
    t.file(&format!("/usr/lib/modules/{KV}/modules.dep"), "");
    all.push((t, format!("{none} /boot/efi/tyron/initrd.img-K: ")));
    all
}

/// Each refusal at the dump: one, in `restore_refused` and `boot.soplos`.
#[test]
fn each_refusal_at_dump() {
    for (t, want) in refused_trees() {
        let why = refused(&dump(&t));
        assert!(
            why.starts_with(&format!("Soplos Linux: {want}")),
            "{want}\n{why}"
        );
    }
}

/// GRUB with another generator is load's general step's, and a package list
/// that couldn't be read says of no package that it isn't there.
#[test]
fn soplos_not_refused_for_these() {
    let t = grub_uefi(false);
    uninstall(&t, "dracut");
    install(&t, &["initramfs-tools"]);
    accepted(&dump(&t), "grub");
    let t = grub_uefi(false);
    uninstall(&t, "grub-efi-amd64-bin");
    let mut v = dump(&t);
    set_at(&mut v, &["boot", "packages_error"], "why".into());
    let sys = Sys::new(t.root(), Box::new(runner()), true);
    crate::boot::soplos::settle(&sys, &mut v);
    assert_eq!(v.at(&["boot", "soplos", "refused"]), Some(&Value::Null));
}

/// Only on Soplos: other systems' trees with an install.conf of Limine's
/// dump as without it.
#[test]
fn not_soplos_no_field() {
    let cachyos = super::cachyos::limine_fallback(true);
    let debian = super::uefi_shim();
    for t in [&cachyos, &debian] {
        let before = run(t, true, FakeRunner::default());
        t.file(
            CONF,
            "FIRMWARE=uefi\nFAT_DIR=/boot/efi\nNAME=tyron\nEFI_FILE=BOOTX64.EFI\n",
        );
        let v = run(t, true, FakeRunner::default());
        assert!(v.at(&["boot", "soplos"]).is_none());
        assert_eq!(v.get("boot"), before.get("boot"));
        assert_eq!(v.get("warnings"), before.get("warnings"));
    }
}

/// V planned with ARGS, its disk sda going to nvme1n1.
fn plan_of(v: &Value, args: &[&str]) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let to = |s: &str, t: &str| (s.to_string(), t.to_string());
    let mapping = Mapping {
        pairs: vec![to("sda", "nvme1n1"), to("sdb", "nvme2n1")],
        ..Mapping::default()
    };
    commands::build(&l, &o, &mapping)
}

/// The plan of T's dump, which has no problem.
fn plan(t: &Tree, args: &[&str]) -> Built {
    let b = plan_of(&dump(t), args);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    b
}

/// What the boot stage makes and writes for Soplos's boot, in order and in
/// short: the scripts by a name, the target's root as T.
fn steps(b: &Built) -> Vec<String> {
    let scripts = [
        ("dracut", DRACUT_ONE_IMAGE),
        ("dracut-tab", DRACUT_ONE_IMAGE_TAB),
        ("dracut-keep", DRACUT_ONE_IMAGE_KEEP_MODE),
        ("dracut-keep-tab", DRACUT_ONE_IMAGE_KEEP_MODE_TAB),
        ("LIMINE_BIOS", LIMINE_BIOS),
    ];
    let words = [
        "grub-install",
        "update-grub",
        "limine",
        "LIMINE",
        "BOOTX64",
        "bootctl",
        "dracut",
        "initr",
        "kernel-install",
    ];
    b.stage(Stage::Boot)
        .iter()
        .map(|c| {
            let a: Vec<&str> = c.argv.iter().map(String::as_str).collect();
            let named = |s: &str| scripts.iter().find(|(_, x)| *x == s).map(|(n, _)| *n);
            match a[..] {
                [
                    "chroot",
                    "/mnt/bko-target",
                    "sh",
                    "-c",
                    script,
                    "sh",
                    ref rest @ ..,
                ] if named(script).is_some() => {
                    [&[named(script).unwrap()], rest].concat().join(" ")
                }
                _ => a.join(" ").replace("/mnt/bko-target", "T"),
            }
        })
        .filter(|c| words.iter().any(|w| c.contains(w)) || c.starts_with("efibootmgr "))
        // (NVRAM's old copies of an entry deleted, and SELinux's labels:
        // every system's.)
        .filter(|c| !c.contains(" efi-dedupe ") && !c.contains("setfiles"))
        .collect()
}

/// The boot entry LABEL for FILE (`load_option`) on the target's first
/// partition.
fn entry(label: &str, file: &str) -> String {
    let file = file.replacen(' ', " --unicode ", 1);
    format!(
        "efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label {label} --loader {file}"
    )
}

fn has_note(b: &Built, part: &str) -> bool {
    b.notes.iter().any(|n| n.contains(part))
}

/// GRUB's steps on UEFI, its fallback a copy of it: DRACUT's script, and the
/// directory under EFI/.
fn grub_steps(dracut: &str, dir: &str) -> Vec<String> {
    vec![
        format!("{dracut} {KV} /boot/initrd.img-{KV}"),
        format!(
            "chroot T grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={dir} --no-nvram"
        ),
        format!("cp T/boot/efi/EFI/{dir}/grubx64.efi T/boot/efi/EFI/BOOT/BOOTX64.EFI"),
        "chroot T env LANG=C update-grub".into(),
        entry(dir, &format!("\\EFI\\{dir}\\grubx64.efi")),
    ]
}

#[test]
fn uefi_grub_plain() {
    let b = plan(&grub_uefi(false), &[]);
    assert_eq!(steps(&b), grub_steps("dracut-keep", "tyron"));
    assert!(!has_note(&b, "Soplos Linux: "), "{:?}", b.notes);
}

/// With LUKS2 only dracut's script is another; crypttab makes the swap, with
/// its random key, and load nothing.
#[test]
fn uefi_grub_luks2_random_swap() {
    let b = plan(&grub_uefi(true), &[]);
    assert_eq!(steps(&b), grub_steps("dracut-keep-tab", "tyron"));
    assert!(has_note(
        &b,
        "plain dm-crypt that crypttab makes at every boot with a random key"
    ));
    let all = super::plan_text_of(b.stage(Stage::Format));
    assert!(
        !all.contains("mkswap") && all.contains("mkfs.btrfs"),
        "{all}"
    );
}

/// The directory under EFI/ that GRUB goes to.
#[test]
fn uefi_grub_folders() {
    let to = |t: &Tree| -> Vec<String> {
        let all = steps(&plan(t, &[]));
        let ids = all.iter().filter_map(|c| c.split_once("--bootloader-id="));
        ids.map(|(_, r)| r.split(' ').next().unwrap().to_string())
            .collect()
    };
    let debian = "\\EFI\\debian\\grubx64.efi";
    // Started from Debian's menu: its directory is another system's.
    let t = grub_uefi(false);
    grub_in(&t, "debian");
    started(&t, "debian", debian);
    assert_eq!(to(&t), ["tyron"]);
    // GRUB in EFI/debian alone is Soplos's own.
    remove(&t, "/boot/efi/EFI/tyron/grubx64.efi");
    assert_eq!(to(&t), ["debian"]);
    // No entry: the edition's, not the one of a grub-install without an id.
    let t = grub_uefi(false);
    grub_in(&t, "soplos");
    started(&t, "", "");
    assert_eq!(to(&t), ["tyron"]);
    remove(&t, "/boot/efi/EFI/tyron/grubx64.efi");
    assert_eq!(to(&t), ["soplos"]);
    // Only the fallback.
    remove(&t, "/boot/efi/EFI/soplos/grubx64.efi");
    assert_eq!(to(&t), ["tyron"]);
    // Another edition since the installation: where the entry says.
    let t = grub_uefi(false);
    let tyson = crate::osrel::tests::SOPLOS.replace("=tyron", "=tyson");
    t.file("/etc/os-release", tyson);
    assert_eq!(to(&t), ["tyron"]);
    grub_in(&t, "soplos");
    assert_eq!(to(&t), ["tyron"]);
    // Started from the menu of another edition on the same ESP: with this
    // one's own GRUB there, that is another Soplos.
    let t = grub_uefi(false);
    grub_in(&t, "tyson");
    started(&t, "tyson", "\\EFI\\tyson\\grubx64.efi");
    assert_eq!(to(&t), ["tyron"]);
}

/// With grub-efi-amd64 and grub-pc-bin, and no grub-pc.
#[test]
fn bios_grub() {
    let b = plan(&grub_bios(), &[]);
    assert_eq!(
        steps(&b),
        [
            format!("dracut-keep {KV} /boot/initrd.img-{KV}"),
            "chroot T grub-install --target=i386-pc /dev/nvme1n1".into(),
            "chroot T env LANG=C update-grub".into(),
        ]
    );
}

const SD_BOOT_FILE: &str = "\\EFI\\systemd\\systemd-bootx64.efi";

#[test]
fn sdboot_initrd_made_in_place() {
    let t = sd_boot(false, false);
    // One that no entry names stays as it was.
    t.file(&format!("/boot/efi/tyron/{KV}/initrd.img-{KV}"), "unused");
    let mut want = vec![
        format!("dracut-keep {KV} /boot/initrd.img-{KV}"),
        format!("dracut {KV} /boot/efi/tyron/{KV}/initrd"),
        entry("Linux Boot Manager", SD_BOOT_FILE),
    ];
    let b = plan(&t, &[]);
    assert_eq!(steps(&b), want);
    assert!(has_note(
        &b,
        "Soplos Linux: systemd-boot, its menu and the kernels came back with the ESP; "
    ));
    // --removable: its loader at the fallback path, where there is none.
    let b = plan(&t, &["--removable"]);
    want.insert(2, "sh -c [ -e T/boot/efi/EFI/BOOT/BOOTX64.EFI ] || { mkdir -p T/boot/efi/EFI/BOOT && cp T/boot/efi/EFI/systemd/systemd-bootx64.efi T/boot/efi/EFI/BOOT/BOOTX64.EFI; }".into());
    assert_eq!(steps(&b), want);
}

/// The copy of /boot's image is copied again, with its time, after dracut.
fn copied(to: &str) -> [String; 2] {
    let (src, dst) = (format!("T/boot/initrd.img-{KV}"), format!("T{to}"));
    [format!("cp {src} {dst}"), format!("touch -r {src} {dst}")]
}

#[test]
fn sdboot_initrd_img_copied_luks2() {
    let b = plan(&sd_boot(true, true), &[]);
    let [cp, touch] = copied(&format!("/boot/efi/tyron/{KV}/initrd.img-{KV}"));
    assert_eq!(
        steps(&b),
        [
            format!("dracut-keep-tab {KV} /boot/initrd.img-{KV}"),
            cp,
            touch,
            entry("Linux Boot Manager", SD_BOOT_FILE),
        ]
    );
}

/// /boot is the ESP: no mode or owner to keep there either.
#[test]
fn sdboot_on_a_fat_boot() {
    let parts = &[Part::Fat("/boot"), Part::Root, Part::Swap];
    let t = machine(
        "scn-soplos-fatboot-load",
        Disk {
            parts,
            ..uefi_disk(false)
        },
    );
    sd_boot_files(&t, "/boot");
    sd_boot_entry(&t, "/boot", "tyron", KV, true);
    t.file("/etc/kernel/entry-token", "tyron\n");
    started(&t, "Linux Boot Manager", SD_BOOT_FILE);
    let [cp, touch] = copied(&format!("/boot/tyron/{KV}/initrd.img-{KV}"));
    assert_eq!(
        steps(&plan(&t, &[])),
        [
            format!("dracut {KV} /boot/initrd.img-{KV}"),
            cp,
            touch,
            entry("Linux Boot Manager", SD_BOOT_FILE),
        ]
    );
}

/// Another token's entry and a snapshot's stay as they were; and without a
/// token file the machine ID's are this system's.
#[test]
fn sdboot_other_entries_kept_and_token() {
    for token in ["tyron", MACHINE_ID] {
        let t = sd_boot(false, false);
        if token == MACHINE_ID {
            remove(&t, "/etc/kernel/entry-token");
            sd_boot_entry(&t, "/boot/efi", MACHINE_ID, KV, false);
        }
        sd_boot_entry(&t, "/boot/efi", "debian", KV, false);
        t.file("/boot/efi/loader/entries/tyron-snapshot-1.conf", "title Soplos Linux snapshot 1\nlinux /tyron/snapshots/1/vmlinuz\ninitrd /tyron/snapshots/1/initrd\n");
        assert_eq!(
            steps(&plan(&t, &[]))[..2],
            [
                format!("dracut-keep {KV} /boot/initrd.img-{KV}"),
                format!("dracut {KV} /boot/efi/{token}/{KV}/initrd"),
            ]
        );
    }
}

/// Behind shim nothing of systemd-boot is written either: shim is the
/// fallback, and stays.
#[test]
fn sdboot_behind_shim() {
    let t = sd_boot(false, true);
    install(&t, &["shim-signed"]);
    t.file("/boot/efi/EFI/soplos/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![1u8; 300]);
    started(&t, "Soplos Linux", SHIM_FILE);
    let b = plan(&t, &[]);
    let all = steps(&b);
    assert_eq!(all.len(), 4, "{all:?}");
    assert_eq!(all[3], entry("Soplos Linux", SHIM_FILE));
    assert!(!has_note(&b, "WARNING"), "{:?}", b.notes);
    // Shim at the fallback path finds systemd-boot only by fbx64.efi.
    let warned = |t: &Tree| has_note(&plan(t, &["--no-nvram"]), "WARNING: Soplos Linux may not ");
    assert!(warned(&t));
    t.file("/boot/efi/EFI/BOOT/fbx64.efi", "fallback");
    assert!(!warned(&t));
}

/// Debian's entry for shim, which tells it to start systemd-boot.
const SHIM_FILE: &str = "\\EFI\\soplos\\shimx64.efi \\EFI\\systemd\\systemd-bootx64.efi \\0";
const LIMINE_FILE: &str = "\\EFI\\tyron\\BOOTX64.EFI";

/// /boot inside the LUKS2 root; two kernels, each with its copy.
#[test]
fn limine_uefi_luks2_boot_inside() {
    let parts = &[Part::Fat("/boot/efi"), Part::Root, Part::Swap];
    let t = limine_uefi(Disk {
        parts,
        ..uefi_disk(true)
    });
    kernel(&t, OLD_KV, "older");
    limine_files(
        &t,
        "/boot/efi",
        "/boot/efi/EFI/tyron/limine.conf",
        &[OLD_KV, KV],
    );
    let b = plan(&t, &[]);
    let [cp, touch] = copied(&format!("/boot/efi/tyron/initrd.img-{KV}"));
    assert_eq!(
        steps(&b),
        [
            format!("dracut-keep-tab {OLD_KV} /boot/initrd.img-{OLD_KV}"),
            format!("dracut-keep-tab {KV} /boot/initrd.img-{KV}"),
            cp.replace(KV, OLD_KV),
            touch.replace(KV, OLD_KV),
            cp,
            touch,
            entry("Soplos Linux", LIMINE_FILE),
        ]
    );
    assert!(has_note(
        &b,
        "Soplos Linux: Limine, its menu and the kernels came back with the ESP; "
    ));
}

/// A second kernel that didn't fit on the ESP, and the unused FAT at
/// /boot/limine: one copy.
#[test]
fn limine_uefi_small_esp() {
    let parts = &[
        Part::Fat("/boot/efi"),
        Part::Fat("/boot/limine"),
        Part::Root,
    ];
    let t = limine_uefi(Disk {
        parts,
        ..uefi_disk(false)
    });
    kernel(&t, OLD_KV, "older");
    let [cp, touch] = copied(&format!("/boot/efi/tyron/initrd.img-{KV}"));
    assert_eq!(
        steps(&plan(&t, &[])),
        [
            format!("dracut-keep {OLD_KV} /boot/initrd.img-{OLD_KV}"),
            format!("dracut-keep {KV} /boot/initrd.img-{KV}"),
            cp,
            touch,
            entry("Soplos Linux", LIMINE_FILE),
        ]
    );
}

/// --removable: Limine and its menu, by a script that load/soplos.rs tests.
#[test]
fn limine_uefi_removable() {
    let all = steps(&plan(&limine_uefi(uefi_disk(false)), &["--removable"]));
    assert_eq!(all.len(), 5, "{all:?}");
    assert!(all[3].contains(
        "cp \"$1/limine.conf\" \"$2/limine.conf\" && cp \"$1/BOOTX64.EFI\" \"$2/BOOTX64.EFI\""
    ));
    assert!(
        all[3].ends_with(" sh T/boot/efi/EFI/tyron T/boot/efi/EFI/BOOT"),
        "{}",
        all[3]
    );
}

/// Started from the menu of a Debian whose root isn't in the backup: for
/// systemd-boot, also behind shim, and for Limine, Soplos's own entry is made
/// first, the source's or a new one; where that is only a "may", or
/// with --no-nvram, how to make it is said.
#[test]
fn own_entry_first_beside_debian() {
    let debian = ("debian", "\\EFI\\debian\\grubx64.efi");
    let shim = |t: Tree| {
        t.file("/boot/efi/EFI/soplos/shimx64.efi", vec![1u8; 300]);
        t
    };
    for (make, own, dir, file) in [
        (
            (|| sd_boot(false, true)) as fn() -> Tree,
            "Linux Boot Manager",
            "systemd",
            SD_BOOT_FILE,
        ),
        (|| sd_boot(false, true), "Soplos Linux", "soplos", SHIM_FILE),
        (
            || limine_uefi(uefi_disk(false)),
            "Soplos Linux",
            "tyron",
            LIMINE_FILE,
        ),
    ] {
        let tree = |stub, entries: &[(&str, &str)]| {
            let t = if dir == "soplos" {
                shim(make())
            } else {
                make()
            };
            debian_beside(&t, stub, entries);
            t
        };
        let entries = |b: &Built| -> Vec<String> {
            let all = steps(b).into_iter();
            all.filter(|c| c.starts_with("efibootmgr ")).collect()
        };
        let said = |b: &Built, part: &str| {
            let all = b.notes.iter().filter(|n| n.contains(part));
            assert_eq!(all.count(), 1, "{file} {part}: {:?}", b.notes);
        };
        // Shim is told to start systemd-boot, as Debian's package does it.
        let quoted = file.replacen(' ', "' --unicode '", 1);
        let make_it = format!(
            "(efibootmgr --create --disk /dev/nvme1n1 --part 1 --label {dir} --loader '{quoted}')"
        );
        // (The last one made is the first in the boot order.)
        let t = tree(true, &[debian, (own, file)]);
        let b = plan(&t, &[]);
        assert_eq!(entries(&b), [entry(debian.0, debian.1), entry(own, file)]);
        said(&b, "is made first, the source's others after it");
        // Another machine's NVRAM doesn't have the source's to put first.
        let b = plan(&t, &["--no-nvram"]);
        said(&b, &make_it);
        assert!(!has_note(&b, "--bootorder"), "{:?}", b.notes);
        let nothing = "WARNING: Soplos Linux may not start by itself on the restored machine";
        assert_eq!(has_note(&b, nothing), dir == "tyron", "{:?}", b.notes);
        let t = tree(true, &[debian]);
        let b = plan(&t, &[]);
        assert_eq!(entries(&b), [entry(debian.0, debian.1), entry(dir, file)]);
        let b = plan(&t, &["--no-nvram"]);
        assert_eq!(entries(&b), [""; 0]);
        said(&b, &make_it);
        said(&b, "no boot entry is made (--no-nvram)");
        // Without Debian's grub.cfg, its menu only may have been there.
        let b = plan(&tree(false, &[debian]), &[]);
        assert_eq!(entries(&b), [entry(debian.0, debian.1)]);
        said(&b, "WARNING: EFI/debian's loader is the first ");
        said(&b, &make_it);
        // Soplos's own first: as the source had them, and nothing said.
        let t = tree(true, &[(own, file), debian]);
        let b = plan(&t, &[]);
        assert_eq!(entries(&b), [entry(debian.0, debian.1), entry(own, file)]);
        assert!(
            !has_note(&b, "EFI/debian's loader is the first "),
            "{:?}",
            b.notes
        );
        assert!(!has_note(&b, "none is made"), "{:?}", b.notes);
    }
}

/// An entry for shim without the argument that names systemd-boot starts no
/// Soplos, also where an old GRUB is beside shim: the one with it goes first,
/// else a new one.
#[test]
fn shim_entry_without_its_argument() {
    let debian = ("debian", "\\EFI\\debian\\grubx64.efi");
    let (bare, told) = (
        ("soplos", "\\EFI\\soplos\\shimx64.efi"),
        ("Soplos", SHIM_FILE),
    );
    let new = ("soplos", SHIM_FILE);
    for (old_grub, order, want) in [
        (false, &[debian, bare, told][..], &[bare, debian, told][..]),
        (false, &[bare, debian, told], &[debian, bare, told]),
        (false, &[debian, bare], &[bare, debian, new]),
        (true, &[debian, bare, told], &[bare, debian, told]),
    ] {
        let t = sd_boot(false, true);
        t.file("/boot/efi/EFI/soplos/shimx64.efi", vec![1u8; 300]);
        debian_beside(&t, true, order);
        if old_grub {
            grub_in(&t, "soplos");
            t.file(&var("BootCurrent"), [6u8, 0, 0, 0, 3, 0]);
            loader_info(&t, "systemd-boot 263-1");
        }
        let b = plan(&t, &[]);
        let want: Vec<String> = want.iter().map(|(l, f)| entry(l, f)).collect();
        assert_eq!(steps(&b)[3..], want, "{:?}", b.notes);
        assert!(has_note(&b, "is made first, the source's others after it"));
    }
}

/// Nothing known to start it is a WARNING: no entry, or none made, or one for
/// a file that isn't there, and no copy of its loader at the fallback path.
/// Another's entry whose menu is in the backup is only said.
#[test]
fn nothing_starts_it_is_said() {
    let warning = "WARNING: Soplos Linux may not start by itself on the restored machine";
    let how = "(efibootmgr --create --disk /dev/nvme1n1 --part 1 --label tyron --loader '\\EFI\\tyron\\BOOTX64.EFI')";
    let t = limine_uefi(uefi_disk(false));
    for (args, want) in [
        (&["--no-nvram"][..], true),
        (&["--no-nvram", "--removable"], false),
        (&[], false),
    ] {
        let b = plan(&t, args);
        assert_eq!(has_note(&b, warning), want, "{args:?}: {:?}", b.notes);
        assert_eq!(has_note(&b, how), want, "{args:?}");
    }
    // Limine's copy at the fallback path needs a limine.conf there; and an
    // old GRUB's isn't Soplos's loader, whatever is beside it.
    let fallback = "/boot/efi/EFI/BOOT/BOOTX64.EFI";
    let warned = |t: &Tree| has_note(&plan(t, &["--no-nvram"]), warning);
    t.file(fallback, vec![5u8; 300]);
    assert!(warned(&t));
    t.file("/boot/efi/EFI/BOOT/limine.conf", "menu");
    assert!(!warned(&t));
    grub_in(&t, "tyron");
    t.file(fallback, vec![2u8; 400]);
    assert!(warned(&t));
    for f in [fallback, "/boot/efi/EFI/tyron/grubx64.efi"] {
        remove(&t, f);
    }
    started(&t, "tyron", "\\EFI\\tyron\\grubx64.efi");
    assert!(has_note(&plan(&t, &[]), warning));
    started(&t, "", "");
    assert!(has_note(&plan(&t, &[]), warning));
    // systemd-boot's copy is at the fallback path.
    let t = sd_boot(false, false);
    assert!(!has_note(&plan(&t, &["--no-nvram"]), "WARNING"));
    // Debian's menu, with nothing of Debian's that load makes empty.
    grub_in(&t, "debian");
    started(&t, "debian", "\\EFI\\debian\\grubx64.efi");
    let b = plan(&t, &[]);
    assert!(!has_note(&b, "WARNING"), "{:?}", b.notes);
    assert!(has_note(
        &b,
        "the source's boot order has no entry for EFI/systemd's loader, and none is made: the first one that starts anything is for \\EFI\\debian\\grubx64.efi, "
    ));
}

/// An old GRUB in Limine's folder isn't put first: Limine's own entry is.
#[test]
fn old_grub_beside_limine_not_put_first() {
    let t = limine_uefi(uefi_disk(false));
    grub_in(&t, "tyron");
    let all = [
        ("debian", "\\EFI\\debian\\grubx64.efi"),
        ("tyron", "\\EFI\\tyron\\grubx64.efi"),
        ("Soplos Linux", LIMINE_FILE),
    ];
    debian_beside(&t, true, &all);
    t.file(&var("BootCurrent"), [6u8, 0, 0, 0, 3, 0]);
    loader_info(&t, "Limine 12.11.1");
    let made = steps(&plan(&t, &[])).split_off(3);
    assert_eq!(made, [1, 0, 2].map(|i: usize| entry(all[i].0, all[i].1)));
}

/// Nobody's known loader first in the boot order (Arch's GRUB), where load
/// makes a filesystem empty: a WARNING, also with an entry of Soplos's own.
#[test]
fn unknown_loader_first_is_a_warning() {
    let arch = ("GRUB", "\\EFI\\GRUB\\grubx64.efi");
    let warning = "WARNING: Soplos Linux may not start by itself on the restored machine: the entry for \\EFI\\GRUB\\grubx64.efi is the first ";
    for entries in [&[arch, ("Soplos Linux", LIMINE_FILE)][..], &[arch]] {
        let t = limine_uefi(uefi_disk(false));
        grub_in(&t, "GRUB");
        debian_beside(&t, false, entries);
        t.file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
        let b = plan(&t, &[]);
        assert!(has_note(&b, warning), "{:?}", b.notes);
        assert!(has_note(&b, "sdb1 (ext4), made empty"), "{:?}", b.notes);
    }
    // Nothing made empty.
    let t = limine_uefi(uefi_disk(false));
    grub_in(&t, "GRUB");
    started(&t, arch.0, arch.1);
    let b = plan(&t, &[]);
    assert!(!has_note(&b, "WARNING"), "{:?}", b.notes);
}

/// Limine on UEFI whose FAT is an ESP of its own, at /boot/limine, beside
/// the one at /boot/efi.
fn limine_two_esps() -> Tree {
    let t = machine(
        "scn-soplos-2esps-limine",
        Disk {
            parts: &[
                Part::Fat("/boot/limine"),
                Part::Fat("/boot/efi"),
                Part::Root,
            ],
            ..uefi_disk(false)
        },
    );
    let conf = "/boot/limine/EFI/tyron/limine.conf";
    limine_files(&t, "/boot/limine", conf, &[KV]);
    t.file("/boot/limine/EFI/tyron/BOOTX64.EFI", vec![5u8; 300])
        .file(
            CONF,
            "FIRMWARE=uefi\nFAT_DIR=/boot/limine\nNAME=tyron\nEFI_FILE=BOOTX64.EFI\n",
        );
    started(&t, "Soplos Linux", LIMINE_FILE);
    t
}

/// With two ESPs, the loader's own counts: its fallback, the command that
/// makes its entry, and --removable's copy.  The other one, at /boot/efi, has
/// another system's fallback.
#[test]
fn two_esps_the_loaders_own() {
    let limine = limine_two_esps();
    let sd = machine(
        "scn-soplos-2esps-sdboot",
        Disk {
            parts: &[Part::Fat("/boot"), Part::Fat("/boot/efi"), Part::Root],
            ..uefi_disk(false)
        },
    );
    sd_boot_files(&sd, "/boot");
    sd_boot_entry(&sd, "/boot", "tyron", KV, true);
    sd.file("/etc/kernel/entry-token", "tyron\n");
    remove(&sd, "/boot/EFI/BOOT/BOOTX64.EFI");
    started(&sd, "Linux Boot Manager", SD_BOOT_FILE);
    let warning = "WARNING: Soplos Linux may not start by itself on the restored machine";
    for (t, dir, file, copy) in [
        (
            limine,
            "tyron",
            LIMINE_FILE,
            " sh T/boot/limine/EFI/tyron T/boot/limine/EFI/BOOT",
        ),
        (
            sd,
            "systemd",
            SD_BOOT_FILE,
            " && cp T/boot/EFI/systemd/systemd-bootx64.efi T/boot/EFI/BOOT/BOOTX64.EFI; }",
        ),
    ] {
        t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![9u8; 200]);
        let b = plan(&t, &["--no-nvram"]);
        assert!(has_note(&b, warning), "{:?}", b.notes);
        let how = format!("--disk /dev/nvme1n1 --part 1 --label {dir} --loader '{file}')");
        assert!(has_note(&b, &how), "{:?}", b.notes);
        let b = plan(&t, &["--no-nvram", "--removable"]);
        assert!(!has_note(&b, "WARNING"), "{:?}", b.notes);
        let last = steps(&b).pop().unwrap();
        assert!(last.ends_with(copy), "{last}");
    }
}

/// A Limine left on another ESP isn't put first: its images are old ones.
#[test]
fn limine_on_another_esp_not_put_first() {
    let t = limine_two_esps();
    limine_files(&t, "/boot/efi", "/boot/efi/EFI/tyron/limine.conf", &[KV]);
    t.file("/boot/efi/EFI/tyron/BOOTX64.EFI", vec![5u8; 300]);
    let debian = "\\EFI\\debian\\grubx64.efi";
    let all = [
        ("debian", debian),
        ("old", LIMINE_FILE),
        ("own", LIMINE_FILE),
    ];
    debian_beside(&t, true, &all);
    t.file(&var("Boot0001"), load_option("debian", 2, debian))
        .file(&var("Boot0002"), load_option("old", 2, LIMINE_FILE));
    let second = |l, f| entry(l, f).replace("--part 1", "--part 2");
    assert_eq!(
        steps(&plan(&t, &[]))[3..],
        [
            second("old", LIMINE_FILE),
            second("debian", debian),
            entry("own", LIMINE_FILE)
        ]
    );
}

/// The loader's FAT that is no ESP, or an ESP that is no partition of a disk:
/// nothing load does is known to start Soplos, and there is no command with
/// the disk in it.
#[test]
fn loader_on_no_plain_esp_is_a_warning() {
    let warning = "WARNING: Soplos Linux may not start by itself on the restored machine";
    let with_esps = |t: &Tree, change: &dyn Fn(&mut Vec<Value>)| {
        let mut v = dump(t);
        let Some(Value::Arr(esps)) = v.get_mut("boot").and_then(|b| b.get_mut("esps")) else {
            panic!("no boot.esps")
        };
        change(esps);
        plan_of(&v, &["--no-nvram", "--removable"])
    };
    let b = with_esps(&limine_two_esps(), &|esps| {
        esps.retain(|e| e.get_str("mounted_at") != Some("/boot/limine"));
    });
    assert!(has_note(&b, warning), "{:?}", b.notes);
    let t = sd_boot(false, true);
    t.file("/boot/efi/EFI/soplos/shimx64.efi", vec![1u8; 300]);
    let b = with_esps(&t, &|esps| esps[0].put("device", "md127"));
    assert!(has_note(&b, warning), "{:?}", b.notes);
    let how = "(efibootmgr --create --loader), for shim with --unicode '\\EFI\\systemd\\systemd-bootx64.efi \\0'";
    assert!(has_note(&b, how), "{:?}", b.notes);
}

/// Limine's boot code goes last, on the target of the disk that its FAT is
/// on, whatever disk install.conf names.
#[test]
fn limine_bios_gpt_and_mbr() {
    for (gpt, number) in [(true, " 1"), (false, "")] {
        for named in ["/dev/sda", "/dev/sdb"] {
            let t = limine_bios(gpt);
            install(&t, &["grub-pc", "grub-pc-bin"]);
            let conf = std::fs::read_to_string(t.p(CONF)).unwrap();
            t.file(CONF, conf.replace("/dev/sda", named));
            let b = plan(&t, &["--removable"]);
            let [cp, touch] = copied(&format!("/boot/limine/tyron/initrd.img-{KV}"));
            assert_eq!(
                steps(&b),
                [
                    format!("dracut-keep {KV} /boot/initrd.img-{KV}"),
                    cp,
                    touch,
                    format!("LIMINE_BIOS /boot/limine /dev/nvme1n1{number}"),
                ]
            );
            assert!(has_note(
                &b,
                &format!("install.conf still names the source's disk ({named}), ")
            ));
        }
    }
}

/// Every refusal of the dump is load's only problem, in the same words, and
/// no image or loader is made; so too without the dump's `boot.soplos`.
#[test]
fn each_refusal_at_load() {
    let mut dumps: Vec<Value> = refused_trees().iter().map(|(t, _)| dump(t)).collect();
    // Row 2.
    let t = limine_bios(true);
    grub_on_a_second_disk(&t);
    dumps.push(dump(&t));
    for v in &dumps {
        let b = plan_of(v, &[]);
        assert_eq!(b.problems, [refused(v)]);
        assert!(!has_note(&b, "Soplos Linux: "), "{:?}", b.notes);
        let made = steps(&b);
        assert!(
            made.iter().all(|c| c.starts_with("efibootmgr ")),
            "{made:?}"
        );
    }
    let mut v = dump(&grub_uefi(false));
    let Some(Value::Obj(boot)) = v.get_mut("boot") else {
        unreachable!()
    };
    boot.retain(|(k, _)| k != "soplos");
    let b = plan_of(&v, &[]);
    assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
    assert!(b.problems[0].contains("dump again with this bko-holt"));
}

/// An image on the FAT without one in /boot is made in place; one whose
/// kernel has no modules stays, with a note.  What isn't a plain path or
/// name reaches no command.
#[test]
fn image_without_boot_copy_or_modules() {
    let t = limine_uefi(uefi_disk(false));
    remove(&t, &format!("/boot/initrd.img-{KV}"));
    // (DKMS's modules, left by a removed kernel, are none.)
    t.file("/boot/efi/tyron/initrd.img-7.0.1-soplos-v1", "alone")
        .file(
            "/usr/lib/modules/7.0.1-soplos-v1/updates/dkms/x.ko",
            "left behind",
        );
    let mut v = dump(&t);
    let b = plan_of(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(
        steps(&b),
        [
            format!("dracut {KV} /boot/efi/tyron/initrd.img-{KV}"),
            entry("Soplos Linux", LIMINE_FILE),
        ]
    );
    assert!(has_note(
        &b,
        "kernel 7.0.1-soplos-v1 has no modules in /lib/modules/7.0.1-soplos-v1, so dracut can't remake its initramfs; the restored /boot/efi/tyron/initrd.img-7.0.1-soplos-v1 stays"
    ));
    for (key, bad) in [
        ("version", "--sysroot=x"),
        ("version", "../x"),
        ("path", "/boot/../etc/shadow"),
        ("path", "boot/x"),
    ] {
        let was = v.clone();
        let n = arr(&v, &["boot", "soplos", "images"]).len() - 1;
        let at = ["boot", "soplos", "images", &n.to_string(), key];
        *v.at_mut(&at).unwrap() = bad.into();
        let b = plan_of(&v, &[]);
        assert_eq!(b.problems.len(), 1, "{bad}: {:?}", b.problems);
        assert_eq!(steps(&b), [entry("Soplos Linux", LIMINE_FILE)]);
        v = was;
    }
    for (key, bad) in [("fat", "/boot/../x"), ("name", "../x")] {
        let was = v.clone();
        set_at(&mut v, &["boot", "soplos", "limine", key], bad.into());
        let b = plan_of(&v, &["--removable"]);
        assert_eq!(b.problems.len(), 1, "{bad}: {:?}", b.problems);
        v = was;
    }
}

/// The notes on the processor's level and on an unsigned GRUB.
#[test]
fn soplos_level_and_signing_notes() {
    let level = |kernels: &[&str]| {
        let t = grub_uefi(false);
        for k in kernels {
            kernel(&t, k, "x");
        }
        remove(&t, &format!("/boot/vmlinuz-{KV}"));
        remove(&t, &format!("/boot/config-{KV}"));
        remove(&t, &format!("/boot/initrd.img-{KV}"));
        plan(&t, &[])
    };
    let said = "every kernel is built for x86-64-v";
    assert!(has_note(
        &level(&["7.4.1-soplos-v3"]),
        &format!("{said}3 or higher: ")
    ));
    assert!(has_note(
        &level(&["7.4.1-soplos-v3", "7.3.9-soplos-v2"]),
        &format!("{said}2 or higher: ")
    ));
    assert!(!has_note(&level(&["7.4.1-soplos-v3", OLD_KV]), said));
    let unsigned = "the new GRUB is unsigned: turn Secure Boot off for the first start";
    for (t, signed, want) in [
        (grub_uefi(false), false, true),
        (grub_uefi(false), true, false),
        (sd_boot(false, false), false, false),
    ] {
        t.file(&var("SecureBoot"), [6u8, 0, 0, 0, 1]);
        if signed {
            install(&t, &["grub-efi-amd64-signed"]);
        }
        assert_eq!(has_note(&plan(&t, &[]), unsigned), want, "{signed}");
    }
}
