//! `PCLinuxOS` (docs/design/pclinuxos.md, PC2): mylive-install's layouts in
//! small, as the pclinuxos and pclinuxos-bios guests have them ("What PC1
//! found"): UEFI with the ESP at /boot/EFI and no boot entry of its own,
//! BIOS on MBR with a separate /boot, an XFS root and install.sh naming the
//! install disk, and roots the installer can't make (LUKS, LVM, md).  Red
//! Hat's mkinitrd's nash images in `/boot/initrd-K.img` with the
//! `.old` copies rebuild-initrds leaves, GRUB 2 in /boot/grub2 without shim,
//! DNF's rpm database.  A Fedora install beside them, which the arm
//! `PCLinuxOS` leaves must still take.

use super::{arr, efi_load_option, plan_text, put, run, s};
use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::mkinitrd_rh::MKINITRD_ONE;
use crate::load::{Stage, shell_quote};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::probe::{ext, fat, luks, lvm, md, misc, xfs};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
/// The ISO's kernel, and an update's, which is the one running.
const KV_OLD: &str = "6.18.64-pclos1";
const KV: &str = "6.18.65-pclos1";
const ESP_PART: &str = "9c105000-0000-4000-8000-000000000001";
/// `ext::sample::image`'s UUID, and `xfs::sample::image`'s.
const EXT4: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
const XFS: &str = "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf";
const SWAP_UUID: &str = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
const LUKS_UUID: &str = "9c105000-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
/// `PCLinuxOS`'s /etc/os-release (a link to /usr/lib/os-release there).
const OS_RELEASE: &str = "NAME=\"PCLinuxOS\"\nVERSION=\"2026\"\nID=pclinuxos\nVERSION_ID=2026\nID_LIKE=\"mandriva\"\nPRETTY_NAME=\"PCLinuxOS 2026\"\nANSI_COLOR=\"1;37\"\nHOME_URL=\"http://www.pclinuxos.com/\"\nSUPPORT_URL=\"http://www.pclinuxos.com/\"\n";
const INITRDOPTS: &str = "--with nvme_rdma --with nvme_fcloop --with nvme_loop --with nvmet_fc --with nvmet_rdma --with nvmet --with nvmem_core";
/// The start of mkinitrd 6.0.93, and a line it writes an init with.
const MKINITRD: &str = "#!/bin/bash --norc\n#\n# mkinitrd\n#\n# Copyright 2005-2008 Red Hat, Inc.  All rights reserved.\n\n. /usr/libexec/initrd-functions\n\ncat << EOF > $RCFILE\n#!/bin/nash\nEOF\n";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// GPT: the ESP (vfat at /boot/EFI), swap, ext4 / (Automated).
    Uefi,
    /// MBR: ext4 /boot, swap, XFS / (Manual), GRUB's boot.img in the MBR.
    Bios,
    /// `Uefi` with / in LUKS2, on an LV, or on an md RAID1 of one member.
    Luks,
    Lvm,
    Md,
}

/// What each image's init begins with.
fn images(runner: FakeRunner, inits: &[(&str, &str)]) -> FakeRunner {
    inits.iter().fold(runner, |r, (k, init)| {
        r.with(
            &format!(
                "sh -c {} sh /boot/initrd-{k}.img",
                crate::boot::FIRST_LINE_OF_INIT
            ),
            init,
        )
    })
}

fn rpms(list: &[(&str, &str, &str)]) -> FakeRunner {
    let out: String = list
        .iter()
        .map(|(n, v, a)| format!("{n}\t{v}\t{a}\n"))
        .collect();
    FakeRunner::default().with(
        "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
        &out,
    )
}

/// The rpms of a `PCLinuxOS` install that bko-holt looks for, and some it
/// doesn't; dracut is in the repository, not on the ISO.
fn pclinuxos_rpms(dracut: bool) -> FakeRunner {
    let mut l = vec![
        ("bootloader-utils", "1.16-4pclos2023", "noarch"),
        ("dnf", "5.4.8-1pclos2026", "x86_64"),
        ("dosfstools", "3.0.28-1pclos2015", "x86_64"),
        ("drakxtools-backend", "17.20-27pclos2026", "x86_64"),
        ("e2fsprogs", "1.47.4-1pclos2026", "x86_64"),
        ("efibootmgr", "0.12-2pclos2017", "x86_64"),
        ("grub2", "2.14-4pclos2026", "x86_64"),
        ("grub2-efi", "2.14-4pclos2026", "x86_64"),
        ("kernel-6.18.64-pclos1", "1-1pclos2026", "x86_64"),
        ("kernel-6.18.65-pclos1", "1-1pclos2026", "x86_64"),
        ("mkinitrd", "6.0.93-29pclos2026", "x86_64"),
        ("nash", "6.0.93-29pclos2026", "x86_64"),
        ("xfsprogs", "7.3.0-1pclos2026", "x86_64"),
    ];
    if dracut {
        l.push(("dracut", "112-1pclos2026", "x86_64"));
    }
    rpms(&l)
}

