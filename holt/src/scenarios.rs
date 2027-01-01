//! Whole-system tests: fake Debian 13 machines, two Chimera Linux (BIOS
//! GRUB, UEFI systemd-boot), Fedora Kinoite, Bazzite and Aurora
//! on ostree and the Thinkpad's Gentoo (their /sys, /proc, /dev,
//! /etc, /run, /boot and /var as a directory tree, the disks as image files
//! under /dev) laid out the way Debian's installer and `BackOtter`'s test
//! guests lay real ones out, run through the full report.

use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::parttable::{BIOS_BOOT, ESP};
use crate::probe::{btrfs, ext, fat, luks, lvm, misc, zfs};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

mod anduinos;
mod antix;
mod audit_md_probe;
mod audit_probe;
mod audit_r2bugreport;
mod b5_boot_code;
mod biglinux;
mod btrfs_seed;
mod btrfs_toplevel;
mod btrfs_two_mounts;
mod bystanders;
mod cachyos;
mod centos;
mod chimera;
mod debian;
mod debian14;
mod deepin;
mod dmcrypt;
mod easyos;
mod elementary;
mod espcopies;
mod freebsd;
mod garuda;
mod gentoo;
mod gentoo_bls;
mod gnomeos;
mod guix;
mod kali;
mod kaos;
mod kdelinux;
mod kepttable;
mod linuxlite;
mod lmde7;
mod luks_keys;
mod mageia;
mod mdwhole;
mod midnightbsd;
mod mint27;
mod mocaccino;
mod mountviews;
mod mx;
mod neon;
pub(crate) mod nitrux;
mod nobara;
mod not_in_backup;
mod obarun;
mod openindiana;
mod openkylin;
mod openkylin_custom;
mod openmamba;
mod openmandriva;
mod ostree;
mod parrot;
mod pclinuxos;
mod peppermint;
mod pikaos;
mod proxmox;
mod puppy;
mod qubes;
mod rawpart;
mod rawvol;
mod records;
mod slackware;
mod solus;
mod space;
mod sparky;
mod stacks;
mod steamos;
mod tinyhat;
mod truenas;
mod tuxedo;
mod twopaths;
mod ubuntu_core;
mod ugrd;
mod ultramarine;
mod unbacked;
mod unshown;
mod vanilla;
mod vitruvian;
mod wholedisk;
mod wholeitself;
mod zfs_root;
mod zfsbootmenu;
mod zimaos;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const RAID: &str = "a19d880f-05fc-4d3b-a006-743f0f84911e";

fn put(img: &mut [u8], at_sector: usize, data: &[u8]) {
    let o = at_sector * 512;
    let n = data.len().min(img.len() - o);
    img[o..o + n].copy_from_slice(&data[..n]);
}

fn run(t: &Tree, privileged: bool, runner: FakeRunner) -> Value {
    run_tz(t, privileged, runner, None)
}

/// run, with the kernel's `sys_tz` as `sys_tz` (`Sys::with_sys_tz`).
fn run_tz(t: &Tree, privileged: bool, runner: FakeRunner, sys_tz: Option<i32>) -> Value {
    let sys = Sys::new(t.root(), Box::new(runner), privileged).with_sys_tz(sys_tz);
    let os = crate::osrel::read(&sys);
    crate::osrel::check_supported(os.as_ref()).unwrap();
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    // Whatever the scenario, the output is valid JSON that reads back the same.
    // (Compared as text: a positive Int reads back as a UInt.)
    assert_eq!(
        crate::json::parse(&v.pretty()).unwrap().compact(),
        v.compact()
    );
    assert_eq!(
        crate::json::parse(&v.compact()).unwrap().compact(),
        v.compact()
    );
    // Redacted for a bug report, it still plans the same.
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
    without_sizes(v)
}

/// The dump V without its marks of a filesystem bigger than its device
/// (load/sizes.rs, whose own tests check them): most of the samples'
/// superblocks say more than the small disks of these trees have.
fn without_sizes(mut v: Value) -> Value {
    let size = |m: Option<&str>| {
        m.is_some_and(|m| {
            m.contains(" bytes), bigger than ") && m.contains(": the dump is inconsistent (")
        })
    };
    if let Some(Value::Arr(w)) = v.get_mut("warnings") {
        w.retain(|m| !size(m.as_str()));
    }
    if let Value::Obj(kv) = &mut v {
        kv.retain_mut(|(k, r)| match r {
            Value::Arr(r) if k == "restore_refused" => {
                r.retain(|m| !size(m.get_str("text")));
                !r.is_empty()
            }
            _ => true,
        });
    }
    v
}

/// This test binary, as a plan names bko-holt (its own helpers), quoted.
fn unflag_exe() -> String {
    crate::load::shell_quote(
        &std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned()),
    )
}

/// R, a plan's restore stage as text, makes the read-only snapshot PATH in the
/// btrfs mounted at TOP: under a temporary name and with its ID, from BASE; then
/// exact from the backup's AT, cloning the files that LIVE (FROM in the backup)
/// has; then in its place, and read-only.  (The steps: load/snapshots.rs.)
fn assert_shares(
    r: &str,
    top: &str,
    [path, base, at]: [&str; 3],
    id: u64,
    [from, live]: [&str; 2],
) {
    let mut rest = r;
    for step in [
        format!("# {path}: a snapshot of {base} (ID {id}, as on the source), under a temporary name until it is made exact\n"),
        format!(" btrfs-snapshot make {top} {path} {id} --new-id {id} --base {base}"),
        format!(
            " btrfs-snapshot fill {top} {path} {id} --from latest:{at} --clone-at {from} --clone-from {live} "
        ),
        format!(" btrfs-snapshot place {top} {path} {id}\n"),
        format!("btrfs property set -ts {top}/{path} ro true\n"),
    ] {
        let i = rest.find(&step).unwrap_or_else(|| panic!("no {step}after the steps before it: {r}"));
        rest = &rest[i + step.len()..];
    }
}

fn s<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    v.at(path)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no string at {path:?}"))
}

fn u(v: &Value, path: &[&str]) -> u64 {
    v.at(path)
        .and_then(Value::as_u64)
        .unwrap_or_else(|| panic!("no number at {path:?}"))
}

fn arr<'a>(v: &'a Value, path: &[&str]) -> &'a Vec<Value> {
    v.at(path)
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("no array at {path:?}"))
}

/// The debian13 test guest: BIOS, MBR, /boot ext4 (1), extended (2) holding
/// swap (5) and a btrfs root (6) in subvolume @rootfs; GRUB in the MBR and
/// the gap after it.
fn bios_btrfs() -> Tree {
    let t = Tree::new("scn-bios");
    t.debian13();
    let mut img = vec![0u8; 48 * MIB];
    img[..512].copy_from_slice(&grub::grub2_boot_img(1));
    img[440..444].copy_from_slice(&0x5eed_0001u32.to_le_bytes());
    // grub2_boot_img wrote the signature; the entries come next.
    put(&mut img, 1, &grub::grub2_diskboot_img());
    mbr_entry(&mut img[..512], 0, 0x80, 0x83, 2048, 16384); // /boot 8 MiB
    mbr_entry(&mut img[..512], 1, 0, 0x05, 18430, 79874); // extended
    let e1 = 18430 * 512;
    mbr_entry(&mut img[e1..e1 + 512], 0, 0, 0x82, 2, 8192);
    mbr_entry(&mut img[e1..e1 + 512], 1, 0, 0x05, 8194, 71680);
    let e2 = (18430 + 8194) * 512;
    mbr_entry(&mut img[e2..e2 + 512], 0, 0, 0x83, 2, 71678);
    put(
        &mut img,
        2048,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20 | 0x1000,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "",
        ),
    );
    put(&mut img, 18432, &misc::sample::swap(1024, ""));
    put(
        &mut img,
        26626,
        &btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let boot_uuid = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 16384, &img)
        .partition("vda", "vda2", "254:2", 2, 18430, 2, &img)
        .partition("vda", "vda5", "254:5", 5, 18432, 8192, &img)
        .partition("vda", "vda6", "254:6", 6, 26626, 71678, &img)
        .file("/sys/block/vda/device/model", "")
        .file("/run/udev/data/b254:0", "S:disk/by-path/pci-0000:00:04.0\nE:ID_PATH=pci-0000:00:04.0\nE:ID_PART_TABLE_TYPE=dos\nE:ID_PART_TABLE_UUID=5eed0001\n")
        .file("/run/udev/data/b254:1", format!("S:disk/by-uuid/{boot_uuid}\nE:ID_FS_TYPE=ext4\nE:ID_FS_UUID={boot_uuid}\nE:ID_FS_USAGE=filesystem\nE:ID_FS_VERSION=1.0\nE:ID_PART_ENTRY_SCHEME=dos\nE:ID_PART_ENTRY_TYPE=0x83\nE:ID_PART_ENTRY_UUID=5eed0001-01\nE:ID_PART_ENTRY_FLAGS=0x80\n"))
        .file("/run/udev/data/b254:5", format!("E:ID_FS_TYPE=swap\nE:ID_FS_UUID={swap_uuid}\nE:ID_FS_USAGE=other\nE:ID_PART_ENTRY_TYPE=0x82\n"))
        .file("/run/udev/data/b254:6", format!("E:ID_FS_TYPE=btrfs\nE:ID_FS_UUID={root_uuid}\nE:ID_FS_USAGE=filesystem\nE:ID_PART_ENTRY_TYPE=0x83\nE:ID_PART_ENTRY_UUID=5eed0001-06\n"))
        .file("/proc/self/mountinfo", "26 1 0:25 /@rootfs / rw,relatime shared:1 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=256,subvol=/@rootfs\n27 26 254:1 / /boot rw,relatime shared:2 - ext4 /dev/vda1 rw\n28 26 0:5 / /dev rw - devtmpfs udev rw\n")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/vda5 partition 4194300 0 -2\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-6.12.48+deb13-amd64 root=UUID={root_uuid} ro rootflags=subvol=@rootfs quiet\n"))
        .file("/proc/sys/kernel/osrelease", "6.12.48+deb13-amd64\n")
        .file("/proc/sys/kernel/hostname", "deb13\n")
        .file("/etc/fstab", format!("UUID={root_uuid} / btrfs defaults,subvol=@rootfs 0 0\nUUID={boot_uuid} /boot ext4 defaults 0 2\nUUID={swap_uuid} none swap sw 0 0\n/dev/sr0 /media/cdrom0 udf,iso9660 user,noauto 0 0\n"))
        .file("/var/lib/dpkg/status", "Package: grub-pc\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.12-9+deb13u2\n\nPackage: btrfs-progs\nStatus: install ok installed\nArchitecture: amd64\nVersion: 6.14-1\n\nPackage: initramfs-tools\nStatus: install ok installed\nArchitecture: all\nVersion: 0.148.3\n")
        .file("/var/cache/debconf/config.dat", "Name: grub-pc/install_devices\nTemplate: grub-pc/install_devices\nValue: /dev/disk/by-path/pci-0000:00:04.0\nOwners: grub-pc\nFlags: seen\n\n")
        .file("/boot/grub/i386-pc/normal.mod", "x")
        .file("/boot/grub/i386-pc/core.img", "x")
        .file("/boot/grub/grub.cfg", format!("insmod part_msdos\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {boot_uuid}\nmenuentry 'Debian GNU/Linux' {{\n\tlinux\t/vmlinuz-6.12.48+deb13-amd64 root=UUID={root_uuid} ro rootflags=subvol=@rootfs quiet\n\tinitrd\t/initrd.img-6.12.48+deb13-amd64\n}}\n"))
        .file("/boot/vmlinuz-6.12.48+deb13-amd64", "k")
        .file("/boot/initrd.img-6.12.48+deb13-amd64", "i")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_CMDLINE_LINUX=\"console=ttyS0\"\n");
    t
}

