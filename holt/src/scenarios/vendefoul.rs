//! Vendefoul Wolf 6 (Devuan 6 excalibur underneath, `OpenRC`): the Bspwm
//! image of 2026-05-31 as its changed Refracta installs it on UEFI without
//! encryption, in small (the ESP is 512 MiB and the root 20 GiB there).  The
//! files' text and the ESP's list are those of the image and of the trial
//! install of 2026-12-28 in a VM, but:
//! - the UUIDs, which the sample images fix;
//! - fstab's lines and the swap file, by Refracta's script and its
//!   /etc/refractainstaller.conf (the trial install made no swap file);
//! - grub.cfg and /etc/default/grub, cut short;
//! - the versions of packages that nothing here reads;
//! - `MokListRT`, which shim makes at each start: not read on this system.
//!
//! What sets it apart from `devuan6`: shim and GRUB in EFI/BOOT only
//! (`grub-install --bootloader-id=vendefoul --removable`) and no boot entry;
//! grub-pc installed and grub-efi-amd64 not (its -bin and -signed are);
//! /boot/vmlinuz and /boot/initrd.img, links to a kernel that is gone; a
//! /swapfile, with RESUME=none; three old kernels' module directories
//! without a kernel.

use super::peppermint::{firmware_nvme_option, plan};
use super::{LINUX, MIB, arr, efi_load_option, plan_text, plan_text_of, put, run, s};
use crate::efi::{GLOBAL, SHIM};
use crate::load::Stage;
use crate::load::commands::Built;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// The image's own kernel, unsigned.
const KV: &str = "6.18.32-vendefoul";
/// The one that /boot/vmlinuz and /boot/initrd.img still name.
const GONE: &str = "6.18.29-vendefoul";
const ESP_PARTUUID: &str = "7e4def00-0000-4000-8000-000000000001";
/// The ESP's vfat volume ID, and the ext4 root's UUID (`ext::sample`'s).
const ESP_ID: &str = "7E4D-0001";
const ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";

fn var(n: &str) -> String {
    format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}")
}

/// The stub grub.cfg that Debian's signed GRUB reads (126 bytes there).
fn stub() -> String {
    format!(
        "search.fs_uuid {ROOT} root hd0,gpt2 \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n"
    )
}

