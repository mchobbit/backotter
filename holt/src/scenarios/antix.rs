//! antiX 26.1 (docs/design/antix.md): what its installer (gazelle-installer,
//! "minstall") lays out on a BIOS machine, as `antix-bootstrap.sh` makes it
//! for `BackShot1` on the A100: an MBR (dos) disk, ext4 / (`rootantiX26`,
//! bootable) first and a swap partition (`swapantiX`, type 0x83 as minstall
//! leaves a new partition) after it, GRUB's boot.img in the MBR and core.img
//! in the gap.  Its os-release is Debian 13's verbatim (antiX says what it is
//! only in /etc/lsb-release and /etc/antix-version), so the Debian 13 row
//! takes it; runit is PID 1 and there is no systemd at all; two kernels
//! (antiX's "Legacy" 5.10 and "Modern" 6.6) under initramfs-tools.  The
//! restore is Debian 13's BIOS path: grub-install --target=i386-pc onto the
//! disk debconf names, update-grub with os-prober off, update-initramfs for
//! every kernel, and nothing of systemd or of UEFI.

use super::{arr, plan_text, put, run, s};
use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::{Built, Cmd};
use crate::parttable::build::mbr_entry;
use crate::probe::{ext, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
/// antiX 26.1's two kernels: "Legacy" (vmlinuz on the ISO) and "Modern"
/// (vmlinuz1), the one update-grub puts first and this boot runs.
const KV_LEGACY: &str = "5.10.256-antix.1-amd64-smp";
const KV: &str = "6.6.139-antix.1-amd64-smp";
/// `ext::sample::image`'s UUID, and `misc::sample::swap`'s.
const ROOT_UUID: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
const SWAP_UUID: &str = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
/// The rehearsal's NVMe (antix-bootstrap-qemu.sh), as udev names it.
const BY_ID: &str = "disk/by-id/nvme-QEMU_NVMe_Ctrl_BKOANXTEST";
/// antiX 26.1's /usr/lib/os-release, which /etc/os-release links to.
const OS_RELEASE: &str = "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nVERSION=\"13 (trixie)\"\nVERSION_CODENAME=trixie\nDEBIAN_VERSION_FULL=13.7\nID=debian\nHOME_URL=\"https://www.debian.org/\"\nSUPPORT_URL=\"https://www.debian.org/support\"\nBUG_REPORT_URL=\"https://bugs.debian.org/\"\n";
/// antiX's /etc/default/grub, in short: its init-diversity block makes
/// GRUB_DEFAULT saved.
const DEFAULT_GRUB: &str = "GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet selinux=0\"\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_DISABLE_OS_PROBER=false\nGRUB_GFXMODE=1024x768\nif [ -e /usr/lib/init-diversity ] || [ -e /lib/init-diversity ] ; then\n\tGRUB_DEFAULT=saved\n\tGRUB_SAVEDEFAULT=true\n\tGRUB_DISABLE_SUBMENU=y\nfi\nif [ -f /etc/lsb-release ]; then\n\tGRUB_DISTRIBUTOR=`grep PRETTY_NAME /etc/lsb-release | cut -d= -f2 | cut -d\\\" -f2 2> /dev/null || echo Debian`\nfi\n";
/// The menu entries' name: GRUB_DISTRIBUTOR from lsb-release's PRETTY_NAME.
const OS: &str = "antiX-26.1 Stephen Kapos GNU/Linux";

/// The machine antix-bootstrap.sh leaves: nvme0n1 (48 MiB here), MBR with
/// disk identifier 0x5eed0a26, p1 ext4 / from 1 MiB (bootable), p2 swap.
fn antix() -> Tree {
    let t = Tree::new("scn-antix");
    let mut img = vec![0u8; 48 * MIB];
    img[..512].copy_from_slice(&grub::grub2_boot_img(1));
    img[440..444].copy_from_slice(&0x5eed_0a26u32.to_le_bytes());
    put(&mut img, 1, &grub::grub2_diskboot_img());
    mbr_entry(&mut img[..512], 0, 0x80, 0x83, 2048, 65536);
    mbr_entry(&mut img[..512], 1, 0, 0x83, 67584, 26624);
    put(
        &mut img,
        2048,
        // Debian 13's mke2fs.conf ext4 defaults: has_journal, ext_attr,
        // resize_inode, dir_index, orphan_file; filetype, extent, 64bit,
        // flex_bg, metadata_csum_seed; sparse_super, large_file, huge_file,
        // dir_nlink, extra_isize, metadata_csum.
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20 | 0x1000,
            0x2 | 0x40 | 0x80 | 0x200 | 0x2000,
            0x1 | 0x2 | 0x8 | 0x20 | 0x40 | 0x400,
            "rootantiX26",
        ),
    );
    put(&mut img, 67584, &misc::sample::swap(1024, "swapantiX"));
    let (r, w) = (ROOT_UUID, SWAP_UUID);
    let k = KV;
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 65536, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 67584, 26624, &img)
        .file("/sys/block/nvme0n1/device/model", "QEMU NVMe Ctrl\n")
        .file("/sys/block/nvme0n1/device/serial", "BKOANXTEST\n")
        .file("/run/udev/data/b259:0", format!("S:{BY_ID}\nE:ID_SERIAL_SHORT=BKOANXTEST\nE:ID_PART_TABLE_TYPE=dos\nE:ID_PART_TABLE_UUID=5eed0a26\n"))
        .file("/run/udev/data/b259:1", format!("S:disk/by-uuid/{r}\nS:disk/by-label/rootantiX26\nE:ID_FS_TYPE=ext4\nE:ID_FS_UUID={r}\nE:ID_FS_LABEL=rootantiX26\nE:ID_FS_USAGE=filesystem\nE:ID_FS_VERSION=1.0\nE:ID_PART_ENTRY_SCHEME=dos\nE:ID_PART_ENTRY_TYPE=0x83\nE:ID_PART_ENTRY_UUID=5eed0a26-01\nE:ID_PART_ENTRY_FLAGS=0x80\n"))
        .file("/run/udev/data/b259:2", format!("S:disk/by-uuid/{w}\nS:disk/by-label/swapantiX\nE:ID_FS_TYPE=swap\nE:ID_FS_UUID={w}\nE:ID_FS_LABEL=swapantiX\nE:ID_FS_USAGE=other\nE:ID_PART_ENTRY_SCHEME=dos\nE:ID_PART_ENTRY_TYPE=0x83\nE:ID_PART_ENTRY_UUID=5eed0a26-02\n"))
        .file("/proc/self/mountinfo", "26 1 259:1 / / rw,noatime shared:1 - ext4 /dev/nvme0n1p1 rw,lazytime\n28 26 0:5 / /dev rw - devtmpfs udev rw\n")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/nvme0n1p2 partition 13308 0 -2\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} root=UUID={r} ro quiet selinux=0\n"))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "thinkpad\n")
        .file("/etc/os-release", OS_RELEASE)
        .file("/etc/debian_version", "13.7\n")
        .file("/etc/lsb-release", "PRETTY_NAME=\"antiX-26.1 Stephen Kapos\"\nDISTRIB_ID=antiX\nDISTRIB_RELEASE=26.1\nDISTRIB_CODENAME=trixie\nDISTRIB_DESCRIPTION=\"antiX\"\n")
        .file("/etc/antix-version", "antiX-26.1_x64-full Stephen Kapos 28 September 2026\n")
        // minstall's makeFstab, as antix-bootstrap.sh writes it.
        .file("/etc/fstab", format!("# Pluggable devices are handled by uDev, they are not in fstab\nUUID={r} / ext4 noatime,lazytime 1 1\nUUID={w} swap swap discard=once 0 0\n"))
        .file("/etc/crypttab", "")
        // runit, not systemd: no /etc/systemd, no systemctl.
        .file("/etc/runit/1", "#!/bin/sh\n")
        .file("/etc/sv/ssh/run", "#!/bin/sh\nexec /usr/sbin/sshd -D -e\n")
        .symlink("/etc/runit/runsvdir/default/ssh", "../../../sv/ssh")
        .symlink("/etc/runit/runsvdir/current", "default")
        .dir("/usr/lib/init-diversity")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\nCOMPRESS=zstd\n")
        .file("/var/lib/dpkg/status", "Package: grub-pc\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.12-9+deb13u2\n\nPackage: initramfs-tools\nStatus: install ok installed\nArchitecture: all\nVersion: 0.148.4\n\nPackage: runit-init-antix\nStatus: install ok installed\nArchitecture: all\nVersion: 2.2.0-5.0nosystemd1\n\nPackage: e2fsprogs\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.47.2-3+b3\n")
        // minstall's debconf-set-selections: the disk by its by-id link.
        .file("/var/cache/debconf/config.dat", format!("Name: grub-pc/install_devices\nTemplate: grub-pc/install_devices\nValue: /dev/{BY_ID}\nOwners: grub-pc\nFlags: seen\n\n"))
        .file("/boot/grub/i386-pc/normal.mod", "x")
        .file("/boot/grub/i386-pc/core.img", "x")
        .file("/boot/grub/grubenv", format!("# GRUB Environment Block\nsaved_entry={OS}, with Linux {k}\n{}", "#".repeat(1024 - 51 - OS.len() - k.len())))
        .file("/boot/grub/grub.cfg", format!("insmod part_msdos\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {r}\nmenuentry '{OS}, with Linux {k}' {{\n\tlinux\t/boot/vmlinuz-{k} root=UUID={r} ro quiet selinux=0\n\tinitrd\t/boot/initrd.img-{k}\n}}\nmenuentry '{OS}, with Linux {KV_LEGACY}' {{\n\tlinux\t/boot/vmlinuz-{KV_LEGACY} root=UUID={r} ro quiet selinux=0\n\tinitrd\t/boot/initrd.img-{KV_LEGACY}\n}}\n"))
        .file("/etc/default/grub", DEFAULT_GRUB)
        .dir("/etc/default/grub.d");
    for kv in [KV_LEGACY, KV] {
        t.file(&format!("/boot/vmlinuz-{kv}"), "k")
            .file(&format!("/boot/initrd.img-{kv}"), "i")
            .file(
                &format!("/boot/config-{kv}"),
                "CONFIG_EXT4_FS=m\nCONFIG_BLK_DEV_NVME=y\n",
            )
            .file(&format!("/boot/System.map-{kv}"), "")
            .dir(&format!("/usr/lib/modules/{kv}/kernel"));
    }
    t
}