/// An image system on which rpm, used as a tool, left a directory of its
/// own: DUMP of T is as without it, with no word of rpm or of a refusal.
fn stray_rpm_database(t: &Tree, dump: impl Fn(&Tree) -> Value) {
    let without = dump(t);
    t.dir("/var/lib/rpm");
    let with = dump(t);
    assert_eq!(with.at(&["boot", "packages_error"]), None);
    assert_eq!(with.get("warnings"), without.get("warnings"));
    assert_eq!(with.get("boot"), without.get("boot"));
}

/// What the btrfs tools answer in the `bios_btrfs` scenario.
fn bios_btrfs_runner() -> FakeRunner {
    FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /", "ID 256 gen 99 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000001 path @rootfs\n")
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "")
        .with("btrfs property get -t s /", "ro=false\n")
        .with("btrfs property get -t i /", "compression=zstd\n")
}

/// Chopin itself: UEFI with Secure Boot off, `NVMe`, GPT with an ESP and an
/// ext4 root, shim + GRUB, its real EFI variables.
fn uefi_shim() -> Tree {
    use crate::efi::real::*;
    use crate::efi::{GLOBAL, LOADER, SHIM};
    let t = Tree::new("scn-uefi");
    t.debian13();
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000aaaa",
            parts: vec![
                (
                    ESP,
                    "0b5f04ed-e731-4ac6-933e-83ff25657722",
                    2048,
                    73727,
                    0,
                    "EFI System Partition",
                ),
                (
                    LINUX,
                    "11112222-3333-4444-5555-666677778888",
                    73728,
                    131_038,
                    0,
                    "",
                ),
            ],
        },
    );
    // 35 MiB: just enough clusters to be FAT32, as mkfs.fat -F 32 needs.
    let esp = fat::sample::fat32(71680, 0x1234_abcd, "");
    put(&mut img, 2048, &esp);
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    let v_ = |n: &str, g: &str| format!("/sys/firmware/efi/efivars/{n}-{g}");
    t.disk("nvme1n1", "259:0", &img, 512)
        .partition("nvme1n1", "nvme1n1p1", "259:1", 1, 2048, 71680, &img)
        .partition("nvme1n1", "nvme1n1p2", "259:2", 2, 73728, 57311, &img)
        .file("/sys/block/nvme1n1/device/model", "CT2000P3SSD8\n")
        .file("/sys/block/nvme1n1/device/serial", "2240E6789ABC\n")
        .file("/sys/block/nvme1n1/device/firmware_rev", "P9CR40A\n")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001", GLOBAL), unhex(BOOT0001_SHIM))
        .file(&v_("Boot0002", GLOBAL), unhex(BOOT0002_GRUB))
        .file(&v_("BootOrder", GLOBAL), unhex("07000000 0100 0200"))
        .file(&v_("BootCurrent", GLOBAL), unhex("06000000 0100"))
        .file(&v_("SecureBoot", GLOBAL), unhex("06000000 00"))
        .file(&v_("LoaderInfo", LOADER), unhex(LOADER_INFO))
        .file(&v_("MokListRT", SHIM), [0u8; 8])
        .symlink("/dev/disk/by-partuuid/0b5f04ed-e731-4ac6-933e-83ff25657722", "../../nvme1n1p1")
        .file("/proc/self/mountinfo", "26 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme1n1p2 rw,errors=remount-ro\n27 26 259:1 / /boot/efi rw,relatime shared:2 - vfat /dev/nvme1n1p1 rw,fmask=0077\n")
        .file("/boot/efi/EFI/debian/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/debian/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/debian/mmx64.efi", vec![3u8; 200])
        .file("/boot/efi/EFI/debian/grub.cfg", "search.fs_uuid 10111213-1415-1617-1819-1a1b1c1d1e1f root \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n")
        .file("/etc/fstab", "UUID=10111213-1415-1617-1819-1a1b1c1d1e1f / ext4 errors=remount-ro 0 1\nPARTUUID=0b5f04ed-e731-4ac6-933e-83ff25657722 /boot/efi vfat umask=0077 0 1\n")
        .file("/var/lib/dpkg/status", "Package: grub-efi-amd64-signed\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1+2.12+9+deb13u2\n\nPackage: shim-signed\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.47+15.8-1\n")
        .file("/boot/grub/x86_64-efi/normal.mod", "x");
    t
}

/// Debian's "Guided - use entire disk and set up encrypted LVM": GPT with
/// ESP, /boot, and LUKS2 holding a PV with root and `swap_1`.
fn luks_lvm_tree() -> Tree {
    let t = Tree::new("scn-luks-lvm");
    t.debian13();
    let mut img = vec![0u8; 64 * MIB];
    let luks_uuid = "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000bbbb",
            parts: vec![
                (
                    ESP,
                    "aaaaaaaa-0000-0000-0000-000000000001",
                    2048,
                    34815,
                    0,
                    "",
                ),
                (
                    LINUX,
                    "aaaaaaaa-0000-0000-0000-000000000002",
                    34816,
                    51199,
                    0,
                    "",
                ),
                (
                    LINUX,
                    "aaaaaaaa-0000-0000-0000-000000000003",
                    51200,
                    131_038,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(32768, 1, "EFI"));
    put(
        &mut img,
        34816,
        &ext::sample::image(0x4, 0x2 | 0x40, 0x1, "boot"),
    );
    put(&mut img, 51200, &luks::sample::luks2(luks_uuid, ""));
    // The opened container (dm-0) holds the PV; the LVs are dm-1 and dm-2.
    let pv = lvm::sample::pv(512, 1 << 20);
    let vgid = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";
    t.disk("sda", "8:0", &img, 512)
        .partition("sda", "sda1", "8:1", 1, 2048, 32768, &img)
        .partition("sda", "sda2", "8:2", 2, 34816, 16384, &img)
        .partition("sda", "sda3", "8:3", 3, 51200, 79839, &img)
        .file("/sys/block/sda/sda3/holders/dm-0", "")
        .file("/run/udev/data/b8:0", "E:ID_BUS=ata\nE:ID_SERIAL_SHORT=QM00001\n")
        .disk("dm-0", "253:0", &pv, 512)
        .file("/sys/block/dm-0/dm/name", "sda3_crypt\n")
        .file("/sys/block/dm-0/dm/uuid", "CRYPT-LUKS2-6c3e5f0e6b0a4d6c9a2e8f7e1d2c3b4a-sda3_crypt\n")
        .file("/sys/block/dm-0/slaves/sda3", "")
        .file("/sys/block/dm-0/holders/dm-1", "")
        .file("/sys/block/dm-0/holders/dm-2", "")
        .disk("dm-1", "253:1", &ext::sample::image(0x4, 0x2 | 0x40 | 0x80, 0x1, "root"), 512)
        .file("/sys/block/dm-1/dm/name", "vg0-root\n")
        .file("/sys/block/dm-1/dm/uuid", format!("LVM-{vgid}r00t00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-1/slaves/dm-0", "")
        .disk("dm-2", "253:2", &misc::sample::swap(16, ""), 512)
        .file("/sys/block/dm-2/dm/name", "vg0-swap_1\n")
        .file("/sys/block/dm-2/dm/uuid", format!("LVM-{vgid}sw4p00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-2/slaves/dm-0", "")
        .symlink("/dev/mapper/vg0-root", "../dm-1")
        .symlink("/dev/mapper/sda3_crypt", "../dm-0")
        .file("/proc/self/mountinfo", "26 1 253:1 / / rw,relatime - ext4 /dev/mapper/vg0-root rw\n27 26 8:2 / /boot rw - ext4 /dev/sda2 rw\n28 27 8:1 / /boot/efi rw - vfat /dev/sda1 rw\n")
        .file("/etc/crypttab", format!("sda3_crypt UUID={luks_uuid} none luks,discard\n"))
        .file("/etc/fstab", "/dev/mapper/vg0-root / ext4 errors=remount-ro 0 1\n/dev/mapper/vg0-swap_1 none swap sw 0 0\n");
    t
}

/// Every file, directory and link under DIR, but SKIP, with its mode, size,
/// mtime and (a small file's) bytes or (a link's) target: what a command
/// that wrote nothing there leaves as it was.
fn tree_state(dir: &std::path::Path, skip: &std::path::Path) -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p == skip {
                continue;
            }
            let m = std::fs::symlink_metadata(&p).unwrap();
            let what = if m.is_dir() {
                todo.push(p.clone());
                String::new()
            } else if m.is_symlink() {
                std::fs::read_link(&p).unwrap().display().to_string()
            } else if m.size() <= 1 << 16 {
                format!("{:?}", std::fs::read(&p).unwrap())
            } else {
                String::new()
            };
            out.push(format!(
                "{} {:o} {} {}.{} {what}",
                p.display(),
                m.mode(),
                m.size(),
                m.mtime(),
                m.mtime_nsec()
            ));
        }
    }
    out.sort();
    out
}