/// The disk of KIND as vda, its stack (dm-0 or md0) over vda3, and what
/// mounts where: fstab and mountinfo.
fn disk(t: &Tree, kind: Kind) {
    let mut img = vec![0u8; 100 * MIB];
    let root_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    let swap = format!("UUID={SWAP_UUID} none   swap sw 0 0\n");
    let head = "#### Static Filesystem Table File\nproc /proc proc defaults 0 0\nnone /dev/pts devpts defaults 0 0\n";
    let (fstab, mountinfo);
    if kind == Kind::Bios {
        img[..512].copy_from_slice(&grub::grub2_boot_img(1));
        img[440..444].copy_from_slice(&0x9c10_5001u32.to_le_bytes());
        put(&mut img, 1, &grub::grub2_diskboot_img());
        mbr_entry(&mut img[..512], 0, 0x80, 0x83, 2048, 65536);
        mbr_entry(&mut img[..512], 1, 0, 0x82, 67584, 8192);
        mbr_entry(&mut img[..512], 2, 0, 0x83, 75776, 129_000);
        put(&mut img, 2048, &root_fs);
        put(&mut img, 67584, &misc::sample::swap(1024, ""));
        put(&mut img, 75776, &xfs::sample::image(""));
        t.disk("vda", "254:0", &img, 512)
            .partition("vda", "vda1", "254:1", 1, 2048, 65536, &img)
            .partition("vda", "vda2", "254:2", 2, 67584, 8192, &img)
            .partition("vda", "vda3", "254:3", 3, 75776, 129_000, &img);
        fstab = format!(
            "{head}# /dev/vda3\nUUID={XFS} / xfs defaults,rw 0 1\n# /dev/vda1\nUUID={EXT4} /boot ext4 defaults,rw 0 0\n# /dev/vda2\n{}",
            swap.replace(" none ", " swap ")
        );
        mountinfo = "26 1 254:3 / / rw,relatime shared:1 - xfs /dev/vda3 rw,attr2\n27 26 254:1 / /boot rw,relatime shared:2 - ext4 /dev/vda1 rw\n".to_string();
    } else {
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "9c105000-0000-4000-8000-00000000d15c",
                parts: vec![
                    (ESP, ESP_PART, 2048, 73727, 0, "primary"),
                    (
                        SWAP,
                        "9c105000-0000-4000-8000-000000000002",
                        73728,
                        81919,
                        0,
                        "primary",
                    ),
                    (
                        LINUX,
                        "9c105000-0000-4000-8000-000000000003",
                        81920,
                        204_766,
                        0,
                        "primary",
                    ),
                ],
            },
        );
        put(&mut img, 2048, &fat::sample::fat32(71680, 0xa99c_c32b, ""));
        put(&mut img, 73728, &misc::sample::swap(1024, ""));
        let n = 204_766 - 81920 + 1;
        match kind {
            Kind::Luks => put(&mut img, 81920, &luks::sample::luks2(LUKS_UUID, "")),
            Kind::Lvm => put(&mut img, 81920, &lvm::sample::pv(512, 1 << 20)),
            Kind::Md => put(
                &mut img,
                81920,
                &md::sample::v1(n * 512, 4096, "pclinuxos:0", 1, 0, 0),
            ),
            _ => put(&mut img, 81920, &root_fs),
        }
        t.disk("vda", "254:0", &img, 512)
            .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
            .partition("vda", "vda2", "254:2", 2, 73728, 8192, &img)
            .partition("vda", "vda3", "254:3", 3, 81920, n as u64, &img)
            .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../vda1");
        let dm = |name: &str, uuid: String| {
            t.disk("dm-0", "253:0", &root_fs, 512)
                .file("/sys/block/dm-0/dm/name", format!("{name}\n"))
                .file("/sys/block/dm-0/dm/uuid", uuid)
                .file("/sys/block/dm-0/slaves/vda3", "")
                .file("/sys/block/vda/vda3/holders/dm-0", "")
                .symlink(&format!("/dev/mapper/{name}"), "../dm-0");
            (format!("/dev/mapper/{name}"), "253:0".to_string())
        };
        let (dev, devno) = match kind {
            Kind::Luks => {
                t.file("/etc/crypttab", format!("cryptroot UUID={LUKS_UUID}\n"));
                let hex = LUKS_UUID.replace('-', "");
                dm("cryptroot", format!("CRYPT-LUKS2-{hex}-cryptroot\n"))
            }
            Kind::Lvm => dm(
                "vg0-root",
                "LVM-Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUvr00t00aaaabbbbccccddddeeeeffffff\n".into(),
            ),
            Kind::Md => {
                t.disk("md0", "9:0", &root_fs, 512)
                    .file("/sys/block/md0/slaves/vda3", "")
                    .file("/sys/block/vda/vda3/holders/md0", "")
                    .file("/sys/block/md0/md/level", "raid1\n")
                    .file("/sys/block/md0/md/raid_disks", "1\n")
                    .file("/sys/block/md0/md/metadata_version", "1.2\n")
                    .file("/sys/block/md0/md/array_state", "clean\n")
                    .file("/sys/block/md0/md/degraded", "0\n")
                    .file("/sys/block/md0/md/dev-vda3/slot", "0\n")
                    .file("/sys/block/md0/md/dev-vda3/state", "in_sync\n")
                    .file("/run/udev/data/b9:0", "S:md/0\nE:MD_UUID=30313233:34353637:38393a3b:3c3d3e3f\nE:MD_NAME=pclinuxos:0\nE:MD_DEVNAME=0\n");
                ("/dev/md0".to_string(), "9:0".to_string())
            }
            _ => ("/dev/vda3".to_string(), "254:3".to_string()),
        };
        let spec = if dev == "/dev/vda3" {
            format!("UUID={EXT4}")
        } else {
            dev.clone()
        };
        fstab = format!(
            "{head}# /dev/vda3\n{spec} /  ext4 defaults 0 1\n# /dev/vda2\n{swap}# /dev/vda1\nUUID=A99C-C32B /boot/EFI  vfat defaults 0 1\n"
        );
        mountinfo = format!(
            "26 1 {devno} / / rw,relatime shared:1 - ext4 {dev} rw\n27 26 254:1 / /boot/EFI rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022,dmask=0022\n"
        );
    }
    t.file("/sys/block/vda/device/model", "")
        .file("/etc/fstab", fstab)
        .file(
            "/proc/self/mountinfo",
            mountinfo + "40 26 0:5 / /dev rw - devtmpfs devtmpfs rw\n",
        )
        .file(
            "/proc/swaps",
            "Filename\tType\tSize\tUsed\tPriority\n/dev/vda2 partition 4092 0 -2\n",
        );
}

/// efivarfs: the firmware booted FILE (the entry named DESC) on the ESP,
/// with no MOK variable.
fn efivars(t: &Tree, desc: &str, file: &str) {
    use crate::efi::GLOBAL;
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &var("Boot0001"),
            efi_load_option(desc, 1, 2048, 71680, ESP_PART, file),
        )
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0]);
}

/// A `PCLinuxOS` install of KIND: both kernels with their nash images, the
/// `.old` copy of the install's image, /boot/grub2 with drakx's install.sh.
fn pclinuxos(kind: Kind) -> Tree {
    let t = Tree::new(&format!("scn-pclinuxos-{kind:?}"));
    disk(&t, kind);
    let bios = kind == Kind::Bios;
    let (root, kdir) = if bios { (XFS, "") } else { (EXT4, "/boot") };
    let opts = format!(
        "root=UUID={root} ro console=tty0 console=ttyS0,115200n8 splash quiet resume=UUID={SWAP_UUID} noiswmd audit=0 vga=788"
    );
    t.file("/usr/lib/os-release", OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/pclinuxos-release", "PCLinuxOS release 2026 (PCLinuxOS) for x86_64\n")
        .file("/etc/default/grub", format!("GRUB_CMDLINE_LINUX_DEFAULT=\"splash quiet resume=UUID={SWAP_UUID} noiswmd audit=0 vga=788\"\nGRUB_DEFAULT=saved\nGRUB_DISABLE_OS_PROBER=false\nGRUB_DISABLE_SUBMENU=y\nGRUB_DISTRIBUTOR=PCLinuxOS\nGRUB_SAVEDEFAULT=true\nGRUB_TIMEOUT=10\nGRUB_CMDLINE_LINUX=\"console=tty0 console=ttyS0,115200n8\"\n"))
        .file("/boot/grub2/grub.cfg", format!("search --no-floppy --fs-uuid --set=root {EXT4}\nmenuentry 'PCLinuxOS, with Linux {KV}' --class pclinuxos {{\n\tlinux\t{kdir}/vmlinuz-{KV} {opts}\n\tinitrd\t{kdir}/initrd-{KV}.img\n}}\n"))
        .file("/boot/grub2/grubenv", format!("# GRUB Environment Block\n{}", "#".repeat(999)))
        .file(
            "/boot/grub2/install.sh",
            if bios { "grub2-install /dev/vda\n" } else { "grub2-install\n" },
        )
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "pclinuxos\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE={kdir}/vmlinuz-{KV} {opts}\n"))
        .dir("/var/lib/rpm")
        .file("/sbin/mkinitrd", MKINITRD)
        .file("/etc/sysconfig/mkinitrd", "# This file can be used to alter the default behaviour of mkinitrd.\n")
        .file("/etc/sysconfig/installkernel", format!("# -*- Mode: shell-script -*-\nNOLINK=\"\"\nNOENTRY=\"\"\nINITRDOPTS=\"{INITRDOPTS}\"\n"));
    for (v, n) in [(KV_OLD, 10), (KV, 20)] {
        t.file(&format!("/boot/vmlinuz-{v}"), vec![b'k'; n])
            .file(&format!("/boot/initrd-{v}.img"), vec![b'i'; n + 1])
            .file(&format!("/boot/config-{v}"), "")
            .file(&format!("/boot/System.map-{v}"), "")
            .dir(&format!("/lib/modules/{v}/kernel"));
    }
    t.file(&format!("/boot/initrd-{KV_OLD}.img.old"), "live")
        .symlink("/boot/vmlinuz", &format!("vmlinuz-{KV}"))
        .symlink("/boot/initrd.img", &format!("initrd-{KV}.img"))
        .symlink("/boot/config", &format!("config-{KV}"))
        .file("/boot/grub2/i386-pc/boot.img", "x")
        .file("/boot/grub2/i386-pc/core.img", "x");
    if bios {
        t.file("/boot/grub2/i386-pc/normal.mod", "x");
    } else {
        let grubx64 = vec![2u8; 400];
        efivars(&t, "UEFI Misc Device", "\\EFI\\BOOT\\BOOTX64.EFI");
        t.file("/boot/grub2/x86_64-efi/normal.mod", "x")
            .file("/boot/EFI/EFI/pclinuxos/grubx64.efi", &grubx64)
            .file("/boot/EFI/EFI/BOOT/BOOTX64.EFI", &grubx64);
    }
    t
}

