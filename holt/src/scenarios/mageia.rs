//! Mageia 10 (docs/design/mageia.md, M3): `DrakX`'s layouts in small, as the
//! mageia10 guest has them ("What M2 found"): UEFI with the ESP at
//! /boot/EFI (and the `/boot/efi -> EFI` link grub2-efi's %post makes),
//! BIOS on MBR with install.sh naming the install disk, and LUKS2 with a
//! plain /boot.  dracut's `/boot/initrd-K.img` with the flavour-less links
//! and a flavour link (vmlinuz-desktop), GRUB 2 in /boot/grub2 without shim,
//! urpmi's rpm database.

use super::{arr, efi_load_option, plan_text, put, run, s};
use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::{Stage, shell_quote};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::probe::{ext, fat, luks, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
/// The running kernel after vm-update, and the install's.
const KV: &str = "6.18.60-desktop-1.mga10";
const KV_OLD: &str = "6.18.35-desktop-1.mga10";
const ESP_PART: &str = "3a9e1a00-0000-4000-8000-000000000001";
/// The ext4 root (`ext::sample::image`'s UUID); /boot's (LUKS) differs.
const ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
const BOOT: &str = "b0111213-1415-1617-1819-1a1b1c1d1e1f";
const SWAP_UUID: &str = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
const LUKS_UUID: &str = "3a9e1a00-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
/// Mageia 10's /etc/os-release.
const OS_RELEASE: &str = "NAME=\"Mageia\"\nVERSION=\"10\"\nID=mageia\nVERSION_ID=10\nID_LIKE=\"mandriva fedora\"\nPRETTY_NAME=\"Mageia 10\"\nANSI_COLOR=\"1;36\"\nHOME_URL=\"https://www.mageia.org/\"\nSUPPORT_URL=\"https://www.mageia.org/support/\"\nBUG_REPORT_URL=\"https://bugs.mageia.org/\"\n";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// GPT: the ESP (vfat at /boot/EFI), ext4 /, swap.
    Uefi,
    /// MBR: ext4 / (active), swap; GRUB's boot.img in the MBR.
    Bios,
    /// GPT: the ESP, ext4 /boot, LUKS2 holding ext4 / (no swap).
    Luks,
}