/// The debian13-zfs test guest: MBR, /boot ext4, swap, and a ZFS pool on
/// partition 3, imported, with the zfs tools answering.
fn zfs_root_tree() -> (Tree, FakeRunner) {
    let t = Tree::new("scn-zfs");
    t.debian13();
    let mut img = vec![0u8; 64 * MIB];
    mbr_entry(&mut img[..512], 0, 0x80, 0x83, 2048, 8192);
    mbr_entry(&mut img[..512], 1, 0, 0x82, 10240, 4096);
    mbr_entry(&mut img[..512], 2, 0, 0xbf, 14336, 116_736);
    img[..440].copy_from_slice(&grub::grub2_boot_img(1)[..440]);
    let cfg = crate::json::parse(
        r#"{"version": 5000, "name": "rpool", "state": 0, "txg": 4, "pool_guid": 777, "hostname": "deb13zfs", "top_guid": 1, "guid": 1,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 1, "path": "/dev/vda3", "whole_disk": 0, "ashift": 12},
            "features_for_read": {"com.delphix:hole_birth": true}}"#,
    )
    .unwrap();
    let vdev = zfs::pack::vdev(116_736 * 512, &cfg);
    put(&mut img, 14336, &vdev);
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 8192, &img)
        .partition("vda", "vda2", "254:2", 2, 10240, 4096, &img)
        .partition("vda", "vda3", "254:3", 3, 14336, 116_736, &img)
        .file("/etc/zfs/zpool.cache", zfs::pack::packed(&crate::json::parse(r#"{"rpool": {"name": "rpool", "pool_guid": 777}}"#).unwrap()))
        .file("/proc/self/mountinfo", "26 1 0:24 / / rw,relatime shared:1 - zfs rpool/ROOT/debian rw,xattr,posixacl\n27 26 254:1 / /boot rw - ext4 /dev/vda1 rw\n")
        .file("/proc/cmdline", "BOOT_IMAGE=/vmlinuz root=ZFS=rpool/ROOT/debian ro\n");
    let runner = FakeRunner::default()
        .with("zpool list -H -o name", "rpool\n")
        .with("zpool get -H -p -o property,value,source all rpool", "size\t62277025792\t-\nashift\t12\tlocal\ncachefile\t/etc/zfs/zpool.cache\tlocal\nfree\t1\t-\nfeature@encryption\tenabled\tlocal\nfeature@async_destroy\tenabled\tlocal\nshort\n")
        .with(
            "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies",
            "rpool\tfilesystem\t1000\t2000\t96\t/\toff\tno\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\nrpool/ROOT/debian\tfilesystem\t900\t2000\t900\t/\tnoauto\tyes\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\n",
        )
        .with_zfs_props(
            "rpool\tcompression\tlz4\tlocal\nrpool\tcom.example:tag\tx y\tlocal\nrpool/ROOT/debian\tmountpoint\t/\tlocal\nrpool/ROOT/debian\tcanmount\tnoauto\tlocal\n",
        )
        .with(
            "zpool status -j --json-int -P rpool",
            r#"{"output_version": {"command": "zpool status", "vers_major": 0, "vers_minor": 1}, "pools": {"rpool": {"name": "rpool", "state": "ONLINE",
               "vdevs": {"rpool": {"name": "rpool", "vdev_type": "root", "vdevs": {"/dev/vda3": {"name": "/dev/vda3", "vdev_type": "disk", "path": "/dev/vda3"}}}}}}}"#,
        );
    (t, runner)
}

/// An EFI boot entry as efivarfs gives it: its attributes, then the load
/// option (active), the description, the ESP's hard-drive node, the file.
fn efi_load_option(
    desc: &str,
    part: u32,
    start: u64,
    size: u64,
    partuuid: &str,
    file: &str,
) -> Vec<u8> {
    let utf16 = |t: &str| -> Vec<u8> {
        t.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    let mut path = vec![4u8, 1, 42, 0];
    path.extend(part.to_le_bytes());
    path.extend(start.to_le_bytes());
    path.extend(size.to_le_bytes());
    path.extend(crate::parttable::build::guid_bytes(partuuid));
    path.extend([2u8, 2]);
    let f = utf16(file);
    path.extend([4u8, 4]);
    path.extend(((4 + f.len()) as u16).to_le_bytes());
    path.extend(f);
    path.extend([0x7fu8, 0xff, 4, 0]);
    let mut out = vec![7u8, 0, 0, 0];
    out.extend(1u32.to_le_bytes());
    out.extend((path.len() as u16).to_le_bytes());
    out.extend(utf16(desc));
    out.extend(path);
    out
}

/// `x` at `path` (object keys only), in place.
fn set_at(v: &mut Value, path: &[&str], x: Value) {
    let Some((last, rest)) = path.split_last() else {
        return;
    };
    let mut cur = v;
    for p in rest {
        let Value::Obj(o) = cur else {
            panic!("no object at {p}")
        };
        cur = &mut o
            .iter_mut()
            .find(|(k, _)| k == p)
            .unwrap_or_else(|| panic!("no {p}"))
            .1;
    }
    let Value::Obj(o) = cur else {
        panic!("no object for {last}")
    };
    match o.iter_mut().find(|(k, _)| k == last) {
        Some(slot) => slot.1 = x,
        None => o.push((last.to_string(), x)),
    }
}

/// Portage's database entries in `t`: each package's PF, CATEGORY, CHOST
/// (glibc amd64) and USE.
fn gentoo_packages(t: &Tree, pkgs: &[(&str, &str, &str)]) {
    for (cat, pf, use_) in pkgs {
        let d = format!("/var/db/pkg/{cat}/{pf}");
        t.file(&format!("{d}/PF"), format!("{pf}\n"))
            .file(&format!("{d}/CATEGORY"), format!("{cat}\n"))
            .file(&format!("{d}/CHOST"), "x86_64-pc-linux-gnu\n")
            .file(&format!("{d}/USE"), format!("{use_}\n"));
    }
}

const GENTOO_BTRFS_KV: &str = "6.18.65-gentoo-dist-bin";
const GENTOO_BTRFS_ESP: &str = "4e5f6a7b-2222-4222-8333-944455556666";
/// The btrfs (`btrfs::sample::image`'s UUID).
const GENTOO_BTRFS_ROOT: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";

/// What btrfs answers on the A100's Gentoo: @ and @home at the top level,
/// the default the top level, nothing read-only.
fn gentoo_btrfs_runner() -> FakeRunner {
    let u = |n: u32| format!("7d9b2c3d-0000-4000-8000-000000000{n}");
    FakeRunner::default()
        .with(
            "btrfs subvolume list -a -p -u -q /",
            &format!(
                "ID 256 gen 900 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/@\nID 257 gen 880 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/@home\n",
                u(256),
                u(257)
            ),
        )
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "")
        .with("btrfs property get -t s /", "ro=false\n")
        .with("btrfs property get -t i /", "")
        .with("btrfs property get -t s /home", "ro=false\n")
        .with("btrfs property get -t i /home", "")
}

/// Whether each dracut command of the boot stage gives its warnings to the
/// terminal (`Cmd::warns`): a lost crypttab line's, so only with a crypttab.
fn dracut_warns(b: &crate::load::commands::Built) -> Vec<bool> {
    b.stage(crate::load::Stage::Boot)
        .iter()
        .filter(|c| c.shell().contains("dracut --force "))
        .map(|c| c.warns)
        .collect()
}