const NASH: [(&str, &str); 2] = [(KV_OLD, "#!/bin/nash\n"), (KV, "#!/bin/nash\n")];

/// V's plan, vda going to vdb.
fn plan(v: &Value) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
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

/// KIND's dump and its plan.
fn pclinuxos_plan(kind: Kind) -> (Value, Built) {
    let t = pclinuxos(kind);
    let v = run(&t, true, images(pclinuxos_rpms(false), &NASH));
    let b = plan(&v);
    (v, b)
}

fn boot_stage(b: &Built) -> String {
    b.stage(Stage::Boot).iter().map(Cmd::shell).collect()
}

/// The command that makes kernel K's image again.
fn mkinitrd(k: &str) -> String {
    format!(
        "chroot /mnt/bko-target sh -c {} sh {k}\n",
        shell_quote(MKINITRD_ONE)
    )
}

/// Both kernels made again, once each, the older first, and by nothing
/// else; after it GRUB's step, at G.
fn check_mkinitrd(bt: &str, g: usize) {
    let (a, b) = (
        bt.find(&mkinitrd(KV_OLD)).expect(bt),
        bt.find(&mkinitrd(KV)).expect(bt),
    );
    assert!(a < b && b < g, "{bt}");
    assert_eq!(bt.matches("mkinitrd -f ").count(), 2, "{bt}");
    for not in [
        "update-initramfs",
        "dracut",
        "grub-install",
        "bootloader-config",
        "--with nvme ",
    ] {
        assert!(!bt.contains(not), "{not}: {bt}");
    }
}

/// The dump's side, every layout: supported by its ID; rpm's packages;
/// mkinitrd-rh with its evidence; both kernels with their initrd-K.img, the
/// `.old` copy no kernel's.
fn check_dump(v: &Value, kind: Kind) {
    assert_eq!(
        (s(v, &["os", "id"]), s(v, &["os", "version_id"])),
        ("pclinuxos", "2026")
    );
    for (p, ver) in [
        ("nash", "6.0.93-29pclos2026"),
        ("mkinitrd", "6.0.93-29pclos2026"),
        ("bootloader-utils", "1.16-4pclos2023"),
        ("grub2", "2.14-4pclos2026"),
        ("grub2-efi", "2.14-4pclos2026"),
    ] {
        assert_eq!(s(v, &["boot", "packages", p]), ver, "{p}");
    }
    // Names other guests have aren't recorded for their sake.
    for p in ["dnf", "drakxtools-backend"] {
        assert_eq!(v.at(&["boot", "packages", p]), None, "{p}");
    }
    assert_eq!(s(v, &["boot", "grub", "dir"]), "/boot/grub2");
    let i = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(i, &["generator"]), "mkinitrd-rh");
    assert_eq!(s(i, &["mkinitrd_rh", "script"]), "/sbin/mkinitrd");
    assert_eq!(s(i, &["mkinitrd_rh", "initrdopts"]), INITRDOPTS);
    assert_eq!(
        v.at(&["boot", "initramfs", "update_initramfs"]),
        None,
        "{}",
        i.compact()
    );
    let made: Vec<(&str, &str)> = arr(i, &["mkinitrd_rh", "images"])
        .iter()
        .map(|x| (s(x, &["kernel"]), s(x, &["made_by"])))
        .collect();
    assert_eq!(made, [(KV_OLD, "nash"), (KV, "nash")]);
    let why: Vec<&str> = arr(i, &["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        why.contains(&"/etc/sysconfig/mkinitrd sets nothing")
            && why.contains(&"/boot/initrd-6.18.65-pclos1.img has a nash init: mkinitrd made it")
            && !why.iter().any(|w| w.contains("dracut")),
        "{why:?}"
    );
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    if kind == Kind::Bios {
        assert_eq!(s(v, &["firmware", "mode"]), "bios");
        assert_eq!(s(l, &["package"]), "grub2");
    } else {
        assert_eq!(s(v, &["firmware", "mode"]), "uefi");
        assert_eq!(s(l, &["package"]), "grub2-efi");
        let esp = v.at(&["boot", "esps", "0"]).unwrap();
        assert_eq!(
            (s(esp, &["device"]), s(esp, &["mounted_at"])),
            ("vda1", "/boot/EFI")
        );
    }
    let kernels: Vec<(&str, Option<u64>, bool)> = arr(v, &["boot", "kernels", "installed"])
        .iter()
        .map(|x| {
            (
                s(x, &["version"]),
                x.get("initrd_bytes").and_then(Value::as_u64),
                x.get("running") == Some(&Value::Bool(true)),
            )
        })
        .collect();
    assert_eq!(
        kernels,
        [(KV_OLD, Some(11), false), (KV, Some(21), true)],
        "{}",
        v.at(&["boot", "kernels"]).unwrap().compact()
    );
    let old: Vec<&str> = arr(v, &["boot", "kernels", "old_copies"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(old, [format!("initrd-{KV_OLD}.img.old")]);
    assert!(arr(v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// UEFI, the Automated layout (the pclinuxos guest): each kernel's image
/// made again by mkinitrd, EFI/pclinuxos/grubx64.efi written again by
/// grub2-install (never Fedora's keep-the-ESP arm), the fallback copy the
/// source booted through renewed, grub.cfg remade.  install.sh (plain
/// grub2-install) isn't touched; the `.old` copy comes back as it was.
#[test]
fn pclinuxos_uefi() {
    let (v, b) = pclinuxos_plan(Kind::Uefi);
    check_dump(&v, Kind::Uefi);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    let g = bt.find("chroot /mnt/bko-target grub2-install --target=x86_64-efi --efi-directory=/boot/EFI --bootloader-id=pclinuxos --no-nvram\n").expect(&bt);
    check_mkinitrd(&bt, g);
    let cp = bt
        .find("cp /mnt/bko-target/boot/EFI/EFI/pclinuxos/grubx64.efi /mnt/bko-target/boot/EFI/EFI/BOOT/BOOTX64.EFI\n")
        .expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n")
        .expect(&bt);
    assert!(g < cp && cp < cfg, "{bt}");
    // os-prober off by a true this tree has: /bin isn't a link to usr/bin.
    let off = bt.find("f=/mnt/bko-target/usr/bin/true; [ -e \"$f\" ] || f=/mnt/bko-target/bin/true; mount --bind \"$f\" /mnt/bko-target/usr/bin/os-prober; }").expect(&bt);
    assert!(cp < off && off < cfg, "{bt}");
    assert_eq!(bt.matches("grub2-install").count(), 1, "{bt}");
    for not in ["i386-pc", "install.sh", ".old", "initramfs-"] {
        assert!(!bt.contains(not), "{not}: {bt}");
    }
    let notes = b.notes.join("\n");
    assert!(
        notes.contains("PCLinuxOS: GRUB 2 without shim, so grub2-install writes EFI/pclinuxos/grubx64.efi again"),
        "{notes}"
    );
    assert!(
        notes.contains(&format!(
            "bootloader-config's .old copies in /boot (initrd-{KV_OLD}.img.old) came back as they were"
        )),
        "{notes}"
    );
    // It has no NVRAM entry of its own, and no note says one is made.
    assert!(
        !bt.contains("--label pclinuxos") && !notes.contains("efibootmgr"),
        "{notes}"
    );
    assert!(!notes.contains("through shim"), "{notes}");

    // The A100's install, whose own NVRAM entry booted it: made again.
    let t = pclinuxos(Kind::Uefi);
    efivars(&t, "pclinuxos", "\\EFI\\pclinuxos\\grubx64.efi");
    std::fs::remove_file(t.p("/boot/EFI/EFI/BOOT/BOOTX64.EFI")).unwrap();
    let v = run(&t, true, images(pclinuxos_rpms(false), &NASH));
    let b = plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    assert!(
        bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label pclinuxos --loader '\\EFI\\pclinuxos\\grubx64.efi'\n")
            && bt.contains("--bootloader-id=pclinuxos --no-nvram\n")
            && !bt.contains("BOOTX64.EFI"),
        "{bt}"
    );

    // --removable: grub2-install has no --force-extra-removable (Debian's),
    // so its image is copied to the fallback path.
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) =
        crate::load::parse_args(&["l.json".to_string(), "--removable".to_string()])
    else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Default::default()
        },
    );
    let bt = boot_stage(&b);
    assert!(
        bt.contains("--bootloader-id=pclinuxos --no-nvram\n")
            && bt.contains("cp /mnt/bko-target/boot/EFI/EFI/pclinuxos/grubx64.efi /mnt/bko-target/boot/EFI/EFI/BOOT/BOOTX64.EFI"),
        "{bt}"
    );
}

/// The guard is the os.id, whatever `via_shim` says: a `PCLinuxOS` that
/// booted through somebody's shim still gets its own GRUB again, with a
/// note that it is unsigned.
#[test]
fn pclinuxos_through_a_shim_of_the_owners() {
    let t = pclinuxos(Kind::Uefi);
    efivars(&t, "pclinuxos", "\\EFI\\pclinuxos\\shimx64.efi");
    t.file("/boot/EFI/EFI/pclinuxos/shimx64.efi", vec![1u8; 300]);
    let v = run(&t, true, images(pclinuxos_rpms(false), &NASH));
    assert_eq!(
        v.at(&["boot", "loader", "via_shim"]),
        Some(&Value::Bool(true))
    );
    let b = plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        boot_stage(&b).contains("grub2-install --target=x86_64-efi "),
        "{}",
        boot_stage(&b)
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("booted through shim") && n.contains("unsigned")),
        "{:?}",
        b.notes
    );
}

