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

/// grub-install as Refracta ran it, but for the entry: at the removable path.
const REMOVABLE: &str = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=vendefoul --removable --no-nvram\n";

/// T's boot entry Boot000NUM, first in `BootOrder` and the one that booted.
fn entry_first(t: &Tree, num: u8, label: &str, file: &str) {
    t.file(
        &var(&format!("Boot000{num}")),
        efi_load_option(label, 1, 2048, 71680, ESP_PARTUUID, file),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, num, 0, 2, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, num, 0]);
}

/// What the refusals beside another system say to do.
const WAY_OUT: &str = "if the other system is gone, delete its directory and boot entries; if it's on another disk, leave that disk out (--exclude-disk); then dump and back up again";

/// The refusal with a directory of this system's own (MINE), but OTHER's first.
fn other_first(mine: &str, other: &str) -> String {
    format!(
        "Vendefoul Wolf: GRUB's ESP or the boot entries of the backed-up disks have Vendefoul Wolf's EFI/{mine} and another system's EFI/{other}, and the boot entries, or with none the ESP's file list, put EFI/{other} first: load would install Vendefoul Wolf's GRUB into EFI/{other}, so it doesn't guess (put a boot entry for Vendefoul Wolf's own directory first and restart from it, then dump and back up again; or, {WAY_OUT})"
    )
}

/// The refusal with OTHER's GRUB and no directory of this system's own.
fn only_other(other: &str) -> String {
    format!(
        "Vendefoul Wolf: GRUB's ESP or the boot entries of the backed-up disks have another system's GRUB (EFI/{other}) and no directory of Vendefoul Wolf's (EFI/vendefoul or EFI/vendefoulwolf), so whether EFI/BOOT is Vendefoul Wolf's GRUB (its installer's grub-install --removable) can't be told: load won't install into the other system's directory or guess ({WAY_OUT})"
    )
}

/// Windows's boot entry, Boot0000; `BootOrder` is the test's to set.
fn windows_entry(t: &Tree) {
    t.file(
        &var("Boot0000"),
        efi_load_option(
            "Windows Boot Manager",
            1,
            2048,
            71680,
            ESP_PARTUUID,
            "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
        ),
    );
}

/// Another Linux's shim and GRUB in EFI/DIR, on the same ESP.
fn other_linux(t: &Tree, dir: &str) {
    let dir = format!("/boot/efi/EFI/{dir}");
    t.file(&format!("{dir}/shimx64.efi"), vec![5u8; 300])
        .file(&format!("{dir}/grubx64.efi"), vec![6u8; 400])
        .file(&format!("{dir}/grub.cfg"), "configfile x\n");
}