/// The installed system, booted from the firmware's own entry for the disk.
fn tree() -> Tree {
    let t = Tree::new("scn-vendefoul");
    let k = KV;
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "7e4def00-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PARTUUID, 2048, 73727, 0, ""),
                (
                    LINUX,
                    "7e4def00-0000-4000-8000-000000000002",
                    73728,
                    204_766,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x7e4d_0001, ""));
    let root_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    put(&mut img, 73728, &root_fs);
    let (shim, grub, mm) = (vec![1u8; 300], vec![2u8; 400], vec![3u8; 200]);
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 131_039, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PARTUUID}"), "../../vda1")
        .symlink(&format!("/dev/disk/by-uuid/{ROOT}"), "../../vda2")
        .symlink(&format!("/dev/disk/by-uuid/{ESP_ID}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0002"), firmware_nvme_option())
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(&format!("/sys/firmware/efi/efivars/MokListRT-{SHIM}"), [0u8; 8])
        .file("/proc/self/mountinfo", "26 1 254:2 / / rw,noatime shared:1 - ext4 /dev/vda2 rw\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/swapfile                               file\t\t262140\t\t0\t\t-2\n")
        // Refracta's lines: by UUID, tabs, the swap file before the ESP.
        .file("/etc/fstab", format!("UUID={ROOT}\t/\text4\tdefaults,noatime\t0\t1\n/swapfile\tnone\tswap\tsw\t0\t0\nUUID={ESP_ID}\t/boot/efi\tvfat\tumask=0077\t0\t1\n"))
        .file("/swapfile", "")
        .file("/usr/lib/os-release", crate::osrel::tests::VENDEFOUL)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "13.5\n")
        .file("/etc/devuan_version", "excalibur\n")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initrd.img-{k}"), "live-boot's, as the image has it")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .symlink("/boot/vmlinuz", &format!("/boot/vmlinuz-{GONE}"))
        .symlink("/boot/initrd.img", &format!("/boot/initrd.img-{GONE}"))
        .symlink("/vmlinuz", &format!("/boot/vmlinuz-{k}"))
        .symlink("/initrd.img", &format!("/boot/initrd.img-{k}"))
        .file("/boot/grub/grub.cfg", format!("insmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {ROOT}\nmenuentry 'VendefoulWolf Bspwm GNU/Linux' {{\n\tlinux\t/boot/vmlinuz-{k} root=UUID={ROOT} ro  quiet tpm_tis.interrupts=0\n\tinitrd\t/boot/initrd.img-{k}\n}}\n"))
        // The image's own, from its grub-pc, and the install's.
        .file("/boot/grub/i386-pc/normal.mod", "x")
        .file("/boot/grub/i386-pc/core.img", "x")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet tpm_tis.interrupts=0\"\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_BACKGROUND=\"/boot/grub/splash.png\"\nGRUB_DISABLE_OS_PROBER=false\nGRUB_THEME=/usr/share/desktop-base/grub-themes/desktop-grub-theme/theme.txt\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\nKEYMAP=n\nCOMPRESS=zstd\nDEVICE=\nNFSROOT=auto\nRUNSIZE=10%\nFSTYPE=auto\n")
        .file("/etc/initramfs-tools/conf.d/resume", "RESUME=none\n")
        .file("/etc/initramfs-tools/conf.d/eggs-safe-initramfs.conf", "UMASK=0077\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/usr/lib/modules/6.12.57+deb13-amd64/modules.dep", "")
        .file("/usr/lib/modules/6.12.63+deb13-amd64/modules.dep", "")
        .file("/usr/lib/modules/6.12.85+deb13-amd64/modules.dep", "")
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/grubx64.efi", &grub)
        .file("/boot/efi/EFI/BOOT/mmx64.efi", &mm)
        .file("/boot/efi/EFI/BOOT/BOOTX64.CSV", "shimx64.efi,debian,,This is the boot entry for debian\n")
        .file("/boot/efi/EFI/BOOT/grub.cfg", stub())
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "vendetest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} root=UUID={ROOT} ro quiet tpm_tis.interrupts=0\n"));
    let pkgs = [
        ("shim-signed", "1.47+15.8-1"),
        ("grub-efi-amd64-signed", "1+2.12+9+deb13u2"),
        ("grub-efi-amd64-bin", "2.12-9+deb13u2"),
        ("grub-pc", "2.12-9+deb13u2"),
        ("grub-pc-bin", "2.12-9+deb13u2"),
        ("grub-common", "2.12-9+deb13u2"),
        ("grub2-common", "2.12-9+deb13u2"),
        ("linux-image-6.18.32-vendefoul", "6.18.32-1"),
        ("initramfs-tools", "0.148.4"),
        ("live-tools", "1:20240525"),
        ("cryptsetup", "2:2.7.5-2"),
        ("openrc", "0.56-1"),
        ("sysvinit-core", "3.14-4devuan1"),
        ("efibootmgr", "18-2"),
        ("os-prober", "1.83"),
        ("e2fsprogs", "1.47.2-3"),
        ("dosfstools", "4.2-1.2"),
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

/// T dumped and planned: the plan, and its boot stage's text.
fn planned(t: &Tree) -> (Built, String) {
    let b = plan(&run(t, true, FakeRunner::default()), &[]);
    let bt = plan_text_of(b.stage(Stage::Boot));
    (b, bt)
}

/// grub-install into EFI/ID, as the generic step runs it.
fn install(id: &str) -> String {
    format!(
        "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={id} --no-nvram\n"
    )
}

/// In the list by its own ID.
#[test]
fn vendefoul_is_supported() {
    assert!(
        crate::osrel::SUPPORTED
            .iter()
            .any(|r| *r == ("vendefoul", "6", "Vendefoul Wolf 6"))
    );
}

/// Read back: supported by its own ID, GRUB on UEFI, through shim, by the ESP's
/// grubx64.efi (grub-pc doesn't make it a BIOS system's, and no package is
/// taken for the loader's but -signed), one kernel (the links to the one that
/// is gone are recorded as links, no kernel of their own, nor are the old
/// kernels' module directories), the swap file.
#[test]
fn vendefoul_dump() {
    let v = run(&tree(), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "vendefoul");
    assert_eq!(s(&v, &["os", "version_id"]), "6");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub", "{}", l.compact());
    assert_eq!(s(l, &["firmware"]), "uefi");
    assert_eq!(l.get_bool("via_shim"), Some(true), "{}", l.compact());
    assert_eq!(s(l, &["package"]), "grub-efi-amd64-signed");
    assert_eq!(s(l, &["shim_package"]), "shim-signed");
    assert!(v.at(&["boot", "packages", "grub-pc"]).is_some());
    assert!(v.at(&["boot", "packages", "grub-efi-amd64"]).is_none());
    let k: Vec<&str> = arr(&v, &["boot", "kernels", "installed"])
        .iter()
        .map(|k| s(k, &["version"]))
        .collect();
    assert_eq!(k, [KV]);
    assert_eq!(
        s(&v, &["boot", "kernels", "symlinks", "/boot/vmlinuz"]),
        format!("/boot/vmlinuz-{GONE}")
    );
    let i = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(i, &["generator"]), "initramfs-tools");
    assert_eq!(s(i, &["resume"]), "none");
    let swaps = arr(&v, &["storage", "swaps"]);
    assert_eq!(swaps.len(), 1, "{swaps:?}");
    assert_eq!(s(&swaps[0], &["file"]), "/swapfile");
    let files: Vec<&str> = arr(&v, &["boot", "esps", "0", "contents", "files"])
        .iter()
        .map(|f| s(f, &["path"]))
        .collect();
    assert_eq!(files.len(), 5, "{files:?}");
    assert!(
        files.iter().all(|p| p.starts_with("EFI/BOOT/")),
        "{files:?}"
    );
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// Planned: both file systems made with their UUIDs, so fstab and the stub
/// grub.cfg in EFI/BOOT, which comes back with the ESP, stay right and the
/// firmware starts the disk from EFI/BOOT as it did; update-initramfs for
/// each kernel; GRUB for UEFI only, whatever grub-pc says; grub.cfg made
/// again with os-prober off; no boot entry, as the source had none; nothing
/// for the swap file, which is a file of the backup.
///
/// The open point, for the user to decide: with no directory of this
/// system's on the ESP and no entry to name one, grub-install's
/// --bootloader-id is `bootloader_id`'s default, "debian", as for a Devuan
/// installed with --removable (`peppermint_not_removable_only`).  It adds an
/// EFI/debian that the source didn't have, and leaves EFI/BOOT alone.
/// Beside another Linux it is worse: `vendefoul_shared_esp_is_open`.
/// Peppermint's step (load/peppermint.rs) runs the installer's
/// `--removable` again instead; it isn't used here until the user says so.
#[test]
fn vendefoul_plan() {
    let (b, bt) = planned(&tree());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.notes.is_empty(), "{:?}", b.notes);
    let all = plan_text(&b);
    let made = |tool: &str, uuid: &str, dev: &str| {
        all.lines()
            .any(|l| l.starts_with(tool) && l.contains(uuid) && l.contains(dev))
    };
    assert!(made("mkfs.fat ", "-i 7E4D0001 ", "/dev/vdb1"), "{all}");
    assert!(
        made("mke2fs ", &format!("-U {ROOT} "), "/dev/vdb2"),
        "{all}"
    );
    assert!(
        !all.contains("mkswap") && !all.contains("cryptsetup luks"),
        "{all}"
    );

    let i = bt
        .find("chroot /mnt/bko-target update-initramfs -u -k all\n")
        .expect(&bt);
    let g = bt.find(&install("debian")).expect(&bt);
    let off = bt
        .find("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober")
        .expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    assert!(i < g && g < off && off < cfg, "{bt}");
    assert_eq!(bt.matches("grub-install ").count(), 1, "{bt}");
    assert!(
        !bt.contains("i386-pc")
            && !bt.contains("efibootmgr")
            && !bt.contains("EFI/BOOT")
            && !bt.contains("removable"),
        "{bt}"
    );
}