/// BIOS on an MBR, a separate ext4 /boot and an XFS root (the pclinuxos-bios
/// guest): grub2-install onto the disk whose MBR held GRUB, install.sh made
/// to name that disk as Mageia's is, and `grub2` as the loader's package.
#[test]
fn pclinuxos_bios() {
    let (v, b) = pclinuxos_plan(Kind::Bios);
    check_dump(&v, Kind::Bios);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    let g = bt
        .find("chroot /mnt/bko-target grub2-install --target=i386-pc /dev/vdb\n")
        .expect(&bt);
    check_mkinitrd(&bt, g);
    let sh = bt.find("/mnt/bko-target/boot/grub2/install.sh").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n")
        .expect(&bt);
    assert!(g < sh && sh < cfg, "{bt}");
    assert!(
        !bt.contains("efibootmgr") && !bt.contains("x86_64-efi"),
        "{bt}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("PCLinuxOS: /boot/grub2/install.sh") && n.contains("/dev/vdb")),
        "{:?}",
        b.notes
    );
    // Mageia's script (its run is mageia.rs's), naming the disk GRUB is on
    // by its by-id link.
    let cmd = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.iter().any(|a| a.contains("/boot/grub2/install.sh")))
        .unwrap();
    assert!(
        cmd.argv[2].contains("d=/dev/vdb;")
            && cmd.argv[2].contains("b=/dev/disk/by-id;")
            && cmd
                .why
                .as_deref()
                .is_some_and(|w| w.starts_with("PCLinuxOS: ") && w.contains("grub2's updates run")),
        "{cmd:?}"
    );
}

/// The pclinuxos-bios guest's XFS, made by xfsprogs 7.2.1 with metadir, on a
/// rescue system whose kernel hasn't it (the Debian 13 rescuer's 6.12,
/// "What PC6 ran"): the plan is refused, and a writing run with it, before
/// anything is written, where load used to format the disk and then fail to
/// mount it.  Not on a kernel that has it, nor with / made ext4.
#[test]
fn pclinuxos_bios_xfs_metadir_on_an_older_rescue_kernel() {
    use crate::load::{Parsed, parse_args, run as load_run};
    use crate::sys::Sys;
    let t = pclinuxos(Kind::Bios);
    // exchange, parent and metadir beside the sample's features, as the
    // guest's superblock has them; and the samples' sizes (1 GiB, and 64 MiB
    // of ext4), which are more than their partitions, made to fit.
    let patch = |dev: &str, at: usize, bytes: &[u8]| {
        let mut b = std::fs::read(t.p(dev)).unwrap();
        b[at..at + bytes.len()].copy_from_slice(bytes);
        t.file(dev, b);
    };
    for (dev, at) in [("/dev/vda3", 0), ("/dev/vda", 75776 * 512)] {
        patch(dev, at + 216, &0x1ebu32.to_be_bytes());
        patch(dev, at + 8, &16000u64.to_be_bytes());
        // One allocation group, no bigger than that, and its log in it.
        patch(dev, at + 84, &16000u32.to_be_bytes());
        patch(dev, at + 96, &2048u32.to_be_bytes());
    }
    for (dev, at) in [("/dev/vda1", 0), ("/dev/vda", 2048 * 512)] {
        patch(dev, at + 1024 + 4, &8192u32.to_le_bytes());
    }
    let v = run(&t, true, images(pclinuxos_rpms(false), &NASH));
    let text = v.pretty();
    assert!(text.contains("\"metadir\""), "{text}");

    // The rescue system: a blank vdb as big as the source's, its tools.
    let rescue = Tree::new("scn-pclos-rescue");
    rescue
        .disk("vdb", "253:16", &[], 512)
        .file("/sys/block/vdb/size", "204800\n")
        .file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
        .file("/proc/filesystems", "nodev\ttmpfs\n\text4\n\txfs\n");
    for p in [
        "wipefs", "dd", "sfdisk", "udevadm", "mke2fs", "tune2fs", "mkfs.xfs", "mkswap", "mkdir",
        "mount", "umount", "chroot", "cp", "sh", "bash",
    ] {
        rescue.file(&format!("/usr/sbin/{p}"), "");
    }
    rescue.bko_holt();
    // What the trial answers on each kernel: `with` is every command it
    // was asked, the trial's script among them.
    struct Answer(&'static str, std::rc::Rc<std::cell::RefCell<Vec<String>>>);
    impl crate::sys::Runner for Answer {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            self.1
                .borrow_mut()
                .push(format!("{prog} {}", args.join(" ")));
            (prog == "unshare").then(|| self.0.to_string())
        }
    }
    let load = |kernel: &str, said: &'static str, extra: &[&str]| {
        rescue.file("/proc/sys/kernel/osrelease", format!("{kernel}\n"));
        let calls = std::rc::Rc::default();
        let here = Sys::new(
            rescue.root(),
            Box::new(Answer(said, std::rc::Rc::clone(&calls))),
            true,
        );
        let mut args = vec!["l.json".to_string(), "--map".into(), "vda=vdb".into()];
        args.extend(extra.iter().map(ToString::to_string));
        let Ok(Parsed::Run(o)) = parse_args(&args) else {
            unreachable!()
        };
        let (code, out, err) = load_run(&o, &text, &here);
        let tried: Vec<String> = calls
            .borrow()
            .iter()
            .filter(|c| c.starts_with("unshare "))
            .cloned()
            .collect();
        (code, out, err, tried)
    };
    const OLD: &str = "6.12.118+deb13-amd64";
    const REFUSED: &str = "/dev/vdb3 (xfs, mounted at /): this system's kernel (6.12.118+deb13-amd64) can't mount xfs with metadir, which the source's has";
    let cannot = "full mount\n1 ok\nagain mount\n";
    let (code, out, _, tried) = load(OLD, cannot, &[]);
    assert_eq!(code, crate::load::EXIT_PLAN_PROBLEMS, "{out}");
    assert!(out.contains(&format!("\n#   - {REFUSED}")), "{out}");
    assert!(
        out.contains("start a rescue system with Linux 6.13 or newer\n"),
        "{out}"
    );
    assert_eq!(tried.len(), 1, "{tried:?}");
    assert!(
        tried[0].contains(",metadir=1 ") && tried[0].contains(",metadir=0 "),
        "{}",
        tried[0]
    );
    // The trial touches no disk: not the target's name, nor the source's
    // UUID.
    assert!(
        !tried[0].contains("/dev/vd") && !tried[0].contains(XFS),
        "{}",
        tried[0]
    );
    // A writing stage refuses the same.
    for stages in [["--only", "partition"], ["--through", "mount"]] {
        let (code, out, err, _) = load(OLD, cannot, &stages);
        assert_eq!(code, crate::load::EXIT_PLAN_PROBLEMS);
        assert!(
            err.contains(REFUSED) && err.contains("nothing was written"),
            "{err}"
        );
        assert!(!out.contains("wipefs"), "{out}");
    }
    // A vendor's 6.12 with metadir backported, and a kernel that has it by
    // its version (which tries nothing): the same plan, and no problem.
    let (code, backported, _, tried) = load(OLD, "full ok\n", &[]);
    assert_eq!((code, tried.len()), (0, 1), "{backported}");
    let (code, new, _, tried) = load("6.18.65", "", &[]);
    assert_eq!((code, tried.len()), (0, 0), "{new}");
    assert_eq!(new, backported);
    assert!(!new.contains("kernel can"), "{new}");
    // Not told: a note, and no problem.
    let (code, out, _, _) = load(OLD, "full mount\n1 mount\n", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("#   - /dev/vdb3 (xfs, mounted at /): whether this system's kernel (6.12.118+deb13-amd64) can mount xfs with metadir wasn't checked: "),
        "{out}"
    );
    // --reformat: what's made is ext4, and the source's XFS isn't.
    let (_, out, _, tried) = load(OLD, cannot, &["--reformat", "/=ext4"]);
    assert!(
        tried.is_empty() && !out.contains("metadir") && out.contains("mke2fs -F -q -t ext4"),
        "{out}"
    );
}