/// The antiX machine read back and planned for the same disk, as
/// `BackShot1`'s bs1-restore maps it.
fn antix_plan(t: &Tree) -> (Value, Built) {
    let v = run(t, true, FakeRunner::default());
    let b = plan_of(&v);
    (v, b)
}

/// The plan for a dumped layout, nvme0n1 mapped onto itself.
fn plan_of(v: &Value) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "nvme0n1".into())],
            ..Mapping::default()
        },
    )
}

/// The dump: Debian 13 by its os-release, BIOS, the dos table with its
/// identifier, GRUB in the MBR and gap, the bootable ext4 and the swap in
/// its 0x83 partition, both labels, the two kernels, initramfs-tools.
#[test]
fn antix_dump() {
    let (v, _) = antix_plan(&antix());
    assert_eq!(
        (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
        ("debian", "13")
    );
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    let disk = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(disk, &["name"]), "nvme0n1");
    assert_eq!(s(disk, &["partition_table", "type"]), "dos");
    assert_eq!(s(disk, &["partition_table", "disk_signature"]), "5eed0a26");
    assert_eq!(s(disk, &["boot_code", "kind"]), "grub2");
    assert_eq!(s(disk, &["boot_code", "grub_core_in"]), "post-mbr-gap");
    let parts = arr(disk, &["partitions"]);
    assert_eq!(parts.len(), 2);
    assert_eq!(s(&parts[0], &["content", "type"]), "ext4");
    assert_eq!(s(&parts[0], &["content", "label"]), "rootantiX26");
    assert_eq!(parts[0].get("bootable"), Some(&Value::Bool(true)));
    assert_eq!(arr(&parts[0], &["mounted_at"])[0].as_str(), Some("/"));
    assert_eq!(s(&parts[1], &["content", "type"]), "swap");
    assert_eq!(s(&parts[1], &["content", "label"]), "swapantiX");
    assert_eq!(s(&parts[1], &["content", "uuid"]), SWAP_UUID);
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(s(&v, &["boot", "loader", "firmware"]), "bios");
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    assert_eq!(arr(&v, &["boot", "kernels", "installed"]).len(), 2);
}