/// A Mageia 10 install of KIND: both kernels (the install's and the
/// update's), the flavour links, /boot/grub2 with `DrakX`'s install.sh,
/// grubenv and grub.cfg, and rpm's database (answered by `runner`).
fn mageia(kind: Kind) -> (Tree, FakeRunner) {
    use crate::efi::GLOBAL;
    let t = Tree::new(&format!("scn-mageia-{kind:?}"));
    let mut img = vec![0u8; 100 * MIB];
    let root_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    let uefi = kind != Kind::Bios;
    if uefi {
        let (second, third) = if kind == Kind::Luks {
            (LINUX, LINUX)
        } else {
            (LINUX, SWAP)
        };
        let (b, c) = if kind == Kind::Luks {
            ((73728, 90111), (90112, 204_766))
        } else {
            ((73728, 196_607), (196_608, 204_766))
        };
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "3a9e1a00-0000-4000-8000-00000000d15c",
                parts: vec![
                    (ESP, ESP_PART, 2048, 73727, 0, ""),
                    (
                        second,
                        "3a9e1a00-0000-4000-8000-000000000002",
                        b.0,
                        b.1,
                        0,
                        "",
                    ),
                    (
                        third,
                        "3a9e1a00-0000-4000-8000-000000000003",
                        c.0,
                        c.1,
                        0,
                        "",
                    ),
                ],
            },
        );
        put(&mut img, 2048, &fat::sample::fat32(71680, 0x3a9e_0001, ""));
        if kind == Kind::Luks {
            let mut boot_fs = root_fs.clone();
            boot_fs[1024 + 104] = 0xb0;
            put(&mut img, 73728, &boot_fs);
            put(&mut img, 90112, &luks::sample::luks2(LUKS_UUID, ""));
        } else {
            put(&mut img, 73728, &root_fs);
            put(&mut img, 196_608, &misc::sample::swap(1024, ""));
        }
        t.disk("vda", "254:0", &img, 512)
            .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
            .partition("vda", "vda2", "254:2", 2, b.0, b.1 - b.0 + 1, &img)
            .partition("vda", "vda3", "254:3", 3, c.0, c.1 - c.0 + 1, &img)
            .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../vda1");
    } else {
        img[..512].copy_from_slice(&grub::grub2_boot_img(1));
        img[440..444].copy_from_slice(&0x3a9e_0001u32.to_le_bytes());
        put(&mut img, 1, &grub::grub2_diskboot_img());
        mbr_entry(&mut img[..512], 0, 0x80, 0x83, 2048, 194_560);
        mbr_entry(&mut img[..512], 1, 0, 0x82, 196_608, 8192);
        put(&mut img, 2048, &root_fs);
        put(&mut img, 196_608, &misc::sample::swap(1024, ""));
        t.disk("vda", "254:0", &img, 512)
            .partition("vda", "vda1", "254:1", 1, 2048, 194_560, &img)
            .partition("vda", "vda2", "254:2", 2, 196_608, 8192, &img);
    }
    t.file("/sys/block/vda/device/model", "");
    let k = KV;
    let swap = kind != Kind::Luks;
    // fstab as `DrakX` writes it: a comment naming each entry's device.
    let (fstab, mut mountinfo, root_dev, kdir) = match kind {
        Kind::Uefi => (
            format!("# Entry for /dev/vda2 :\nUUID={ROOT} / ext4 relatime,acl 1 1\n# Entry for /dev/vda1 :\nUUID=3A9E-0001 /boot/EFI vfat umask=0,iocharset=utf8 0 0\nnone /proc proc defaults 0 0\n# Entry for /dev/vda3 :\nUUID={SWAP_UUID} swap swap defaults 0 0\n"),
            "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw,acl\n27 26 254:1 / /boot/EFI rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0000,dmask=0000,iocharset=utf8\n".to_string(),
            format!("UUID={ROOT}"),
            "/boot",
        ),
        Kind::Bios => (
            format!("# Entry for /dev/vda1 :\nUUID={ROOT} / ext4 relatime,acl 1 1\nnone /proc proc defaults 0 0\n# Entry for /dev/vda2 :\nUUID={SWAP_UUID} swap swap defaults 0 0\n"),
            "26 1 254:1 / / rw,relatime shared:1 - ext4 /dev/vda1 rw,acl\n".to_string(),
            format!("UUID={ROOT}"),
            "/boot",
        ),
        Kind::Luks => {
            let hex = LUKS_UUID.replace('-', "");
            t.disk("dm-0", "253:0", &root_fs, 512)
                .file("/sys/block/dm-0/dm/name", "crypt_vda3\n")
                .file(
                    "/sys/block/dm-0/dm/uuid",
                    format!("CRYPT-LUKS2-{hex}-crypt_vda3\n"),
                )
                .file("/sys/block/dm-0/slaves/vda3", "")
                .file("/sys/block/vda/vda3/holders/dm-0", "")
                .symlink("/dev/mapper/crypt_vda3", "../dm-0")
                .file("/etc/crypttab", format!("crypt_vda3 UUID={LUKS_UUID}\n"));
            (
                format!("# Entry for /dev/mapper/crypt_vda3 :\n/dev/mapper/crypt_vda3 / ext4 relatime,acl 1 1\n# Entry for /dev/vda2 :\nUUID={BOOT} /boot ext4 relatime,acl 1 2\n# Entry for /dev/vda1 :\nUUID=3A9E-0001 /boot/EFI vfat umask=0,iocharset=utf8 0 0\nnone /proc proc defaults 0 0\n"),
                "26 1 253:0 / / rw,relatime shared:1 - ext4 /dev/mapper/crypt_vda3 rw,acl\n27 26 254:2 / /boot rw,relatime shared:2 - ext4 /dev/vda2 rw,acl\n28 27 254:1 / /boot/EFI rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0000,dmask=0000,iocharset=utf8\n".to_string(),
                "/dev/mapper/crypt_vda3".to_string(),
                "",
            )
        }
    };
    mountinfo.push_str("40 26 0:5 / /dev rw - devtmpfs devtmpfs rw\n");
    let resume = if swap {
        format!(" resume=UUID={SWAP_UUID}")
    } else {
        String::new()
    };
    let opts = format!("root={root_dev} nokmsboot noiswmd{resume} console=ttyS0,115200n8 audit=0");
    let (gdir, search) = ("/boot/grub2", if kind == Kind::Luks { BOOT } else { ROOT });
    let cfg = format!(
        "insmod part_{}\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {search}\nmenuentry 'Mageia' --class mageia {{\n\tlinux\t{kdir}/vmlinuz-{k} {opts}\n\tinitrd\t{kdir}/initrd-{k}.img\n}}\n",
        if uefi { "gpt" } else { "msdos" }
    );
    // install.sh as `DrakX` writes it: BIOS names the disk (here the
    // source's sda, which the restore's vdb isn't), UEFI doesn't.
    let install_sh = if uefi {
        "grub2-install"
    } else {
        "grub2-install /dev/sda"
    };
    t.file("/etc/os-release", OS_RELEASE)
        .file("/etc/mageia-release", "Mageia release 10 (Official) for x86_64\n")
        .symlink("/lib", "usr/lib")
        .file("/etc/fstab", fstab)
        .file("/proc/self/mountinfo", mountinfo)
        .file(
            "/proc/swaps",
            if swap {
                format!(
                    "Filename\tType\tSize\tUsed\tPriority\n/dev/vda{} partition 4194300 0 -2\n",
                    if uefi { 3 } else { 2 }
                )
            } else {
                "Filename\tType\tSize\tUsed\tPriority\n".to_string()
            },
        )
        .file("/etc/default/grub", format!("GRUB_CMDLINE_LINUX_DEFAULT=\"nokmsboot noiswmd{resume} console=ttyS0,115200n8 audit=0\"\nGRUB_DEFAULT=saved\nGRUB_SAVEDEFAULT=true\nGRUB_ENABLE_CRYPTODISK=y\nGRUB_DISABLE_OS_PROBER=false\nGRUB_TIMEOUT=10\nGRUB_DISTRIBUTOR=Mageia\n"))
        .file(&format!("{gdir}/grub.cfg"), &cfg)
        .file(&format!("{gdir}/install.sh"), install_sh)
        .file(
            &format!("{gdir}/grubenv"),
            format!("# GRUB Environment Block\n# WARNING: Do not edit this file by tools other than grub-editenv!!!\nsaved_entry=gnulinux-simple-{ROOT}\nboot_success=0\n{}", "#".repeat(900)),
        )
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "mageia10\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE={kdir}/vmlinuz-{k} {opts}\n"))
        .dir("/var/lib/rpm")
        .file("/etc/urpmi/urpmi.cfg", "Core\\ Release {\n  key-ids: 80420f66\n  mirrorlist: $MIRRORLIST\n  with-dir: media/core/release\n}\n");
    if swap {
        t.file(
            "/etc/dracut.conf.d/51-mageia-resume.conf",
            format!("add_device+=\" UUID={SWAP_UUID} \"\n"),
        );
    }
    for (v, n) in [(KV_OLD, 10), (KV, 20)] {
        t.file(&format!("/boot/vmlinuz-{v}"), vec![b'k'; n])
            .file(&format!("/boot/initrd-{v}.img"), vec![b'i'; n + 1])
            .file(&format!("/boot/config-{v}"), "")
            .file(&format!("/boot/System.map-{v}"), "")
            .dir(&format!("/usr/lib/modules/{v}/kernel"));
    }
    // The flavour-less links `DrakX`'s bootloader-config makes, and a
    // flavour link (kernel-desktop's older %post), which is no kernel.
    t.symlink("/boot/vmlinuz", &format!("vmlinuz-{k}"))
        .symlink("/boot/initrd.img", &format!("initrd-{k}.img"))
        .symlink("/boot/vmlinuz-desktop", &format!("vmlinuz-{k}"))
        .symlink("/boot/initrd-desktop.img", &format!("initrd-{k}.img"));
    let mut rpms = vec![
        ("grub2-common", "2.12-15.1.mga10", "noarch"),
        ("bootloader-utils", "1.15-12.mga10", "noarch"),
        ("kernel-desktop-latest", "6.18.60-1.mga10", "x86_64"),
        ("kernel-desktop-6.18.60-1.mga10", "1-1.mga10", "x86_64"),
        ("dracut", "109-3.mga10", "x86_64"),
        ("efibootmgr", "18-3.mga10", "x86_64"),
        ("e2fsprogs", "1.47.3-1.mga10", "x86_64"),
        ("urpmi", "8.137-1.mga10", "noarch"),
        ("remove-old-kernels", "1.0.6-1.mga10", "noarch"),
    ];
    if uefi {
        rpms.extend([
            ("grub2-efi", "2.12-15.1.mga10", "x86_64"),
            ("dosfstools", "4.2-6.mga10", "x86_64"),
        ]);
        let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
        let grubx64 = vec![2u8; 400];
        t.file("/sys/firmware/efi/fw_platform_size", "64\n")
            .file(
                &var("Boot0001"),
                efi_load_option(
                    "mageia",
                    1,
                    2048,
                    71680,
                    ESP_PART,
                    "\\EFI\\mageia\\grubx64.efi",
                ),
            )
            .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
            .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
            .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
            .file("/boot/grub2/x86_64-efi/normal.mod", "x")
            .file("/boot/EFI/EFI/mageia/grubx64.efi", &grubx64)
            .dir("/boot/EFI/EFI/BOOT")
            .symlink("/boot/efi", "EFI");
    } else {
        rpms.push(("grub2", "2.12-15.1.mga10", "x86_64"));
        t.file("/boot/grub2/i386-pc/normal.mod", "x")
            .file("/boot/grub2/i386-pc/core.img", "x");
    }
    if kind == Kind::Luks {
        rpms.push(("cryptsetup", "2.8.1-1.mga10", "x86_64"));
    }
    let rpms: String = rpms
        .iter()
        .map(|(n, v, a)| format!("{n}\t{v}\t{a}\n"))
        .collect();
    let runner = FakeRunner::default().with(
        "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
        &rpms,
    );
    (t, runner)
}