/// A dump's crypttab with a LUKS swap's line alone.
fn crypttab_swap() -> Value {
    crate::json::parse(r#"[{"name":"swap","device":"UUID=5d1b8bd0-6d6c-4d0e-9a4e-0c5f5d1d7a11","key":"none","options":"luks"}]"#).unwrap()
}

/// A plan from a tree, the source disk vda going to vdb.
fn kali_plan(t: &Tree) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let v = run(t, true, FakeRunner::default());
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// Every stage's commands, in order.
fn plan_text(b: &crate::load::commands::Built) -> String {
    use crate::load::{Stage, commands::Cmd};
    Stage::ALL
        .iter()
        .map(|st| {
            format!(
                "# {st:?}\n{}",
                b.stage(*st).iter().map(Cmd::shell).collect::<String>()
            )
        })
        .collect()
}

const ELEMENTARY_KV: &str = "6.14.0-37-generic";
/// The ESP's PARTUUID, and its vfat volume ID.
const ELEMENTARY_ESP: &str = "e1e0e1e0-0000-4000-8000-000000000001";
const ELEMENTARY_ESP_ID: &str = "E1E0-0008";
/// elementary OS 8.1's /etc/os-release (the elementary8 guest, docs/design/elementary.md).
const ELEMENTARY_OS_RELEASE: &str = "PRETTY_NAME=\"elementary OS 8\"\nNAME=\"elementary OS\"\nVERSION_ID=\"8\"\nVERSION=\"8.1\"\nVERSION_CODENAME=circe\nID=elementary\nID_LIKE=\"ubuntu debian\"\nUBUNTU_CODENAME=noble\nUBUNTU_VERSION_ID=\"24.04\"\nUBUNTU_CODENAME=noble\n";
/// The size in sysfs of the dm device that holds `lvm::sample::METADATA`'s
/// physical volume: 15 GiB, room for its 3839 extents.  The sample device
/// itself is smaller, and load refuses a physical volume bigger than its
/// device.
const PV_SECTORS: &str = "31457280\n";

/// The VG UUID of the `data` group (`lvm::sample::METADATA`'s), as
/// device-mapper writes it.
const ELEMENTARY_VG: &str = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";

/// elementary OS 8.1 as distinst lays out the default UEFI install
/// (docs/design/elementary.md), in small (the ESP is 278 MiB there): GPT
/// with a vfat ESP at /boot/efi and one LVM PV, VG `data` with LVs `root`
/// (ext4, /) and `swap`, both named by /dev/mapper in fstab.  Encrypted
/// (LUKS): an ext4 /boot partition between them, and the PV inside LUKS2
/// opened as `cryptdata` (crypttab `cryptdata UUID=… none luks`).
/// initramfs-tools' /boot/initrd.img-K; Ubuntu's shim and signed GRUB in
/// EFI/ubuntu (distinst maps "elementary OS" to ubuntu) and shim at the
/// fallback path.  distinst ran grub-install with
/// --boot-directory=/boot/efi/EFI/ubuntu, so the stub EFI/ubuntu/grub.cfg
/// points at EFI/ubuntu/grub/grub.cfg on the ESP, with the modules beside
/// it; /boot/grub/grub.cfg is update-grub's.  Booted from NVRAM's shim
/// entry with Secure Boot on.
fn elementary(luks: bool) -> Tree {
    elementary_with(luks, false)
}

/// A LUKS1 header as `cryptsetup luksFormat --type luks1` makes it (OG4
/// C-LOAD), shaped as guix15-lvm's dump records it: aes xts-plain64,
/// sha256, a 512-bit key, the payload at 4096 sectors (2 MiB), the volume
/// key digest at 452753 iterations; Manjaro's Calamares pattern in its
/// slots: slot 0 the passphrase (7598376 PBKDF2 iterations, what GRUB's
/// cryptomount spends), slot 1 /crypto_keyfile.bin.  No salt or digest:
/// probe reads none.
fn luks1_header(uuid: &str) -> Vec<u8> {
    let mut h = vec![0u8; 4096];
    h[0..6].copy_from_slice(b"LUKS\xba\xbe");
    h[6..8].copy_from_slice(&1u16.to_be_bytes());
    h[8..11].copy_from_slice(b"aes");
    h[40..51].copy_from_slice(b"xts-plain64");
    h[72..78].copy_from_slice(b"sha256");
    h[104..108].copy_from_slice(&4096u32.to_be_bytes());
    h[108..112].copy_from_slice(&64u32.to_be_bytes());
    h[164..168].copy_from_slice(&452_753u32.to_be_bytes());
    h[168..168 + uuid.len()].copy_from_slice(uuid.as_bytes());
    for (i, iters) in [(0usize, 7_598_376u32), (1, 1_000_000)] {
        let k = 208 + 48 * i;
        h[k..k + 4].copy_from_slice(&0x00ac_71f3u32.to_be_bytes());
        h[k + 4..k + 8].copy_from_slice(&iters.to_be_bytes());
        h[k + 40..k + 44].copy_from_slice(&(8 + 512 * i as u32).to_be_bytes());
        h[k + 44..k + 48].copy_from_slice(&4000u32.to_be_bytes());
    }
    for i in 2..8 {
        let k = 208 + 48 * i;
        h[k..k + 4].copy_from_slice(&0x0000_deadu32.to_be_bytes());
    }
    h
}

/// elementary OS 8 (`elementary`), its LUKS container LUKS1 when LUKS1
/// (`luks1_header`; the dm UUID CRYPT-LUKS1-...).
fn elementary_with(luks: bool, luks1: bool) -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new(match (luks, luks1) {
        (true, true) => "scn-elementary-luks1",
        (true, false) => "scn-elementary-luks",
        _ => "scn-elementary",
    });
    let k = ELEMENTARY_KV;
    let luks_uuid = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let mut img = vec![0u8; 100 * MIB];
    let mut parts = vec![(ESP, ELEMENTARY_ESP, 2048, 73727, 0, "")];
    if luks {
        parts.push((
            LINUX,
            "e1e0e1e0-0000-4000-8000-000000000002",
            73728,
            90111,
            0,
            "",
        ));
    }
    let pv_start: u64 = if luks { 90112 } else { 73728 };
    parts.push((
        LINUX,
        if luks {
            "e1e0e1e0-0000-4000-8000-000000000003"
        } else {
            "e1e0e1e0-0000-4000-8000-000000000002"
        },
        pv_start,
        204_766,
        0,
        "",
    ));
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "e1e0e1e0-0000-4000-8000-00000000d15c",
            parts,
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0xe1e0_0008, ""));
    // The root's UUID is ext::sample's (10111213-...); /boot's differs.
    let root = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let boot = "b0111213-1415-1617-1819-1a1b1c1d1e1f";
    let mut boot_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    boot_fs[1024 + 104] = 0xb0;
    if luks {
        put(&mut img, 73728, &boot_fs);
    }
    let metadata = lvm::sample::METADATA
        .replacen("vg0 {", "data {", 1)
        .replace("swap_1 {", "swap {")
        .replace(
            "/dev/vda5",
            if luks {
                "/dev/mapper/cryptdata"
            } else {
                "/dev/vda2"
            },
        );
    // (As many extents as vda2 holds.)
    let extents = if luks {
        "pe_count = 3839"
    } else {
        "pe_count = 15"
    };
    let metadata = metadata.replace("pe_count = 3839", extents);
    let pv = lvm::sample::pv_with(512, 1 << 20, &metadata);
    let pv_part = if luks { "vda3" } else { "vda2" };
    if !luks {
        put(&mut img, pv_start as usize, &pv);
    } else {
        put(
            &mut img,
            pv_start as usize,
            &if luks1 {
                luks1_header(luks_uuid)
            } else {
                luks::sample::luks2(luks_uuid, "")
            },
        );
    }
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(
            &format!("/dev/disk/by-partuuid/{ELEMENTARY_ESP}"),
            "../../vda1",
        );
    if luks {
        t.partition("vda", "vda2", "254:2", 2, 73728, 16384, &img)
            .partition(
                "vda",
                "vda3",
                "254:3",
                3,
                pv_start,
                204_767 - pv_start,
                &img,
            );
    } else {
        t.partition(
            "vda",
            "vda2",
            "254:2",
            2,
            pv_start,
            204_767 - pv_start,
            &img,
        );
    }
    // The LVs (and, encrypted, the LUKS mapping under them) as dm devices.
    let lv = |id: &str| format!("LVM-{ELEMENTARY_VG}{id}aaaabbbbccccddddeeeeffffff");
    let root_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    let swap_fs = misc::sample::swap(1024, "");
    let (lv_parent, first_lv) = if luks { ("dm-0", 1) } else { (pv_part, 0) };
    if luks {
        let hex = luks_uuid.replace('-', "");
        t.disk("dm-0", "253:0", &pv, 512)
            .file("/sys/block/dm-0/size", PV_SECTORS)
            .file("/sys/block/dm-0/dm/name", "cryptdata\n")
            .file(
                "/sys/block/dm-0/dm/uuid",
                format!("CRYPT-LUKS{}-{hex}-cryptdata\n", if luks1 { 1 } else { 2 }),
            )
            .file("/sys/block/dm-0/slaves/vda3", "")
            .file("/sys/block/vda/vda3/holders/dm-0", "")
            .symlink("/dev/mapper/cryptdata", "../dm-0");
    }
    for (i, (name, id, image)) in [
        ("data-root", "r00t00", &root_fs),
        ("data-swap", "sw4p00", &swap_fs),
    ]
    .into_iter()
    .enumerate()
    {
        let dm = format!("dm-{}", first_lv + i);
        t.disk(&dm, &format!("253:{}", first_lv + i), image, 512)
            .file(&format!("/sys/block/{dm}/dm/name"), format!("{name}\n"))
            .file(&format!("/sys/block/{dm}/dm/uuid"), format!("{}\n", lv(id)))
            .file(&format!("/sys/block/{dm}/slaves/{lv_parent}"), "")
            .symlink(&format!("/dev/mapper/{name}"), &format!("../{dm}"));
        if luks {
            t.file(&format!("/sys/block/dm-0/holders/{dm}"), "");
        } else {
            t.file(&format!("/sys/block/vda/{pv_part}/holders/{dm}"), "");
        }
    }
    let (root_dm, swap_dm) = if luks {
        ("253:1", "dm-2")
    } else {
        ("253:0", "dm-1")
    };
    let mut mountinfo = format!(
        "26 1 {root_dm} / / rw,noatime shared:1 - ext4 /dev/mapper/data-root rw,errors=remount-ro\n"
    );
    let mut fstab = format!("UUID={ELEMENTARY_ESP_ID}  /boot/efi  vfat  umask=0077  0  0\n");
    if luks {
        mountinfo.push_str("27 26 254:2 / /boot rw,relatime shared:2 - ext4 /dev/vda2 rw\n28 27 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n");
        fstab.push_str(&format!(
            "UUID={boot}  /boot  ext4  noatime,errors=remount-ro  0  0\n"
        ));
        t.file(
            "/etc/crypttab",
            format!("cryptdata UUID={luks_uuid} none luks\n"),
        );
    } else {
        mountinfo.push_str("27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n");
    }
    fstab.push_str("/dev/mapper/data-root  /  ext4  noatime,errors=remount-ro  0  0\n/dev/mapper/data-swap  none  swap  defaults  0  0\n");
    // Where GRUB finds the kernels: / on the root LV, or /boot's own file system.
    let (search, kdir) = if luks { (boot, "") } else { (root, "/boot") };
    let (shim, grub, mm) = (vec![1u8; 300], vec![2u8; 400], vec![3u8; 200]);
    let full_cfg = format!(
        "insmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {search}\nmenuentry 'elementary OS 8' {{\n\tlinux\t{kdir}/vmlinuz-{k} root=/dev/mapper/data-root ro quiet splash\n\tinitrd\t{kdir}/initrd.img-{k}\n}}\n"
    );
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option("elementary OS 8", 1, 2048, 71680, ELEMENTARY_ESP, "\\EFI\\ubuntu\\shimx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 1])
        .file("/proc/self/mountinfo", mountinfo)
        .file("/proc/swaps", format!("Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/{swap_dm}                               partition\t4194300\t\t0\t\t-2\n"))
        .file("/etc/fstab", fstab)
        .file("/usr/lib/os-release", ELEMENTARY_OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "trixie/sid\n")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initrd.img-{k}"), "initramfs-tools")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .symlink("/boot/vmlinuz", &format!("vmlinuz-{k}"))
        .symlink("/boot/initrd.img", &format!("initrd.img-{k}"))
        .file("/boot/grub/grub.cfg", &full_cfg)
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_TIMEOUT=0\nGRUB_DISTRIBUTOR=`( . /etc/os-release; echo ${NAME:-Ubuntu} ) 2>/dev/null || echo Ubuntu`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\nGRUB_ENABLE_CRYPTODISK=y\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/boot/efi/EFI/ubuntu/shimx64.efi", &shim)
        .file("/boot/efi/EFI/ubuntu/grubx64.efi", &grub)
        .file("/boot/efi/EFI/ubuntu/mmx64.efi", &mm)
        .file("/boot/efi/EFI/ubuntu/BOOTX64.CSV", "shimx64.efi,ubuntu,,This is the boot entry for ubuntu\n")
        .file("/boot/efi/EFI/ubuntu/grub.cfg", format!("search.fs_uuid {ELEMENTARY_ESP_ID} root \nset prefix=($root)'/EFI/ubuntu/grub'\nconfigfile $prefix/grub.cfg\n"))
        .file("/boot/efi/EFI/ubuntu/grub/grub.cfg", &full_cfg)
        .file("/boot/efi/EFI/ubuntu/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/fbx64.efi", vec![4u8; 100])
        .file("/boot/efi/EFI/BOOT/mmx64.efi", &mm)
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "elementary-pc\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE={kdir}/vmlinuz-{k} root=/dev/mapper/data-root ro quiet splash\n"));
    let mut pkgs = vec![
        ("shim-signed", "1.58+15.8-0ubuntu1"),
        ("grub-efi-amd64-signed", "1.202.5+2.12-1ubuntu7.3"),
        ("grub-efi-amd64", "2.12-1ubuntu7.3"),
        ("grub-efi-amd64-bin", "2.12-1ubuntu7.3"),
        ("grub-common", "2.12-1ubuntu7.3"),
        ("grub2-common", "2.12-1ubuntu7.3"),
        ("mokutil", "0.6.0-2build3"),
        ("linux-generic-hwe-24.04", "6.14.0-37.37~24.04.1"),
        ("linux-image-6.14.0-37-generic", "6.14.0-37.37~24.04.1"),
        ("initramfs-tools", "0.142ubuntu25.5"),
        ("lvm2", "2.03.16-3ubuntu3.2"),
        ("efibootmgr", "18-1build2"),
        ("os-prober", "1.81ubuntu4"),
        ("e2fsprogs", "1.47.0-2.4~exp1ubuntu4.1"),
        ("dosfstools", "4.2-1.1build1"),
    ];
    if luks {
        pkgs.extend([
            ("cryptsetup", "2:2.7.0-1ubuntu4.2"),
            ("cryptsetup-initramfs", "2:2.7.0-1ubuntu4.2"),
        ]);
    }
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