/// dracut installed beside mkinitrd (it's in `PCLinuxOS`'s repository): the
/// images say which tool made them, and bko-holt goes by the one that boots.
#[test]
fn pclinuxos_with_dracut_beside_mkinitrd() {
    let lsinitrd =
        "Image: /boot/initrd: 30M\n========\nVersion: dracut-112\n\ndracut modules:\nbase\n";
    let of = |runner: FakeRunner| -> (Value, Built) {
        let v = run(&pclinuxos(Kind::Uefi), true, runner);
        let b = plan(&v);
        (v, b)
    };
    let generator = |v: &Value| s(v, &["boot", "initramfs", "generator"]).to_string();
    let evidence = |v: &Value| -> String {
        arr(v, &["boot", "initramfs", "evidence"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    };
    // nash images: mkinitrd's, though dracut is installed.
    let (v, b) = of(images(pclinuxos_rpms(true), &NASH));
    assert_eq!(generator(&v), "mkinitrd-rh");
    assert!(
        evidence(&v).contains("dracut is installed too; the images that boot are mkinitrd's"),
        "{}",
        evidence(&v)
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    check_mkinitrd(&bt, bt.find("grub2-install").expect(&bt));
    // An owner who switched to dracut: each of its images made again by
    // dracut under the name GRUB boots it by, not as initramfs-K.img.
    let dracut_one = |k: &str| {
        format!(
            "chroot /mnt/bko-target sh -c {} sh {k} /boot/initrd-{k}.img\n",
            shell_quote(crate::load::commands::DRACUT_ONE_IMAGE)
        )
    };
    let (v, b) = of(
        images(pclinuxos_rpms(true), &[(KV_OLD, ""), (KV, "#!/bin/sh\n")])
            .with(&format!("lsinitrd /boot/initrd-{KV_OLD}.img"), lsinitrd)
            .with(&format!("lsinitrd /boot/initrd-{KV}.img"), lsinitrd),
    );
    assert_eq!(generator(&v), "dracut");
    assert!(
        evidence(&v).contains("the images it made are the ones that boot"),
        "{}",
        evidence(&v)
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    let (x, y) = (
        bt.find(&dracut_one(KV_OLD)).expect(&bt),
        bt.find(&dracut_one(KV)).expect(&bt),
    );
    assert!(x < y && y < bt.find("grub2-install").expect(&bt), "{bt}");
    assert!(
        !bt.contains("initramfs-") && !bt.contains("mkinitrd") && !bt.contains("--kver"),
        "{bt}"
    );
    // A source with a crypttab: the same commands, with the script that
    // keeps the restored images' lines (docs/design/centos.md).
    let mut tab = v.clone();
    tab.at_mut(&["storage"])
        .unwrap()
        .put("crypttab", super::crypttab_swap());
    assert_eq!(super::dracut_warns(&b), [false, false]);
    let b = plan(&tab);
    assert_eq!(super::dracut_warns(&b), [true, true]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(
        boot_stage(&b),
        bt.replace(
            &shell_quote(crate::load::commands::DRACUT_ONE_IMAGE),
            &shell_quote(crate::load::commands::DRACUT_ONE_IMAGE_TAB)
        )
    );
    assert_ne!(boot_stage(&b), bt);
    // The running kernel's is dracut's, the older's mkinitrd's: that one
    // stays.
    let (v, b) = of(images(
        pclinuxos_rpms(true),
        &[(KV_OLD, "#!/bin/nash\n"), (KV, "#!/bin/sh\n")],
    )
    .with(&format!("lsinitrd /boot/initrd-{KV}.img"), lsinitrd));
    assert_eq!(generator(&v), "dracut");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    assert!(
        bt.contains(&dracut_one(KV)) && !bt.contains(&dracut_one(KV_OLD)),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| *n
            == format!(
                "dracut: kernel {KV_OLD} has an image mkinitrd made; its restored image stays"
            )),
        "{:?}",
        b.notes
    );
    // No modules for any of them: nothing to make, so a problem.
    let mut gone = v.clone();
    super::set_at(
        &mut gone,
        &["boot", "kernels", "installed"],
        Value::Arr(vec![]),
    );
    assert!(
        plan(&gone)
            .problems
            .iter()
            .any(|p| p.starts_with("dracut: no kernel in /boot has an initrd-K.img")),
    );
    // One of each: the running kernel's decides, and the other's stays.
    let (v, b) = of(
        images(pclinuxos_rpms(true), &[(KV_OLD, ""), (KV, "#!/bin/nash\n")])
            .with(&format!("lsinitrd /boot/initrd-{KV_OLD}.img"), lsinitrd),
    );
    assert_eq!(generator(&v), "mkinitrd-rh");
    let bt = boot_stage(&b);
    assert!(
        bt.contains(&mkinitrd(KV)) && !bt.contains(&mkinitrd(KV_OLD)),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| *n
            == format!(
                "mkinitrd: kernel {KV_OLD} has an image dracut made; its restored image stays"
            )),
        "{:?}",
        b.notes
    );
    // None could be read (no gzip or cpio): mkinitrd, which a kernel update
    // runs.
    let (v, b) = of(pclinuxos_rpms(true));
    assert_eq!(generator(&v), "mkinitrd-rh");
    let bt = boot_stage(&b);
    check_mkinitrd(&bt, bt.find("grub2-install").expect(&bt));
    // Images nobody here made, or no modules: nothing to make, so a problem.
    let (_, b) = of(images(
        pclinuxos_rpms(false),
        &[(KV_OLD, "#!/bin/sh\n"), (KV, "#!/bin/sh\n")],
    ));
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("mkinitrd: no kernel in /boot has an initrd-K.img")),
        "{:?}",
        b.problems
    );
}

/// A package `mkinitrd` whose /sbin/mkinitrd isn't Red Hat's script (a link
/// to dracut's, Slackware's program) isn't this generator: dracut if it's
/// installed, else none, which is a plan problem and not Debian's
/// update-initramfs run on an RPM system.
#[test]
fn rpm_tree_with_no_generator() {
    let t = pclinuxos(Kind::Uefi);
    t.file("/sbin/mkinitrd", "#!/bin/sh\nexec dracut \"$@\"\n");
    let v = run(&t, true, images(pclinuxos_rpms(false), &NASH));
    assert_eq!(
        v.at(&["boot", "initramfs", "generator"]),
        Some(&Value::Null)
    );
    let b = plan(&v);
    let why = "no initramfs generator bko-holt load knows (the dump found none), and the source has no update-initramfs: the initramfs can't be made again, so the restored images would stay as the source's";
    assert_eq!(b.problems, [why]);
    let all = plan_text(&b);
    assert!(
        !all.contains("update-initramfs") && !all.contains("mkinitrd -f"),
        "{all}"
    );
    let v = run(&t, true, images(pclinuxos_rpms(true), &NASH));
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    // A system with an update-initramfs of its own, and no generator
    // bko-holt knows, still gets it.
    t.file("/usr/sbin/update-initramfs", "#!/bin/sh\n");
    let v = run(&t, true, images(pclinuxos_rpms(false), &NASH));
    assert_eq!(
        v.at(&["boot", "initramfs", "update_initramfs"]),
        Some(&Value::Bool(true))
    );
    let b = plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        boot_stage(&b).contains("chroot /mnt/bko-target update-initramfs -u -k all\n"),
        "{}",
        boot_stage(&b)
    );
}