/// KIND's dump and its plan, the source disk vda going to vdb.
fn mageia_plan(kind: Kind) -> (Value, Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let (t, runner) = mageia(kind);
    let v = run(&t, true, runner);
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    );
    (v, b)
}

fn boot_stage(b: &Built) -> String {
    b.stage(Stage::Boot).iter().map(Cmd::shell).collect()
}

/// The dump's side, every layout: supported by its ID; urpmi's rpm names
/// (grub2-efi as the UEFI loader's package); dracut; both kernels with
/// their initrd-K.img, and no "desktop" kernel from the flavour link.
fn check_dump(v: &Value, kind: Kind) {
    assert_eq!(
        (s(v, &["os", "id"]), s(v, &["os", "version_id"])),
        ("mageia", "10")
    );
    for (p, ver) in [
        ("grub2-common", "2.12-15.1.mga10"),
        ("bootloader-utils", "1.15-12.mga10"),
        ("kernel-desktop-latest", "6.18.60-1.mga10"),
        ("dracut", "109-3.mga10"),
    ] {
        assert_eq!(s(v, &["boot", "packages", p]), ver, "{p}");
    }
    assert_eq!(s(v, &["boot", "grub", "dir"]), "/boot/grub2");
    assert_eq!(s(v, &["boot", "initramfs", "generator"]), "dracut");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    if kind == Kind::Bios {
        assert_eq!(s(v, &["firmware", "mode"]), "bios");
    } else {
        assert_eq!(s(v, &["firmware", "mode"]), "uefi");
        assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
        assert_eq!(s(l, &["package"]), "grub2-efi");
        assert_eq!(s(v, &["boot", "packages", "grub2-efi"]), "2.12-15.1.mga10");
        let esp = v.at(&["boot", "esps", "0"]).unwrap();
        assert_eq!(
            (s(esp, &["device"]), s(esp, &["mounted_at"])),
            ("vda1", "/boot/EFI")
        );
        let files: Vec<&str> = arr(esp, &["contents", "files"])
            .iter()
            .map(|f| s(f, &["path"]))
            .collect();
        assert_eq!(files, ["EFI/mageia/grubx64.efi"]);
        let disk = v.at(&["storage", "disks", "0"]).unwrap();
        assert_eq!(s(disk, &["partitions", "0", "type_name"]), "EFI System");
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
    assert!(arr(v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// Mageia 10 on UEFI (the mageia10 guest): load remakes each kernel's
/// initrd-K.img with dracut, writes EFI/mageia/grubx64.efi again with
/// grub2-install (no shim: Fedora's keep-the-ESP arm isn't Mageia's;
/// decision 5), then grub2-mkconfig, then the "mageia" entry.  install.sh
/// (plain grub2-install) isn't touched; no initramfs- name anywhere.
#[test]
fn mageia_uefi() {
    let (v, b) = mageia_plan(Kind::Uefi);
    check_dump(&v, Kind::Uefi);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    let d = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            shell_quote(crate::load::commands::DRACUT_EACH_KERNEL)
        ))
        .expect(&bt);
    let g = bt.find("chroot /mnt/bko-target grub2-install --target=x86_64-efi --efi-directory=/boot/EFI --bootloader-id=mageia --no-nvram\n").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n")
        .expect(&bt);
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label mageia --loader '\\EFI\\mageia\\grubx64.efi'\n").expect(&bt);
    assert!(d < g && g < cfg && cfg < nvram, "{bt}");
    assert_eq!(bt.matches("grub2-install").count(), 1, "{bt}");
    // No grub-install (Mageia has only grub2-*), no fallback copy (there's
    // no EFI/BOOT/BOOTX64.EFI), no BIOS install, no install.sh rewrite.
    for not in [
        "grub-install",
        "BOOTX64.EFI",
        "i386-pc",
        "install.sh",
        "initramfs-",
        "update-grub",
    ] {
        assert!(!bt.contains(not), "{not}: {bt}");
    }
    let notes = b.notes.join("\n");
    assert!(
        notes.contains(
            "Mageia: GRUB 2 without shim, so grub2-install writes EFI/mageia/grubx64.efi again"
        ),
        "{notes}"
    );
    assert!(!notes.contains("through shim"), "{notes}");
    assert!(!notes.contains("install.sh"), "{notes}");

    // With the fallback path a copy of GRUB (`DrakX`'s --removable, or one
    // made by hand), it's renewed with it.
    let (t, runner) = mageia(Kind::Uefi);
    t.file("/boot/EFI/EFI/BOOT/BOOTX64.EFI", vec![2u8; 400]);
    let v = run(&t, true, runner);
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b2 = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Default::default()
        },
    );
    let bt2 = boot_stage(&b2);
    let g = bt2.find("grub2-install --target=x86_64-efi").expect(&bt2);
    let cp = bt2
        .find("cp /mnt/bko-target/boot/EFI/EFI/mageia/grubx64.efi /mnt/bko-target/boot/EFI/EFI/BOOT/BOOTX64.EFI\n")
        .expect(&bt2);
    assert!(g < cp, "{bt2}");
}