fn plan_text_of(cmds: &[crate::load::commands::Cmd]) -> String {
    cmds.iter().map(crate::load::commands::Cmd::shell).collect()
}

/// SCRIPT as it reads inside a plan's `sh -c '...'` (its quotes doubled up
/// as `shell_quote` writes them), without the outer two.
fn in_sh(script: &str) -> String {
    let q = crate::load::shell_quote(&format!("{script}@"));
    q[1..q.len() - 2].to_string()
}

/// A boot key step's start, inside its `sh -c '...'`, for crypttab's key
/// file K of NAME on UNDER (crate::keylink::or_fail), made with a
/// temporary key the step after it removes: K resolved in the restored
/// tree into `$k`, else the step fails.
fn key_or_fail(k: &str, name: &str, under: &str) -> String {
    key_or_fail_kept(k, name, under, crate::keylink::Kept::Temp(None))
}

/// `key_or_fail`, KEPT saying what still opens UNDER on a refusal.
fn key_or_fail_kept(k: &str, name: &str, under: &str, kept: crate::keylink::Kept<'_>) -> String {
    in_sh(&crate::keylink::or_fail("/mnt/bko-target", k, name, under, kept, ""))
}

/// The end of a boot key step with --key-file GIVEN (`Kept::Given`) after
/// the restored key file K's keyslot, inside its `sh -c '...'`: `; ` and
/// the removal of the temporary key TMP a format stage without --key-file
/// left (crate::load::commands::given_temp_key_removal), K tested (with
/// SLOT, crypttab's ` --key-slot=N`, and SLICE, its keyfile options) for
/// NAME on UNDER.
fn given_temp_removal(tmp: &str, given: &str, name: &str, under: &str, k: &str, slot: &str, slice: &str) -> String {
    let keep_test = format!("cryptsetup open --test-passphrase{slot} --key-file=\"$k\"{slice} {under}");
    let k = format!("the restored key file {k}");
    in_sh(&format!(
        "; {}",
        crate::load::commands::given_temp_key_removal(tmp, given, under, name, &k, &keep_test, true, true)
    ))
}

/// What follows `||` after the luksAddKey of a boot key step with
/// --key-file GIVEN, inside its `sh -c '...'`, for crypttab's key file K
/// of NAME on UNDER, its temporary key `RUN_DIR/keys/NAME`
/// (crate::load::commands::given_add_failed).
fn given_add_failed(given: &str, name: &str, under: &str, k: &str) -> String {
    let tmp = format!("{}/keys/{name}", crate::sys::RUN_DIR);
    in_sh(&crate::load::commands::given_add_failed(given, under, name, k, Some(&tmp)))
}

/// The removal of the temporary key TMP after a recorded key file was
/// refused, in a boot key step with --key-file GIVEN (`or_warn_else`'s
/// REFUSED, not yet inside `sh -c '...'`): once GIVEN opens UNDER (any
/// keyslot), else a warning, for NAME.
fn given_refused_removal(tmp: &str, given: &str, name: &str, under: &str) -> String {
    let keep_test = format!("cryptsetup open --test-passphrase --key-file={given} {under}");
    crate::load::commands::given_temp_key_removal(tmp, given, under, name, "--key-file's key", &keep_test, false, false)
}

/// Whether every keyslot the plan text BT removes (`luksRemoveKey DEV
/// KEY`) is a temporary key's (`RUN_DIR/keys/NAME`), and BT removes one:
/// with --key-file, its keyslot stays, and a temporary key a format stage
/// without --key-file left goes (given_temp_removal).  Each removal is
/// gated in its own line (one step's script): right after a key test
/// (`if cryptsetup open --test-passphrase ... 2>/dev/null; then`, the
/// key kept shown to open the device just before), and every luksAddKey
/// before it in that script ends the script on failure (`|| exit`, or
/// given_add_failed's block ending with its status), so no removal runs
/// after a luksAddKey that failed.
fn removes_only_temp(bt: &str) -> bool {
    let keys = format!("{}/keys/", crate::load::RUN_DIR);
    // Where a command starts (not a word in a text a step prints: "remove
    // it: cryptsetup luksRemoveKey ...", "(cryptsetup luksAddKey ...)").
    let runs = |before: &str| {
        before.strip_suffix("cryptsetup ").is_some_and(|b| {
            [") ", "then ", "else ", "; ", "{ "].iter().any(|e| b.ends_with(e))
        })
    };
    let mut n = 0;
    bt.match_indices("luksRemoveKey ").filter(|(i, _)| runs(&bt[..*i])).all(|(i, w)| {
        n += 1;
        let line = &bt[bt[..i].rfind('\n').map_or(0, |l| l + 1)..i];
        let gated = line.ends_with(" 2>/dev/null; then cryptsetup ")
            && line
                .rfind("if cryptsetup open --test-passphrase")
                .is_some_and(|g| !line[g..].contains(";;") && !line[g..].contains("; fi"));
        let adds_guarded = line
            .match_indices("luksAddKey ")
            .filter(|(a, _)| runs(&line[..*a]))
            .all(|(a, _)| {
                line[a..]
                    .split(";;")
                    .next()
                    .is_some_and(|seg| {
                        let seg = seg.trim_end();
                        // `|| exit`, or given_add_failed's block, which
                        // ends with luksAddKey's status too.
                        seg.ends_with("|| exit") || (seg.contains(" || { ak=$?; ") && seg.ends_with("exit \"$ak\"; }"))
                    })
            });
        gated
            && adds_guarded
            && bt[i + w.len()..]
                .split_whitespace()
                .nth(1)
                .is_some_and(|k| k.starts_with(&keys))
    }) && n > 0
}

/// The `echo`ed warning of a boot key step whose temporary key TMP is gone
/// (crate::load::commands::temp_key_gone_text), for NAME on UNDER whose
/// restored key file is K (crypttab's slice SLICE), inside its `sh -c '...'`.
fn temp_key_gone(tmp: &str, name: &str, under: &str, k: &str, slice: &str) -> String {
    in_sh(&crate::load::shell_quote(&crate::load::commands::temp_key_gone_text(tmp, name, under, "/mnt/bko-target", k, slice)))
}

/// A boot key step's start and end around its body, inside its `sh -c
/// '...'`, for NAME's recorded key file K whose keyslot can be left out
/// (crate::keylink::or_warn) with WARNING.
fn key_or_warn(k: &str, name: &str, warning: &str) -> (String, String) {
    key_or_warn_else(k, name, warning, "")
}

/// `key_or_warn` with REFUSED run after the warning
/// (crate::keylink::or_warn_else).
fn key_or_warn_else(k: &str, name: &str, warning: &str, refused: &str) -> (String, String) {
    let s = in_sh(&crate::keylink::or_warn_else("/mnt/bko-target", k, name, true, warning, "@BODY@", refused));
    let (a, b) = s.split_once("@BODY@").unwrap();
    (a.to_string(), b.to_string())
}

/// Every scenario's dump, by name, for tests that must hold over all of
/// them (load's fit.rs).  Each tree is built, dumped and dropped before the
/// next: held all at once they were ~3.5 GiB of tmpfs.
pub(crate) fn dumps() -> Vec<(&'static str, Value)> {
    DUMPS.iter().map(|(n, f)| (*n, f())).collect()
}

/// One scenario's dump by its name in `dumps`, built alone.
pub(crate) fn dump(name: &str) -> Value {
    let (_, f) = DUMPS
        .iter()
        .find(|(n, _)| *n == name)
        .unwrap_or_else(|| panic!("no scenario {name}"));
    f()
}