/// T's plan is refused, with WANT its one problem, and has no grub-install.
fn refused(t: &Tree, want: &str) {
    let (b, bt) = planned(t);
    assert_eq!(b.problems, [want], "{bt}");
    assert!(!bt.contains("grub-install"), "{want}: {bt}");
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

/// Planned: both file systems made with their UUIDs, so fstab stays right;
/// update-initramfs for each kernel; GRUB for UEFI only, whatever grub-pc
/// says, at the removable path only, as Refracta's `grub-install
/// --bootloader-id=vendefoul --removable` put it (load/peppermint.rs; user,
/// 2026-12-28), so no EFI/debian; the check that the fallback loader is the
/// restored system's; grub.cfg made again with os-prober off; no boot entry,
/// as the source had none; nothing for the swap file, which is a file of the
/// backup.
#[test]
fn vendefoul_plan() {
    let (b, bt) = planned(&tree());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(
        b.notes,
        [
            "Vendefoul Wolf: shim and GRUB at the removable path only (EFI/BOOT/BOOTX64.EFI), as its installer's grub-install --removable put them; made there again the same way, with no EFI/vendefoul directory and no NVRAM write"
        ]
    );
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
    let g = bt.find(REMOVABLE).expect(&bt);
    let chk = bt
        .find("&& cmp -s /boot/efi/EFI/BOOT/BOOTX64.EFI \"$f\" && exit 0; done;")
        .expect(&bt);
    let off = bt
        .find("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober")
        .expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    assert!(i < g && g < chk && chk < off && off < cfg, "{bt}");
    assert_eq!(
        bt.matches("chroot /mnt/bko-target grub-install ").count(),
        1,
        "{bt}"
    );
    assert!(
        !bt.contains("i386-pc") && !bt.contains("efibootmgr") && !bt.contains("debian"),
        "{bt}"
    );
}

/// The firmware's entry for EFI/BOOT on the disk (many machines make one):
/// it names no directory, so GRUB goes where it does without it, and the
/// entry is made again.
#[test]
fn vendefoul_firmware_entry() {
    let t = tree();
    entry_first(&t, 1, "UEFI OS", "\\EFI\\BOOT\\BOOTX64.EFI");
    let (b, bt) = planned(&t);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(bt.contains(REMOVABLE), "{bt}");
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
/// binds no efivarfs, no entry.  GRUB goes there again, by the generic step,
/// and nothing starts the restored disk that didn't start the source.
#[test]
fn vendefoul_by_lupinus() {
    let (b, bt) = planned(&lupinus_tree());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(bt.contains(&install("vendefoulwolf")), "{bt}");
    assert_eq!(bt.matches("grub-install ").count(), 1, "{bt}");
    assert!(!bt.contains("efibootmgr"), "{bt}");
}

/// On an ESP shared with another Linux, by its directory, its boot entry or
/// both, the plan is refused by either installer, and no grub-install runs:
/// - Refracta's EFI/BOOT only: it may be either system's GRUB;
/// - Lupinus's EFI/vendefoulwolf beside it: `bootloader_id` picks the other's
///   (with no entry, when the loaders differ:
///   `vendefoul_same_loaders_as_debian`).
#[test]
fn vendefoul_shared_esp_is_refused() {
    for other in ["debian", "ubuntu"] {
        for (with_dir, with_entry) in [(true, false), (true, true), (false, true)] {
            for lupinus in [false, true] {
                let t = if lupinus { lupinus_tree() } else { tree() };
                if with_dir {
                    other_linux(&t, other);
                }
                if with_entry {
                    entry_first(&t, 1, other, &format!("\\EFI\\{other}\\shimx64.efi"));
                }
                let want = if lupinus {
                    other_first("vendefoulwolf", other)
                } else {
                    only_other(other)
                };
                refused(&t, &want);
            }
        }
    }
    // A literal GRUB_DISTRIBUTOR, a person's edit, doesn't make a Debian's
    // directory this system's.
    let t = tree();
    other_linux(&t, "debian");
    t.file("/etc/default/grub", "GRUB_DISTRIBUTOR=\"Debian\"\n");
    let (b, bt) = planned(&t);
    assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
    assert!(!bt.contains("grub-install"), "{bt}");
}

/// Lupinus beside a Debian with the same signed packages, no entry: the two
/// directories' loaders are byte copies, and then `bootloader_id` picks the
/// one that isn't EFI/debian, this system's own.
#[test]
fn vendefoul_same_loaders_as_debian() {
    let t = lupinus_tree();
    t.file("/boot/efi/EFI/debian/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/debian/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/debian/grub.cfg", "configfile x\n");
    let (b, bt) = planned(&t);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(bt.contains(&install("vendefoulwolf")), "{bt}");
    assert_eq!(bt.matches("grub-install ").count(), 1, "{bt}");
}

/// Its own directory's entry first in `BootOrder`, but started by Ubuntu's:
/// the entry that started the source ranks first, so it's refused until the
/// person restarts from its own.
#[test]
fn vendefoul_entry_first_but_not_started_from() {
    let t = lupinus_tree();
    other_linux(&t, "ubuntu");
    entry_first(&t, 3, "ubuntu", "\\EFI\\ubuntu\\shimx64.efi");
    entry_first(&t, 1, "vendefoulwolf", "\\EFI\\vendefoulwolf\\shimx64.efi");
    t.file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0, 3, 0, 2, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 3, 0]);
    refused(&t, &other_first("vendefoulwolf", "ubuntu"));
    t.file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
    let (b, bt) = planned(&t);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(bt.contains(&install("vendefoulwolf")), "{bt}");
}