/// The plan: the table and both filesystems as they were (the disk
/// identifier, the boot flag, the swap's 0x83 type, labels and UUIDs), /
/// mounted with fstab's options, then update-initramfs for both kernels,
/// grub-install --target=i386-pc onto the disk, update-grub with os-prober
/// off; nothing of UEFI or systemd (antiX has neither).
#[test]
fn antix_plan_is_debian_bios() {
    let (v, b) = antix_plan(&antix());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // GRUB's disk comes from debconf's grub-pc/install_devices (minstall's
    // by-id link), not from the MBR fallback: the dump carries it, the plan
    // says so, and with the MBR's GRUB gone from the layout the same
    // grub-install is still planned.  A name nothing resolves, with no MBR
    // to fall back on, plans none: the check has teeth.
    assert_eq!(
        s(&v, &["boot", "grub", "debconf", "grub-pc/install_devices"]),
        format!("/dev/{BY_ID}")
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n
                .starts_with("debconf's grub-pc/install_devices still names the source's disks")),
        "{:?}",
        b.notes
    );
    let gi = "chroot /mnt/bko-target grub-install --target=i386-pc /dev/nvme0n1\n";
    let mut no_mbr = v.clone();
    no_mbr
        .at_mut(&["storage", "disks", "0", "boot_code"])
        .unwrap()
        .put("kind", "none");
    let nb = plan_of(&no_mbr);
    assert!(nb.problems.is_empty(), "{:?}", nb.problems);
    let nbt: String = nb.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert_eq!(nbt.matches(gi).count(), 1, "{nbt}");
    no_mbr.at_mut(&["boot", "grub", "debconf"]).unwrap().put(
        "grub-pc/install_devices",
        "/dev/disk/by-id/nvme-NOT_THIS_DISK",
    );
    let stale = plan_of(&no_mbr);
    assert!(
        !plan_text(&stale).contains("grub-install"),
        "{}",
        plan_text(&stale)
    );
    assert!(
        stale
            .problems
            .iter()
            .any(|p| p.starts_with("BIOS GRUB: no install device")),
        "{:?}",
        stale.problems
    );
    let p = plan_text(&b);
    for want in [
        "label: dos\nlabel-id: 0x5eed0a26\n",
        "/dev/nvme0n1p1 : start=2048, size=65536, type=83, bootable\n/dev/nvme0n1p2 : start=67584, size=26624, type=83\n",
        &format!("-U {ROOT_UUID} -L rootantiX26 "),
        &format!("mkswap -U {SWAP_UUID} -L swapantiX --pagesize 4096 /dev/nvme0n1p2\n"),
        "mount -t ext4 -o noatime,lazytime /dev/nvme0n1p1 /mnt/bko-target\n",
    ] {
        assert!(p.contains(want), "{want}\n{p}");
    }
    for never in [
        "efibootmgr",
        "x86_64-efi",
        "systemctl",
        "systemd-machine-id-setup",
        "bootctl",
        "swapon",
    ] {
        assert!(!p.contains(never), "{never}\n{p}");
    }
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let ird = bt.find("update-initramfs -u -k all;").expect(&bt);
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    let g = bt.find(gi).expect(&bt);
    let off = bt.find("# os-prober off").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C update-grub\n")
        .expect(&bt);
    assert!(ird < g && g < off && off < cfg, "{bt}");
}

/// antiX is planned as the Debian 13 it says it is: the same machine with
/// no /etc/lsb-release or /etc/antix-version gets the same plan, so nothing
/// in bko-holt tells antiX apart (docs/design/antix.md, "bko-holt").
#[test]
fn antix_is_planned_as_debian_13() {
    let t = antix();
    let (_, b) = antix_plan(&t);
    for f in ["/etc/lsb-release", "/etc/antix-version"] {
        std::fs::remove_file(t.p(f)).unwrap();
    }
    let (_, plain) = antix_plan(&t);
    assert_eq!(plan_text(&b), plan_text(&plain));
    assert_eq!(b.notes, plain.notes);
}