type Dump = (&'static str, fn() -> Value);

const DUMPS: &[Dump] = &[
    ("bios_btrfs", || {
        run(&bios_btrfs(), true, bios_btrfs_runner())
    }),
    ("uefi_shim", || {
        run(&uefi_shim(), true, FakeRunner::default())
    }),
    ("luks_lvm", || {
        run(&luks_lvm_tree(), true, FakeRunner::default())
    }),
    ("thin_lvm", || {
        run(&vanilla::thin_lvm_tree(), true, vanilla::thin_lvm_runner())
    }),
    ("vanilla", || {
        run(&vanilla::vanilla_tree(true), true, vanilla::vanilla_runner())
    }),
    ("kdelinux", kdelinux::kdelinux_dump),
    ("vanilla_fresh", || {
        run(&vanilla::vanilla_tree(false), true, vanilla::vanilla_runner())
    }),
    ("md_raid1", || {
        run(&debian::md_raid1_tree(), true, FakeRunner::default())
    }),
    ("zfs_root", || {
        let (t, r) = zfs_root_tree();
        run(&t, true, r)
    }),
    ("whole_disk_fs", || {
        run(&debian::misc_tree(), true, FakeRunner::default())
    }),
    ("kinoite_ostree", || {
        run(&ostree::kinoite_ostree(), true, ostree::kinoite_runner())
    }),
    ("kinoite45_ostree", ostree::kinoite45_dump),
    ("bazzite45_ostree", ostree::bazzite45_dump),
    ("aurora45_ostree", ostree::aurora45_dump),
    ("gentoo_thinkpad", || {
        run(&gentoo::gentoo_thinkpad(), true, FakeRunner::default())
    }),
    ("pikaos", || run(&pikaos::pikaos(), true, FakeRunner::default())),
    ("biglinux", || run(&biglinux::biglinux(), true, biglinux::biglinux_runner())),
    ("anduinos", || run(&anduinos::anduinos(), true, anduinos::anduinos_runner())),
    ("kali", || run(&kali::kali(), true, FakeRunner::default())),
    ("neon", || run(&neon::neon(), true, FakeRunner::default())),
    ("elementary", || {
        run(&elementary(false), true, FakeRunner::default())
    }),
    ("elementary_luks", || {
        run(&elementary(true), true, FakeRunner::default())
    }),
    ("tuxedo", tuxedo::tuxedo_dump),
    ("mint27", mint27::mint27_dump),
    ("lmde7", lmde7::lmde7_dump),
    ("vitruvian", vitruvian::vitruvian_dump),
    ("vitruvian_bios", vitruvian::vitruvian_bios_dump),
    ("deepin", deepin::deepin_dump),
    ("deepin_plain", deepin::deepin_plain_dump),
    ("nitrux", nitrux::nitrux_dump),
    ("slackware15", || {
        run(&slackware::slackware15(), true, FakeRunner::default())
    }),
    ("slackware15_uefi", || {
        run(&slackware::slackware15_uefi(), true, FakeRunner::default())
    }),
    ("slackware_current", || {
        run(&slackware::slackware_current(), true, FakeRunner::default())
    }),
    ("proxmox", || {
        let (t, r) = proxmox::proxmox(false);
        run(&t, true, r)
    }),
    ("proxmox_mirror", || {
        let (t, r) = proxmox::proxmox(true);
        run(&t, true, r)
    }),
    ("guix_uefi", || {
        run(&guix::guix_uefi(), true, FakeRunner::default())
    }),
    ("guix_bios", || run(&guix::guix_bios(), true, guix::guix_bios_runner())),
    ("truenas", || {
        let (t, r) = truenas::truenas(false);
        run(&t, true, r)
    }),
    ("truenas_mirror", || {
        let (t, r) = truenas::truenas(true);
        run(&t, true, r)
    }),
    ("zfsbootmenu", || {
        let (t, r) = zfsbootmenu::zfsbootmenu(false);
        run(&t, true, r)
    }),
    ("zfsbootmenu_enc", || {
        let (t, r) = zfsbootmenu::zfsbootmenu(true);
        run(&t, true, r)
    }),
    ("qubes", || {
        let (t, r) = qubes_tree();
        run(&t, true, r)
    }),
    // SteamOS 3 (docs/design/steamos.md): a fresh install, after the update
    // into B, after an other-slot boot, with an update pending, and the
    // system image's labels with an untriggered /esp.
    ("steamos_fresh", || {
        steamos::steamos_dump(steamos::Steam::default()).0
    }),
    ("steamos_updated", || {
        steamos::steamos_dump(steamos::Steam {
            updated: true,
            ..steamos::Steam::default()
        })
        .0
    }),
    ("steamos_other_boot", || {
        steamos::steamos_dump(steamos::Steam {
            updated: true,
            other_boot: true,
            ..steamos::Steam::default()
        })
        .0
    }),
    ("steamos_pending", || {
        steamos::steamos_dump(steamos::Steam {
            pending: true,
            ..steamos::Steam::default()
        })
        .0
    }),
    ("steamos_image_labels", || {
        steamos::steamos_dump(steamos::Steam {
            image_labels: true,
            esp_untriggered: true,
            ..steamos::Steam::default()
        })
        .0
    }),
];

/// A dump's JSON object member K, for writing (tests that reshape a dump).
fn member<'a>(v: &'a mut Value, k: &str) -> &'a mut Value {
    let Value::Obj(o) = v else {
        panic!("no object for {k}")
    };
    &mut o
        .iter_mut()
        .find(|(n, _)| n == k)
        .unwrap_or_else(|| panic!("no {k}"))
        .1
}