/// Mageia 10 on BIOS with an MBR (decision 10: no guest, this scenario):
/// Fedora's BIOS path (grub2-install --target=i386-pc onto the disk whose
/// MBR held GRUB, grub2-mkconfig), and install.sh made to name that disk
/// (decision 11), with a note.
#[test]
fn mageia_bios() {
    let (v, b) = mageia_plan(Kind::Bios);
    check_dump(&v, Kind::Bios);
    assert_eq!(
        s(&v, &["storage", "disks", "0", "boot_code", "kind"]),
        "grub2"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    let g = bt
        .find("chroot /mnt/bko-target grub2-install --target=i386-pc /dev/vdb\n")
        .expect(&bt);
    let sh = bt.find("/mnt/bko-target/boot/grub2/install.sh").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n")
        .expect(&bt);
    assert!(g < sh && sh < cfg, "{bt}");
    assert!(
        !bt.contains("efibootmgr") && !bt.contains("x86_64-efi") && !bt.contains("grub-install"),
        "{bt}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Mageia: /boot/grub2/install.sh") && n.contains("/dev/vdb")),
        "{:?}",
        b.notes
    );
}

/// The install.sh rewrite, run: `DrakX`'s one line naming another disk is
/// made to name the new one by its /dev/disk/by-id link (a model-and-serial
/// one before `wwn-`, never NVMe's `nvme-eui.` while another exists),
/// keeping its missing newline (or its newline); one naming that link
/// already, UEFI's plain grub2-install, something else, no file at all, a
/// USB disk and a disk with no by-id link are left alone (not even
/// rewritten in place).  The rescue's /dev/disk/by-id and the disk are
/// stand-ins in a tree.
#[cfg(target_os = "linux")]
#[test]
fn mageia_install_sh_rewrite_runs() {
    use std::os::unix::fs::symlink;
    let b = mageia_plan(Kind::Bios).1;
    let cmd = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.iter().any(|a| a.contains("/boot/grub2/install.sh")))
        .unwrap()
        .clone();
    let t = Tree::new("scn-mageia-install-sh");
    let target = t.p("/mnt/bko-target");
    let byid = t.p("/dev/disk/by-id");
    let (vdb, other) = (t.p("/dev/vdb"), t.p("/dev/vda"));
    t.file("/dev/vdb", "").file("/dev/vda", "");
    let script = cmd.argv[2]
        .replace("/mnt/bko-target", &target.to_string_lossy())
        .replace("/dev/disk/by-id", &byid.to_string_lossy())
        .replace("d=/dev/vdb;", &format!("d={};", vdb.to_string_lossy()));
    assert!(script.contains(&*vdb.to_string_lossy()), "{script}");
    let f = t.p("/mnt/bko-target/boot/grub2/install.sh");
    // LINKS: by-id names and whether each points at the disk (or another).
    let run_on = |links: &[(&str, bool)], before: Option<&str>| -> Option<String> {
        let _ = std::fs::remove_dir_all(&byid);
        t.dir("/dev/disk/by-id");
        for (n, ours) in links {
            symlink(if *ours { &vdb } else { &other }, byid.join(n)).unwrap();
        }
        let _ = std::fs::remove_file(&f);
        if let Some(b) = before {
            t.file("/mnt/bko-target/boot/grub2/install.sh", b);
        } else {
            t.dir("/mnt/bko-target/boot/grub2");
        }
        let st = std::process::Command::new("sh")
            .args(["-c", &script])
            .status()
            .unwrap();
        assert!(st.success(), "{before:?}");
        std::fs::read_to_string(&f).ok()
    };
    let link = |n: &str| format!("grub2-install {}", byid.join(n).to_string_lossy());
    let qemu = [
        ("virtio-bko-target", true),
        ("virtio-bko-rescue", false),
        ("wwn-0x5000c500deadbeef", true),
    ];
    assert_eq!(
        run_on(&qemu, Some("grub2-install /dev/sda")),
        Some(link("virtio-bko-target"))
    );
    assert_eq!(
        run_on(&qemu, Some("grub2-install /dev/sda\n")),
        Some(link("virtio-bko-target") + "\n")
    );
    // The disk's own name now (the rescue's /dev/vdb) is no stable name.
    assert_eq!(
        run_on(&qemu, Some("grub2-install /dev/vdb")),
        Some(link("virtio-bko-target"))
    );
    let nvme = [
        ("nvme-eui.0025388b91b2c0a1", true),
        ("nvme-nvme.144d-53333", true),
        ("nvme-Samsung_SSD_980_S64DNX0R123456", true),
        ("nvme-Samsung_SSD_980_S64DNX0R123456-part1", false),
    ];
    assert_eq!(
        run_on(&nvme, Some("grub2-install /dev/nvme0n1")),
        Some(link("nvme-Samsung_SSD_980_S64DNX0R123456"))
    );
    assert_eq!(
        run_on(&[("nvme-eui.0025388b91b2c0a1", true), ("wwn-0x1", true)], Some("grub2-install /dev/sda")),
        Some(link("wwn-0x1"))
    );
    assert_eq!(
        run_on(&[("nvme-eui.0025388b91b2c0a1", true)], Some("grub2-install /dev/sda")),
        Some(link("nvme-eui.0025388b91b2c0a1"))
    );
    let already = link("virtio-bko-target");
    let usb = [("usb-SanDisk_Ultra_0101-0:0", true), ("ata-WDC_X", true)];
    for (links, same) in [
        (&qemu[..], already.as_str()),
        (&qemu[..], "grub2-install"),
        (&qemu[..], "grub2-install --removable"),
        (&qemu[..], "grub2-install /dev/sda\ngrub2-install /dev/sdb\n"),
        (&qemu[..], "#!/bin/sh\ngrub2-install /dev/sda\n"),
        (&usb[..], "grub2-install /dev/sda"),
        (&[("virtio-bko-rescue", false)][..], "grub2-install /dev/sda"),
        (&[][..], "grub2-install /dev/sda"),
    ] {
        assert_eq!(run_on(links, Some(same)).as_deref(), Some(same), "{links:?}");
    }
    assert_eq!(run_on(&qemu, None), None);
}