/// / on LUKS, LVM or md, which the installer doesn't make: refused by name,
/// with no mkinitrd planned (decision 3).
#[test]
fn pclinuxos_root_on_luks_lvm_or_md_is_refused() {
    for (kind, what) in [
        (Kind::Luks, "LUKS"),
        (Kind::Lvm, "LVM"),
        (Kind::Md, "md RAID"),
    ] {
        let (v, b) = pclinuxos_plan(kind);
        assert_eq!(
            s(&v, &["boot", "initramfs", "generator"]),
            "mkinitrd-rh",
            "{what}"
        );
        let want = format!(
            "PCLinuxOS's root is on {what}; bko-holt has no tested way to rebuild a mkinitrd (nash) image that opens it, so it won't restore this machine"
        );
        assert!(b.problems.contains(&want), "{what}: {:?}", b.problems);
        assert!(!plan_text(&b).contains("mkinitrd -f"), "{what}");
    }
    // Not for LVM (or md) under anything else, which rc.sysinit brings up:
    // / on a plain partition beside it.
    let (mut v, _) = pclinuxos_plan(Kind::Lvm);
    let mut fstab = arr(&v, &["storage", "fstab"]).to_vec();
    for e in &mut fstab {
        if e.get("file").and_then(Value::as_str) == Some("/") {
            super::set_at(e, &["resolves_to"], "vda2".into());
        }
    }
    super::set_at(&mut v, &["storage", "fstab"], Value::Arr(fstab));
    assert!(
        !plan(&v)
            .problems
            .iter()
            .any(|p| p.starts_with("PCLinuxOS's root is on")),
    );
}

/// A Fedora 44 install on the same disk: GRUB 2 in /boot/grub2 with shim on
/// the ESP, dracut's images; the firmware's entry boots FILE.
fn fedora(file: &str, mok: bool) -> (Value, Built) {
    let v = run(
        &fedora_tree(file, mok),
        true,
        rpms(&[
            ("dracut", "108-5.fc44", "x86_64"),
            ("grub2-efi-x64", "2.12-40.fc44", "x86_64"),
            ("shim-x64", "16.1-5", "x86_64"),
        ]),
    );
    let b = plan(&v);
    (v, b)
}

fn fedora_tree(file: &str, mok: bool) -> Tree {
    let t = Tree::new("scn-fedora-beside-pclinuxos");
    disk(&t, Kind::Uefi);
    efivars(&t, "Fedora", file);
    if mok {
        t.file(
            &format!("/sys/firmware/efi/efivars/MokListRT-{}", crate::efi::SHIM),
            [6u8, 0, 0, 0, 1],
        );
    }
    let k = "7.1.5-200.fc44.x86_64";
    t.file("/etc/os-release", "NAME=\"Fedora Linux\"\nVERSION=\"44 (Workstation Edition)\"\nID=fedora\nVERSION_ID=44\nPRETTY_NAME=\"Fedora Linux 44 (Workstation Edition)\"\n")
        .file("/etc/default/grub", "GRUB_TIMEOUT=5\nGRUB_ENABLE_BLSCFG=true\n")
        .file("/boot/grub2/grub.cfg", format!("search --no-floppy --fs-uuid --set=root {EXT4}\n"))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} root=UUID={EXT4} ro\n"))
        .dir("/var/lib/rpm")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initramfs-{k}.img"), "i")
        .dir(&format!("/lib/modules/{k}/kernel"))
        .file("/boot/EFI/EFI/fedora/shimx64.efi", vec![1u8; 300])
        .file("/boot/EFI/EFI/fedora/grubx64.efi", vec![2u8; 400]);
    t
}

/// rpm gives no list (audit gap-silent-dump-2): the dump says so and lists
/// nothing, rather than an empty list; the generator is found by its program,
/// and the plan is the same, also of such a dump without `package_db`: no
/// list isn't another package manager's.  With no program either, load
/// refuses and names the cause.
#[test]
fn fedora_whose_rpm_gives_no_list() {
    let file = "\\EFI\\fedora\\shimx64.efi";
    let (_, listed) = fedora(file, true);
    let warned = |v: &Value| v.get("warnings").map(Value::compact).unwrap_or_default();
    let t = fedora_tree(file, true);
    t.file("/usr/bin/dracut", "#!/usr/bin/bash\n");
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(v.at(&["boot", "packages"]), None);
    assert_eq!(s(&v, &["boot", "packages_error"]), "`rpm -qa` failed");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    let w = warned(&v);
    assert!(
        w.contains("`rpm -qa` failed: the package list isn't recorded"),
        "{w}"
    );
    assert!(!w.contains("load refuses"), "{w}");
    let without_db = |v: &Value| {
        let mut v = v.clone();
        if let Some(Value::Obj(o)) = v.at_mut(&["boot"]) {
            o.retain(|(k, _)| k != "package_db");
        }
        v
    };
    for v in [&v, &without_db(&v)] {
        let b = plan(v);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(boot_stage(&b), boot_stage(&listed));
    }

    let v = run(&fedora_tree(file, true), true, FakeRunner::default());
    let w = warned(&v);
    assert!(w.contains("bko-holt load refuses this dump"), "{w}");
    for v in [&v, &without_db(&v)] {
        let b = plan(v);
        assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
        assert!(
            b.problems[0].contains("(the dump couldn't read the package list: `rpm -qa` failed)"),
            "{:?}",
            b.problems
        );
    }
}

/// `NixOS` with a database rpm left when it was used as a tool: no word of
/// rpm, and the empty list as without one; load asks for no generator there.
#[test]
fn nixos_with_a_stray_rpm_database() {
    let t = fedora_tree("\\EFI\\fedora\\shimx64.efi", true);
    t.file(
        "/etc/os-release",
        "ID=nixos\nNAME=NixOS\nVERSION_ID=\"26.05\"\nPRETTY_NAME=\"NixOS 26.05 (Yarara)\"\n",
    );
    let v = run(&t, true, FakeRunner::default());
    let w = v.get("warnings").map(Value::compact).unwrap_or_default();
    assert!(!w.contains("rpm") && !w.contains("load refuses"), "{w}");
    assert_eq!(v.at(&["boot", "packages_error"]), None);
    assert_eq!(
        v.at(&["boot", "packages"]).map(Value::compact).as_deref(),
        Some("{}")
    );
    let b = plan(&v);
    assert!(
        !b.problems.iter().any(|p| p.contains("initramfs generator")),
        "{:?}",
        b.problems
    );
}