/// Ubuntu on a second disk with an ESP of its own, by its boot entry: refused
/// too; with that disk left out of the dump, as the refusal says, GRUB goes
/// where it does alone.
#[test]
fn vendefoul_other_linux_on_another_disk() {
    const PARTUUID: &str = "7e4def00-0000-4000-8000-0000000000c1";
    for lupinus in [false, true] {
        let t = if lupinus { lupinus_tree() } else { tree() };
        let mut img = vec![0u8; 40 * MIB];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "7e4def00-0000-4000-8000-00000000d15d",
                parts: vec![(ESP, PARTUUID, 2048, 73727, 0, "")],
            },
        );
        put(&mut img, 2048, &fat::sample::fat32(71680, 0x7e4d_0002, ""));
        t.disk("vdc", "254:32", &img, 512)
            .partition("vdc", "vdc1", "254:33", 1, 2048, 71680, &img)
            .symlink(&format!("/dev/disk/by-partuuid/{PARTUUID}"), "../../vdc1")
            .file(
                &var("Boot0001"),
                efi_load_option(
                    "ubuntu",
                    1,
                    2048,
                    71680,
                    PARTUUID,
                    "\\EFI\\ubuntu\\shimx64.efi",
                ),
            )
            .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0, 1, 0]);
        let (b, bt) = planned(&t);
        let want = if lupinus {
            other_first("vendefoulwolf", "ubuntu")
        } else {
            only_other("ubuntu")
        };
        assert!(b.problems.contains(&want), "{:?}", b.problems);
        assert!(!bt.contains("grub-install"), "{bt}");

        let sys = crate::sys::Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let (only, exclude) = crate::report::choose_disks(&sys, &[], &["vdc".to_string()]).unwrap();
        let v = crate::report::build_with(
            &sys,
            crate::osrel::read(&sys).as_ref(),
            "2026-11-04T00:00:00Z",
            &only,
            &exclude,
            &crate::luksheader::Options::default(),
        )
        .unwrap();
        let b = plan(&super::without_sizes(v), &[]);
        let bt = plan_text_of(b.stage(Stage::Boot));
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let want = if lupinus {
            install("vendefoulwolf")
        } else {
            REMOVABLE.to_string()
        };
        assert!(bt.contains(&want), "{bt}");
        assert_eq!(
            bt.matches("chroot /mnt/bko-target grub-install ").count(),
            1,
            "{bt}"
        );
    }
}

/// Lupinus, then Refracta on the same ESP: GRUB goes in the directory, and
/// EFI/BOOT, which starts the disk, stays as the backup has it.
#[test]
fn vendefoul_by_both_installers() {
    let t = tree();
    t.file("/boot/efi/EFI/vendefoulwolf/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/vendefoulwolf/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/vendefoulwolf/grub.cfg", stub());
    let (b, bt) = planned(&t);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(bt.contains(&install("vendefoulwolf")), "{bt}");
    assert_eq!(bt.matches("grub-install ").count(), 1, "{bt}");
    assert!(!bt.contains("EFI/BOOT"), "{bt}");
}

/// No fallback loader and no directory of its own: refused, alone, with
/// Windows's files, and with its entry (the generic step would write into
/// EFI/Microsoft then, else make an EFI/debian).
#[test]
fn vendefoul_without_a_loader() {
    for whole_dir in [false, true] {
        for (files, entry) in [(false, false), (true, false), (true, true)] {
            let t = tree();
            if whole_dir {
                std::fs::remove_dir_all(t.p("/boot/efi/EFI/BOOT")).unwrap();
            } else {
                std::fs::remove_file(t.p("/boot/efi/EFI/BOOT/BOOTX64.EFI")).unwrap();
            }
            if files {
                t.file("/boot/efi/EFI/Microsoft/Boot/bootmgfw.efi", vec![9u8; 500]);
            }
            if entry {
                windows_entry(&t);
                t.file(&var("BootOrder"), [7u8, 0, 0, 0, 0, 0, 2, 0]);
            }
            refused(
                &t,
                "Vendefoul Wolf: the dump lists no EFI/BOOT/BOOTX64.EFI on GRUB's ESP and no GRUB in Vendefoul Wolf's own directory (EFI/vendefoul or EFI/vendefoulwolf), so where Vendefoul Wolf's GRUB goes can't be told: load won't add a directory that the source doesn't have, or write into another system's (install GRUB again on the source, then dump and back up again)",
            );
        }
    }
}