/// LUKS2 with a plain /boot (`DrakX`'s encrypted layout, and `BackShot1`'s on
/// the A100): the container made again with its UUID and opened before /
/// is made; dracut's images; GRUB as on UEFI.  The flavour link and the
/// kernels as above.
#[test]
fn mageia_luks_plain_boot() {
    let (v, b) = mageia_plan(Kind::Luks);
    check_dump(&v, Kind::Luks);
    assert_eq!(s(&v, &["storage", "crypttab", "0", "name"]), "crypt_vda3");
    assert_eq!(s(&v, &["storage", "crypttab", "0", "resolves_to"]), "vda3");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
    assert!(
        asm.contains("cryptsetup luksFormat ")
            && asm.contains(&format!(" --uuid={LUKS_UUID} /dev/vdb3\n"))
            && asm.contains("cryptsetup open --persistent --allow-discards /dev/vdb3 crypt_vda3\n# LUKS2 on /dev/vdb3: cryptsetup open exits 0 even when it can't make the flags persistent\n# check: /dev/vdb3's LUKS2 header has exactly the source's persistent flags (allow-discards) (read back by bko-holt's own probe)\n"),
        "{asm}"
    );
    let bt = boot_stage(&b);
    assert!(
        bt.contains("chroot /mnt/bko-target grub2-install --target=x86_64-efi --efi-directory=/boot/EFI --bootloader-id=mageia --no-nvram\n")
            && bt.contains("grub2-mkconfig -o /boot/grub2/grub.cfg\n")
            && bt.contains(&shell_quote(crate::load::commands::DRACUT_EACH_KERNEL_TAB)),
        "{bt}"
    );
    // The whole plan names no Fedora-style image and no shim.
    let all = plan_text(&b);
    assert!(
        !all.contains("initramfs-") && !all.contains("shim"),
        "{all}"
    );
}

/// load never gives Mageia's swap a new UUID (F10): the conf.d file
/// `DrakX` writes (51-mageia-resume.conf: `add_device+=` by UUID) and
/// `resume=UUID=` come back as restored and stay right.  Every mkswap in
/// the plan is the source's with its UUID.
#[test]
fn mageia_swap_keeps_its_uuid() {
    for (kind, dev) in [(Kind::Uefi, "/dev/vdb3"), (Kind::Bios, "/dev/vdb2")] {
        let (_, b) = mageia_plan(kind);
        let all = plan_text(&b);
        let mk: Vec<&str> = all
            .lines()
            .filter(|l| l.split_whitespace().any(|w| w == "mkswap"))
            .collect();
        assert_eq!(
            mk,
            [format!("mkswap -U {SWAP_UUID} --pagesize 4096 {dev}")],
            "{kind:?}: {all}"
        );
        assert!(!all.contains("51-mageia-resume.conf"), "{kind:?}: {all}");
    }
}