/// The firmware's entry for EFI/BOOT on the disk (many machines make one):
/// it names no directory of the system's, so GRUB goes where it does
/// without it, and the entry is made again.
#[test]
fn vendefoul_firmware_entry() {
    let t = tree();
    t.file(
        &var("Boot0001"),
        efi_load_option(
            "UEFI OS",
            1,
            2048,
            71680,
            ESP_PARTUUID,
            "\\EFI\\BOOT\\BOOTX64.EFI",
        ),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
    let (b, bt) = planned(&t);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(bt.contains(&install("debian")), "{bt}");
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'UEFI OS' --loader '\\EFI\\BOOT\\BOOTX64.EFI'\n"), "{bt}");
}

/// The system as Lupinus leaves its ESP: EFI/vendefoulwolf, no EFI/BOOT.
fn lupinus_tree() -> Tree {
    let t = tree();
    std::fs::remove_dir_all(t.p("/boot/efi/EFI/BOOT")).unwrap();
    t.file("/boot/efi/EFI/vendefoulwolf/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/vendefoulwolf/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/vendefoulwolf/grub.cfg", stub());
    t
}

/// Lupinus, the image's other installer: a plain grub-install, so GRUB in
/// EFI/vendefoulwolf (os-release's NAME) only, with no EFI/BOOT and, as it
/// binds no efivarfs, no entry.  With no other directory on the ESP, GRUB
/// goes there again (beside another Linux's it may not:
/// `vendefoul_shared_esp_is_open`), and nothing starts the restored disk
/// that didn't start the source.
#[test]
fn vendefoul_by_lupinus() {
    let (b, bt) = planned(&lupinus_tree());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(bt.contains(&install("vendefoulwolf")), "{bt}");
    assert_eq!(bt.matches("grub-install ").count(), 1, "{bt}");
    assert!(!bt.contains("efibootmgr"), "{bt}");
}

/// The same open point on an ESP shared with another Linux: GRUB goes into
/// that system's directory, over its own, with or without its boot entry,
/// and the plan doesn't say so.  By either installer:
/// - Refracta's EFI/BOOT only: the other's directory is the only one there;
/// - Lupinus's EFI/vendefoulwolf beside it: load doesn't know that directory
///   for this system's.  The os-release ID is "vendefoul", and
///   `GRUB_DISTRIBUTOR` is a command, which load doesn't run, so the first
///   directory listed is taken (`esp_bootloader_id`), or the entry's.
///   EFI/vendefoulwolf is then not made again.
///
/// What load does today, not what it should.  Peppermint's step refuses such
/// a source of its own; for this one it would have to count both "vendefoul"
/// and "vendefoulwolf" as the system's directories.
#[test]
fn vendefoul_shared_esp_is_open() {
    for other in ["debian", "ubuntu"] {
        for lupinus in [false, true] {
            for with_entry in [false, true] {
                let t = if lupinus { lupinus_tree() } else { tree() };
                let dir = format!("/boot/efi/EFI/{other}");
                t.file(&format!("{dir}/shimx64.efi"), vec![5u8; 300])
                    .file(&format!("{dir}/grubx64.efi"), vec![6u8; 400])
                    .file(&format!("{dir}/grub.cfg"), "configfile x\n");
                if with_entry {
                    let file = format!("\\EFI\\{other}\\shimx64.efi");
                    t.file(
                        &var("Boot0001"),
                        efi_load_option(other, 1, 2048, 71680, ESP_PARTUUID, &file),
                    )
                    .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0, 1, 0]);
                    // Lupinus's has nothing in EFI/BOOT for the disk's own
                    // entry: the other's GRUB started it.
                    if lupinus {
                        t.file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
                    }
                }
                let (b, bt) = planned(&t);
                let case = format!("{other}, lupinus {lupinus}, entry {with_entry}: {bt}");
                assert!(b.problems.is_empty(), "{:?} {case}", b.problems);
                assert!(b.notes.is_empty(), "{:?} {case}", b.notes);
                assert!(bt.contains(&install(other)), "{case}");
                assert_eq!(bt.matches("grub-install ").count(), 1, "{case}");
            }
        }
    }
}