/// An older dump's empty list, whose rpm had failed: dracut on Fedora, with a
/// note and the same boot stage (the user, 2026-12-22); refused as ever on
/// `PCLinuxOS`, whose own tool is another.
#[test]
fn older_dump_with_an_empty_package_list() {
    let old = |mut v: Value| {
        let boot = v.at_mut(&["boot"]).unwrap();
        // An older dump doesn't say which database its list came from.
        if let Value::Obj(o) = &mut *boot {
            o.retain(|(k, _)| k != "package_db");
        }
        boot.put("packages", crate::json::Obj::new());
        boot.at_mut(&["initramfs"])
            .unwrap()
            .put("generator", Value::Null);
        v
    };
    let (v, listed) = fedora("\\EFI\\fedora\\shimx64.efi", true);
    let b = plan(&old(v.clone()));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(boot_stage(&b), boot_stage(&listed));
    let note = "the backup's package list is empty";
    assert_eq!(b.notes.iter().filter(|n| n.contains(note)).count(), 1);
    assert!(!listed.notes.iter().any(|n| n.contains(note)));
    // A list that has packages, and no generator among them: refused.
    let mut other = old(v);
    let list = other.at_mut(&["boot", "packages"]).unwrap();
    list.put("grub2-efi-x64", "2.12");
    assert_eq!(plan(&other).problems.len(), 1);

    let (v, _) = pclinuxos_plan(Kind::Uefi);
    let b = plan(&old(v));
    assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
    assert!(
        b.problems[0].contains("(the dump's package list is empty)"),
        "{:?}",
        b.problems
    );
}

/// `PCLinuxOS` with no list from rpm: its mkinitrd is known by the script's
/// text, before dracut, which is there too.
#[test]
fn pclinuxos_whose_rpm_gives_no_list() {
    let (_, listed) = pclinuxos_plan(Kind::Uefi);
    let t = pclinuxos(Kind::Uefi);
    t.file("/usr/bin/dracut", "#!/bin/bash\n");
    let v = run(&t, true, images(FakeRunner::default(), &NASH));
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitrd-rh");
    assert_eq!(v.at(&["boot", "packages"]), None);
    let b = plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(boot_stage(&b), boot_stage(&listed));
}

/// Fedora stays in the arm `PCLinuxOS` leaves, through shim and not: a
/// firmware entry that boots grubx64.efi itself (no MOK variable, so
/// `via_shim` is false) keeps the restored ESP's images too, as Fedora's
/// grub2-install refuses EFI.  The boot entry's file apart, the plans are
/// the same.
#[test]
fn fedora_is_untouched_whatever_it_booted() {
    let (shim, grub) = (
        fedora("\\EFI\\fedora\\shimx64.efi", true),
        fedora("\\EFI\\fedora\\grubx64.efi", false),
    );
    for ((v, b), via) in [(&shim, true), (&grub, false)] {
        assert_eq!(
            v.at(&["boot", "loader", "via_shim"]),
            Some(&Value::Bool(via))
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let bt = boot_stage(b);
        assert!(
            !bt.contains("grub2-install")
                && !bt.contains("mkinitrd")
                && bt.contains("grub2-mkconfig -o /boot/grub2/grub.cfg\n")
                && bt.contains(&shell_quote(crate::load::commands::DRACUT_EACH_KERNEL)),
            "{bt}"
        );
        assert!(
            b.notes.iter().any(|n| n == "UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE): the ESP's shim and GRUB are the restored ones; only grub.cfg is remade"),
            "{:?}",
            b.notes
        );
    }
    assert_eq!(
        plan_text(&shim.1).replace("shimx64.efi", "grubx64.efi"),
        plan_text(&grub.1)
    );
}

/// The same on fedora44-uefi's own dump (the corpus): its plan with
/// `via_shim` made false is its plan.
#[test]
fn fedora_corpus_plan_without_via_shim() {
    let src = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/fedora44-uefi/src.json"
    );
    let v = crate::json::parse(&std::fs::read_to_string(src).unwrap()).unwrap();
    let mut direct = v.clone();
    super::set_at(
        &mut direct,
        &["boot", "loader", "via_shim"],
        Value::Bool(false),
    );
    let (a, b) = (plan(&v), plan(&direct));
    assert_eq!(plan_text(&a), plan_text(&b));
    assert_eq!((&a.notes, &a.problems), (&b.notes, &b.problems));
    assert!(!boot_stage(&b).contains("grub2-install"));
}

/// `MKINITRD_ONE` run by sh over T as the chroot's /, after MKINITRD, which
/// defines mkinitrd (and mount and umount, else no-ops): its exit and what
/// it printed.
fn run_mkinitrd_one(t: &Tree, k: &str, mkinitrd: &str) -> (Option<i32>, String) {
    let mut script = MKINITRD_ONE.to_string();
    for p in [
        "/lib/modules/$k",
        "/etc/sysconfig/installkernel",
        "/usr/lib/kbd/",
        "/tmp/.delete.map",
        "/etc/blkid",
    ] {
        assert!(script.contains(p), "{p}");
        script = script.replace(p, &format!("{}{p}", t.root().display()));
    }
    let o = std::process::Command::new("sh")
        .args([
            "-c",
            &format!("mount() {{ :; }}\numount() {{ :; }}\n{mkinitrd}\n{script}"),
            "sh",
            k,
        ])
        .output()
        .unwrap();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
    )
}

/// `MKINITRD_ONE`, run by sh over a fake tree: INITRDOPTS from installkernel
/// last, word by word; none without the file; a kernel without modules left
/// alone; mkinitrd's failure the script's.
#[test]
fn mkinitrd_one_runs() {
    let t = Tree::new("scn-mkinitrd-one");
    t.dir(&format!("/lib/modules/{KV}/kernel"))
        .dir("/lib/modules/6.1-gone");
    let run_one =
        |k: &str, body: &str| run_mkinitrd_one(&t, k, &format!("mkinitrd() {{ {body}; }}"));
    let args = "printf '%s\\n' \"$#:$*\"";
    assert_eq!(
        run_one(KV, args),
        (Some(0), format!("3:-f /boot/initrd-{KV}.img {KV}\n"))
    );
    t.file(
        "/etc/sysconfig/installkernel",
        "NOLINK=\"\"\nINITRDOPTS=\"--with nvmet --with nvmem_core\"\n",
    );
    assert_eq!(
        run_one(KV, args),
        (
            Some(0),
            format!("7:-f /boot/initrd-{KV}.img {KV} --with nvmet --with nvmem_core\n")
        )
    );
    assert_eq!(
        run_one("6.1-gone", args),
        (
            Some(0),
            "kernel 6.1-gone has no modules: its restored /boot/initrd-6.1-gone.img stays\n".into()
        )
    );
    assert_eq!(run_one(KV, "return 4").0, Some(4));
}