fn corpus_dump(name: &str) -> Value {
    crate::json::parse(
        &std::fs::read_to_string(format!(
            "{}/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap(),
    )
    .unwrap()
}

/// An ext4 sample with label L and UUID U.
fn ext4_with(label: &str, uuid: &str) -> Vec<u8> {
    let mut img = ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20,
        0x2 | 0x40 | 0x80 | 0x200,
        0x1 | 0x2 | 0x400,
        label,
    );
    let b: Vec<u8> = (0..16)
        .map(|i| u8::from_str_radix(&uuid.replace('-', "")[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    img[1024 + 104..1024 + 120].copy_from_slice(&b);
    img
}

// ---- Qubes OS 4.3 -----------------------------------------------------------

const QUBES_LUKS: &str = "9b0e5c11-0000-4000-8000-000000000003";
const QUBES_ESP: &str = "9b0e5c11-0000-4000-8000-000000000001";
const QUBES_ROOT_UUID: &str = "9b0e5c11-0000-4000-8000-0000000000aa";
const QUBES_KV: &str = "6.18.51-1.qubes.fc41.x86_64";
const QUBES_VG: &str = "Qub3s0d0m0AbCdEfGhIjKlMnOpQrStUv";

/// One thin LV of the qubes43 guest's vm-pool: its name, its origin, its
/// virtual size in GiB, what it holds ("gpt" a template's disk image,
/// "ext4:N" a private's ext4 with UUID byte N, "zero" nothing) and whether
/// it has activation skip.
struct QLv {
    name: &'static str,
    origin: Option<&'static str>,
    gib: u64,
    holds: &'static str,
    skip: bool,
}

/// The 26 thin LVs of vm-pool after Q1's revisions.sh (docs/design/qubes.md,
/// "What Q1 found"), with chains of three, a 10 GiB template-root revision
/// beside 20 GiB roots, one revision with activation skip (Qubes's own are
/// -kn; LVM's default -ky), a volatile volume and a leftover -snap.
fn qubes_lvs() -> Vec<QLv> {
    let q = |name, origin, gib, holds| QLv {
        name,
        origin,
        gib,
        holds,
        skip: false,
    };
    vec![
        q("vm-fedora-44-xfce-root-1794670030-back", None, 10, "gpt"),
        q(
            "vm-fedora-44-xfce-root-1794670062-back",
            Some("vm-fedora-44-xfce-root-1794670030-back"),
            20,
            "gpt",
        ),
        q(
            "vm-fedora-44-xfce-root",
            Some("vm-fedora-44-xfce-root-1794670062-back"),
            20,
            "gpt",
        ),
        q(
            "vm-fedora-44-xfce-private-1794670063-back",
            None,
            2,
            "ext4:1",
        ),
        q(
            "vm-fedora-44-xfce-private",
            Some("vm-fedora-44-xfce-private-1794670063-back"),
            2,
            "ext4:1",
        ),
        q("vm-debian-13-xfce-root-1794670100-back", None, 20, "gpt"),
        q(
            "vm-debian-13-xfce-root-1794670200-back",
            Some("vm-debian-13-xfce-root-1794670100-back"),
            20,
            "gpt",
        ),
        q(
            "vm-debian-13-xfce-root",
            Some("vm-debian-13-xfce-root-1794670200-back"),
            20,
            "gpt",
        ),
        q(
            "vm-debian-13-xfce-private-1794670101-back",
            None,
            2,
            "ext4:2",
        ),
        q(
            "vm-debian-13-xfce-private-1794670201-back",
            Some("vm-debian-13-xfce-private-1794670101-back"),
            2,
            "ext4:2",
        ),
        q(
            "vm-debian-13-xfce-private",
            Some("vm-debian-13-xfce-private-1794670201-back"),
            2,
            "ext4:2",
        ),
        q("vm-work-private-1794670226-back", None, 2, "ext4:3"),
        QLv {
            name: "vm-work-private-1794670270-back",
            origin: Some("vm-work-private-1794670226-back"),
            gib: 2,
            holds: "ext4:3",
            skip: true,
        },
        q(
            "vm-work-private",
            Some("vm-work-private-1794670270-back"),
            2,
            "ext4:3",
        ),
        q("vm-work-volatile", None, 10, "zero"),
        q("vm-personal-private-1794670230-back", None, 2, "ext4:4"),
        q(
            "vm-personal-private-1794670280-back",
            Some("vm-personal-private-1794670230-back"),
            2,
            "ext4:4",
        ),
        q(
            "vm-personal-private",
            Some("vm-personal-private-1794670280-back"),
            2,
            "ext4:4",
        ),
        q("vm-sys-net-private-1794670300-back", None, 2, "ext4:5"),
        q(
            "vm-sys-net-private",
            Some("vm-sys-net-private-1794670300-back"),
            2,
            "ext4:5",
        ),
        q(
            "vm-sys-net-root-snap",
            Some("vm-fedora-44-xfce-root"),
            20,
            "gpt",
        ),
        q("vm-sys-firewall-private", None, 2, "ext4:6"),
        q("vm-default-dvm-private", None, 2, "ext4:7"),
        q("vm-default-mgmt-dvm-private", None, 2, "ext4:8"),
        q("vm-untrusted-private", None, 2, "ext4:9"),
        // Vault's private has dom0's root's filesystem UUID, as a cloned
        // image would: fstab's UUID= still finds the mounted one.
        q("vm-vault-private", None, 2, "ext4:root"),
    ]
}

/// `qubes_dom0`'s metadata: swap (linear), root-pool with dom0's `root`,
/// vm-pool with `qubes_lvs()`, their _tdata/_tmeta and the spare.
fn qubes_vg_text() -> String {
    let id = |n: usize| format!("qv{n:04}-aaaa-bbbb-cccc-dddd-eeee-ffffff");
    let striped = |n: usize, name: &str, extents: u64, at: u64, visible: bool| {
        let st = if visible {
            r#"["READ", "WRITE", "VISIBLE"]"#
        } else {
            r#"["READ", "WRITE"]"#
        };
        format!(
            "{name} {{\nid = \"{}\"\nstatus = {st}\nflags = []\ncreation_time = 1794660000\ncreation_host = \"dom0\"\nsegment_count = 1\n\nsegment1 {{\nstart_extent = 0\nextent_count = {extents}\n\ntype = \"striped\"\nstripe_count = 1\n\nstripes = [\n\"pv0\", {at}\n]\n}}\n}}\n",
            id(n)
        )
    };
    let pool = |n: usize, name: &str, extents: u64| {
        format!(
            "{name} {{\nid = \"{}\"\nstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\nflags = []\ncreation_time = 1794660000\ncreation_host = \"dom0\"\nsegment_count = 1\n\nsegment1 {{\nstart_extent = 0\nextent_count = {extents}\n\ntype = \"thin-pool\"\nmetadata = \"{name}_tmeta\"\npool = \"{name}_tdata\"\ntransaction_id = 40\nchunk_size = 128\ndiscards = \"passdown\"\nzero_new_blocks = 1\n}}\n}}\n",
            id(n)
        )
    };
    let thin = |n: usize,
                name: &str,
                pool: &str,
                gib: u64,
                dev: usize,
                origin: Option<&str>,
                skip: bool| {
        let o = origin
            .map(|o| format!("origin = \"{o}\"\n"))
            .unwrap_or_default();
        let flags = if skip { r#"["ACTIVATION_SKIP"]"# } else { "[]" };
        format!(
            "{name} {{\nid = \"{}\"\nstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\nflags = {flags}\ncreation_time = 1794660000\ncreation_host = \"dom0\"\nsegment_count = 1\n\nsegment1 {{\nstart_extent = 0\nextent_count = {}\n\ntype = \"thin\"\nthin_pool = \"{pool}\"\ntransaction_id = {dev}\ndevice_id = {dev}\n{o}}}\n}}\n",
            id(n),
            gib * 256
        )
    };
    // 4 MiB extents: swap 1006, root-pool 5120 + 10 meta, vm-pool 8827 + 9 meta, spare 10.
    let mut lvs = String::new();
    lvs += &striped(1, "swap", 1006, 0, true);
    lvs += &pool(2, "root-pool", 5120);
    lvs += &thin(3, "root", "root-pool", 20, 1, None, false);
    lvs += &striped(4, "root-pool_tdata", 5120, 1006, false);
    lvs += &striped(5, "root-pool_tmeta", 10, 6126, false);
    lvs += &striped(6, "lvol0_pmspare", 10, 6136, false);
    lvs += &pool(7, "vm-pool", 8827);
    lvs += &striped(8, "vm-pool_tdata", 8827, 6146, false);
    lvs += &striped(9, "vm-pool_tmeta", 9, 14973, false);
    for (i, l) in qubes_lvs().iter().enumerate() {
        lvs += &thin(10 + i, l.name, "vm-pool", l.gib, i + 1, l.origin, l.skip);
    }
    format!(
        "qubes_dom0 {{\nid = \"Qub3s0-d0m0-AbCd-EfGh-IjKl-MnOp-QrStUv\"\nseqno = 120\nformat = \"lvm2\"\nstatus = [\"RESIZEABLE\", \"READ\", \"WRITE\"]\nflags = []\nextent_size = 8192\nmax_lv = 0\nmax_pv = 0\nmetadata_copies = 0\n\nphysical_volumes {{\n\npv0 {{\nid = \"Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\ndevice = \"/dev/mapper/luks-{QUBES_LUKS}\"\n\nstatus = [\"ALLOCATABLE\"]\nflags = []\ndev_size = 125798400\npe_start = 2048\npe_count = 15355\n}}\n}}\n\nlogical_volumes {{\n\n{lvs}}}\n}}\n# Generated by LVM2 version 2.03.23(2) (2023-11-21)\n\ncontents = \"Text Format Volume Group\"\nversion = 1\n\ndescription = \"\"\n\ncreation_host = \"dom0\"\ncreation_time = 1794670300\n"
    )
}

/// qubes.xml for the guest's qubes: the templates' root, private and
/// volatile in vm-pool, the `AppVMs`' private and volatile (their root a
/// snapshot of their template's, made at start).
fn qubes_xml() -> String {
    let dom = |class: &str, name: &str, template: bool| {
        let root = if template {
            format!(
                "<volume name=\"root\" pool=\"vm-pool\" vid=\"qubes_dom0/vm-{name}-root\" revisions_to_keep=\"2\" rw=\"True\" save_on_stop=\"True\" size=\"21474836480\" snap_on_start=\"False\"/>"
            )
        } else {
            format!(
                "<volume name=\"root\" pool=\"vm-pool\" vid=\"qubes_dom0/vm-{name}-root\" rw=\"False\" snap_on_start=\"True\" source=\"qubes_dom0/vm-fedora-44-xfce-root\"/>"
            )
        };
        format!(
            "<domain id=\"domain-{name}\" class=\"{class}\"><properties><property name=\"name\">{name}</property></properties><volume-config>{root}<volume name=\"private\" pool=\"vm-pool\" vid=\"qubes_dom0/vm-{name}-private\" revisions_to_keep=\"2\" rw=\"True\" save_on_stop=\"True\" size=\"2147483648\"/><volume name=\"volatile\" pool=\"vm-pool\" vid=\"qubes_dom0/vm-{name}-volatile\" rw=\"True\" size=\"10737418240\"/><volume name=\"kernel\" pool=\"linux-kernel\" vid=\"6.18.51-1.qubes.fc41\" rw=\"False\"/></volume-config></domain>\n"
        )
    };
    let mut d = String::new();
    d += &dom("TemplateVM", "fedora-44-xfce", true);
    d += &dom("TemplateVM", "debian-13-xfce", true);
    for (c, n) in [
        ("AppVM", "work"),
        ("AppVM", "personal"),
        ("AppVM", "untrusted"),
        ("AppVM", "vault"),
        ("AppVM", "default-dvm"),
        ("AppVM", "default-mgmt-dvm"),
        ("AppVM", "sys-net"),
        ("DispVM", "sys-firewall"),
    ] {
        d += &dom(c, n, false);
    }
    format!(
        "<?xml version='1.0' encoding='utf-8'?>\n<qubes version=\"3.0\"><properties><property name=\"default_template\">fedora-44-xfce</property></properties><pools><pool dir_path=\"/var/lib/qubes\" driver=\"file\" name=\"varlibqubes\"/><pool dir_path=\"/var/lib/qubes/vm-kernels\" driver=\"linux-kernel\" name=\"linux-kernel\"/><pool driver=\"lvm_thin\" name=\"vm-pool\" thin_pool=\"vm-pool\" volume_group=\"qubes_dom0\" revisions_to_keep=\"2\"/></pools><domains>\n{d}<domain id=\"domain-0\" class=\"AdminVM\"><properties><property name=\"name\">dom0</property></properties></domain></domains></qubes>\n"
    )
}

/// The qubes43 guest (docs/design/qubes.md, "What Q0 found" and "What Q1
/// found") as dump reads it from dom0's root: GPT with the ESP (Qubes's
/// GRUB in EFI/qubes, its copy at EFI/BOOT), /boot ext4 and LUKS2 holding
/// VG `qubes_dom0`: swap, root-pool with dom0's root (ext4, /), vm-pool with
/// `qubes_lvs()`; Xen 4.19.5 in /boot and `20_linux_xen`'s menu; NVRAM's
/// "Qubes OS" entry; qubes.xml.
fn qubes_tree() -> (Tree, FakeRunner) {
    qubes_tree_without(&[])
}

/// `qubes_tree` with the LVs of these names inactive: in the metadata, but
/// without a device-mapper device.
fn qubes_tree_without(inactive: &[&str]) -> (Tree, FakeRunner) {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-qubes43");
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "9b0e5c11-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, QUBES_ESP, 2048, 34815, 0, "EFI System Partition"),
                (
                    LINUX,
                    "9b0e5c11-0000-4000-8000-000000000002",
                    34816,
                    51199,
                    0,
                    "",
                ),
                (
                    LINUX,
                    "9b0e5c11-0000-4000-8000-000000000004",
                    51200,
                    131_038,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(32768, 0x9b0e_0001, ""));
    put(
        &mut img,
        34816,
        &ext4_with("", "9b0e5c11-0000-4000-8000-0000000000b0"),
    );
    put(&mut img, 51200, &luks::sample::luks2(QUBES_LUKS, ""));
    let pv = lvm::sample::pv_with(512, 1 << 20, &qubes_vg_text());
    let luks_dm = format!("luks-{QUBES_LUKS}");
    let lvid = |n: usize| format!("qv{n:04}aaaabbbbccccddddeeeeffffff");
    let lv_uuid = |n: usize| format!("LVM-{QUBES_VG}{}", lvid(n));
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let grub = vec![2u8; 400];
    t.file("/etc/os-release", "NAME=Qubes\nVERSION=\"4.3.2 (R4.3)\"\nID=qubes\nVERSION_ID=4.3\nPRETTY_NAME=\"Qubes OS 4.3.2 (R4.3)\"\nANSI_COLOR=\"0;31\"\n")
        .disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 32768, &img)
        .partition("vda", "vda2", "254:2", 2, 34816, 16384, &img)
        .partition("vda", "vda3", "254:3", 3, 51200, 79839, &img)
        .file("/sys/block/vda/device/model", "")
        .file("/sys/block/vda/vda3/holders/dm-0", "")
        .symlink(&format!("/dev/disk/by-partuuid/{QUBES_ESP}"), "../../vda1")
        .disk("dm-0", "253:0", &pv, 512)
        .file("/sys/block/dm-0/dm/name", format!("{luks_dm}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{}-{luks_dm}\n", QUBES_LUKS.replace('-', "")))
        .file("/sys/block/dm-0/slaves/vda3", "")
        .symlink(&format!("/dev/mapper/{luks_dm}"), "../dm-0");
    // The LVs' device-mapper devices: swap and the pools' layers on dm-0,
    // the thin LVs on their pool's -tpool.
    let gpt_img = {
        let mut g = vec![0u8; 512 * 512];
        write_gpt(
            &mut g,
            512,
            &GptSpec {
                disk_guid: "9b0e5c11-0000-4000-8000-0000000000c0",
                parts: vec![
                    (
                        BIOS_BOOT,
                        "9b0e5c11-0000-4000-8000-0000000000c1",
                        40,
                        79,
                        0,
                        "",
                    ),
                    (
                        LINUX,
                        "9b0e5c11-0000-4000-8000-0000000000c2",
                        80,
                        470,
                        0,
                        "Root filesystem",
                    ),
                ],
            },
        );
        g
    };
    let mut devs: Vec<(String, String, Vec<u8>, Vec<String>)> = vec![
        (
            "qubes_dom0-swap".into(),
            lv_uuid(1),
            misc::sample::swap(16, ""),
            vec!["dm-0".into()],
        ),
        (
            "qubes_dom0-root--pool_tmeta".into(),
            lv_uuid(5) + "-tmeta",
            vec![0u8; 65536],
            vec!["dm-0".into()],
        ),
        (
            "qubes_dom0-root--pool_tdata".into(),
            lv_uuid(4) + "-tdata",
            vec![0u8; 65536],
            vec!["dm-0".into()],
        ),
        (
            "qubes_dom0-root--pool-tpool".into(),
            lv_uuid(2) + "-tpool",
            vec![0u8; 65536],
            vec!["dm-2".into(), "dm-3".into()],
        ),
        (
            "qubes_dom0-root".into(),
            lv_uuid(3),
            ext4_with("", QUBES_ROOT_UUID),
            vec!["dm-4".into()],
        ),
        (
            "qubes_dom0-vm--pool_tmeta".into(),
            lv_uuid(9) + "-tmeta",
            vec![0u8; 65536],
            vec!["dm-0".into()],
        ),
        (
            "qubes_dom0-vm--pool_tdata".into(),
            lv_uuid(8) + "-tdata",
            vec![0u8; 65536],
            vec!["dm-0".into()],
        ),
        (
            "qubes_dom0-vm--pool-tpool".into(),
            lv_uuid(7) + "-tpool",
            vec![0u8; 65536],
            vec!["dm-6".into(), "dm-7".into()],
        ),
    ];
    for (i, l) in qubes_lvs().iter().enumerate() {
        let image = match l.holds {
            "gpt" => gpt_img.clone(),
            "zero" => vec![0u8; 65536],
            "ext4:root" => ext4_with("", QUBES_ROOT_UUID),
            e => ext4_with(
                "",
                &format!(
                    "9b0e5c11-0000-4000-8000-0000000001{:02}",
                    e.trim_start_matches("ext4:").parse::<u32>().unwrap()
                ),
            ),
        };
        devs.push((
            format!("qubes_dom0-{}", l.name.replace('-', "--")),
            lv_uuid(10 + i),
            image,
            vec!["dm-8".into()],
        ));
    }
    for (i, (name, uuid, image, slaves)) in devs.iter().enumerate() {
        if inactive
            .iter()
            .any(|l| *name == format!("qubes_dom0-{}", l.replace('-', "--")))
        {
            continue;
        }
        let dm = format!("dm-{}", i + 1);
        t.disk(&dm, &format!("253:{}", i + 1), image, 512)
            .file(&format!("/sys/block/{dm}/dm/name"), format!("{name}\n"))
            .file(&format!("/sys/block/{dm}/dm/uuid"), format!("{uuid}\n"))
            .symlink(&format!("/dev/mapper/{name}"), &format!("../{dm}"));
        for s in slaves {
            t.file(&format!("/sys/block/{dm}/slaves/{s}"), "")
                .file(&format!("/sys/block/{s}/holders/{dm}"), "");
        }
    }
    let root_dm = devs.iter().position(|d| d.0 == "qubes_dom0-root").unwrap() + 1;
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0004"), efi_load_option("Qubes OS", 1, 2048, 32768, QUBES_ESP, "\\EFI\\qubes\\grubx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 4, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 4, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", format!("26 1 253:{root_dm} / / rw,relatime shared:1 - ext4 /dev/mapper/qubes_dom0-root rw,discard\n27 26 254:2 / /boot rw,relatime shared:2 - ext4 /dev/vda2 rw\n28 27 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n"))
        .file("/etc/fstab", format!("UUID={QUBES_ROOT_UUID} / ext4 defaults,discard,x-systemd.device-timeout=0 1 1\nUUID=9b0e5c11-0000-4000-8000-0000000000b0 /boot ext4 defaults,discard 1 2\nUUID=9B0E-0001 /boot/efi vfat umask=0077,shortname=winnt 0 2\n/dev/mapper/qubes_dom0-swap none swap defaults,x-systemd.device-timeout=0 0 0\n"))
        .file("/etc/crypttab", format!("{luks_dm} UUID={QUBES_LUKS} none discard\n"))
        .file("/var/lib/qubes/qubes.xml", qubes_xml())
        .file("/etc/default/grub", crate::qubes::sample::DEFAULT_GRUB.replace("bc000000-0000-4000-8000-000000000003", QUBES_LUKS))
        .file("/boot/grub2/grub.cfg", crate::qubes::sample::GRUB_CFG.replace("bc000000-0000-4000-8000-000000000003", QUBES_LUKS))
        .file("/etc/grub.d/20_linux_xen", "#! /bin/sh\n")
        .file("/boot/xen-4.19.5.gz", "xen")
        .file(&format!("/boot/vmlinuz-{QUBES_KV}"), "k")
        .file(&format!("/boot/initramfs-{QUBES_KV}.img"), "dracut")
        .file(&format!("/boot/config-{QUBES_KV}"), "")
        .dir(&format!("/usr/lib/modules/{QUBES_KV}/kernel"))
        .file("/boot/efi/EFI/qubes/grubx64.efi", &grub)
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &grub)
        .dir("/var/lib/rpm")
        .file("/proc/sys/kernel/osrelease", format!("{QUBES_KV}\n"))
        .file("/proc/sys/kernel/hostname", "dom0\n")
        .file("/proc/cmdline", format!("placeholder root=/dev/mapper/qubes_dom0-root ro rd.luks.uuid=luks-{QUBES_LUKS} rd.lvm.lv=qubes_dom0/root\n"));
    let rpms: String = [
        ("grub2-efi-x64", "2.12-30.fc41"),
        ("grub2-tools", "2.12-30.fc41"),
        ("dracut", "105-1.fc41"),
        ("lvm2", "2.03.23-1.fc41"),
        ("cryptsetup", "2.7.5-1.fc41"),
        ("efibootmgr", "18-6.fc41"),
        ("e2fsprogs", "1.47.1-3.fc41"),
        ("dosfstools", "4.2-12.fc41"),
        ("xen", "4.19.5-1.fc41"),
        ("xen-hypervisor", "4.19.5-1.fc41"),
        ("kernel", "6.18.51-1.qubes.fc41"),
        ("qubes-core-dom0", "4.3.29-1.fc41"),
        ("qubes-release", "4.3-3"),
    ]
    .iter()
    .map(|(n, v)| format!("{n}\t{v}\tx86_64\n"))
    .collect();
    let skip = "vm-work-private-1794670270-back";
    let full = format!("qubes_dom0/{skip}");
    let runner = FakeRunner::default()
        .with("rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n", &rpms)
        .with(crate::qubes::sample::LVS, &qubes_lvs_out(&[(skip, "Vwi---tz-k", "thin,sparse")]))
        .with(crate::qubes::sample::PVS, &format!("  qubes_dom0|/dev/mapper/{luks_dm}\n"))
        .with(&format!("lvchange --activate y --ignoreactivationskip {full}"), "")
        .with(&format!("blockdev --setro /dev/mapper/qubes_dom0-{}", skip.replace('-', "--")), "")
        .with(&format!("lvchange --activate n {full}"), "")
        .with("dmsetup status qubes_dom0-root--pool-tpool", "0 41943040 thin-pool 40 2304/2560 89000/327680 - rw discard_passdown queue_if_no_space - 1024\n")
        .with("dmsetup status qubes_dom0-vm--pool-tpool", "0 72302592 thin-pool 40 4100/2304 190000/564928 - rw discard_passdown queue_if_no_space - 1024\n")
        .with("dmsetup status qubes_dom0-vm--work--private", "0 4194304 thin 524288 4194303\n");
    (t, runner)
}

/// lvs's listing of `qubes_dom0`: root and the vm-pool up, and INACTIVE
/// (name, `lv_attr`, layout).
fn qubes_lvs_out(inactive: &[(&str, &str, &str)]) -> String {
    use crate::qubes::sample::lvs;
    let mut out = lvs(
        "qubes_dom0",
        "root",
        "Vwi-aotz--",
        "thin,sparse",
        "root-pool",
        "",
    ) + &lvs("qubes_dom0", "vm-pool", "twi-aotz--", "thin,pool", "", "");
    for (n, attr, layout) in inactive {
        let pool = if attr.starts_with('V') { "vm-pool" } else { "" };
        out += &lvs("qubes_dom0", n, attr, layout, pool, "");
    }
    out
}

fn qubes_plan(v: &Value) -> crate::load::commands::Built {
    qubes_plan_with(v, &[])
}

fn qubes_plan_with(v: &Value, args: &[&str]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let a: Vec<String> = ["l.json", "--repo", "/srv/bko-repo"]
        .iter()
        .chain(args)
        .map(ToString::to_string)
        .collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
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

fn warning_texts(v: &Value) -> Vec<String> {
    arr(v, &["warnings"])
        .iter()
        .filter_map(|w| w.as_str().map(str::to_string))
        .collect()
}

/// The dump's warnings that say load refuses it, each with the option that
/// answers it (`restore_refused`).
fn refusals(v: &Value) -> Vec<(String, Option<String>)> {
    let text = |m: &Value, k: &str| m.get(k).and_then(Value::as_str).map(str::to_string);
    // (No key: the dump has none.)
    v.get("restore_refused")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|m| (text(m, "text").unwrap(), text(m, "accept")))
        .collect()
}

/// `x` at `path` (object keys and array indexes), in place.
fn set_in(v: &mut Value, path: &[&str], x: Value) {
    let Some((last, rest)) = path.split_first().map(|(f, r)| (f, r)) else {
        return;
    };
    match v {
        Value::Arr(a) => {
            let i: usize = last.parse().unwrap();
            if rest.is_empty() {
                a[i] = x;
            } else {
                set_in(&mut a[i], rest, x);
            }
        }
        Value::Obj(o) => {
            if rest.is_empty() {
                match o.iter_mut().find(|(k, _)| k == last) {
                    Some(slot) => slot.1 = x,
                    None => o.push((last.to_string(), x)),
                }
            } else {
                set_in(
                    &mut o
                        .iter_mut()
                        .find(|(k, _)| k == last)
                        .unwrap_or_else(|| panic!("no {last}"))
                        .1,
                    rest,
                    x,
                );
            }
        }
        _ => panic!("no object or array at {last}"),
    }
}