/// Beside another Linux, but with GRUB sure to go in a directory of this
/// system's own: its boot entry is first, or, with no entry, its directory.
/// Then it goes there by the generic step, and nowhere else.
#[test]
fn vendefoul_own_directory_beside_another() {
    for own in ["vendefoul", "vendefoulwolf"] {
        for (other, with_entry) in [("ubuntu", true), ("void_grub", false)] {
            let t = tree();
            t.file(&format!("/boot/efi/EFI/{own}/shimx64.efi"), vec![1u8; 300])
                .file(&format!("/boot/efi/EFI/{own}/grubx64.efi"), vec![2u8; 400]);
            other_linux(&t, other);
            if with_entry {
                entry_first(&t, 1, own, &format!("\\EFI\\{own}\\shimx64.efi"));
            }
            let (b, bt) = planned(&t);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            assert!(bt.contains(&install(own)), "{bt}");
            assert_eq!(
                bt.matches("chroot /mnt/bko-target grub-install ").count(),
                1,
                "{bt}"
            );
            assert!(!bt.contains(&format!("EFI/{other}")), "{bt}");
        }
    }
}

/// Windows on the same ESP: its loader is no GRUB, so each installer's GRUB
/// goes where it does alone, with or without Windows's entry.
#[test]
fn vendefoul_beside_windows() {
    for lupinus in [false, true] {
        for with_entry in [false, true] {
            let t = if lupinus { lupinus_tree() } else { tree() };
            t.file("/boot/efi/EFI/Microsoft/Boot/bootmgfw.efi", vec![9u8; 500])
                .file("/boot/efi/EFI/Microsoft/Boot/BCD", vec![8u8; 100]);
            if with_entry {
                windows_entry(&t);
                t.file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0, 0, 0]);
            }
            if lupinus && with_entry {
                // As Peppermint's step: Windows's entry is the only one that
                // names a directory, and it isn't this system's.
                refused(&t, &other_first("vendefoulwolf", "Microsoft"));
                continue;
            }
            let (b, bt) = planned(&t);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let want = if lupinus {
                install("vendefoulwolf")
            } else {
                REMOVABLE.to_string()
            };
            assert!(bt.contains(&want), "{bt}");
            assert_eq!(
                bt.matches("chroot /mnt/bko-target grub-install ").count(),
                1,
                "{bt}"
            );
            assert!(!bt.contains("EFI/Microsoft"), "{bt}");
        }
    }
}

/// The fallback loader another's: a copy of Windows's or of systemd-boot, or
/// with no stub grub.cfg beside it.  grub-install --removable would write
/// over it, so the plan is refused.
#[test]
fn vendefoul_fallback_of_another() {
    for other in [
        "EFI/Microsoft/Boot/bootmgfw.efi",
        "EFI/systemd/systemd-bootx64.efi",
    ] {
        let t = tree();
        let loader = vec![4u8; 700];
        t.file(&format!("/boot/efi/{other}"), &loader)
            .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &loader);
        refused(
            &t,
            &format!(
                "Vendefoul Wolf: its ESP's fallback loader EFI/BOOT/BOOTX64.EFI is a copy of {other}, another loader's, not Vendefoul Wolf's GRUB: grub-install --removable would overwrite it, so load doesn't guess"
            ),
        );
    }
    let t = tree();
    std::fs::remove_file(t.p("/boot/efi/EFI/BOOT/grub.cfg")).unwrap();
    refused(
        &t,
        "Vendefoul Wolf: its ESP has EFI/BOOT/BOOTX64.EFI but no EFI/BOOT/grub.cfg, the stub its installer's grub-install --removable writes beside it with grub-efi-amd64-signed installed, so whether the fallback loader is Vendefoul Wolf's GRUB can't be told: grub-install --removable would overwrite it, so load doesn't guess",
    );
}

/// The step is for the systems of its table alone: the same disk as Devuan 6
/// (base-files' own os-release) goes the generic way, with no word about it:
/// GRUB in EFI/debian, `bootloader_id`'s default, or over the only
/// directory there (sparky.md's rule).
#[test]
fn vendefoul_disk_as_devuan() {
    for ubuntu in [false, true] {
        let t = tree();
        t.file("/usr/lib/os-release", "PRETTY_NAME=\"Devuan GNU/Linux 6 (excalibur)\"\nNAME=\"Devuan GNU/Linux\"\nVERSION_ID=\"6\"\nVERSION=\"6 (excalibur)\"\nVERSION_CODENAME=\"excalibur\"\nID=devuan\nID_LIKE=debian\n");
        if ubuntu {
            other_linux(&t, "ubuntu");
        }
        let (b, bt) = planned(&t);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(b.notes.is_empty(), "{:?}", b.notes);
        let id = if ubuntu { "ubuntu" } else { "debian" };
        assert!(bt.contains(&install(id)), "{bt}");
        assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
        assert!(!bt.contains("removable"), "{bt}");
    }
}