/// `MKINITRD_ONE` leaves what is outside /boot as it was: mkinitrd 6.0.93
/// unpacks delete.map.gz in its place and removes delete.map, and what it
/// runs writes the blkid cache anew.
#[test]
fn mkinitrd_one_keeps_the_tree() {
    use std::os::unix::fs::MetadataExt;
    let t = Tree::new("scn-mkinitrd-one-keeps");
    let dir = "/usr/lib/kbd/keymaps/i386/include";
    let tab = "/etc/blkid/blkid.tab";
    t.dir(&format!("/lib/modules/{KV}/kernel"))
        .dir("/tmp")
        .file(&format!("{dir}/delete.map.gz"), "gz")
        .file(tab, "the source's\n");
    let root = t.root().display().to_string();
    // A tmpfs over a directory, and what mkinitrd does (gzip doesn't write
    // over a file), failing in the end or not.
    let fakes = |rc: i32| {
        format!(
            "mount() {{ [ \"$*\" = '-n -t tmpfs tmpfs {root}/etc/blkid' ] && mv {root}/etc/blkid {root}/under && mkdir {root}/etc/blkid; }}
umount() {{ [ \"$*\" = '-n {root}/etc/blkid' ] && rm -r {root}/etc/blkid && mv {root}/under {root}/etc/blkid; }}
mkinitrd() {{ d={root}{dir}; [ ! -e $d/delete.map ] || return 9; echo shipped > $d/delete.map; rm -f $d/delete.map; echo /dev/vdb3 > {root}{tab}.new; mv {root}{tab}.new {root}{tab}; return {rc}; }}"
        )
    };
    let set = |f: &str| {
        assert!(
            std::process::Command::new("touch")
                .args(["-t", "202601020304.05", &t.p(f).to_string_lossy()])
                .status()
                .unwrap()
                .success()
        );
    };
    let meta = |f: &str| {
        let m = std::fs::symlink_metadata(t.p(f)).unwrap();
        (m.mtime(), m.mtime_nsec(), m.mode(), m.ino())
    };
    let owners = format!("{dir}/delete.map");
    // Someone's directory with the name the mark gets in /tmp.
    let in_tmp = "/tmp/.delete.map.bko-holt";
    t.dir(in_tmp);
    let mut files = vec![dir, "/etc/blkid", tab, in_tmp];
    for own in [false, true] {
        if own {
            t.file(&owners, "the owner's\n");
            files.push(&owners);
        }
        for f in files.iter().rev() {
            set(f);
        }
        let before: Vec<_> = files.iter().map(|f| meta(f)).collect();
        for rc in [0, 4] {
            assert_eq!(run_mkinitrd_one(&t, KV, &fakes(rc)).0, Some(rc));
            let after: Vec<_> = files.iter().map(|f| meta(f)).collect();
            assert_eq!(before, after, "own {own}, {rc}");
        }
        assert_eq!(
            std::fs::read_dir(t.p(dir)).unwrap().count(),
            if own { 2 } else { 1 }
        );
    }
    assert_eq!(std::fs::read_dir(t.p("/tmp")).unwrap().count(), 1);
    let text = |f: &str| std::fs::read_to_string(t.p(f)).unwrap();
    assert_eq!(text(&owners), "the owner's\n");
    assert_eq!(text(tab), "the source's\n");
}

/// Audit mut-9b: `MKINITRD_ONE` killed while mkinitrd has delete.map
/// unpacked, then run again: the owner's delete.map is still aside as
/// delete.map.bko-holt, and the rerun moves mkinitrd's leftover over it.
/// The owner's file is gone.  (docs/design/pclinuxos.md's known limit says a
/// killed mkinitrd can leave delete.map.bko-holt, not that a rerun
/// overwrites it.)
#[test]
fn mkinitrd_one_run_again_keeps_the_owners_delete_map() {
    let t = Tree::new("scn-mkinitrd-one-killed");
    let dir = "/usr/lib/kbd/keymaps/i386/include";
    t.dir(&format!("/lib/modules/{KV}/kernel"))
        .dir("/tmp")
        .file(&format!("{dir}/delete.map.gz"), "gz")
        .file(&format!("{dir}/delete.map"), "the owner's\n");
    let d = format!("{}{dir}", t.root().display());
    // mkinitrd 6.0.93 unpacks delete.map in place; the run is stopped then.
    let (code, _) = run_mkinitrd_one(
        &t,
        KV,
        &format!("mkinitrd() {{ echo shipped > {d}/delete.map; kill -TERM $$; }}"),
    );
    assert_ne!(code, Some(0));
    let (code, _) = run_mkinitrd_one(&t, KV, "mkinitrd() { :; }");
    assert_eq!(code, Some(0));
    let read = |f: &str| std::fs::read_to_string(t.p(&format!("{dir}/{f}"))).ok();
    assert_eq!(
        (read("delete.map"), read("delete.map.bko-holt")),
        (Some("the owner's\n".to_string()), None),
    );
}

/// The kbd package's include directory, where mkinitrd unpacks delete.map.
const KBD: &str = "/usr/lib/kbd/keymaps/i386/include";

/// `MKINITRD_ONE` over T, killed before the STOP_ATth command that changes
/// a file (0: not killed); mkinitrd unpacks delete.map and removes it.
/// touch counts as two, as it makes the file and then sets its time.
fn run_mkinitrd_one_until(t: &Tree, stop_at: usize) -> Option<i32> {
    let kbd = t.p(KBD).display().to_string();
    let fakes = format!(
        "STOP_AT={stop_at}
step() {{ STOP_AT=$((STOP_AT - 1)); [ $STOP_AT -ne 0 ] || kill -KILL $$; }}
touch() {{ step; [ -e \"$3\" ] || : > \"$3\"; step; command touch \"$@\"; }}
mv() {{ step; command mv \"$@\"; }}
rm() {{ step; command rm \"$@\"; }}
mkinitrd() {{ step; gzip -dc {kbd}/delete.map.gz > {kbd}/delete.map; rm -f {kbd}/delete.map; }}"
    );
    run_mkinitrd_one(t, KV, &fakes).0
}

/// All that a run may not change: each file of `KBD` by its name, and the
/// directory itself (""), with inode, mode, owner, mtime and content.
fn kbd_files(t: &Tree) -> Vec<(String, [i64; 6], String)> {
    use std::os::unix::fs::MetadataExt;
    let dir = t.p(KBD);
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.push(String::new());
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let path = dir.join(&name);
            let m = std::fs::symlink_metadata(&path).unwrap();
            let meta = [
                m.ino() as i64,
                m.mode().into(),
                m.uid().into(),
                m.gid().into(),
                m.mtime(),
                m.mtime_nsec(),
            ];
            let content = match std::fs::read_link(&path) {
                Ok(to) => to.display().to_string(),
                Err(_) => std::fs::read_to_string(&path).unwrap_or_default(),
            };
            (name, meta, content)
        })
        .collect()
}

/// `MKINITRD_ONE` killed between any two commands, then run whole: the
/// owner's delete.map (or its absence) and the directory's mtime are as they
/// first were, and nothing is left over.  The same with the rerun killed
/// anywhere too (TWICE), and from what an older bko-holt's kill left, with
/// the owner's file aside, already back, or none.
#[test]
fn mkinitrd_one_killed_anywhere_keeps_the_owners_delete_map() {
    const FILE: &str = "echo \"the owner's\" > delete.map; chmod 640 delete.map; \
        touch -d '2020-02-03 04:05:06.7' delete.map; ";
    const LINK: &str = "ln -s nowhere delete.map; ";
    const OLD_MARK: &str = "touch -r . .delete.map.bko-holt; ";
    const ASIDE: &str = "mv delete.map delete.map.bko-holt; ";
    const LEFTOVER: &str = "gzip -dc delete.map.gz > delete.map; ";
    let tree = |owners: &str, half_done: &str| {
        let t = Tree::new("scn-mkinitrd-one-killed-anywhere");
        t.dir(&format!("/lib/modules/{KV}/kernel"))
            .dir("/tmp")
            .dir(KBD);
        let sh = |script: &str| {
            let done = std::process::Command::new("sh")
                .args(["-ec", script])
                .current_dir(t.p(KBD))
                .status();
            assert!(done.unwrap().success(), "{script}");
        };
        sh("echo shipped | gzip > delete.map.gz");
        sh(&format!("{owners}touch -d '2021-03-04 05:06:07.8' ."));
        let before = kbd_files(&t);
        sh(half_done);
        (t, before)
    };
    for (owners, half_done, twice) in [
        ("", String::new(), true),
        (FILE, String::new(), true),
        (LINK, String::new(), false),
        ("", OLD_MARK.to_string(), false),
        ("", format!("{OLD_MARK}{LEFTOVER}"), false),
        (FILE, OLD_MARK.to_string(), false),
        (LINK, OLD_MARK.to_string(), false),
        (FILE, format!("{OLD_MARK}{ASIDE}"), false),
        (FILE, format!("{OLD_MARK}{ASIDE}{LEFTOVER}"), false),
    ] {
        for first in 1.. {
            let mut first_was_killed = false;
            for second in 1.. {
                let (t, before) = tree(owners, &half_done);
                first_was_killed = run_mkinitrd_one_until(&t, first).is_none();
                let second_was_killed = run_mkinitrd_one_until(&t, second).is_none();
                let last = run_mkinitrd_one_until(&t, 0);
                let when = format!("{owners}{half_done}killed at {first}, then at {second}");
                assert_eq!(last, Some(0), "{when}");
                assert_eq!(kbd_files(&t), before, "{when}");
                let in_tmp = std::fs::read_dir(t.p("/tmp")).unwrap().count();
                assert_eq!(in_tmp, 0, "{when}");
                if !twice || !second_was_killed {
                    break;
                }
            }
            if !first_was_killed {
                assert!(first > 5, "{first}");
                break;
            }
        }
    }
}
