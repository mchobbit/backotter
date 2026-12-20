//! Whole-system tests: fake Debian 13 machines, two Chimera Linux (BIOS
//! GRUB, UEFI systemd-boot), one Fedora Kinoite on ostree and the
//! Thinkpad's Gentoo (their /sys, /proc, /dev,
//! /etc, /run, /boot and /var as a directory tree, the disks as image files
//! under /dev) laid out the way Debian's installer and `BackOtter`'s test
//! guests lay real ones out, run through the full report.

use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::parttable::{BIOS_BOOT, ESP};
use crate::probe::{btrfs, ext, fat, luks, lvm, md, misc, zfs};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

mod audit_md_probe;
mod audit_probe;
mod audit_r2bugreport;
mod b5_boot_code;
mod bystanders;
mod centos;
mod dmcrypt;
mod easyos;
mod espcopies;
mod gentoo_bls;
mod gnomeos;
mod kaos;
mod mageia;
mod openindiana;
mod pclinuxos;
mod peppermint;
mod puppy;
mod qubes;
mod rawpart;
mod rawvol;
mod records;
mod slackware;
mod stacks;
mod steamos;
mod tinyhat;
mod truenas;
mod tuxedo;
mod ubuntu_core;
mod ugrd;
mod unbacked;
mod zfsbootmenu;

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
    v
}

/// This test binary, as a plan names bko-holt (its own helpers), quoted.
fn unflag_exe() -> String {
    crate::load::shell_quote(
        &std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned()),
    )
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

/// What the btrfs tools answer in the `bios_btrfs` scenario.
fn bios_btrfs_runner() -> FakeRunner {
    FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /", "ID 256 gen 99 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000001 path @rootfs\n")
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "")
        .with("btrfs property get -t s /", "ro=false\n")
        .with("btrfs property get -t i /", "compression=zstd\n")
}

/// A btrfs whose tools the dump can't run (NixOS's, before its
/// /run/current-system/sw was on the dump's path): no subvolume list, and
/// a warning saying so.
#[test]
fn btrfs_without_its_tools_warns() {
    let v = run(&bios_btrfs(), true, FakeRunner::default());
    let b = v.at(&["storage", "btrfs", "0"]).unwrap();
    assert!(b.get("subvolumes").unwrap().is_null());
    assert_eq!(s(b, &["mounted_subvolumes", "0", "subvol"]), "/@rootfs");
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(w.contains(&"btrfs b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf: `btrfs subvolume list /` failed or btrfs isn't installed: its subvolumes aren't listed"), "{w:?}");
    let v = run(&bios_btrfs(), true, bios_btrfs_runner());
    assert!(
        !arr(&v, &["warnings"])
            .iter()
            .any(|x| x.as_str().is_some_and(|x| x.contains("subvolume list")))
    );
}

#[test]
fn bios_mbr_btrfs_guest() {
    let t = bios_btrfs();
    let v = run(&t, true, bios_btrfs_runner());
    assert_eq!(s(&v, &["format"]), "bko-holt");
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    assert_eq!(v.get("privileged"), Some(&Value::Bool(true)));
    let disk = &v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(disk, &["name"]), "vda");
    assert_eq!(s(disk, &["transport"]), "virtio");
    assert_eq!(s(disk, &["partition_table", "type"]), "dos");
    assert_eq!(s(disk, &["partition_table", "disk_signature"]), "5eed0001");
    assert_eq!(s(disk, &["boot_code", "kind"]), "grub2");
    assert_eq!(
        disk.at(&["boot_code", "grub_core_present"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(s(disk, &["boot_code", "grub_core_in"]), "post-mbr-gap");
    assert!(disk.get("content").unwrap().is_null());
    let parts = arr(disk, &["partitions"]);
    let names: Vec<&str> = parts
        .iter()
        .map(|p| p.get("name").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(names, vec!["vda1", "vda2", "vda5", "vda6"]);
    for p in parts {
        assert_eq!(
            p.get("matches_kernel"),
            Some(&Value::Bool(true)),
            "{}",
            p.compact()
        );
    }
    assert_eq!(s(&parts[0], &["content", "type"]), "ext4");
    assert_eq!(parts[0].get("bootable"), Some(&Value::Bool(true)));
    assert_eq!(arr(&parts[0], &["mounted_at"])[0].as_str(), Some("/boot"));
    assert_eq!(parts[1].get("extended"), Some(&Value::Bool(true)));
    assert_eq!(s(&parts[2], &["content", "type"]), "swap");
    assert_eq!(parts[2].get("logical"), Some(&Value::Bool(true)));
    assert_eq!(s(&parts[3], &["content", "type"]), "btrfs");
    assert_eq!(s(&parts[3], &["uuid"]), "5eed0001-06");
    assert_eq!(arr(&parts[3], &["mounted_at"])[0].as_str(), Some("/"));
    // btrfs: mounted subvolume and the tool's subvolume list.
    let b = v.at(&["storage", "btrfs", "0"]).unwrap();
    assert_eq!(s(b, &["uuid"]), "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf");
    assert_eq!(s(b, &["mounted_subvolumes", "0", "subvol"]), "/@rootfs");
    assert_eq!(s(b, &["subvolumes", "0", "path"]), "@rootfs");
    assert_eq!(u(b, &["default_subvolume", "id"]), 5);
    assert_eq!(
        b.at(&["subvolumes", "0", "readonly"]),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        s(b, &["subvolumes", "0", "properties", "compression"]),
        "zstd"
    );
    assert!(b.get("qgroups").unwrap().is_null());
    // fstab resolves to devices; the CD drive (absent) resolves to nothing.
    let f = arr(&v, &["storage", "fstab"]);
    assert_eq!(s(&f[0], &["resolves_to"]), "vda6");
    assert_eq!(s(&f[1], &["resolves_to"]), "vda1");
    assert_eq!(s(&f[2], &["resolves_to"]), "vda5");
    assert!(f[3].get("resolves_to").unwrap().is_null());
    assert_eq!(s(&v, &["storage", "swaps", "0", "device"]), "vda5");
    // Mounts: devtmpfs is left out; btrfs's anonymous devno still resolves.
    let m = arr(&v, &["storage", "mounts"]);
    assert_eq!(m.len(), 2);
    assert_eq!(s(&m[0], &["device"]), "vda6");
    assert!(m.iter().all(|x| x.get("alias_of").is_none()));
    // Not ostree: the backup reads each mount where it is.
    assert_eq!(s(&v, &["storage", "physical_root"]), "/");
    let bs = arr(&v, &["storage", "backup_sources"]);
    let pairs: Vec<(&str, &str)> = bs
        .iter()
        .map(|x| (s(x, &["path"]), s(x, &["from"])))
        .collect();
    assert_eq!(pairs, vec![("/", "/"), ("/boot", "/boot")]);
    assert_eq!(s(&bs[0], &["subvol"]), "/@rootfs");
    assert!(bs[1].get("subvol").unwrap().is_null());
    assert!(v.at(&["boot", "ostree"]).is_none());
    // Boot.
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(s(&v, &["boot", "loader", "package"]), "grub-pc");
    assert_eq!(
        s(&v, &["boot", "grub", "debconf", "grub-pc/install_devices"]),
        "/dev/disk/by-path/pci-0000:00:04.0"
    );
    assert_eq!(
        arr(&v, &["boot", "grub", "installed_platforms"])[0].as_str(),
        Some("i386-pc")
    );
    assert_eq!(
        s(&v, &["boot", "grub", "grub_cfg", "entries", "0"]),
        "Debian GNU/Linux"
    );
    assert_eq!(
        s(&v, &["boot", "grub", "default_grub", "GRUB_CMDLINE_LINUX"]),
        "console=ttyS0"
    );
    assert_eq!(
        s(&v, &["boot", "cmdline", "storage", "rootflags"]),
        "subvol=@rootfs"
    );
    assert_eq!(
        v.at(&["boot", "kernels", "installed", "0", "running"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    assert!(v.at(&["boot", "efi"]).unwrap().is_null());
    // Topology reads as a tree.
    let topo = v.at(&["storage", "topology"]).unwrap().as_object().unwrap();
    assert_eq!(topo.len(), 1);
    assert!(
        topo[0].0.starts_with("vda (disk, 48 MiB, dos)"),
        "{}",
        topo[0].0
    );
    let kids: Vec<&str> = topo[0]
        .1
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert!(
        kids[3].starts_with("vda6 (partition, ") && kids[3].ends_with("btrfs on /"),
        "{kids:?}"
    );
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(s(&v, &["host", "hostname"]), "deb13");
}

/// The chimera guest's system on `bios_btrfs`'s disk: Chimera's os-release
/// (ID quoted, no `VERSION_ID`), apk's database through /lib -> usr/lib, no
/// dpkg or debconf, initramfs-tools' kernel files as Chimera names them.
fn chimera_bios() -> Tree {
    let t = bios_btrfs();
    let v = "6.18.62-0-generic";
    for f in [
        "/var/lib/dpkg/status",
        "/var/cache/debconf/config.dat",
        "/etc/debian_version",
        "/boot/vmlinuz-6.12.48+deb13-amd64",
        "/boot/initrd.img-6.12.48+deb13-amd64",
    ] {
        std::fs::remove_file(t.p(f)).unwrap();
    }
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    t.file("/etc/os-release", "NAME=\"Chimera\"\nID=\"chimera\"\nPRETTY_NAME=\"Chimera Linux\"\n")
        .symlink("/lib", "usr/lib")
        .file(
            "/usr/lib/apk/db/installed",
            "C:Q1aaa=\nP:linux-lts\nV:6.18.62-r0\nA:x86_64\n\nC:Q1bbb=\nP:grub\nV:2.14-r1\nA:x86_64\n\nC:Q1ccc=\nP:grub-i386-pc\nV:2.14-r1\nA:x86_64\n\nC:Q1ddd=\nP:initramfs-tools\nV:0.148.3-r2\nA:noarch\n\nC:Q1eee=\nP:btrfs-progs\nV:6.17-r0\nA:x86_64\n\n",
        )
        .file(&format!("/boot/vmlinuz-{v}"), "k")
        .file(&format!("/boot/initrd.img-{v}"), "i")
        .file(&format!("/boot/config-{v}"), "")
        .dir(&format!("/usr/lib/modules/{v}/kernel"))
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .file("/proc/sys/kernel/osrelease", format!("{v}\n"))
        .file("/proc/sys/kernel/hostname", "chimera\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-{v} root=UUID={root_uuid} ro rootflags=subvol=@rootfs\n"))
        .file("/boot/grub/grub.cfg", format!("insmod part_msdos\ninsmod ext2\nmenuentry 'Chimera Linux' {{\n\tlinux\t/vmlinuz-{v} root=UUID={root_uuid} ro rootflags=subvol=@rootfs\n\tinitrd\t/initrd.img-{v}\n}}\n"));
    t
}

#[test]
fn chimera_bios_guest() {
    let v = run(&chimera_bios(), true, bios_btrfs_runner());
    assert_eq!(s(&v, &["os", "id"]), "chimera");
    assert!(v.at(&["os", "version_id"]).unwrap().is_null());
    assert_eq!(s(&v, &["os", "pretty_name"]), "Chimera Linux");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(s(&v, &["boot", "loader", "firmware"]), "bios");
    assert_eq!(s(&v, &["boot", "loader", "package"]), "grub-i386-pc");
    assert!(v.at(&["boot", "grub", "debconf"]).unwrap().is_null());
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    assert_eq!(
        s(&v, &["boot", "kernels", "installed", "0", "version"]),
        "6.18.62-0-generic"
    );
    assert_eq!(arr(&v, &["boot", "kernels", "installed"]).len(), 1);
    assert_eq!(
        v.at(&["boot", "kernels", "installed", "0", "running"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        v.at(&["boot", "kernels", "installed", "0", "modules_installed"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        s(&v, &["boot", "packages", "initramfs-tools"]),
        "0.148.3-r2"
    );
    assert_eq!(s(&v, &["boot", "packages", "linux-lts"]), "6.18.62-r0");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    // load reads it, and boots it with Chimera's own tools.
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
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
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(
        bt.contains(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            crate::load::shell_quote(commands::UPDATE_INITRAMFS_RESUME)
        )),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"),
        "{bt}"
    );
    assert!(!bt.contains("update-grub"), "{bt}");
}

/// The chimera-uefi guest's boot, on `uefi_shim`'s disk: GPT, the ESP as /boot
/// (vmlinuz-V and initrd.img-V on it), Chimera's systemd-boot without systemd
/// (`LoaderInfo`, apk's systemd-boot), gen-systemd-boot's entries, root ext4.
fn chimera_uefi() -> Tree {
    use crate::efi::{GLOBAL, LOADER};
    let t = Tree::new("scn-chimera-uefi");
    let v = "6.18.62-0-generic";
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000bbbb",
            parts: vec![
                (
                    ESP,
                    "0b5f04ed-e731-4ac6-933e-83ff25657722",
                    2048,
                    73727,
                    0,
                    "",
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
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1234_abcd, ""));
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    let mut loader_info = vec![6u8, 0, 0, 0];
    for c in "systemd-boot 256.11".encode_utf16().chain([0]) {
        loader_info.extend(c.to_le_bytes());
    }
    let opts = "root=PARTUUID=11112222-3333-4444-5555-666677778888 ro console=ttyS0,115200n8";
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 57311, &img)
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&format!("/sys/firmware/efi/efivars/SecureBoot-{GLOBAL}"), [6u8, 0, 0, 0, 0])
        .file(&format!("/sys/firmware/efi/efivars/LoaderInfo-{LOADER}"), loader_info)
        .symlink("/dev/disk/by-partuuid/0b5f04ed-e731-4ac6-933e-83ff25657722", "../../vda1")
        .symlink("/dev/disk/by-partuuid/11112222-3333-4444-5555-666677778888", "../../vda2")
        .file("/proc/self/mountinfo", "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw\n27 26 254:1 / /boot rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022\n")
        .file("/etc/fstab", "UUID=10111213-1415-1617-1819-1a1b1c1d1e1f / ext4 defaults 0 1\nPARTUUID=0b5f04ed-e731-4ac6-933e-83ff25657722 /boot vfat defaults 0 2\n")
        .file("/etc/os-release", "NAME=\"Chimera\"\nID=\"chimera\"\nPRETTY_NAME=\"Chimera Linux\"\n")
        .symlink("/lib", "usr/lib")
        .file(
            "/usr/lib/apk/db/installed",
            "C:Q1aaa=\nP:linux-lts\nV:6.18.62-r0\nA:x86_64\n\nC:Q1bbb=\nP:systemd-boot\nV:256.11-r5\nA:x86_64\n\nC:Q1ccc=\nP:systemd-boot-efi\nV:256.11-r5\nA:x86_64\n\nC:Q1ddd=\nP:initramfs-tools\nV:0.148.3-r2\nA:noarch\n\nC:Q1eee=\nP:efibootmgr\nV:18-r0\nA:x86_64\n\n",
        )
        .file("/boot/EFI/systemd/systemd-bootx64.efi", vec![1u8; 300])
        .file("/boot/EFI/BOOT/BOOTX64.EFI", vec![1u8; 300])
        .file("/boot/loader/loader.conf", "timeout 3\n")
        .file(&format!("/boot/loader/entries/chimera-{v}.conf"), format!("title Chimera Linux\nlinux /vmlinuz-{v}\ninitrd /initrd.img-{v}\noptions {opts} quiet splash\n"))
        .file(&format!("/boot/loader/entries/chimera-{v}-recovery.conf"), format!("title Chimera Linux\nlinux /vmlinuz-{v}\ninitrd /initrd.img-{v}\noptions {opts} single\n"))
        .file(&format!("/boot/vmlinuz-{v}"), "k")
        .file(&format!("/boot/initrd.img-{v}"), "i")
        .file(&format!("/boot/config-{v}"), "")
        .dir(&format!("/usr/lib/modules/{v}/kernel"))
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .file("/etc/default/systemd-boot-cmdline", "console=ttyS0,115200n8\n")
        .file("/proc/sys/kernel/osrelease", format!("{v}\n"))
        .file("/proc/sys/kernel/hostname", "chimera-uefi\n")
        .file("/proc/cmdline", format!("initrd=\\initrd.img-{v} {opts} quiet splash\n"));
    t
}

#[test]
fn chimera_uefi_guest() {
    let v = run(&chimera_uefi(), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "chimera");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "systemd-boot");
    assert_eq!(s(&v, &["boot", "loader", "firmware"]), "uefi");
    assert_eq!(s(&v, &["boot", "loader", "package"]), "systemd-boot");
    assert_eq!(
        v.at(&["boot", "loader", "via_shim"]),
        Some(&Value::Bool(false))
    );
    assert_eq!(s(&v, &["boot", "packages", "systemd-boot"]), "256.11-r5");
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/boot");
    assert_eq!(arr(&v, &["boot", "systemd_boot", "entries"]).len(), 2);
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    assert_eq!(
        s(&v, &["boot", "kernels", "installed", "0", "version"]),
        "6.18.62-0-generic"
    );
    // load reinstalls systemd-boot, then gen-systemd-boot remakes the
    // entries after the initramfs; nothing GRUB's.
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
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
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    let initramfs = bt
        .find("chroot /mnt/bko-target update-initramfs -u -k all\n")
        .expect(&bt);
    let bootctl = bt
        .find("chroot /mnt/bko-target bootctl install --no-variables\n")
        .expect(&bt);
    let made = bt
        .find("chroot /mnt/bko-target sh -c 'gen-systemd-boot; r=$?;")
        .expect(&bt);
    assert!(initramfs < bootctl && bootctl < made, "{bt}");
    assert!(!bt.contains("grub"), "{bt}");
}

/// `CachyOS`'s Limine with the ESP as /boot, booted the way a machine with
/// no NVRAM entry for it boots (vm-run's fresh UEFI variables): through
/// Limine's copy at EFI/BOOT/BOOTX64.EFI, so no boot entry names Limine
/// and, with `loader_info` false, no `LoaderInfo` either.
fn limine_fallback(loader_info: bool) -> Tree {
    use crate::efi::{GLOBAL, LOADER};
    let t = Tree::new(if loader_info {
        "scn-limine-fallback"
    } else {
        "scn-limine-fallback-noinfo"
    });
    let v = "7.3.4-2-cachyos";
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000cccc",
            parts: vec![
                (
                    ESP,
                    "1b5f04ed-e731-4ac6-933e-83ff25657722",
                    2048,
                    73727,
                    0,
                    "",
                ),
                (
                    LINUX,
                    "21112222-3333-4444-5555-666677778888",
                    73728,
                    131_038,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1234_abce, ""));
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    let pkg = |n: &str, ver: &str| {
        (
            format!("/var/lib/pacman/local/{n}-{ver}/desc"),
            format!("%NAME%\n{n}\n\n%VERSION%\n{ver}\n\n%ARCH%\nx86_64\n"),
        )
    };
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 57311, &img)
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&format!("/sys/firmware/efi/efivars/SecureBoot-{GLOBAL}"), [6u8, 0, 0, 0, 0])
        .symlink("/dev/disk/by-partuuid/1b5f04ed-e731-4ac6-933e-83ff25657722", "../../vda1")
        .symlink("/dev/disk/by-partuuid/21112222-3333-4444-5555-666677778888", "../../vda2")
        .file("/proc/self/mountinfo", "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw\n27 26 254:1 / /boot rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0077\n")
        .file("/etc/fstab", "UUID=10111213-1415-1617-1819-1a1b1c1d1e1f / ext4 defaults 0 1\nPARTUUID=1b5f04ed-e731-4ac6-933e-83ff25657722 /boot vfat umask=0077 0 2\n")
        .file("/etc/os-release", "NAME=\"CachyOS Linux\"\nID=cachyos\nID_LIKE=arch\nPRETTY_NAME=\"CachyOS\"\n")
        .file("/boot/EFI/limine/limine_x64.efi", vec![2u8; 300])
        .file("/boot/EFI/BOOT/BOOTX64.EFI", vec![2u8; 300])
        .file("/boot/limine.conf", "timeout: 5\n/CachyOS\n")
        .file(&format!("/boot/{}/linux-cachyos/vmlinuz", "e464d0233015401f967ec0aedf7f3cda"), "k")
        .file(&format!("/boot/{}/linux-cachyos/initramfs", "e464d0233015401f967ec0aedf7f3cda"), "i")
        .dir(&format!("/usr/lib/modules/{v}/kernel"))
        .file("/etc/mkinitcpio.conf", "HOOKS=(base udev autodetect microcode modconf block keyboard keymap consolefont filesystems fsck)\n")
        .file("/proc/sys/kernel/osrelease", format!("{v}\n"))
        .file("/proc/sys/kernel/hostname", "cachyos\n")
        .file("/proc/cmdline", "quiet nowatchdog rw root=PARTUUID=21112222-3333-4444-5555-666677778888\n");
    for (n, ver) in [
        ("limine", "12.9.6-1"),
        ("limine-mkinitcpio-hook", "1.20.0-1"),
        ("mkinitcpio", "40-3"),
        ("linux-cachyos", "7.3.4-2"),
        ("efibootmgr", "18-3"),
    ] {
        let (path, desc) = pkg(n, ver);
        t.file(&path, desc);
    }
    if loader_info {
        let mut info = vec![6u8, 0, 0, 0];
        for c in "Limine 12.9.6".encode_utf16().chain([0]) {
            info.extend(c.to_le_bytes());
        }
        t.file(
            &format!("/sys/firmware/efi/efivars/LoaderInfo-{LOADER}"),
            info,
        );
    }
    t
}

#[test]
fn limine_booted_at_the_fallback_path() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    for loader_info in [true, false] {
        let v = run(&limine_fallback(loader_info), true, FakeRunner::default());
        assert_eq!(s(&v, &["os", "id"]), "cachyos");
        assert_eq!(
            s(&v, &["boot", "loader", "name"]),
            "limine",
            "{}",
            v.at(&["boot", "loader"]).unwrap().compact()
        );
        assert_eq!(s(&v, &["boot", "loader", "package"]), "limine");
        // load doesn't refuse it: the ESP brings Limine back, mkinitcpio
        // remakes the initramfs (its hook copies it into the machine-id
        // directory limine.conf boots).
        let l = Layout::from_json(v).unwrap();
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
        assert!(b.problems.is_empty(), "{loader_info}: {:?}", b.problems);
        let bt: String = b
            .stage(Stage::Boot)
            .iter()
            .map(commands::Cmd::shell)
            .collect();
        assert!(
            bt.contains("chroot /mnt/bko-target mkinitcpio -P\n"),
            "{bt}"
        );
        assert!(!bt.contains("grub"), "{bt}");
        assert!(
            b.notes.iter().any(|n| n.starts_with("Limine: ")),
            "{:?}",
            b.notes
        );
    }
}

#[test]
fn unprivileged_falls_back_to_udev() {
    let t = bios_btrfs();
    let v = run(&t, false, FakeRunner::default());
    assert_eq!(v.get("privileged"), Some(&Value::Bool(false)));
    let w = arr(&v, &["warnings"]);
    assert!(
        w.iter()
            .any(|x| x.as_str().unwrap().contains("not running as root"))
    );
    let disk = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(disk, &["partition_table", "type"]), "dos");
    assert_eq!(s(disk, &["partition_table", "source"]), "udev");
    assert!(disk.get("boot_code").is_none());
    let p1 = v.at(&["storage", "disks", "0", "partitions", "0"]).unwrap();
    assert_eq!(s(p1, &["content", "type"]), "ext4");
    assert_eq!(s(p1, &["content", "source"]), "udev");
    assert_eq!(s(p1, &["type_name"]), "Linux");
    assert_eq!(s(p1, &["uuid"]), "5eed0001-01");
    assert_eq!(u(p1, &["start_bytes"]), 2048 * 512);
    // fstab still resolves through udev's UUIDs.
    assert_eq!(s(&v, &["storage", "fstab", "0", "resolves_to"]), "vda6");
    // The loader still shows from the package, without the MBR.
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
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

/// Chopin's own layout read back.
#[test]
fn uefi_gpt_nvme_shim() {
    let t = uefi_shim();
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(
        v.at(&["firmware", "secure_boot"]),
        Some(&Value::Bool(false))
    );
    let d = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(d, &["model"]), "CT2000P3SSD8");
    assert_eq!(s(d, &["serial"]), "2240E6789ABC");
    assert_eq!(s(d, &["transport"]), "nvme");
    assert_eq!(s(d, &["partition_table", "type"]), "gpt");
    assert_eq!(s(d, &["partition_table", "backup_header"]), "ok");
    assert_eq!(s(d, &["boot_code", "kind"]), "none");
    let p1 = v.at(&["storage", "disks", "0", "partitions", "0"]).unwrap();
    assert_eq!(s(p1, &["type_name"]), "EFI System");
    assert_eq!(s(p1, &["name"]), "nvme1n1p1");
    assert_eq!(s(p1, &["partlabel"]), "EFI System Partition");
    assert_eq!(s(p1, &["content", "type"]), "vfat");
    assert_eq!(s(p1, &["content", "uuid"]), "1234-ABCD");
    // fstab: UUID= and PARTUUID= both resolve.
    assert_eq!(
        s(&v, &["storage", "fstab", "0", "resolves_to"]),
        "nvme1n1p2"
    );
    assert_eq!(
        s(&v, &["storage", "fstab", "1", "resolves_to"]),
        "nvme1n1p1"
    );
    // The boot entry names the ESP by PARTUUID, which maps to its device.
    let e = v.at(&["boot", "efi", "entries", "0"]).unwrap();
    assert_eq!(s(e, &["partition", "device"]), "nvme1n1p1");
    assert_eq!(s(&v, &["boot", "efi", "boot_current"]), "0001");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(s(l, &["package"]), "grub-efi-amd64-signed");
    let esp0 = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp0, &["device"]), "nvme1n1p1");
    assert_eq!(arr(esp0, &["contents", "files"]).len(), 4);
    assert_eq!(
        s(esp0, &["contents", "debian_grub_stub", "search_uuids", "0"]),
        "10111213-1415-1617-1819-1a1b1c1d1e1f"
    );
    assert_eq!(
        arr(&v, &["boot", "grub", "installed_platforms"])[0].as_str(),
        Some("x86_64-efi")
    );
    assert_eq!(s(&v, &["boot", "packages", "shim-signed"]), "1.47+15.8-1");
}

/// The kernel's `sys_tz` (Artix's hwclock --systz in Europe/Paris: -60) in
/// `storage.sys_tz_minuteswest`, and none where it wasn't read (a
/// --sysroot); it survives redaction (`load::commands`'s `fat_time_options`
/// has the ESP mount that uses it).
#[test]
fn sys_tz_recorded() {
    let t = uefi_shim();
    let v = run_tz(&t, true, FakeRunner::default(), Some(-60));
    assert_eq!(
        v.at(&["storage", "sys_tz_minuteswest"])
            .and_then(Value::as_i64),
        Some(-60)
    );
    let (red, _) = crate::redact::redact(&v);
    assert_eq!(
        red.at(&["storage", "sys_tz_minuteswest"])
            .and_then(Value::as_i64),
        Some(-60)
    );
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(v.at(&["storage", "sys_tz_minuteswest"]), None);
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

/// Debian's "Guided - use entire disk and set up encrypted LVM" read back.
#[test]
fn luks_lvm() {
    let luks_uuid = "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let t = luks_lvm_tree();
    let v = run(&t, true, FakeRunner::default());
    let p3 = v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap();
    assert_eq!(s(p3, &["content", "type"]), "crypto_LUKS");
    assert_eq!(s(p3, &["content", "uuid"]), luks_uuid);
    assert_eq!(
        s(p3, &["content", "segments", "0", "encryption"]),
        "aes-xts-plain64"
    );
    assert_eq!(arr(p3, &["holders"])[0].as_str(), Some("dm-0"));
    // crypttab resolves the LUKS UUID to the partition.
    assert_eq!(s(&v, &["storage", "crypttab", "0", "resolves_to"]), "sda3");
    let dms = arr(&v, &["storage", "dm_devices"]);
    assert_eq!(dms.len(), 3);
    assert_eq!(s(&dms[0], &["dm", "target"]), "crypt");
    assert_eq!(s(&dms[0], &["dm", "luks_uuid"]), luks_uuid);
    assert_eq!(s(&dms[0], &["content", "type"]), "LVM2_member");
    assert_eq!(s(&dms[1], &["dm", "target"]), "lvm");
    assert_eq!(s(&dms[1], &["dm", "lv"]), "root");
    assert_eq!(arr(&dms[1], &["mounted_at"])[0].as_str(), Some("/"));
    // The VG, its PV on dm-0, and both LVs on their dm devices.
    let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
    assert_eq!(s(vg, &["name"]), "vg0");
    assert_eq!(s(vg, &["physical_volumes", "0", "device"]), "dm-0");
    assert_eq!(s(vg, &["logical_volumes", "0", "active_device"]), "dm-1");
    assert_eq!(s(vg, &["logical_volumes", "1", "active_device"]), "dm-2");
    // fstab's /dev/mapper paths resolve through the symlinks.
    assert_eq!(s(&v, &["storage", "fstab", "0", "resolves_to"]), "dm-1");
    // The topology nests disk > partition > crypt > LVs.
    let topo = v.get("storage").unwrap().get("topology").unwrap().compact();
    assert!(topo.contains("sda3 (partition"), "{topo}");
    assert!(
        topo.contains("dm-0 (dm, 4 MiB, sda3_crypt) LVM2_member"),
        "{topo}"
    );
    assert!(
        topo.contains("dm-1 (dm, 64 KiB, vg0-root) ext4 \\\"root\\\" on /"),
        "{topo}"
    );
    // dm devices aren't topology roots of their own.
    assert_eq!(
        v.at(&["storage", "topology"])
            .unwrap()
            .as_object()
            .unwrap()
            .len(),
        1
    );
}

/// LVM tags (Nobara's `nobara_reserve`: read-only, no file system, one
/// tag): `luks_lvm` with a tag on the group, two on `root` and one on
/// `swap_1`, made read-only and holding nothing bko-holt recognises (a
/// raw volume).  The dump keeps every tag, and the metadata load gives
/// vgcfgrestore has them all, so it puts them back: read back as dump
/// reads a PV, it has the source's group and LVs, tags and all, but for
/// the read-only LV's WRITE (close's lvchange takes it away again).
#[test]
fn luks_lvm_tags() {
    let t = luks_lvm_tree();
    let swap_from = "id = \"sw4p00-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\nflags = []\n";
    let meta = lvm::sample::METADATA
        .replacen(
            "flags = []\nextent_size",
            "flags = []\ntags = [\"site.lab\"]\nextent_size",
            1,
        )
        .replacen(
            "id = \"r00t00-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\nflags = []\n",
            "id = \"r00t00-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\nflags = []\ntags = [\"os.root\", \"keep\"]\n",
            1,
        )
        .replacen(
            swap_from,
            "id = \"sw4p00-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nstatus = [\"READ\", \"VISIBLE\"]\nflags = []\ntags = [\"nobara.rollback.reserve\"]\n",
            1,
        );
    assert_eq!(meta.matches("tags = [").count(), 3, "{meta}");
    t.disk("dm-0", "253:0", &lvm::sample::pv_with(512, 1 << 20, &meta), 512)
        .disk("dm-2", "253:2", &vec![0u8; 64 * 1024], 512)
        .file("/etc/fstab", "/dev/mapper/vg0-root / ext4 errors=remount-ro 0 1\n");
    let v = run(&t, true, FakeRunner::default());
    let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
    let tags = |x: &Value| x.get("tags").map(Value::compact);
    assert_eq!(tags(vg).as_deref(), Some("[\"site.lab\"]"));
    let lvs = arr(vg, &["logical_volumes"]);
    assert_eq!(tags(&lvs[0]).as_deref(), Some("[\"os.root\",\"keep\"]"));
    assert_eq!(
        tags(&lvs[1]).as_deref(),
        Some("[\"nobara.rollback.reserve\"]")
    );
    // swap_1 is a raw volume of the backup's.
    let dms = arr(&v, &["storage", "dm_devices"]);
    assert!(
        dms[2].get("raw_volume").is_some_and(|r| !r.is_null()),
        "{}",
        dms[2].compact()
    );
    // What vgcfgrestore reads, read back as dump reads it.
    let text = crate::load::commands::vg_metadata(vg).unwrap();
    let back = lvm::vg_summary(&lvm::parse_config(&text).unwrap()).unwrap();
    let mut want = vg.clone();
    set_in(
        &mut want,
        &["logical_volumes", "1", "status"],
        Value::Arr(vec!["READ".into(), "WRITE".into(), "VISIBLE".into()]),
    );
    for (k, x) in want.as_object().unwrap() {
        if k == "logical_volumes" {
            for (i, lv) in x.as_array().unwrap().iter().enumerate() {
                let b = &back.get("logical_volumes").unwrap().as_array().unwrap()[i];
                for (lk, lx) in lv.as_object().unwrap() {
                    if lk != "active_device" {
                        assert_eq!(b.get(lk), Some(lx), "LV {i} {lk}: {text}");
                    }
                }
            }
        } else if !matches!(k.as_str(), "physical_volumes" | "description") {
            assert_eq!(back.get(k), Some(x), "{k}: {text}");
        }
    }
}

/// The VG UUID of `lvm::sample::THIN`, as device-mapper writes it.
const THIN_VG: &str = "VoSr00tAAABBBBCCCCDDDDEEEEFFFFFF";
const THIN_ESP: &str = "7a05e5e5-0000-4000-8000-000000000002";

/// Vanilla OS 3's disk on Debian 13 (docs/design/vanillaos.md; its `ABRoot`
/// isn't what this is about): GPT with vos-boot (ext4, /boot), vos-efi (the
/// ESP) and vos-root, the PV of `lvm::sample::THIN`'s VG: `init` (ext4
/// vos-init), the thin pool `root` and its thin LVs `root-a` (btrfs vos-a,
/// /) and `root-b` (btrfs vos-b, at /part-future), each pool layer a
/// device-mapper device of its own (`-tdata`, `-tmeta`, `-tpool`, `-pool`
/// UUID suffixes).  shim and GRUB in EFI/vanilla.
fn thin_lvm_tree() -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-thin-lvm");
    t.debian13();
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "7a05e5e5-0000-4000-8000-00000000d15c",
            parts: vec![
                (
                    LINUX,
                    "7a05e5e5-0000-4000-8000-000000000001",
                    2048,
                    18431,
                    0,
                    "vos-boot",
                ),
                (ESP, THIN_ESP, 18432, 90111, 0, "vos-efi"),
                (
                    LINUX,
                    "7a05e5e5-0000-4000-8000-000000000003",
                    90112,
                    131_038,
                    0,
                    "vos-root",
                ),
            ],
        },
    );
    put(
        &mut img,
        2048,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "vos-boot",
        ),
    );
    put(
        &mut img,
        18432,
        &fat::sample::fat32(71680, 0x7a05_e5e5, "vos-efi"),
    );
    put(
        &mut img,
        90112,
        &lvm::sample::pv_with(512, 1 << 20, lvm::sample::THIN),
    );
    let mut init = ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20,
        0x2 | 0x40 | 0x80 | 0x200,
        0x1 | 0x2 | 0x400,
        "vos-init",
    );
    init[1024 + 104] = 0x20;
    let root_a = btrfs::sample::image("vos-a", 0x1 | 0x2 | 0x40 | 0x100 | 0x200);
    let mut root_b = root_a.clone();
    root_b[0x10020] = 0xc0;
    root_b[0x1012b..0x10130].copy_from_slice(b"vos-b");
    let lv = |id: &str| format!("LVM-{THIN_VG}{id}aaaabbbbccccddddeeeeffffff");
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let zero = vec![0u8; 0x20000];
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 16384, &img)
        .partition("vda", "vda2", "254:2", 2, 18432, 71680, &img)
        .partition("vda", "vda3", "254:3", 3, 90112, 40927, &img)
        .file("/sys/block/vda/device/model", "")
        .file("/sys/block/vda/vda3/holders/dm-0", "")
        .file("/sys/block/vda/vda3/holders/dm-1", "")
        .file("/sys/block/vda/vda3/holders/dm-2", "");
    for (dm, devno, name, uuid, image, slaves) in [
        (
            "dm-0",
            "253:0",
            "vos--root-init",
            lv("1n1t00"),
            &init,
            vec!["vda3"],
        ),
        (
            "dm-1",
            "253:1",
            "vos--root-root_tmeta",
            lv("tm3ta0") + "-tmeta",
            &zero,
            vec!["vda3"],
        ),
        (
            "dm-2",
            "253:2",
            "vos--root-root_tdata",
            lv("td4ta0") + "-tdata",
            &zero,
            vec!["vda3"],
        ),
        (
            "dm-3",
            "253:3",
            "vos--root-root-tpool",
            lv("p00l00") + "-tpool",
            &zero,
            vec!["dm-1", "dm-2"],
        ),
        (
            "dm-4",
            "253:4",
            "vos--root-root--a",
            lv("r00ta0"),
            &root_a,
            vec!["dm-3"],
        ),
        (
            "dm-5",
            "253:5",
            "vos--root-root--b",
            lv("r00tb0"),
            &root_b,
            vec!["dm-3"],
        ),
        (
            "dm-6",
            "253:6",
            "vos--root-root",
            lv("p00l00") + "-pool",
            &zero,
            vec!["dm-3"],
        ),
    ] {
        t.disk(dm, devno, image, 512)
            .file(&format!("/sys/block/{dm}/dm/name"), format!("{name}\n"))
            .file(&format!("/sys/block/{dm}/dm/uuid"), format!("{uuid}\n"))
            .symlink(&format!("/dev/mapper/{name}"), &format!("../{dm}"));
        for s in slaves {
            t.file(&format!("/sys/block/{dm}/slaves/{s}"), "");
            if s.starts_with("dm-") {
                t.file(&format!("/sys/block/{s}/holders/{dm}"), "");
            }
        }
    }
    let (boot, a, b) = (
        "10111213-1415-1617-1819-1a1b1c1d1e1f",
        "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf",
        "c0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf",
    );
    t.symlink(&format!("/dev/disk/by-partuuid/{THIN_ESP}"), "../../vda2")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001"), efi_load_option("vanilla", 2, 18432, 71680, THIN_ESP, "\\EFI\\vanilla\\shimx64.efi"))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            "26 1 253:4 / / ro,relatime shared:1 - btrfs /dev/mapper/vos--root-root--a ro,space_cache=v2,subvolid=5,subvol=/\n27 26 254:1 / /boot rw,relatime shared:2 - ext4 /dev/vda1 rw\n28 27 254:2 / /boot/efi rw,relatime shared:3 - vfat /dev/vda2 rw,fmask=0077,dmask=0077\n29 26 253:5 / /part-future rw,relatime shared:4 - btrfs /dev/mapper/vos--root-root--b rw,space_cache=v2,subvolid=5,subvol=/\n",
        )
        .file("/etc/fstab", format!("UUID={a} / btrfs defaults 0 0\nUUID={boot} /boot ext4 defaults 0 0\nUUID=7A05-E5E5 /boot/efi vfat umask=0077 0 2\nUUID={b} /part-future btrfs defaults 0 0\n"))
        .file("/boot/efi/EFI/vanilla/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/vanilla/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/vanilla/mmx64.efi", vec![3u8; 200])
        .file("/boot/efi/EFI/vanilla/grub.cfg", format!("search.fs_uuid {boot} root \nset prefix=($root)'/grub'\nconfigfile $prefix/grub.cfg\n"))
        .file("/var/lib/dpkg/status", "Package: grub-efi-amd64-signed\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1+2.12+9+deb13u2\n\nPackage: shim-signed\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.47+15.8-1\n\nPackage: lvm2\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.03.31-2\n\nPackage: thin-provisioning-tools\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.1.0-4\n")
        .file("/usr/sbin/update-initramfs", "")
        .file("/boot/grub/x86_64-efi/normal.mod", "x");
    t
}

/// What btrfs answers for the two roots: no subvolumes.
fn thin_lvm_runner() -> FakeRunner {
    let mut r = FakeRunner::default();
    for m in ["/", "/part-future"] {
        r = r
            .with(&format!("btrfs subvolume list -a -p -u -q {m}"), "")
            .with(
                &format!("btrfs subvolume get-default {m}"),
                "ID 5 (FS_TREE)\n",
            )
            .with(&format!("btrfs subvolume list -a -r {m}"), "")
            .with(&format!("btrfs property get -t s {m}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {m}"), "");
    }
    r
}

/// The thin LVM disk planned, vda going to vdb: vgcfgrestore makes the PV,
/// the group and `init` with their UUIDs; lvcreate then makes the pool at
/// the dump's sizes and chunk size, with a spare as the source had, and
/// root-a and root-b in device-id order, by their names; the format stage
/// formats init and both thin LVs at their /dev/mapper names, with the
/// dump's UUIDs and labels, and nothing on the pool's own devices.
#[test]
fn thin_lvm() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let v = run(&thin_lvm_tree(), true, thin_lvm_runner());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
    assert_eq!(s(vg, &["name"]), "vos-root");
    assert_eq!(s(vg, &["physical_volumes", "0", "device"]), "vda3");
    assert_eq!(s(vg, &["logical_volumes", "2", "name"]), "root-a");
    assert_eq!(s(vg, &["logical_volumes", "2", "active_device"]), "dm-4");
    assert_eq!(
        s(vg, &["logical_volumes", "2", "segments", "0", "type"]),
        "thin"
    );
    let dms = arr(&v, &["storage", "dm_devices"]);
    let tdata = dms
        .iter()
        .position(|d| d.at(&["dm", "lv_layer"]).and_then(Value::as_str) == Some("tdata"))
        .unwrap();
    let plan = |v: Value| {
        let l = Layout::from_json(v).unwrap();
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
    };
    let b = plan(v.clone());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm: String = b
        .stage(Stage::Assemble)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    let lvm = |rest: &str| format!("--devicesfile '' --devices /dev/vdb3 {rest}\n");
    let lines = [
        format!(
            "pvcreate {}",
            lvm(&format!(
                "--uuid Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff --restorefile {RUN_DIR}/lvm/vos-root.vg /dev/vdb3"
            ))
        ),
        format!(
            "vgcfgrestore {}",
            lvm(&format!("--file {RUN_DIR}/lvm/vos-root.vg vos-root"))
        ),
        format!("vgchange {}", lvm("--activate y vos-root")),
        format!(
            "lvcreate {}",
            lvm(
                "--yes --type thin-pool -n root -L 19456m --poolmetadatasize 1024m --chunksize 64k --discards passdown --zero y --poolmetadataspare y vos-root"
            )
        ),
        format!(
            "lvcreate {}",
            lvm("--type thin -V 19456m -n root-a --thinpool root vos-root")
        ),
        format!(
            "lvcreate {}",
            lvm("--type thin -V 19456m -n root-b --thinpool root vos-root")
        ),
    ];
    let mut at = 0;
    for l in &lines {
        let i = asm[at..]
            .find(l.as_str())
            .unwrap_or_else(|| panic!("{l} not after {at}: {asm}"))
            + at;
        at = i + l.len();
    }
    assert_eq!(
        asm.lines().filter(|l| l.starts_with("lvcreate ")).count(),
        3,
        "{asm}"
    );
    // A pool that queues writes when full, as a new one does: no --errorwhenfull anywhere.
    assert!(!asm.contains("--errorwhenfull"), "{asm}");
    assert!(asm.contains("# volume group vos-root: thin pool root (data 19 GiB, metadata 1 GiB) made again by lvcreate, empty; its LV UUID, its data and metadata LVs', those of its thin LVs (vos-root/root-a, vos-root/root-b) and their device ids are new"), "{asm}");
    assert!(
        asm.contains("# thin LV vos-root/root-b: 19 GiB virtual, device id 2 on the source\n"),
        "{asm}"
    );
    let vgfile = b
        .stage(Stage::Assemble)
        .iter()
        .find_map(|c| c.write.as_ref().and(c.stdin.clone()))
        .unwrap();
    assert!(
        vgfile.contains("\t\tinit {\n")
            && !vgfile.contains("root-a")
            && !vgfile.contains("pmspare")
            && !vgfile.contains("thin"),
        "{vgfile}"
    );
    let fmt: String = b
        .stage(Stage::Format)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(
        fmt.contains("-L vos-init")
            && fmt.contains("-U 20111213-1415-1617-1819-1a1b1c1d1e1f")
            && fmt.contains("/dev/mapper/vos--root-init\n"),
        "{fmt}"
    );
    for (label, uuid, dev) in [
        (
            "vos-a",
            "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf",
            "vos--root-root--a",
        ),
        (
            "vos-b",
            "c0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf",
            "vos--root-root--b",
        ),
    ] {
        let l = fmt
            .lines()
            .find(|l| l.starts_with("mkfs.btrfs") && l.ends_with(&format!("/dev/mapper/{dev}")))
            .unwrap_or_else(|| panic!("{dev}: {fmt}"));
        assert!(
            l.contains(&format!("-L {label}")) && l.contains(&format!("-U {uuid}")),
            "{l}"
        );
    }
    assert!(
        !fmt.contains("tdata") && !fmt.contains("tmeta") && !fmt.contains("tpool"),
        "{fmt}"
    );
    let mnt: String = b
        .stage(Stage::Mount)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(
        mnt.contains("/dev/mapper/vos--root-root--a /mnt/bko-target\n"),
        "{mnt}"
    );

    // A probe that found root-a's filesystem on the pool's data device
    // (where its blocks are): still formatted once, on root-a.
    let mut w = v.clone();
    let c = dms
        .iter()
        .find(|d| s(d, &["name"]) == "dm-4")
        .unwrap()
        .get("content")
        .cloned()
        .unwrap();
    let Some(Value::Arr(all)) = w.get("storage").and_then(|s| s.get("dm_devices")).cloned() else {
        panic!()
    };
    let mut all = all;
    let Value::Obj(o) = &mut all[tdata] else {
        panic!()
    };
    o.iter_mut().find(|(k, _)| k == "content").unwrap().1 = c;
    set_at(&mut w, &["storage", "dm_devices"], Value::Arr(all));
    let fmt: String = plan(w)
        .stage(Stage::Format)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert_eq!(fmt.matches("mkfs.btrfs").count(), 2, "{fmt}");

    // Refused: a thin snapshot.
    let text = v.compact().replacen(
        "\"device_id\":2",
        "\"device_id\":2,\"origin\":\"root-a\"",
        1,
    );
    let w = crate::json::parse(&text).unwrap();
    assert_ne!(w.compact(), v.compact());
    assert_eq!(
        plan(w).problems,
        vec![
            "thin snapshot vos-root/root-b (of root-a) holds btrfs, which the dump didn't take as a raw volume (it was mounted or something on it was open, or the dump is older than raw volumes): bko-holt load gives a thin snapshot its content only from a raw image"
        ]
    );

    // A pool without zeroing, full-error on, its data striped; root-b
    // read-only, tagged, with ACTIVATION_SKIP: the flags go on at close,
    // before the group is deactivated.
    let c = v.compact();
    let at = c.find("\"name\":\"root_tdata\"").unwrap();
    let text = format!("{}{}", &c[..at], c[at..].replacen("\"stripe_count\":1", "\"stripe_count\":2,\"stripe_size\":128", 1))
        .replacen(",\"zero_new_blocks\":1", "", 1)
        .replacen("\"name\":\"root\",\"id\":\"p00l00-aaaa-bbbb-cccc-dddd-eeee-ffffff\",\"status\":[\"READ\",\"WRITE\",\"VISIBLE\"]", "\"name\":\"root\",\"id\":\"p00l00-aaaa-bbbb-cccc-dddd-eeee-ffffff\",\"status\":[\"READ\",\"WRITE\",\"VISIBLE\",\"ERROR_WHEN_FULL\"]", 1)
        .replacen("\"id\":\"r00tb0-aaaa-bbbb-cccc-dddd-eeee-ffffff\",\"status\":[\"READ\",\"WRITE\",\"VISIBLE\"],\"flags\":[]", "\"id\":\"r00tb0-aaaa-bbbb-cccc-dddd-eeee-ffffff\",\"status\":[\"READ\",\"VISIBLE\"],\"flags\":[\"ACTIVATION_SKIP\"],\"tags\":[\"keep\"]", 1);
    let b = plan(crate::json::parse(&text).unwrap());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm: String = b
        .stage(Stage::Assemble)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(asm.contains(&format!("lvcreate {}", lvm("--yes --type thin-pool -n root -L 19456m --poolmetadatasize 1024m -i 2 -I 64k --chunksize 64k --discards passdown --zero n --poolmetadataspare y vos-root"))), "{asm}");
    assert!(
        asm.contains(&format!(
            "lvchange {}",
            lvm("--errorwhenfull y vos-root/root")
        )),
        "{asm}"
    );
    // (lvm2 2.03's lvcreate refuses --errorwhenfull with --type thin-pool;
    // lvchange fails setting it to what it is already, so a pool queueing
    // writes, as the first plan's, gets no lvchange.)
    assert!(
        !asm.lines()
            .any(|l| l.contains("--type thin-pool") && l.contains("--errorwhenfull")),
        "{asm}"
    );
    assert!(
        asm.contains(&format!(
            "lvcreate {}",
            lvm("--type thin -V 19456m -n root-b --thinpool root --addtag keep vos-root")
        )),
        "{asm}"
    );
    // Each closer's script (they're `sh -c` steps: asked first whether
    // what they act on is there).
    let close: String = b
        .stage(Stage::Close)
        .iter()
        .map(|c| format!("{}\n", c.argv.last().unwrap()))
        .collect();
    let (skip, ro) = (
        close
            .find(&format!(
                "lvchange {}",
                lvm("--setactivationskip y vos-root/root-b")
            ))
            .expect(&close),
        close
            .find(&format!(
                "lvchange {}",
                lvm("--permission r vos-root/root-b")
            ))
            .expect(&close),
    );
    let off = close.find("--activate n vos-root").expect(&close);
    assert!(
        skip < off && ro < off && !close.contains("root-a"),
        "{close}"
    );

    // Audit review I-2 (LA2's gap): the group's closers run by sh over
    // fakes that fail as LVM does ("Volume group ... not found", "Failed
    // to find logical volume", exit 5).  With the group and root-b there,
    // both flags are set and the group deactivated; close run again (the
    // group gone, its PV closed) and close after a stop before root-b was
    // made end 0, saying so; an lvchange that fails on root-b, there,
    // still fails close.
    let lvm_close: Vec<&commands::Cmd> = b
        .stage(Stage::Close)
        .iter()
        .filter(|c| c.argv.last().is_some_and(|a| a.contains("vos-root")))
        .collect();
    assert_eq!(lvm_close.len(), 3, "{close}");
    let script = format!(
        "set -e\n{}",
        lvm_close.iter().map(|c| c.shell()).collect::<String>()
    );
    let t = crate::testutil::TempDir::new("close-lv-flags");
    let d = t.path().display().to_string();
    let log = format!("{d}/calls");
    // VG/LV, the last argument: the group (`vg-NAME`) and the LV
    // (`lv-NAME`) there, as files.
    let there = format!(
        r#"for a; do :; done; vg=${{a%%/*}}; lv=${{a#*/}}
[ -e {d}/vg-$vg ] || {{ echo "  Volume group \"$vg\" not found" >&2; exit 5; }}
[ "$lv" = "$a" ] || [ -e {d}/lv-$lv ] || {{ echo "  Failed to find logical volume \"$a\"" >&2; exit 5; }}"#
    );
    let bin = crate::load::commands::tests::fakes(
        t.path(),
        &[
            ("lvs", format!("echo \"lvs $*\" >>{log}\n{there}")),
            ("vgs", format!("echo \"vgs $*\" >>{log}\n{there}")),
            (
                "lvchange",
                format!(
                    "echo \"lvchange $*\" >>{log}\n{there}\n[ ! -e {d}/refuse ] || {{ echo \"  Cannot change permissions of $a: it is in use.\" >&2; exit 5; }}"
                ),
            ),
            (
                "vgchange",
                format!("echo \"vgchange $*\" >>{log}\n{there}\nrm -f {d}/active"),
            ),
            ("udevadm", String::new()),
            ("sleep", String::new()),
        ],
    );
    let put = |f: &str| std::fs::write(t.path().join(f), "").unwrap();
    let gone = |f: &str| {
        let _ = std::fs::remove_file(t.path().join(f));
    };
    let run = || {
        gone("calls");
        let o = crate::load::commands::tests::run_script(
            &script,
            &bin,
            t.path(),
            &t.path().join("tmp"),
            None,
        );
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            std::fs::read_to_string(&log).unwrap_or_default(),
        )
    };
    // Everything there: both flags set, then the group deactivated.
    put("vg-vos-root");
    put("lv-root-b");
    put("active");
    let (ok, out, err, calls) = run();
    assert!(ok && !t.path().join("active").exists(), "{err}\n{out}\n{calls}\n{script}");
    for want in [
        "lvchange --devicesfile  --devices /dev/vdb3 --setactivationskip y vos-root/root-b\n",
        "lvchange --devicesfile  --devices /dev/vdb3 --permission r vos-root/root-b\n",
        "vgchange --devicesfile  --devices /dev/vdb3 --activate n vos-root\n",
    ] {
        assert!(calls.contains(want), "{want}: {calls}");
    }
    // Close run again: the group is gone; nothing done, 0, and said.
    gone("vg-vos-root");
    let (ok, out, err, calls) = run();
    assert!(ok, "close again: {err}\n{out}\n{calls}");
    assert!(!calls.contains("lvchange ") && !calls.contains("vgchange "), "{calls}");
    assert_eq!(
        out.matches("vos-root/root-b: not found, no flag to set\n").count(),
        2,
        "{out}"
    );
    // A stop before root-b was made: the group there, root-b not; its
    // flags skipped, the group still deactivated.
    put("vg-vos-root");
    gone("lv-root-b");
    put("active");
    let (ok, out, err, calls) = run();
    assert!(ok && !t.path().join("active").exists(), "no root-b: {err}\n{out}\n{calls}");
    assert!(!calls.contains("lvchange ") && calls.contains("vgchange "), "{calls}");
    // root-b there and lvchange refusing it: close fails, loudly, before
    // the group is touched.
    put("lv-root-b");
    put("refuse");
    let (ok, out, err, calls) = run();
    assert!(
        !ok && err.contains("Cannot change permissions of vos-root/root-b: it is in use."),
        "a refusal: {err}\n{out}\n{calls}"
    );
    assert!(!calls.contains("vgchange "), "{calls}");
}

/// Vanilla OS's VG `vos-var` on vda4: one linear LV `var` (btrfs vos-var).
const VOS_VAR_VG: &str = r#"vos-var {
id = "VaRvg0-AAAA-BBBB-CCCC-DDDD-EEEE-FFFFFF"
seqno = 2
format = "lvm2"			# informational
status = ["RESIZEABLE", "READ", "WRITE"]
flags = []
extent_size = 8192		# 4 Megabytes
max_lv = 0
max_pv = 0
metadata_copies = 0

physical_volumes {

pv0 {
id = "VaRpv0-aaaa-bbbb-cccc-dddd-eeee-ffffff"
device = "/dev/vda4"	# Hint only

status = ["ALLOCATABLE"]
flags = []
dev_size = 49152000	# 23.4375 Gigabytes
pe_start = 2048
pe_count = 5999	# 23.4336 Gigabytes
}
}

logical_volumes {

var {
id = "v4r000-aaaa-bbbb-cccc-dddd-eeee-ffffff"
status = ["READ", "WRITE", "VISIBLE"]
flags = []
creation_time = 1762300004
creation_host = "vanilla"
segment_count = 1

segment1 {
start_extent = 0
extent_count = 5999	# 23.4336 Gigabytes

type = "striped"
stripe_count = 1	# linear

stripes = [
"pv0", 0
]
}
}
}

}
# Generated by LVM2 version 2.03.31(2) (2025-02-27): Wed Nov  5 00:00:04 2025

contents = "Text Format Volume Group"
version = 1

description = "Created *after* executing 'lvcreate -l 100%FREE -n var vos-var'"

creation_host = "vanilla"	# Linux vanilla 6.17.8-amd64 x86_64
creation_time = 1762300004	# Wed Nov  5 00:00:04 2025
"#;

const VANILLA_K: &str = "6.17.8-amd64";
const VANILLA_KB: &str = "6.18.1-amd64";
const VANILLA_A: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
const VANILLA_B: &str = "c0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
const VANILLA_INIT: &str = "20111213-1415-1617-1819-1a1b1c1d1e1f";

/// Vanilla OS 3 as its installer lays it out (docs/design/vanillaos.md):
/// GPT vos-boot (ext4 /boot), vos-efi (the ESP), vos-root (PV of VG
/// vos-root: the init LV, ext4 vos-init, and the thin pool `root` with
/// root-a and root-b, btrfs vos-a and vos-b) and vos-var (PV of VG
/// vos-var: btrfs vos-var at /var).  Running from vos-a, read-only, with
/// `ABRoot`'s /etc overlay; fstab as mount-sys leaves it (/ prepended, /var
/// dropped); the installer's master grub.cfg and vos-a's abroot.cfg in
/// the init LV, which isn't mounted: dump reads it, and vos-b, through
/// read-only mounts of its own in /run/bko-holt (here, the trees already
/// there).  `B_USED`: vos-b filled by an `abroot upgrade` (its kernel and
/// an upgrade's abroot.cfg in init/vos-b), else a fresh install's empty B.
fn vanilla_tree(b_used: bool) -> Tree {
    vanilla_tree_b(b_used, false)
}

/// `vanilla_tree`, vos-b an XFS when `B_XFS` (a root no `ABRoot` makes, but
/// what dump's mount of an XFS it doesn't have looks like).
fn vanilla_tree_b(b_used: bool, b_xfs: bool) -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-vanilla");
    let mut img = vec![0u8; 80 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "7a05e5e5-0000-4000-8000-00000000d15d",
            parts: vec![
                (
                    LINUX,
                    "7a05e5e5-0000-4000-8000-000000000001",
                    2048,
                    18431,
                    0,
                    "vos-boot",
                ),
                (ESP, THIN_ESP, 18432, 90111, 0, "vos-efi"),
                (
                    LINUX,
                    "7a05e5e5-0000-4000-8000-000000000003",
                    90112,
                    131_071,
                    0,
                    "vos-root",
                ),
                (
                    LINUX,
                    "7a05e5e5-0000-4000-8000-000000000004",
                    131_072,
                    163_806,
                    0,
                    "vos-var",
                ),
            ],
        },
    );
    put(
        &mut img,
        2048,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "vos-boot",
        ),
    );
    put(
        &mut img,
        18432,
        &fat::sample::fat32(71680, 0x7a05_e5e5, "vos-efi"),
    );
    put(
        &mut img,
        90112,
        &lvm::sample::pv_with(512, 1 << 20, lvm::sample::THIN),
    );
    let mut var_pv = lvm::sample::pv_with(512, 1 << 20, VOS_VAR_VG);
    var_pv[544..576].copy_from_slice(b"VaRpv0aaaabbbbccccddddeeeeffffff");
    put(&mut img, 131_072, &var_pv);
    let mut init = ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20,
        0x2 | 0x40 | 0x80 | 0x200,
        0x1 | 0x2 | 0x400,
        "vos-init",
    );
    init[1024 + 104] = 0x20;
    let root_a = btrfs::sample::image("vos-a", 0x1 | 0x2 | 0x40 | 0x100 | 0x200);
    let mut root_b = root_a.clone();
    root_b[0x10020] = 0xc0;
    root_b[0x1012b..0x10130].copy_from_slice(b"vos-b");
    if b_xfs {
        root_b = crate::probe::xfs::sample::image("vos-b");
    }
    let mut var = btrfs::sample::image("vos-var", 0x1 | 0x2 | 0x40 | 0x100 | 0x200);
    var[0x10020] = 0xd0;
    let lv = |id: &str| format!("LVM-{THIN_VG}{id}aaaabbbbccccddddeeeeffffff");
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let zero = vec![0u8; 0x20000];
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 16384, &img)
        .partition("vda", "vda2", "254:2", 2, 18432, 71680, &img)
        .partition("vda", "vda3", "254:3", 3, 90112, 40960, &img)
        .partition("vda", "vda4", "254:4", 4, 131_072, 32735, &img)
        .file("/sys/block/vda/device/model", "")
        .file("/sys/block/vda/vda3/holders/dm-0", "")
        .file("/sys/block/vda/vda3/holders/dm-1", "")
        .file("/sys/block/vda/vda3/holders/dm-2", "")
        .file("/sys/block/vda/vda4/holders/dm-7", "");
    for (dm, devno, name, uuid, image, slaves) in [
        (
            "dm-0",
            "253:0",
            "vos--root-init",
            lv("1n1t00"),
            &init,
            vec!["vda3"],
        ),
        (
            "dm-1",
            "253:1",
            "vos--root-root_tmeta",
            lv("tm3ta0") + "-tmeta",
            &zero,
            vec!["vda3"],
        ),
        (
            "dm-2",
            "253:2",
            "vos--root-root_tdata",
            lv("td4ta0") + "-tdata",
            &zero,
            vec!["vda3"],
        ),
        (
            "dm-3",
            "253:3",
            "vos--root-root-tpool",
            lv("p00l00") + "-tpool",
            &zero,
            vec!["dm-1", "dm-2"],
        ),
        (
            "dm-4",
            "253:4",
            "vos--root-root--a",
            lv("r00ta0"),
            &root_a,
            vec!["dm-3"],
        ),
        (
            "dm-5",
            "253:5",
            "vos--root-root--b",
            lv("r00tb0"),
            &root_b,
            vec!["dm-3"],
        ),
        (
            "dm-6",
            "253:6",
            "vos--root-root",
            lv("p00l00") + "-pool",
            &zero,
            vec!["dm-3"],
        ),
        (
            "dm-7",
            "253:7",
            "vos--var-var",
            "LVM-VaRvg0AAAABBBBCCCCDDDDEEEEFFFFFFv4r000aaaabbbbccccddddeeeeffffff".to_string(),
            &var,
            vec!["vda4"],
        ),
    ] {
        t.disk(dm, devno, image, 512)
            .file(&format!("/sys/block/{dm}/dm/name"), format!("{name}\n"))
            .file(&format!("/sys/block/{dm}/dm/uuid"), format!("{uuid}\n"))
            .symlink(&format!("/dev/mapper/{name}"), &format!("../{dm}"));
        for s in slaves {
            t.file(&format!("/sys/block/{dm}/slaves/{s}"), "");
            if s.starts_with("dm-") {
                t.file(&format!("/sys/block/{s}/holders/{dm}"), "");
            }
        }
    }
    let boot = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let base_cfg = "{\n    \"maxParallelDownloads\": 2,\n    \"registry\": \"ghcr.io\",\n    \"name\": \"vanilla-os/gnome\",\n    \"tag\": \"main\",\n    \"updateInitramfsCmd\": \"lpkg --unlock && /usr/sbin/update-initramfs -u && lpkg --lock\",\n    \"partLabelVar\": \"vos-var\",\n    \"partLabelA\": \"vos-a\",\n    \"partLabelB\": \"vos-b\",\n    \"partLabelBoot\": \"vos-boot\",\n    \"partLabelEfi\": \"vos-efi\",\n    \"PartCryptVar\": \"/dev/mapper/vos--var-var\",\n\n    \"thinProvisioning\": false,\n    \"thinInitVolume\": \"\"\n}\n";
    // The installer's: the image's with its last line cut, keys appended.
    let cut: Vec<&str> = base_cfg.lines().collect();
    let etc_cfg = format!(
        "{},\n  \"PartCryptVar\": \"/dev/mapper/vos--var-var\",\n  \"thinProvisioning\": true,\n    \"thinInitVolume\": \"vos-init\"\n}}\n",
        cut[..cut.len() - 1].join("\n")
    );
    let os = "PRETTY_NAME=\"Vanilla OS 3.0\"\nNAME=\"Vanilla OS\"\nVERSION_ID=\"3.0\"\nVERSION=\"3.0 Reunion\"\nVERSION_CODENAME=reunion\nID=vanilla\nID_LIKE=debian\nHOME_URL=\"https://vanillaos.org/\"\n";
    let init_at = "/run/bko-holt/abroot-vos-init";
    t.file("/etc/os-release", os)
        .file("/usr/lib/os-release", os)
        .file("/usr/share/abroot/abroot.json", base_cfg)
        .file("/etc/abroot/abroot.json", etc_cfg)
        .file("/etc/abroot/kargs", "quiet splash bgrt_disable $vt_handoff lsm=integrity\n")
        .file("/abimage.abr", "{\n    \"digest\":\"sha256:a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1\",\n    \"timestamp\":\"2026-11-06T10:00:00Z\",\n    \"image\":\"ghcr.io/vanilla-os/gnome:main\"\n}\n")
        .file(&format!("/usr/lib/modules/{VANILLA_K}/modules.dep"), "")
        .file("/proc/sys/kernel/osrelease", format!("{VANILLA_K}\n"))
        .file("/proc/cmdline", format!("BOOT_IMAGE=(lvm/vos--root-init)/vos-a/vmlinuz-{VANILLA_K} root=UUID={VANILLA_A} quiet splash bgrt_disable lsm=integrity\n"))
        .dir("/boot/init")
        .dir("/part-future")
        .file("/boot/grub/grub.cfg", crate::abroot::tests_master())
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file(&format!("{init_at}/vos-a/vmlinuz-{VANILLA_K}"), vec![7u8; 300])
        .file(&format!("{init_at}/vos-a/initrd.img-{VANILLA_K}"), vec![8u8; 500])
        .file(&format!("{init_at}/vos-a/config-{VANILLA_K}"), "CONFIG_X=y\n")
        .file(&format!("{init_at}/vos-a/System.map-{VANILLA_K}"), "0 T x\n")
        .file(
            &format!("{init_at}/vos-a/abroot.cfg"),
            format!("insmod gzio\ninsmod part_gpt\ninsmod ext2\nlinux   (lvm/vos--root-init)/vos-a/vmlinuz-{VANILLA_K} root=UUID={VANILLA_A} quiet splash bgrt_disable $vt_handoff lsm=integrity\ninitrd  (lvm/vos--root-init)/vos-a/initrd.img-{VANILLA_K}\n"),
        )
        .dir(&format!("{init_at}/vos-b"))
        .dir("/run/bko-holt/abroot-vos-b");
    if b_used {
        t.file(&format!("{init_at}/vos-b/vmlinuz-{VANILLA_KB}"), vec![7u8; 310])
            .file(&format!("{init_at}/vos-b/initrd.img-{VANILLA_KB}"), vec![8u8; 510])
            .file(&format!("{init_at}/vos-b/config-{VANILLA_KB}"), "CONFIG_X=y\n")
            .file(
                &format!("{init_at}/vos-b/abroot.cfg"),
                // An upgrade's: grub-mkconfig's whole output, its 00_header's
                // font search (of vos-b's own UUID) first.
                format!(
                    "{}### BEGIN /etc/grub.d/10_linux ###\n  search --no-floppy --fs-uuid --set=root {VANILLA_INIT}\n  linux   /vos-b/vmlinuz-{VANILLA_KB} root=/dev/mapper/vos--root-root--b quiet splash bgrt_disable $vt_handoff lsm=integrity\n  initrd  /vos-b/initrd.img-{VANILLA_KB}\n### END /etc/grub.d/10_linux ###\n",
                    crate::abroot::tests_upgrade_header()
                ),
            )
            .file("/run/bko-holt/abroot-vos-b/abimage.abr", "{\"digest\":\"sha256:b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2\",\"timestamp\":\"2026-11-10T10:00:00Z\",\"image\":\"ghcr.io/vanilla-os/gnome:main\"}")
            .file(&format!("/run/bko-holt/abroot-vos-b/usr/lib/modules/{VANILLA_KB}/modules.dep"), "");
    }
    t.symlink(&format!("/dev/disk/by-partuuid/{THIN_ESP}"), "../../vda2")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001"), efi_load_option("vanilla", 2, 18432, 71680, THIN_ESP, "\\EFI\\vanilla\\shimx64.efi"))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 1])
        .file(
            "/proc/self/mountinfo",
            "26 1 253:4 / / ro,relatime shared:1 - btrfs /dev/mapper/vos--root-root--a ro,space_cache=v2,subvolid=5,subvol=/\n27 26 0:36 / /var rw,relatime shared:2 - btrfs /dev/mapper/vos--var-var rw,space_cache=v2,subvolid=5,subvol=/\n28 26 0:37 / /etc rw,relatime shared:3 - overlay overlay rw,lowerdir=/etc,upperdir=/var/lib/abroot/etc/vos-a,workdir=/var/lib/abroot/etc/vos-a-work\n29 26 254:1 / /boot rw,relatime shared:4 - ext4 /dev/vda1 rw\n30 29 254:2 / /boot/efi rw,relatime shared:5 - vfat /dev/vda2 rw,fmask=0077,dmask=0077\n",
        )
        .file("/etc/fstab", format!("UUID={VANILLA_A} / btrfs ro,defaults 0 0\nUUID={boot} /boot ext4 defaults 0 2\nUUID=7A05-E5E5 /boot/efi vfat umask=0077 0 2\n"))
        .file("/boot/efi/EFI/vanilla/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/vanilla/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/vanilla/mmx64.efi", vec![3u8; 200])
        .file("/boot/efi/EFI/vanilla/grub.cfg", format!("search.fs_uuid {boot} root \nset prefix=($root)'/grub'\nconfigfile $prefix/grub.cfg\n"))
        .file("/var/lib/dpkg/status", "Package: grub-efi-amd64-signed\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1+2.12+9+deb13u2\n\nPackage: shim-signed\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.47+15.8-1\n\nPackage: initramfs-tools\nStatus: install ok installed\nArchitecture: all\nVersion: 0.148.3\n\nPackage: lvm2\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.03.31-2\n\nPackage: thin-provisioning-tools\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.1.0-4\n\nPackage: abroot\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.6.0\n");
    t
}

/// What btrfs answers for / and /var (no subvolumes), and the read-only
/// mounts dump makes of the init LV and vos-b, both cleanly unmounted
/// (dumpe2fs, btrfs's dump-super).
fn vanilla_runner() -> FakeRunner {
    vanilla_runner_logs(
        crate::rolog::samples::EXT_CLEAN,
        &crate::rolog::samples::btrfs(VANILLA_B, 0, 1),
    )
}

/// `vanilla_runner`, with what dumpe2fs says of the init LV (INIT) and
/// btrfs's dump-super of vos-b (B).
fn vanilla_runner_logs(init: &str, b: &str) -> FakeRunner {
    let mut r = FakeRunner::default()
        .with("dumpe2fs -h /dev/mapper/vos--root-init", init)
        .with(
            "btrfs inspect-internal dump-super /dev/mapper/vos--root-root--b",
            b,
        );
    for m in ["/", "/var"] {
        r = r
            .with(&format!("btrfs subvolume list -a -p -u -q {m}"), "")
            .with(
                &format!("btrfs subvolume get-default {m}"),
                "ID 5 (FS_TREE)\n",
            )
            .with(&format!("btrfs subvolume list -a -r {m}"), "")
            .with(&format!("btrfs property get -t s {m}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {m}"), "");
    }
    for (ty, node, label) in [
        ("ext4", "vos--root-init", "vos-init"),
        ("btrfs", "vos--root-root--b", "vos-b"),
    ] {
        let at = format!("/run/bko-holt/abroot-{label}");
        r = r
            .with(
                &format!(
                    "mount -t {ty} -o {} /dev/mapper/{node} {at}",
                    crate::abroot::ro_options(ty)
                ),
                "",
            )
            .with(&format!("umount {at}"), "");
    }
    r
}

fn vanilla_plan(v: &Value, extra: &[&str]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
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

/// Vanilla OS 3 with both roots used, running from vos-a: boot.abroot
/// (docs/design/vanillaos.md, V2) from abroot.json's merged keys, the
/// master grub.cfg, the init LV and vos-b read through dump's read-only
/// mounts; `backup_sources` in `ABRoot`'s tree with the two unmounted
/// filesystems' mounts; the init LV's kernels.  Planned (V4): both VGs (the
/// thin pool by lvcreate), every filesystem with its label and UUID, the
/// tree mounted with boot/init, part-future and /var, and a boot stage
/// that regenerates nothing: the consistency check, the NVRAM entry, the
/// log.
#[test]
fn vanilla_guest() {
    use crate::load::{Stage, commands::Cmd};
    let v = run(&vanilla_tree(true), true, vanilla_runner());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(s(&v, &["os", "id"]), "vanilla");
    let a = v.at(&["boot", "abroot"]).expect("boot.abroot");
    assert_eq!(s(a, &["present"]), "vos-a");
    assert_eq!(s(a, &["future"]), "vos-b");
    assert_eq!(a.get("thin_two_roots"), Some(&Value::Bool(true)));
    assert_eq!(a.get("operation_lock"), Some(&Value::Bool(false)));
    assert_eq!(
        a.at(&["config", "thinProvisioning"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(s(a, &["config", "thinInitVolume"]), "vos-init");
    assert_eq!(
        s(a, &["config", "PartCryptVar"]),
        "/dev/mapper/vos--var-var"
    );
    assert_eq!(arr(a, &["config", "files"]).len(), 2);
    assert_eq!(s(a, &["grub", "default"]), "0");
    assert_eq!(s(a, &["grub", "default_label"]), "vos-a");
    assert_eq!(
        s(a, &["grub", "entries", "1", "title"]),
        "Previous State (B)"
    );
    assert_eq!(
        s(a, &["grub", "entries", "1", "configfile"]),
        "/vos-b/abroot.cfg"
    );
    assert_eq!(a.at(&["grub", "future_cfg"]), Some(&Value::Bool(false)));
    assert_eq!(s(a, &["init", "device"]), "dm-0");
    assert_eq!(s(a, &["init", "uuid"]), VANILLA_INIT);
    assert_eq!(a.at(&["init", "read"]), Some(&Value::Bool(true)));
    assert_eq!(s(a, &["var", "dm_name"]), "vos--var-var");
    assert_eq!(
        s(a, &["kargs"]),
        "quiet splash bgrt_disable $vt_handoff lsm=integrity"
    );
    let (ra, rb) = (
        a.at(&["roots", "0"]).unwrap(),
        a.at(&["roots", "1"]).unwrap(),
    );
    assert_eq!(
        (s(ra, &["label"]), s(ra, &["device"]), s(ra, &["uuid"])),
        ("vos-a", "dm-4", VANILLA_A)
    );
    assert_eq!(ra.get("present"), Some(&Value::Bool(true)));
    assert!(s(ra, &["abimage", "digest"]).starts_with("sha256:a1a1"));
    assert_eq!(
        s(ra, &["init", "abroot_cfg", "root"]),
        format!("UUID={VANILLA_A}")
    );
    assert_eq!(arr(ra, &["init", "kernels"]), &vec![Value::from(VANILLA_K)]);
    assert_eq!((s(rb, &["label"]), s(rb, &["device"])), ("vos-b", "dm-5"));
    assert_eq!(
        (rb.get("read"), rb.get("empty")),
        (Some(&Value::Bool(true)), Some(&Value::Bool(false)))
    );
    assert!(s(rb, &["abimage", "digest"]).starts_with("sha256:b2b2"));
    assert_eq!(s(rb, &["init", "abroot_cfg", "search_uuid"]), VANILLA_INIT);
    assert_eq!(
        s(rb, &["init", "abroot_cfg", "root"]),
        "/dev/mapper/vos--root-root--b"
    );
    // The init LV's kernels, each marked with its root; nothing in /boot.
    let ks = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(ks.len(), 2, "{ks:?}");
    assert_eq!(
        (
            s(&ks[0], &["version"]),
            s(&ks[0], &["dir"]),
            s(&ks[0], &["root_label"])
        ),
        (VANILLA_K, "/boot/init/vos-a", "vos-a")
    );
    assert_eq!(
        (ks[0].get("running"), ks[0].get("modules_installed")),
        (Some(&Value::Bool(true)), Some(&Value::Bool(true)))
    );
    assert_eq!(
        (s(&ks[1], &["version"]), s(&ks[1], &["root_label"])),
        (VANILLA_KB, "vos-b")
    );
    assert_eq!(u(&ks[1], &["vmlinuz_bytes"]), 310);
    // GRUB through shim, as for any Debian.
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(
        v.at(&["boot", "loader", "via_shim"]),
        Some(&Value::Bool(true))
    );
    // backup_sources: ABRoot's tree; the two unmounted ones with no `from`
    // and the mount a backup makes; `/` with the overlay's note.
    let bs = arr(&v, &["storage", "backup_sources"]);
    let paths: Vec<&str> = bs
        .iter()
        .map(|b| b.get("path").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(
        paths,
        vec![
            "/",
            "/boot",
            "/boot/efi",
            "/boot/init",
            "/part-future",
            "/var"
        ]
    );
    assert!(s(&bs[0], &["note"]).contains("mount --bind / DIR"));
    for (i, node, ty, o) in [
        (
            3,
            "/dev/mapper/vos--root-init",
            "ext4",
            "ro,noload,nodev,nosuid,noexec",
        ),
        (
            4,
            "/dev/mapper/vos--root-root--b",
            "btrfs",
            "ro,rescue=nologreplay,nodev,nosuid,noexec",
        ),
    ] {
        assert!(bs[i].get("from").is_some_and(Value::is_null), "{:?}", bs[i]);
        assert_eq!(
            (
                s(&bs[i], &["mount", "device"]),
                s(&bs[i], &["mount", "fstype"]),
                s(&bs[i], &["mount", "options"])
            ),
            (node, ty, o)
        );
        assert!(s(&bs[i], &["note"]).starts_with("not mounted on the running system"));
        // And `bko-holt ro-mount`, which asks the log again when the
        // backup mounts it there.
        assert_eq!(
            arr(&bs[i], &["mount", "command"]),
            &["bko-holt", "ro-mount", node, s(&bs[i], &["path"])]
                .map(Value::from)
                .to_vec()
        );
    }
    assert!(
        arr(&v, &["boot", "abroot", "warning_codes"]).is_empty(),
        "{:?}",
        v.at(&["boot", "abroot", "warnings"])
    );
    assert!(bs[5].get("mount").is_none() && s(&bs[5], &["from"]) == "/var");

    let b = vanilla_plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(crate::other::restored_marker(&v), "abimage.abr");
    assert!(
        b.notes
            .iter()
            .any(|n| n
                .contains("restored as they were; no initramfs, no grub-install, no update-grub")),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes.iter().any(|n| n.contains("detached")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("was empty")),
        "{:?}",
        b.notes
    );
    let text = |st: Stage| b.stage(st).iter().map(Cmd::shell).collect::<String>();
    // Assemble: both VGs, the thin pool and its thin LVs by lvcreate.
    let asm = text(Stage::Assemble);
    for l in [
        format!("vgcfgrestore --devicesfile '' --devices /dev/vdb3 --file {RUN_DIR}/lvm/vos-root.vg vos-root\n"),
        "lvcreate --devicesfile '' --devices /dev/vdb3 --yes --type thin-pool -n root -L 19456m --poolmetadatasize 1024m --chunksize 64k --discards passdown --zero y --poolmetadataspare y vos-root\n".into(),
        "lvcreate --devicesfile '' --devices /dev/vdb3 --type thin -V 19456m -n root-a --thinpool root vos-root\n".into(),
        "lvcreate --devicesfile '' --devices /dev/vdb3 --type thin -V 19456m -n root-b --thinpool root vos-root\n".into(),
        format!("pvcreate --devicesfile '' --devices /dev/vdb4 --uuid VaRpv0-aaaa-bbbb-cccc-dddd-eeee-ffffff --restorefile {RUN_DIR}/lvm/vos-var.vg /dev/vdb4\n"),
        format!("vgcfgrestore --devicesfile '' --devices /dev/vdb4 --file {RUN_DIR}/lvm/vos-var.vg vos-var\n"),
    ] {
        assert!(asm.contains(&l), "{l}: {asm}");
    }
    // Format: every filesystem with its label and UUID.
    let fmt = text(Stage::Format);
    let line = |end: &str| {
        fmt.lines()
            .find(|l| l.starts_with("mk") && l.split_whitespace().any(|w| w == end))
            .unwrap_or_else(|| panic!("{end}: {fmt}"))
            .to_string()
    };
    for (end, label, uuid) in [
        ("/dev/mapper/vos--root-root--a", "vos-a", VANILLA_A),
        ("/dev/mapper/vos--root-root--b", "vos-b", VANILLA_B),
        ("/dev/mapper/vos--root-init", "vos-init", VANILLA_INIT),
        (
            "/dev/mapper/vos--var-var",
            "vos-var",
            "d0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf",
        ),
        (
            "/dev/vdb1",
            "vos-boot",
            "10111213-1415-1617-1819-1a1b1c1d1e1f",
        ),
    ] {
        let l = line(end);
        assert!(
            l.contains(&format!("-L {label}")) && l.contains(&format!("-U {uuid}")),
            "{l}"
        );
    }
    let esp = line("/dev/vdb2");
    assert!(
        esp.starts_with("mkfs.fat") && esp.contains("vos-efi") && esp.contains("7A05E5E5"),
        "{esp}"
    );
    assert!(
        !fmt.contains("tdata") && !fmt.contains("tmeta") && !fmt.contains("tpool"),
        "{fmt}"
    );
    // Mount: fstab's tree, then ABRoot's three, each made first.
    let m = text(Stage::Mount);
    let order = [
        "mount -t btrfs -o defaults /dev/mapper/vos--root-root--a /mnt/bko-target\n",
        "mount -t ext4 -o defaults /dev/vdb1 /mnt/bko-target/boot\n",
        "mkdir -p /mnt/bko-target/part-future\n# ABRoot: the other root (vos-b), where ABRoot mounts it (not in fstab)\nmount -t btrfs -o defaults /dev/mapper/vos--root-root--b /mnt/bko-target/part-future\n",
        "mkdir -p /mnt/bko-target/var\n# ABRoot: /var, which ABRoot's mount-sys mounts by label (not in fstab)\nmount -t btrfs -o defaults /dev/mapper/vos--var-var /mnt/bko-target/var\n",
        "/dev/vdb2 /mnt/bko-target/boot/efi\n",
        "mkdir -p /mnt/bko-target/boot/init\n# ABRoot: the init LV (both roots' kernels, initramfs and abroot.cfg), where ABRoot mounts it (not in fstab)\nmount -t ext4 -o defaults /dev/mapper/vos--root-init /mnt/bko-target/boot/init\n",
    ];
    let mut at = 0;
    for l in order {
        let i = m[at..]
            .find(l)
            .unwrap_or_else(|| panic!("{l} not after {at}: {m}"))
            + at;
        at = i + l.len();
    }
    assert!(
        b.mount_points
            .iter()
            .any(|p| p == "/mnt/bko-target/boot/init")
            && b.mount_points
                .iter()
                .any(|p| p == "/mnt/bko-target/part-future"),
        "{:?}",
        b.mount_points
    );
    // Boot: nothing regenerated, nothing chrooted.
    let bt = text(Stage::Boot);
    let run: String = bt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for no in [
        "chroot",
        "update-initramfs",
        "grub-install",
        "update-grub",
        "grub-mkconfig",
        "--rbind",
        "dracut",
        "lvm-devices",
        "os-prober",
    ] {
        assert!(!run.contains(no), "{no}: {bt}");
    }
    let pos = |x: &str| bt.find(x).unwrap_or_else(|| panic!("{x}: {bt}"));
    let listed = pos("atimes.before");
    let check = pos(
        "t=$(readlink -f /mnt/bko-target) || exit 1; want=vos-a; ilv=vos--root-init; iuuid=20111213-1415-1617-1819-1a1b1c1d1e1f;",
    );
    assert!(bt.contains(&format!("chk vos-a 0 {VANILLA_A} vos--root-root--a /dev/vos-root/root-a\nchk vos-b 0 {VANILLA_B} vos--root-root--b /dev/vos-root/root-b\n")), "{bt}");
    let nvram = pos(
        "efibootmgr --quiet --create --disk /dev/vdb --part 2 --label vanilla --loader '\\EFI\\vanilla\\shimx64.efi'\n",
    );
    let log = pos(" log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n");
    let back = pos("atimes.after");
    assert!(!bt.contains("cp -a"), "{bt}");
    assert!(
        listed < check && check < nvram && nvram < log && log < back,
        "{bt}"
    );
    assert!(
        b.stage(Stage::Boot)
            .iter()
            .any(|c| c.warns && c.argv.get(2).is_some_and(|x| x.contains("chk vos-b")))
    );
    // --no-nvram: no UEFI entry.
    assert!(
        !vanilla_plan(&v, &["--no-nvram"])
            .stage(Stage::Boot)
            .iter()
            .map(Cmd::shell)
            .collect::<String>()
            .contains("efibootmgr")
    );
}

/// vos-b, the root not running, mounted elsewhere when dumped (at /mnt,
/// which is /var/mnt on Vanilla): load still mounts it at /part-future, so the
/// backup's tree must have it there, or the plan must refuse.
#[test]
#[ignore = "immutable-2: Vanilla's future root mounted elsewhere is restored empty"]
fn vanilla_future_root_mounted_elsewhere() {
    use crate::load::{Stage, commands::Cmd};
    let at = "/var/mnt";
    let t = vanilla_tree(true);
    let mounts = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file("/proc/self/mountinfo", format!("{mounts}31 27 0:38 / {at} rw,relatime shared:6 - btrfs /dev/mapper/vos--root-root--b rw,space_cache=v2,subvolid=5,subvol=/\n"));
    // What vos-b holds, seen at that mount.
    let b_tree = "/run/bko-holt/abroot-vos-b";
    for f in [
        "/abimage.abr".to_string(),
        format!("/usr/lib/modules/{VANILLA_KB}/modules.dep"),
    ] {
        let c = std::fs::read(t.p(&format!("{b_tree}{f}"))).unwrap();
        t.file(&format!("{at}{f}"), c);
    }
    let r = vanilla_runner()
        .with(&format!("btrfs subvolume list -a -p -u -q {at}"), "")
        .with(
            &format!("btrfs subvolume get-default {at}"),
            "ID 5 (FS_TREE)\n",
        )
        .with(&format!("btrfs subvolume list -a -r {at}"), "")
        .with(&format!("btrfs property get -t s {at}"), "ro=false\n")
        .with(&format!("btrfs property get -t i {at}"), "");
    let v = run(&t, true, r);
    let b = vanilla_plan(&v, &[]);
    let mount: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        mount.contains(
            "mount -t btrfs -o defaults /dev/mapper/vos--root-root--b /mnt/bko-target/part-future\n"
        ),
        "{mount}"
    );
    let sources: Vec<(&str, &str)> = arr(&v, &["storage", "backup_sources"])
        .iter()
        .map(|x| {
            (
                s(x, &["path"]),
                x.get("device").and_then(Value::as_str).unwrap_or("-"),
            )
        })
        .collect();
    assert!(
        sources.contains(&("/part-future", "dm-5")) || !b.problems.is_empty(),
        "load mounts vos-b (dm-5) at /part-future, but the backup has it at {at} and nothing at /part-future: sources {sources:?}; no plan problem; dump warnings {:?}",
        warning_texts(&v)
    );
}

/// The future root's btrfs allocation profiles (V5's open finding): sysfs
/// has /sys/fs/btrfs/UUID only while it's mounted, so `abroot::read` records
/// them during its own read-only mount, storage.btrfs takes them, and
/// load's mkfs.btrfs gets -d/-m for vos-b as for the mounted vos-a.  This
/// runner makes vos-b's sysfs directory on dump's mount and removes it on
/// the umount, as the kernel does.
#[test]
fn vanilla_future_root_btrfs_profiles() {
    use crate::load::{Stage, commands::Cmd};
    struct SysfsMounts {
        inner: FakeRunner,
        sysfs: std::path::PathBuf,
    }
    impl crate::sys::Runner for SysfsMounts {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            let out = self.inner.run(prog, args);
            if out.is_some() && args.last() == Some(&"/run/bko-holt/abroot-vos-b") {
                if prog == "mount" {
                    for (k, p) in [("data", "single"), ("metadata", "dup"), ("system", "dup")] {
                        std::fs::create_dir_all(self.sysfs.join(format!("allocation/{k}/{p}")))
                            .unwrap();
                    }
                } else if prog == "umount" {
                    std::fs::remove_dir_all(&self.sysfs).unwrap();
                }
            }
            out
        }
    }
    let t = vanilla_tree(true);
    for k in ["data/single", "metadata/dup", "system/dup"] {
        t.dir(&format!("/sys/fs/btrfs/{VANILLA_A}/allocation/{k}"));
    }
    let profiles = |v: &Value, uuid: &str| {
        arr(v, &["storage", "btrfs"])
            .iter()
            .find(|b| b.get("uuid").and_then(Value::as_str) == Some(uuid))
            .and_then(|b| b.get("allocation_profiles"))
            .cloned()
            .unwrap()
    };
    // Without the record (sysfs never had vos-b): null, mkfs.btrfs's defaults.
    let v0 = run(&t, true, vanilla_runner());
    assert!(profiles(&v0, VANILLA_B).is_null());
    let sys = Sys::new(
        t.root(),
        Box::new(SysfsMounts {
            inner: vanilla_runner(),
            sysfs: t.p(&format!("/sys/fs/btrfs/{VANILLA_B}")),
        }),
        true,
    );
    let v = crate::report::build(
        &sys,
        crate::osrel::read(&sys).as_ref(),
        "2026-11-04T00:00:00Z",
    );
    assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
    assert!(
        !t.p(&format!("/sys/fs/btrfs/{VANILLA_B}")).exists(),
        "dump's mount of vos-b is gone, and its sysfs with it"
    );
    for uuid in [VANILLA_A, VANILLA_B] {
        let p = profiles(&v, uuid);
        assert_eq!(
            (
                s(&p, &["data", "0"]),
                s(&p, &["metadata", "0"]),
                s(&p, &["system", "0"])
            ),
            ("single", "dup", "dup"),
            "{uuid}: {p:?}"
        );
    }
    let b = vanilla_plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let fmt = b
        .stage(Stage::Format)
        .iter()
        .map(Cmd::shell)
        .collect::<String>();
    for end in [
        "/dev/mapper/vos--root-root--a",
        "/dev/mapper/vos--root-root--b",
    ] {
        let l = fmt
            .lines()
            .find(|l| l.starts_with("mkfs.btrfs") && l.split_whitespace().any(|w| w == end))
            .unwrap_or_else(|| panic!("{end}: {fmt}"));
        assert!(l.contains(" -d single -m dup "), "{l}");
    }
}

/// The snapshot calls of a dump's mount of DEV at `/run/bko-holt/TAG`,
/// mounted as TY with OPTS: and the snapshot's name.
fn snapshot_calls(
    r: FakeRunner,
    dev: &str,
    tag: &str,
    ty: &str,
    opts: &str,
) -> (FakeRunner, String) {
    let name = format!("bko-holt-{}-{tag}", std::process::id());
    let at = format!("/run/bko-holt/{tag}");
    let r = r
        .with(&format!("blockdev --getsz {dev}"), "16384\n")
        .with(
            &format!("losetup --find --show /run/bko-holt/{name}.cow"),
            "/dev/loop7\n",
        )
        .with(
            &format!("dmsetup create {name} --table 0 16384 snapshot {dev} /dev/loop7 N 8"),
            "",
        )
        .with("losetup -d /dev/loop7", "")
        .with(
            &format!("mount -t {ty} -o {opts} /dev/mapper/{name} {at}"),
            "",
        )
        .with(&format!("dmsetup remove --deferred {name}"), "")
        .with(&format!("umount {at}"), "");
    (r, name)
}

/// vos-b (the future root) wasn't cleanly unmounted (a log tree in its
/// btrfs superblock): dump reads it through a throwaway snapshot where the
/// kernel replays the log, never mounting vos-b itself, the snapshot let go
/// with the umount; read as ever, no warning; its hint as ever.
#[test]
fn vanilla_dirty_future_root_replayed() {
    let r = vanilla_runner_logs(
        crate::rolog::samples::EXT_CLEAN,
        &crate::rolog::samples::btrfs(VANILLA_B, 30_490_624, 1),
    );
    let (r, name) = snapshot_calls(
        r,
        "/dev/mapper/vos--root-root--b",
        "abroot-vos-b",
        "btrfs",
        "ro,nodev,nosuid,noexec",
    );
    let calls = r.calls.clone();
    let v = run(&vanilla_tree(true), true, r);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let rb = v.at(&["boot", "abroot", "roots", "1"]).unwrap();
    assert_eq!(rb.get("read"), Some(&Value::Bool(true)));
    assert!(s(rb, &["abimage", "digest"]).starts_with("sha256:b2b2"));
    let calls = calls.borrow();
    let at = |p: &str| {
        calls
            .iter()
            .position(|c| c.starts_with(p))
            .unwrap_or_else(|| panic!("{p}: {calls:?}"))
    };
    assert!(
        at("btrfs inspect-internal dump-super /dev/mapper/vos--root-root--b")
            < at("dmsetup create")
    );
    assert!(
        at("dmsetup create")
            < at(&format!(
                "mount -t btrfs -o ro,nodev,nosuid,noexec /dev/mapper/{name}"
            ))
    );
    assert!(
        at(&format!("dmsetup remove --deferred {name}")) < at("umount /run/bko-holt/abroot-vos-b")
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("mount") && c.contains("/dev/mapper/vos--root-root--b")),
        "{calls:?}"
    );
    // The init LV was clean: mounted itself, no replay.
    assert!(calls.iter().any(|c| c
        == "mount -t ext4 -o ro,noload,nodev,nosuid,noexec /dev/mapper/vos--root-init /run/bko-holt/abroot-vos-init"));
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.starts_with("dmsetup create"))
            .count(),
        1
    );
    let bs = arr(&v, &["storage", "backup_sources"]);
    assert_eq!(s(&bs[4], &["path"]), "/part-future");
    assert_eq!(
        s(&bs[4], &["mount", "options"]),
        "ro,rescue=nologreplay,nodev,nosuid,noexec"
    );
    assert_eq!(s(&bs[4], &["mount", "command", "1"]), "ro-mount");
}

/// An XFS future root (no `ABRoot` makes one) whose log is dirty: read
/// through a snapshot mounted `ro,nouuid` (the kernel replays the log
/// there), never `ro` on vos-b itself, which would replay into it.  Its
/// hint: `norecovery`, and `bko-holt ro-mount`.
#[test]
fn vanilla_dirty_xfs_future_root() {
    let r = vanilla_runner().with(
        "xfs_logprint -t /dev/mapper/vos--root-root--b",
        "    log tail: 26 head: 58 state: <DIRTY>\n",
    );
    let (r, _) = snapshot_calls(
        r,
        "/dev/mapper/vos--root-root--b",
        "abroot-vos-b",
        "xfs",
        "ro,nouuid,nodev,nosuid,noexec",
    );
    let calls = r.calls.clone();
    let v = run(&vanilla_tree_b(true, true), true, r);
    let rb = v.at(&["boot", "abroot", "roots", "1"]).unwrap();
    assert_eq!(s(rb, &["fstype"]), "xfs", "{rb:?}");
    assert_eq!(
        rb.get("read"),
        Some(&Value::Bool(true)),
        "{:?}",
        v.get("warnings")
    );
    assert!(
        arr(&v, &["boot", "abroot", "warning_codes"]).is_empty(),
        "{:?}",
        v.at(&["boot", "abroot", "warnings"])
    );
    let calls = calls.borrow();
    assert!(
        calls
            .iter()
            .any(|c| c == "xfs_logprint -t /dev/mapper/vos--root-root--b")
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("mount") && c.contains("/dev/mapper/vos--root-root--b")),
        "{calls:?}"
    );
    let fb = arr(&v, &["storage", "backup_sources"])
        .iter()
        .find(|b| s(b, &["path"]) == "/part-future")
        .unwrap();
    assert_eq!(
        (s(fb, &["mount", "fstype"]), s(fb, &["mount", "options"])),
        ("xfs", "ro,norecovery,nouuid,nodev,nosuid,noexec")
    );
    assert_eq!(
        arr(fb, &["mount", "command"]),
        &[
            "bko-holt",
            "ro-mount",
            "/dev/mapper/vos--root-root--b",
            "/part-future"
        ]
        .map(Value::from)
        .to_vec()
    );
}

/// Both the init LV and vos-b dirty, and no snapshot to be had (no
/// dmsetup): neither mounted nor read, each a warning coded `fs_log` in
/// `boot.abroot` (and in the dump's warnings); both still in
/// `backup_sources`.
#[test]
fn vanilla_dirty_without_dm_is_not_read() {
    let r = vanilla_runner_logs(
        crate::rolog::samples::EXT_DIRTY,
        &crate::rolog::samples::btrfs(VANILLA_B, 30_490_624, 1),
    )
    .without("dmsetup");
    let calls = r.calls.clone();
    let v = run(&vanilla_tree(true), true, r);
    let a = v.at(&["boot", "abroot"]).unwrap();
    assert_eq!(a.at(&["init", "read"]), Some(&Value::Bool(false)));
    assert_eq!(a.at(&["roots", "1", "read"]), Some(&Value::Bool(false)));
    assert_eq!(
        arr(a, &["warning_codes"]),
        &vec![Value::from("fs_log"), Value::from("fs_log")]
    );
    let warns = arr(&v, &["warnings"]);
    for (i, start) in [
        "ABRoot: vos-init (dm-0): /dev/mapper/vos--root-init: its journal (or orphan list) needs recovery",
        "ABRoot: vos-b (dm-5): /dev/mapper/vos--root-root--b: its log tree needs replaying",
    ]
    .iter()
    .enumerate()
    {
        let text = s(a, &["warnings", &i.to_string()]);
        assert!(
            text.starts_with(start) && text.contains("no dmsetup") && text.contains("it isn't read"),
            "{text}"
        );
        assert!(
            warns.iter().any(|x| x.as_str() == Some(text)),
            "{warns:?}"
        );
    }
    assert!(
        !calls.borrow().iter().any(|c| c.starts_with("mount")
            && (c.contains("vos--root-init") || c.contains("vos--root-root--b"))),
        "{:?}",
        calls.borrow()
    );
    let paths: Vec<&str> = arr(&v, &["storage", "backup_sources"])
        .iter()
        .map(|b| s(b, &["path"]))
        .collect();
    assert!(paths.contains(&"/boot/init") && paths.contains(&"/part-future"));
}

/// A fresh install: vos-b formatted but empty, init/vos-b empty.  The dump
/// says so (`empty`), the plan notes it, and the check passes it as a
/// warning; the refusals of version 1 (an upgrade running, BIOS, not the
/// thin two-root scheme, `ABRoot` v1's /.system, --new-uuids).
#[test]
fn vanilla_fresh_install_and_refusals() {
    let t = vanilla_tree(false);
    let v = run(&t, true, vanilla_runner());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let rb = v.at(&["boot", "abroot", "roots", "1"]).unwrap();
    assert_eq!(
        (rb.get("empty"), rb.get("abimage")),
        (Some(&Value::Bool(true)), Some(&Value::Null))
    );
    assert_eq!(arr(rb, &["init", "kernels"]).len(), 0);
    assert_eq!(arr(&v, &["boot", "kernels", "installed"]).len(), 1);
    let b = vanilla_plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("ABRoot: vos-b was empty on the source")),
        "{:?}",
        b.notes
    );
    let bt: String = b
        .stage(crate::load::Stage::Boot)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect();
    assert!(bt.contains(&format!("chk vos-b 1 {VANILLA_B} ")), "{bt}");

    // Refusals.
    let has = |v: &Value, extra: &[&str], want: &str| {
        let p = vanilla_plan(v, extra).problems;
        assert!(p.iter().any(|x| x.contains(want)), "{want}: {p:?}");
    };
    let mut w = v.clone();
    set_at(
        &mut w,
        &["boot", "abroot", "operation_lock"],
        Value::Bool(true),
    );
    has(&w, &[], "operation.lock was there when the dump was made");
    let mut w = v.clone();
    set_at(
        &mut w,
        &["boot", "abroot", "thin_two_roots"],
        Value::Bool(false),
    );
    has(&w, &[], "ABRoot: not the layout version 1 restores");
    let mut w = v.clone();
    set_at(&mut w, &["boot", "abroot", "v1_system"], Value::Bool(true));
    has(&w, &[], "ABRoot v1's /.system");
    let mut w = v.clone();
    set_at(
        &mut w,
        &["boot", "loader", "firmware"],
        Value::Str("bios".into()),
    );
    set_at(&mut w, &["firmware", "mode"], Value::Str("bios".into()));
    has(&w, &[], "ABRoot with BIOS boot isn't restored");
    let mut w = v.clone();
    set_at(
        &mut w,
        &["boot", "abroot", "grub", "default_label"],
        Value::Null,
    );
    has(
        &w,
        &[],
        "the dump has no default entry of the master /boot/grub/grub.cfg",
    );
    has(&v, &["--new-uuids"], "--new-uuids isn't built yet");
    // The source's grub.cfg after an upgrade, before the reboot into it.
    let mut w = v.clone();
    set_at(
        &mut w,
        &["boot", "abroot", "grub", "default_label"],
        Value::Str("vos-b".into()),
    );
    let b = vanilla_plan(&w, &[]);
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("grub.cfg boots vos-b next, not vos-a")),
        "{:?}",
        b.notes
    );
    // ...and here vos-b is empty: refused before anything is written.
    assert!(
        b.problems
            .iter()
            .any(|p| p.contains("grub.cfg boots vos-b by default, and vos-b was empty")),
        "{:?}",
        b.problems
    );
    // Without the present root's abimage.abr, the gate is ABRoot's /var state.
    let c = v.compact();
    let at = c.find("\"abimage\":{\"digest\":\"sha256:a1a1").unwrap();
    let end = at + c[at..].find('}').unwrap() + 1;
    let w = crate::json::parse(&format!("{}\"abimage\":null{}", &c[..at], &c[end..])).unwrap();
    assert_eq!(crate::other::restored_marker(&w), "var/lib/abroot");
}

/// A root --sysroot dump (`Sys::sysroot`, privileged) of Vanilla OS runs
/// no command, so it makes no read-only mount of an `ABRoot` filesystem the
/// running system doesn't mount, and nothing in the tree for one: no
/// /run/bko-holt/abroot-LABEL, no /run/bko-holt.  The init LV's
/// ext4 is in the kernel (its /sys/fs/ext4 entry), so its read goes as far
/// as `Sys::with_mount`.  The whole dump leaves the tree as it was.
#[test]
fn vanilla_sysroot_untouched() {
    let t = vanilla_tree(true);
    t.dir("/sys/fs/ext4/dm-0");
    // dump's own mounts' contents, which the scenario lays out where a
    // fake mount would show them: no mount here, so none.
    std::fs::remove_dir_all(t.p(RUN_DIR)).unwrap();
    let none = t.p("/nonexistent");
    let before = tree_state(t.root(), &none);
    let sys = Sys::sysroot(t.root(), true);
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    assert_eq!(s(&v, &["os", "id"]), "vanilla");
    let a = v.at(&["boot", "abroot"]).expect("boot.abroot");
    assert_eq!(s(a, &["present"]), "vos-a");
    assert!(!t.p(RUN_DIR).exists());
    let after = tree_state(t.root(), &none);
    let changed: Vec<_> = before
        .iter()
        .filter(|l| !after.contains(l))
        .chain(after.iter().filter(|l| !before.contains(l)))
        .collect();
    assert!(changed.is_empty(), "{changed:#?}");
    // Nothing mounted, so nothing said of a failed mount.
    let w = v.get("warnings").map(Value::compact).unwrap_or_default();
    assert!(!w.contains("read-only mount"), "{w}");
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

/// Cinqcent-style md RAID1 over two disks' partitions, ext4 on md0.
fn md_raid1_tree() -> Tree {
    let t = Tree::new("scn-md");
    t.debian13();
    let mut a = vec![0u8; 16 * MIB];
    let mut b = vec![0u8; 16 * MIB];
    for (img, g) in [(&mut a, "a"), (&mut b, "b")] {
        let du = format!("6f1c2c3d-0000-4000-8000-00000000000{g}");
        let pu = format!("aaaaaaaa-0000-0000-0000-00000000000{g}");
        write_gpt(
            img,
            512,
            &GptSpec {
                disk_guid: &du,
                parts: vec![
                    (BIOS_BOOT, &pu, 34, 2047, 0, ""),
                    (RAID, &pu, 2048, 32734, 0, ""),
                ],
            },
        );
        let member = md::sample::v1(
            30687 * 512,
            4096,
            "cinqcent:0",
            1,
            if g == "a" { 0 } else { 1 },
            if g == "a" { 0 } else { 1 },
        );
        put(img, 2048, &member);
    }
    let array = ext::sample::image(0x4, 0x2 | 0x40 | 0x80, 0x1, "data");
    t.disk("sda", "8:0", &a, 512)
        .partition("sda", "sda1", "8:1", 1, 34, 2014, &a)
        .partition("sda", "sda2", "8:2", 2, 2048, 30687, &a)
        .file("/sys/block/sda/sda2/holders/md0", "")
        .disk("sdb", "8:16", &b, 512)
        .partition("sdb", "sdb1", "8:17", 1, 34, 2014, &b)
        .partition("sdb", "sdb2", "8:18", 2, 2048, 30687, &b)
        .file("/sys/block/sdb/sdb2/holders/md0", "")
        .disk("md0", "9:0", &array, 512)
        .file("/sys/block/md0/slaves/sda2", "")
        .file("/sys/block/md0/slaves/sdb2", "")
        .file("/sys/block/md0/md/level", "raid1\n")
        .file("/sys/block/md0/md/raid_disks", "2\n")
        .file("/sys/block/md0/md/metadata_version", "1.2\n")
        .file("/sys/block/md0/md/array_state", "clean\n")
        .file("/sys/block/md0/md/degraded", "0\n")
        .file("/sys/block/md0/md/dev-sda2/slot", "0\n")
        .file("/sys/block/md0/md/dev-sda2/state", "in_sync\n")
        .file("/sys/block/md0/md/dev-sdb2/slot", "1\n")
        .file("/sys/block/md0/md/dev-sdb2/state", "in_sync\n")
        .file("/run/udev/data/b9:0", "S:md/0\nE:MD_UUID=30313233:34353637:38393a3b:3c3d3e3f\nE:MD_NAME=cinqcent:0\nE:MD_DEVNAME=0\n")
        .file("/etc/mdadm/mdadm.conf", "HOMEHOST <system>\nARRAY /dev/md/0 metadata=1.2 UUID=30313233:34353637:38393a3b:3c3d3e3f name=cinqcent:0\n");
    t
}

/// Cinqcent-style md RAID1 over two disks' partitions, read back.
#[test]
fn md_raid1() {
    let t = md_raid1_tree();
    let v = run(&t, true, FakeRunner::default());
    let md0 = v.at(&["storage", "md_arrays", "0"]).unwrap();
    assert_eq!(s(md0, &["md", "level"]), "raid1");
    assert_eq!(
        s(md0, &["md", "uuid"]),
        "30313233:34353637:38393a3b:3c3d3e3f"
    );
    assert_eq!(arr(md0, &["md", "members"]).len(), 2);
    assert_eq!(s(md0, &["md", "members", "1", "state"]), "in_sync");
    assert_eq!(s(md0, &["content", "type"]), "ext4");
    assert_eq!(s(md0, &["content", "label"]), "data");
    let m = v
        .at(&["storage", "disks", "1", "partitions", "1", "content"])
        .unwrap();
    assert_eq!(s(m, &["type"]), "linux_raid_member");
    assert_eq!(s(m, &["mdadm_uuid"]), "30313233:34353637:38393a3b:3c3d3e3f");
    assert_eq!(s(m, &["device_role"]), "active 1");
    assert_eq!(
        s(&v, &["storage", "mdadm_conf", "arrays", "0", "name"]),
        "cinqcent:0"
    );
    assert_eq!(
        s(
            &v,
            &["storage", "disks", "0", "partitions", "0", "type_name"]
        ),
        "BIOS boot"
    );
    // md0 shows under both members in the topology.
    let topo = v.at(&["storage", "topology"]).unwrap().compact();
    assert_eq!(topo.matches("md0 (md, 64 KiB) ext4").count(), 2, "{topo}");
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
            "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot",
            "rpool\tfilesystem\t1000\t2000\t96\t/\toff\tno\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\t-\nrpool/ROOT/debian\tfilesystem\t900\t2000\t900\t/\tnoauto\tyes\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\t-\n",
        )
        .with(
            "zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all",
            "rpool\tcompression\tlz4\tlocal\nrpool\tcom.example:tag\tx y\tlocal\nrpool/ROOT/debian\tmountpoint\t/\tlocal\nrpool/ROOT/debian\tcanmount\tnoauto\tlocal\n",
        )
        .with(
            "zpool status -j --json-int -P rpool",
            r#"{"output_version": {"command": "zpool status", "vers_major": 0, "vers_minor": 1}, "pools": {"rpool": {"name": "rpool", "state": "ONLINE",
               "vdevs": {"rpool": {"name": "rpool", "vdev_type": "root", "vdevs": {"/dev/vda3": {"name": "/dev/vda3", "vdev_type": "disk", "path": "/dev/vda3"}}}}}}}"#,
        );
    (t, runner)
}

/// The debian13-zfs test guest read back.
#[test]
fn zfs_root() {
    let (t, runner) = zfs_root_tree();
    let v = run(&t, true, runner);
    let p3 = v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap();
    assert_eq!(s(p3, &["type_name"]), "Solaris");
    assert_eq!(s(p3, &["content", "type"]), "zfs_member");
    assert_eq!(s(p3, &["content", "label"]), "rpool");
    assert_eq!(u(p3, &["content", "labels_valid"]), 4);
    let pool = v.at(&["storage", "zfs", "pools_from_labels", "0"]).unwrap();
    assert_eq!(s(pool, &["name"]), "rpool");
    assert_eq!(s(pool, &["pool_guid"]), "777");
    assert_eq!(s(pool, &["top_level_vdevs", "0", "path"]), "/dev/vda3");
    assert_eq!(arr(pool, &["member_devices"])[0].as_str(), Some("vda3"));
    assert_eq!(
        u(&v, &["storage", "zfs", "zpool_cache", "rpool", "pool_guid"]),
        777
    );
    let tools = v.at(&["storage", "zfs", "tools"]).unwrap();
    assert_eq!(
        s(tools, &["imported_pools", "0", "properties", "ashift"]),
        "12"
    );
    assert!(
        tools
            .at(&["imported_pools", "0", "properties", "free"])
            .is_none()
    );
    // The pool's figures beside its properties (RT10m): those zpool get
    // gave, null for one it didn't.
    assert_eq!(u(tools, &["imported_pools", "0", "size"]), 62_277_025_792);
    assert_eq!(u(tools, &["imported_pools", "0", "free"]), 1);
    assert!(
        tools
            .at(&["imported_pools", "0", "allocated"])
            .unwrap()
            .is_null()
    );
    assert_eq!(
        s(tools, &["imported_pools", "0", "features", "encryption"]),
        "enabled"
    );
    assert_eq!(s(tools, &["datasets", "1", "name"]), "rpool/ROOT/debian");
    assert_eq!(s(tools, &["datasets", "1", "canmount"]), "noauto");
    assert_eq!(u(tools, &["datasets", "1", "recordsize"]), 131_072);
    assert!(tools.at(&["datasets", "1", "volsize"]).unwrap().is_null());
    assert_eq!(s(tools, &["datasets", "1", "casesensitivity"]), "sensitive");
    // Every local property, user properties too, with its source.
    assert_eq!(
        s(tools, &["datasets", "1", "properties", "canmount", "value"]),
        "noauto"
    );
    assert_eq!(
        s(
            tools,
            &["datasets", "0", "properties", "com.example:tag", "value"]
        ),
        "x y"
    );
    assert_eq!(
        s(
            tools,
            &["datasets", "0", "properties", "compression", "source"]
        ),
        "local"
    );
    assert!(
        tools
            .at(&["datasets", "0", "properties", "canmount"])
            .is_none()
    );
    // The pool's locally set properties, and its vdev tree from zpool status.
    assert_eq!(
        s(
            tools,
            &["imported_pools", "0", "local_properties", "ashift"]
        ),
        "12"
    );
    assert!(
        tools
            .at(&["imported_pools", "0", "local_properties", "size"])
            .is_none()
    );
    assert_eq!(
        s(
            tools,
            &[
                "imported_pools",
                "0",
                "vdevs",
                "vdevs",
                "rpool",
                "vdev_type"
            ]
        ),
        "root"
    );
    assert_eq!(
        s(
            tools,
            &[
                "imported_pools",
                "0",
                "vdevs",
                "vdevs",
                "rpool",
                "vdevs",
                "/dev/vda3",
                "path"
            ]
        ),
        "/dev/vda3"
    );
    assert!(
        tools
            .at(&["imported_pools", "0", "vdevs", "logs"])
            .unwrap()
            .is_null()
    );
    let mounts = arr(&v, &["storage", "mounts"]);
    assert_eq!(s(&mounts[0], &["fstype"]), "zfs");
    assert_eq!(s(&mounts[0], &["source"]), "rpool/ROOT/debian");
    assert_eq!(
        s(&v, &["boot", "cmdline", "storage", "root"]),
        "ZFS=rpool/ROOT/debian"
    );
}

/// The Thinkpad's planned Chimera install, which no test guest has: UEFI,
/// systemd-boot with the ESP as /boot (vda1: kernels and initramfs on it),
/// root on ZFS (vda2: pool rpool, rpool/ROOT/chimera at /, as chimera-zfs
/// names them), the pool's own dataset an encryption root with a passphrase
/// typed at boot (keylocation=prompt), /etc/hostid and zpool.cache.
fn chimera_uefi_zfs() -> (Tree, FakeRunner) {
    use crate::efi::{GLOBAL, LOADER};
    let t = Tree::new("scn-chimera-uefi-zfs");
    let v = "6.18.62-0-generic";
    let mut img = vec![0u8; 96 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000cccc",
            parts: vec![
                (
                    ESP,
                    "0b5f04ed-e731-4ac6-933e-83ff25657722",
                    2048,
                    73727,
                    0,
                    "",
                ),
                (
                    "6a898cc3-1dd2-11b2-99a6-080020c9b98d",
                    "21112222-3333-4444-5555-666677778888",
                    73728,
                    190_463,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1234_abcd, ""));
    let cfg = crate::json::parse(
        r#"{"version": 5000, "name": "rpool", "state": 0, "txg": 4, "pool_guid": 888, "hostname": "thinkpad", "hostid": 305419896, "top_guid": 1, "guid": 1,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 1, "path": "/dev/vda2", "whole_disk": 0, "ashift": 12},
            "features_for_read": {"com.delphix:hole_birth": true}}"#,
    )
    .unwrap();
    put(&mut img, 73728, &zfs::pack::vdev(116_736 * 512, &cfg));
    let mut loader_info = vec![6u8, 0, 0, 0];
    for c in "systemd-boot 256.11".encode_utf16().chain([0]) {
        loader_info.extend(c.to_le_bytes());
    }
    let opts = "root=ZFS=rpool/ROOT/chimera ro";
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 116_736, &img)
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&format!("/sys/firmware/efi/efivars/SecureBoot-{GLOBAL}"), [6u8, 0, 0, 0, 0])
        .file(&format!("/sys/firmware/efi/efivars/LoaderInfo-{LOADER}"), loader_info)
        .symlink("/dev/disk/by-partuuid/0b5f04ed-e731-4ac6-933e-83ff25657722", "../../vda1")
        .symlink("/dev/disk/by-partuuid/21112222-3333-4444-5555-666677778888", "../../vda2")
        .file("/proc/self/mountinfo", "26 1 0:24 / / rw,relatime shared:1 - zfs rpool/ROOT/chimera rw,xattr,posixacl\n27 26 254:1 / /boot rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022\n")
        // Chimera's ZFS guide: no line for / (the pool mounts it), the ESP by UUID.
        .file("/etc/fstab", "UUID=1234-ABCD /boot vfat defaults 0 2\n")
        .file("/etc/os-release", "NAME=\"Chimera\"\nID=\"chimera\"\nPRETTY_NAME=\"Chimera Linux\"\n")
        .file("/etc/hostid", [0x78u8, 0x56, 0x34, 0x12])
        .file("/etc/zfs/zpool.cache", zfs::pack::packed(&crate::json::parse(r#"{"rpool": {"name": "rpool", "pool_guid": 888}}"#).unwrap()))
        .symlink("/lib", "usr/lib")
        .file(
            "/usr/lib/apk/db/installed",
            "C:Q1aaa=\nP:linux-lts\nV:6.18.62-r0\nA:x86_64\n\nC:Q1abb=\nP:linux-lts-zfs-bin\nV:2.4.4.6.18.62-r0\nA:x86_64\n\nC:Q1acc=\nP:zfs\nV:2.4.4-r0\nA:x86_64\n\n\
             C:Q1bbb=\nP:systemd-boot\nV:256.11-r5\nA:x86_64\n\nC:Q1ccc=\nP:systemd-boot-efi\nV:256.11-r5\nA:x86_64\n\nC:Q1ddd=\nP:initramfs-tools\nV:0.148.3-r2\nA:noarch\n\n\
             C:Q1eee=\nP:efibootmgr\nV:18-r0\nA:x86_64\n\n",
        )
        .file("/boot/EFI/systemd/systemd-bootx64.efi", vec![1u8; 300])
        .file("/boot/EFI/BOOT/BOOTX64.EFI", vec![1u8; 300])
        .file("/boot/loader/loader.conf", "timeout 3\n")
        .file(&format!("/boot/loader/entries/chimera-{v}.conf"), format!("title Chimera Linux\nlinux /vmlinuz-{v}\ninitrd /initrd.img-{v}\noptions {opts} quiet\n"))
        .file(&format!("/boot/loader/entries/chimera-{v}-recovery.conf"), format!("title Chimera Linux\nlinux /vmlinuz-{v}\ninitrd /initrd.img-{v}\noptions {opts} single\n"))
        .file(&format!("/boot/vmlinuz-{v}"), "k")
        .file(&format!("/boot/initrd.img-{v}"), "i")
        .file(&format!("/boot/config-{v}"), "")
        .dir(&format!("/usr/lib/modules/{v}/kernel"))
        .file(&format!("/usr/lib/modules/{v}/extra/zfs.ko.zst"), "z")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .file("/etc/default/systemd-boot", "SYSTEMD_BOOT_CMDLINE=\"root=ZFS=rpool/ROOT/chimera\"\n")
        .file("/proc/sys/kernel/osrelease", format!("{v}\n"))
        .file("/proc/sys/kernel/hostname", "thinkpad\n")
        .file("/proc/cmdline", format!("initrd=\\initrd.img-{v} {opts} quiet\n"));
    let runner = FakeRunner::default()
        .with("zpool list -H -o name", "rpool\n")
        .with(
            "zpool get -H -p -o property,value,source all rpool",
            "size\t62277025792\t-\nashift\t12\tlocal\ncachefile\t/etc/zfs/zpool.cache\tlocal\nfree\t1\t-\nfeature@encryption\tactive\tlocal\nfeature@async_destroy\tenabled\tlocal\n",
        )
        .with(
            "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot",
            "rpool\tfilesystem\t1000\t2000\t96\t/\toff\tno\taes-256-gcm\trpool\tpassphrase\tprompt\tavailable\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\t-\n\
             rpool/ROOT\tfilesystem\t900\t2000\t96\tnone\toff\tno\taes-256-gcm\trpool\tpassphrase\tnone\tavailable\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\t-\n\
             rpool/ROOT/chimera\tfilesystem\t900\t2000\t900\t/\tnoauto\tyes\taes-256-gcm\trpool\tpassphrase\tnone\tavailable\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\t-\n",
        )
        .with(
            "zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all",
            "rpool\tcompression\tlz4\tlocal\nrpool\tkeylocation\tprompt\tlocal\nrpool\tcanmount\toff\tlocal\nrpool\tmountpoint\t/\tlocal\nrpool\tacltype\tposix\tlocal\nrpool\txattr\tsa\tlocal\n\
             rpool/ROOT\tmountpoint\tnone\tlocal\nrpool/ROOT\tcanmount\toff\tlocal\nrpool/ROOT/chimera\tmountpoint\t/\tlocal\nrpool/ROOT/chimera\tcanmount\tnoauto\tlocal\n",
        )
        .with(
            "zpool status -j --json-int -P rpool",
            r#"{"output_version": {"command": "zpool status", "vers_major": 0, "vers_minor": 1}, "pools": {"rpool": {"name": "rpool", "state": "ONLINE",
               "vdevs": {"rpool": {"name": "rpool", "vdev_type": "root", "vdevs": {"/dev/vda2": {"name": "/dev/vda2", "vdev_type": "disk", "path": "/dev/vda2"}}}}}}}"#,
        );
    (t, runner)
}

/// bko-holt's plan for the Thinkpad's Chimera install: the pool made with
/// its features and the passphrase's encryption (the passphrase from
/// --key-file, then keylocation=prompt again), / from the dataset before the
/// ESP at /boot, zpool.cache before the initramfs, systemd-boot installed and
/// gen-systemd-boot's entries made after the initramfs; no GRUB.
#[test]
fn chimera_uefi_zfs_thinkpad() {
    let (t, runner) = chimera_uefi_zfs();
    let v = run(&t, true, runner);
    assert_eq!(s(&v, &["os", "id"]), "chimera");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "systemd-boot");
    assert_eq!(s(&v, &["boot", "packages", "systemd-boot"]), "256.11-r5");
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/boot");
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    assert_eq!(
        s(&v, &["boot", "cmdline", "storage", "root"]),
        "ZFS=rpool/ROOT/chimera"
    );
    assert_eq!(
        s(&v, &["storage", "mounts", "0", "source"]),
        "rpool/ROOT/chimera"
    );
    let tools = v.at(&["storage", "zfs", "tools"]).unwrap();
    assert_eq!(s(tools, &["datasets", "0", "encryptionroot"]), "rpool");
    assert_eq!(s(tools, &["datasets", "0", "keyformat"]), "passphrase");
    assert_eq!(s(tools, &["datasets", "0", "keylocation"]), "prompt");
    assert_eq!(
        u(&v, &["storage", "zfs", "zpool_cache", "rpool", "pool_guid"]),
        888
    );
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
    let plan = |extra: &[&str]| {
        let mut a = vec!["l.json".to_string()];
        a.extend(extra.iter().map(ToString::to_string));
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
            unreachable!()
        };
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "nvme0n1".into())],
                ..Mapping::default()
            },
        )
    };
    // A passphrase can't be made up: load asks for it (BackShot1's
    // layout_keys passes keys/disk-passphrase as --key-file rpool=...).
    let no_key = plan(&[]);
    assert!(
        no_key.problems.iter().any(|p| p
            .contains("ZFS encryption root rpool: give its new key with --key-file rpool=FILE")),
        "{:?}",
        no_key.problems
    );
    assert!(
        no_key
            .coded_problems()
            .iter()
            .any(|p| p.code == crate::load::codes::ProblemCode::KeyNeeded
                && p.str_field("name") == Some("rpool")),
        "{:?}",
        no_key.problems
    );
    let b = plan(&["--key-file", "rpool=/run/bs1/disk-passphrase"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| -> String { b.stage(st).iter().map(commands::Cmd::shell).collect() };
    let asm = text(Stage::Assemble);
    let create = asm
        .lines()
        .find(|l| l.starts_with("zpool create "))
        .expect(&asm);
    for w in [
        "-o feature@encryption=enabled",
        "-o ashift=12",
        "-O encryption=aes-256-gcm",
        "-O keyformat=passphrase",
        "-O keylocation=file:///run/bs1/disk-passphrase",
        "-R /mnt/bko-target rpool /dev/nvme0n1p2",
    ] {
        assert!(create.contains(w), "{w}: {create}");
    }
    assert!(asm.contains("zpool reguid -g 888 rpool\n"), "{asm}");
    // Encryption is inherited below the root, never set again.
    let all: String = [Stage::Assemble, Stage::Format, Stage::Mount]
        .into_iter()
        .map(text)
        .collect();
    for l in all.lines().filter(|l| l.starts_with("zfs create ")) {
        assert!(
            !l.contains("encryption") && !l.contains("keyformat") && !l.contains("keylocation"),
            "{l}"
        );
    }
    assert!(
        all.contains("zfs create -u -o mountpoint=/ -o canmount=noauto rpool/ROOT/chimera\n"),
        "{all}"
    );
    let mnt = text(Stage::Mount);
    let root = mnt.find("zfs mount rpool/ROOT/chimera\n").expect(&mnt);
    let esp = mnt
        .find("mount -t vfat -o defaults /dev/nvme0n1p1 /mnt/bko-target/boot\n")
        .expect(&mnt);
    assert!(root < esp, "{mnt}");
    let bt = text(Stage::Boot);
    let prompt = bt.find("zfs set keylocation=prompt rpool\n").expect(&bt);
    let cache = bt
        .find("zpool set cachefile=/mnt/bko-target/etc/zfs/zpool.cache rpool\n")
        .expect(&bt);
    let initramfs = bt
        .find("chroot /mnt/bko-target update-initramfs -u -k all\n")
        .expect(&bt);
    let bootctl = bt
        .find("chroot /mnt/bko-target bootctl install --no-variables\n")
        .expect(&bt);
    let made = bt
        .find("chroot /mnt/bko-target sh -c 'gen-systemd-boot; r=$?;")
        .expect(&bt);
    assert!(
        prompt < initramfs && cache < initramfs && initramfs < bootctl && bootctl < made,
        "{bt}"
    );
    assert!(!bt.contains("grub"), "{bt}");
    let close = text(Stage::Close);
    assert!(close.contains("zpool export rpool"), "{close}");
}

#[test]
fn no_zfs_tools_no_section() {
    let t = Tree::new("scn-nozfs");
    t.debian13();
    let v = run(&t, true, FakeRunner::default());
    assert!(v.at(&["storage", "zfs", "tools"]).unwrap().is_null());
    assert!(v.at(&["storage", "zfs", "zpool_cache"]).unwrap().is_null());
    assert!(arr(&v, &["storage", "disks"]).is_empty());
    assert!(v.at(&["storage", "fstab"]).unwrap().is_null());
    assert_eq!(s(&v, &["boot", "loader", "name"]), "unknown");
}

/// The debian13-zfs guest's dump onto vdb.
fn zfs_root_plan(v: Value) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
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

/// / on ZFS and no zpool installed: no pools would be a wrong answer, so
/// the dump says why (and warns) and load refuses it.  The same for a zpool
/// that's there and fails, and for pools whose datasets a missing zfs
/// can't list.
#[test]
fn zfs_mounted_without_zpool_is_refused() {
    let (t, runner) = zfs_root_tree();
    let v = run(&t, true, runner.without("zpool"));
    let e = s(&v, &["storage", "zfs", "tools", "error"]).to_string();
    assert_eq!(
        e,
        "ZFS file systems are mounted, but zpool isn't installed, so the dump records no pools or datasets; bko-holt load refuses this dump: make zpool work and dump again"
    );
    assert!(
        arr(&v, &["warnings"])
            .iter()
            .any(|w| w.as_str() == Some(e.as_str())),
        "{:?}",
        v.get("warnings")
    );
    let b = zfs_root_plan(v);
    assert!(
        b.problems.contains(&format!("ZFS: {e}")),
        "{:?}",
        b.problems
    );

    let (t, mut runner) = zfs_root_tree();
    runner.answers.remove("zpool list -H -o name");
    let v = run(&t, true, runner);
    let e = s(&v, &["storage", "zfs", "tools", "error"]);
    assert!(e.starts_with("ZFS file systems are mounted, but `zpool list` failed, so the dump records no pools or datasets; "), "{e}");
    assert!(
        zfs_root_plan(v.clone())
            .problems
            .iter()
            .any(|p| p.starts_with("ZFS: ZFS file systems are mounted, but `zpool list` failed"))
    );

    let (t, runner) = zfs_root_tree();
    let v = run(&t, true, runner.without("zfs"));
    assert_eq!(
        s(
            &v,
            &["storage", "zfs", "tools", "imported_pools", "0", "name"]
        ),
        "rpool"
    );
    assert!(arr(&v, &["storage", "zfs", "tools", "datasets"]).is_empty());
    let e = s(&v, &["storage", "zfs", "tools", "error"]);
    assert_eq!(
        e,
        "ZFS pools are imported, but zfs isn't installed, so the dump records none of their datasets; bko-holt load refuses this dump: make zfs work and dump again"
    );
    assert!(
        zfs_root_plan(v.clone())
            .problems
            .contains(&format!("ZFS: {e}"))
    );

    // With both there, none of it.
    let (t, runner) = zfs_root_tree();
    let v = run(&t, true, runner);
    assert_eq!(v.at(&["storage", "zfs", "tools", "error"]), None);
    assert!(
        !zfs_root_plan(v)
            .problems
            .iter()
            .any(|p| p.starts_with("ZFS: "))
    );
}

/// No ZFS mounted, and neither zpool nor zfs installed (most Linux
/// systems): no ZFS, as before, and nothing said of it.
#[test]
fn no_zfs_mounted_without_zpool_is_fine() {
    let t = Tree::new("scn-nozpool");
    t.debian13();
    t.file(
        "/proc/self/mountinfo",
        "26 1 254:6 / / rw,relatime shared:1 - ext4 /dev/vda6 rw\n",
    );
    let v = run(
        &t,
        true,
        FakeRunner::default().without("zpool").without("zfs"),
    );
    assert!(v.at(&["storage", "zfs", "tools"]).unwrap().is_null());
    let w = arr(&v, &["warnings"]);
    assert!(
        !w.iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("zpool") || w.contains("ZFS")),
        "{w:?}"
    );
}

/// A disk with a filesystem straight on it (no table), a loop device, a
/// zram swap device and an empty CD drive.
fn misc_tree() -> Tree {
    let t = Tree::new("scn-misc");
    t.debian13();
    let x = crate::probe::xfs::sample::image("bulk");
    t.disk("sdc", "8:32", &x, 4096)
        .disk("loop0", "7:0", &btrfs::sample::image("img", 0), 512)
        .file("/sys/block/loop0/loop/backing_file", "/var/lib/images/a.img\n")
        .disk("zram0", "252:0", &misc::sample::swap(16, ""), 4096)
        .disk("sr0", "11:0", &[], 2048)
        .disk("sr1", "11:1", &vec![0u8; 1 << 20], 2048)
        .disk("fd0", "2:0", &[0u8; 4096], 512)
        .file("/proc/swaps", "Filename Type Size Used Priority\n/dev/zram0 partition 64 0 100\n/swapfile file 1024 0 -2\n");
    t
}

/// A disk with a filesystem straight on it, a loop device, zram and a CD.
#[test]
fn whole_disk_fs_loop_zram() {
    let t = misc_tree();
    let v = run(&t, true, FakeRunner::default());
    let d = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(d, &["name"]), "sdc");
    assert!(d.get("partition_table").unwrap().is_null());
    assert_eq!(s(d, &["content", "type"]), "xfs");
    assert_eq!(u(d, &["logical_sector_size"]), 4096);
    assert_eq!(
        s(&v, &["storage", "loop_devices", "0", "backing_file"]),
        "/var/lib/images/a.img"
    );
    assert_eq!(
        s(&v, &["storage", "loop_devices", "0", "content", "type"]),
        "btrfs"
    );
    let other = arr(&v, &["storage", "other_devices"]);
    // The empty sr0 is left out; sr1 (a disc in it) and the floppy are
    // listed but never read.
    let kinds: Vec<&str> = other
        .iter()
        .map(|o| o.get("kind").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(kinds, vec!["floppy", "rom", "zram"]);
    assert!(other[0].get("content").unwrap().is_null());
    assert!(other[1].get("content").unwrap().is_null());
    assert_eq!(s(&other[2], &["content", "type"]), "swap");
    // sdc's XFS is mounted nowhere: no backup has its files, and a restore
    // makes it anew, empty (audit r2stacks-3).  Nothing else is said.
    let w = arr(&v, &["warnings"]);
    assert!(
        w.len() == 1
            && w[0].as_str().is_some_and(|w| w
                .starts_with("sdc holds xfs \"bulk\" that nothing had mounted")
                && w.contains("and a restore makes it anew, empty;")),
        "{w:?}"
    );
    let sw = arr(&v, &["storage", "swaps"]);
    assert_eq!(s(&sw[0], &["device"]), "zram0");
    assert!(sw[1].get("device").unwrap().is_null());
    // zram isn't a topology root.
    let roots: Vec<String> = v
        .at(&["storage", "topology"])
        .unwrap()
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, _)| k.clone())
        .collect();
    assert!(roots.iter().all(|r| !r.starts_with("zram")), "{roots:?}");
    assert_eq!(roots.len(), 2);
}

#[test]
fn unreadable_device_warns_and_carries_on() {
    let t = Tree::new("scn-unreadable");
    t.debian13();
    t.disk("sda", "8:0", &vec![0u8; MIB], 512);
    std::fs::remove_file(t.p("/dev/sda")).unwrap();
    let v = run(&t, true, FakeRunner::default());
    let w = arr(&v, &["warnings"]);
    assert!(
        w.iter()
            .any(|x| x.as_str().unwrap().starts_with("/dev/sda:")),
        "{w:?}"
    );
    assert_eq!(s(&v, &["storage", "disks", "0", "name"]), "sda");
}

const KINOITE_CSUM: &str = "10e6a37fe91449ab0256dc707f50023505f76d29b6d34844b63843d0950f7de6";
const KINOITE_BOOTCSUM: &str = "1cc099369334fad8952283b3221e6d78fd79263e6dedc35ce40302458681d413";
const KINOITE_KERNEL: &str = "7.3.3-200.fc44.x86_64";

/// The kinoite44 guest (docs/design/bazzite.md, "What B1 found"), booted:
/// UEFI through shim; GPT with the ESP, an ext4 /boot and a btrfs whose
/// subvolumes root, home and var fstab mounts at /, /home and /var.  `/` is
/// a composefs overlay; the physical root (subvolume root) is at /sysroot,
/// the booted deployment's etc bound at /etc before it in mountinfo, and the
/// stateroot's var bound beneath it.  Two deployments of one commit: .1
/// booted and the default (ostree-2.conf), .0 the rollback.
fn kinoite_ostree() -> Tree {
    use crate::efi::GLOBAL;
    use crate::efi::real::*;
    let (c, b, v) = (KINOITE_CSUM, KINOITE_BOOTCSUM, KINOITE_KERNEL);
    let t = Tree::new("scn-ostree");
    let mut img = vec![0u8; 96 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000cccc",
            parts: vec![
                (
                    ESP,
                    "e53caff6-0000-4000-8000-000000000001",
                    2048,
                    73727,
                    0,
                    "EFI System Partition",
                ),
                (
                    LINUX,
                    "e53caff6-0000-4000-8000-000000000002",
                    73728,
                    106_495,
                    0,
                    "",
                ),
                (
                    LINUX,
                    "e53caff6-0000-4000-8000-000000000003",
                    106_496,
                    196_574,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1e3b_f9f2, ""));
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    put(
        &mut img,
        106_496,
        &btrfs::sample::image("fedora", 0x1 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let boot_uuid = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    // Fedora's shim entry: Debian's from Chopin, renamed (same lengths).
    let shim = BOOT0001_SHIM
        .replace(
            "6400 6500 6200 6900 6100 6e00",
            "4600 6500 6400 6f00 7200 6100",
        )
        .replace(
            "4400 4500 4200 4900 4100 4e00",
            "6600 6500 6400 6f00 7200 6100",
        );
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let dep = |n: u32| format!("/sysroot/ostree/deploy/default/deploy/{c}.{n}");
    let fstab = format!(
        "# Updated by bootc-fstab-edit.service\nUUID={root_uuid} / btrfs subvol=root,compress=zstd:1,ro 0 0\nUUID={boot_uuid} /boot ext4 defaults 1 2\nUUID=1E3B-F9F2 /boot/efi vfat defaults,uid=0,gid=0,umask=077,shortname=winnt 0 2\nUUID={root_uuid} /home btrfs subvol=home,compress=zstd:1 0 0\nUUID={root_uuid} /var btrfs subvol=var,compress=zstd:1 0 0\n"
    );
    let bls = |n: u32, ser: u32, extra: &str| {
        format!(
            "title Fedora Linux 44.20261111.0 (Kinoite) (ostree:{ser})\nversion {n}\noptions ostree=/ostree/boot.1/default/{b}/{ser} console=tty0 console=ttyS0,115200n8 root=UUID={root_uuid} rootflags=subvol=root rw{extra}\nlinux /ostree/default-{b}/vmlinuz-{v}\ninitrd /ostree/default-{b}/initramfs-{v}.img\n"
        )
    };
    t.disk("vda", "253:0", &img, 512)
        .partition("vda", "vda1", "253:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "253:2", 2, 73728, 32768, &img)
        .partition("vda", "vda3", "253:3", 3, 106_496, 90079, &img)
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), unhex(&shim))
        .file(&var("BootOrder"), unhex("07000000 0100"))
        .file(&var("BootCurrent"), unhex("06000000 0100"))
        .file(&var("SecureBoot"), unhex("06000000 00"))
        .file("/usr/lib/os-release", "NAME=\"Fedora Linux\"\nVERSION=\"44.20261111.0 (Kinoite)\"\nID=fedora\nVERSION_ID=44\nPRETTY_NAME=\"Fedora Linux 44.20261111.0 (Kinoite)\"\nVARIANT_ID=kinoite\nOSTREE_VERSION='44.20261111.0'\n")
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/run/ostree-booted", "")
        .file(
            "/proc/self/mountinfo",
            format!(
                "51 1 0:42 / / ro,relatime shared:1 - overlay composefs ro,seclabel,lowerdir+=/run/ostree/.private/cfsroot-lower,datadir+=/sysroot/ostree/repo/objects,redirect_dir=on,metacopy=on
48 51 0:37 /root/ostree/deploy/default/deploy/{c}.1/etc /etc rw,relatime shared:2 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=258,subvol=/root
52 51 0:37 /root /sysroot ro,relatime shared:3 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=258,subvol=/root
53 52 0:37 /root/ostree/deploy/default/var /sysroot/ostree/deploy/default/var rw,relatime shared:4 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=258,subvol=/root
42 51 0:9 / /dev rw,nosuid shared:5 - devtmpfs devtmpfs rw,seclabel
125 51 0:37 /var /var rw,relatime shared:215 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=256,subvol=/var
82 125 0:37 /home /var/home rw,relatime shared:203 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=257,subvol=/home
120 51 253:2 / /boot rw,relatime shared:209 - ext4 /dev/vda2 rw,seclabel
220 120 253:1 / /boot/efi rw,relatime shared:221 - vfat /dev/vda1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=winnt,errors=remount-ro
"
            ),
        )
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition 3984380 0 100\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=(hd0,gpt2)/ostree/default-{b}/vmlinuz-{v} ostree=/ostree/boot.1/default/{b}/0 console=tty0 console=ttyS0,115200n8 root=UUID={root_uuid} rootflags=subvol=root rw bko.rollback=1\n"))
        .file("/proc/sys/kernel/osrelease", format!("{v}\n"))
        .file("/proc/sys/kernel/hostname", "kinoite44\n")
        .file("/etc/fstab", &fstab)
        .file("/etc/crypttab", "")
        .dir("/usr/lib/sysimage/rpm")
        .dir(&format!("/usr/lib/modules/{v}/kernel"))
        .file("/usr/lib/ostree/prepare-root.conf", "[composefs]\nenabled = yes\n[sysroot]\nreadonly = true\n")
        // The physical root.
        .file(&format!("{}/etc/fstab", dep(0)), &fstab)
        .file(&format!("{}/etc/fstab", dep(1)), &fstab)
        .file(&format!("{}/etc/bko-deployment", dep(1)), format!("deployment {c}.1\n"))
        .file(&format!("{}.origin", dep(0)), "[origin]\ncontainer-image-reference=ostree-unverified-registry:quay.io/fedora/fedora-kinoite:44\n")
        .file(&format!("{}.origin", dep(1)), "[origin]\ncontainer-image-reference=ostree-unverified-registry:quay.io/fedora/fedora-kinoite:44\n")
        .dir("/sysroot/ostree/deploy/default/var/tmp")
        .dir("/sysroot/ostree/deploy/default/backing")
        .file("/sysroot/ostree/repo/config", "[core]\nrepo_version=1\nmode=bare\n\n[remote \"default\"]\nurl=quay.io/fedora/fedora-kinoite@sha256:d78c9d54\ngpg-verify=false\n\n[sysroot]\nreadonly=true\nbootloader=none\n")
        .file("/sysroot/ostree/repo/objects/03/ce65e1429cd57bf8e169ef1eb52ede93040a1cc054cf160b1d1f8dafb5b3a2.file", "x")
        .symlink("/sysroot/ostree/boot.1", "boot.1.1")
        .symlink(&format!("/sysroot/ostree/boot.1.1/default/{b}/0"), &format!("../../../deploy/default/deploy/{c}.1"))
        .symlink(&format!("/sysroot/ostree/boot.1.1/default/{b}/1"), &format!("../../../deploy/default/deploy/{c}.0"))
        // /boot and the ESP.
        .symlink("/boot/boot", ".")
        .symlink("/boot/loader", "loader.1")
        .file("/boot/loader.1/entries/ostree-1.conf", bls(1, 1, ""))
        .file("/boot/loader.1/entries/ostree-2.conf", bls(2, 0, " bko.rollback=1"))
        .file(&format!("/boot/ostree/default-{b}/vmlinuz-{v}"), vec![0u8; 19])
        .file(&format!("/boot/ostree/default-{b}/initramfs-{v}.img"), vec![0u8; 24])
        .file(&format!("/boot/ostree/default-{b}/.vmlinuz-{v}.hmac"), "x")
        .file("/boot/bootupd-state.json", "{\"installed\":{\"EFI\":{}}}\n")
        .file("/boot/grub2/grub.cfg", "# Generated by bootupd\nset timeout=1\nsearch --no-floppy --set=root --fs-uuid 10111213-1415-1617-1819-1a1b1c1d1e1f\ninsmod blscfg\nblscfg\n")
        .file("/boot/grub2/grubenv", "# GRUB Environment Block\nboot_success=1\n######\n")
        .file("/boot/grub2/bootuuid.cfg", format!("set BOOT_UUID=\"{boot_uuid}\"\n"))
        .file("/boot/efi/EFI/fedora/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/fedora/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/fedora/grub.cfg", "search --no-floppy --root-dev-only --fs-uuid --set=dev 10111213-1415-1617-1819-1a1b1c1d1e1f\nset prefix=($dev)/grub2\nconfigfile $prefix/grub.cfg\n")
        .file("/boot/efi/EFI/fedora/bootuuid.cfg", format!("set BOOT_UUID=\"{boot_uuid}\"\n"))
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![1u8; 300]);
    t
}

/// What rpm, btrfs and bootc answer on kinoite44.  The btrfs tools are
/// asked at /sysroot, never at /etc (which comes first in mountinfo).
fn kinoite_runner() -> FakeRunner {
    let mut r = FakeRunner::default()
        .with(
            "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
            "grub2-efi-x64\t2.12-66.fc44\tx86_64\nshim-x64\t16.1-7\tx86_64\ngrub2-tools\t2.12-66.fc44\tx86_64\ndracut\t110-1.fc44\tx86_64\nbtrfs-progs\t6.17-1.fc44\tx86_64\nkernel-core\t7.3.3-200.fc44\tx86_64\nostree\t2026.4-1.fc44\tx86_64\nbootupd\t0.3.2-1.fc44\tx86_64\nefibootmgr\t18-11.fc44\tx86_64\n",
        )
        .with("btrfs subvolume list -a -p -u -q /sysroot", "ID 256 gen 113 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000256 path var\nID 257 gen 88 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000257 path home\nID 258 gen 113 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000258 path root\n")
        .with("btrfs subvolume list -a -r /sysroot", "")
        .with("btrfs subvolume get-default /sysroot", "ID 5 (FS_TREE)\n")
        .with(
            "bootc status --json",
            r#"{"apiVersion": "org.containers.bootc/v1", "kind": "BootcHost", "status": {"staged": null, "booted": {"image": {"image": {"image": "quay.io/fedora/fedora-kinoite:44", "transport": "registry"}, "version": "44.20261111.0", "imageDigest": "sha256:c5e91226b7c92214a5fff04ca2836504663bb8025792ad77c9c70b9c5ace3b19"}, "ostree": {"stateroot": "default", "deploySerial": 1}}}}"#,
        );
    for p in ["/sysroot", "/var", "/var/home"] {
        r = r
            .with(&format!("btrfs property get -t s {p}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {p}"), "");
    }
    r
}

#[test]
fn kinoite_ostree_guest() {
    let (c, b, kv) = (KINOITE_CSUM, KINOITE_BOOTCSUM, KINOITE_KERNEL);
    let v = run(&kinoite_ostree(), true, kinoite_runner());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(s(&v, &["os", "id"]), "fedora");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    // Storage: the composefs / isn't a layout mount; /etc and the stateroot
    // var are aliases of /sysroot; the backup tree is fstab's.
    let st = v.get("storage").unwrap();
    assert_eq!(s(st, &["physical_root"]), "/sysroot");
    let ms = arr(st, &["mounts"]);
    let targets: Vec<&str> = ms
        .iter()
        .map(|m| m.get("target").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(
        targets,
        vec![
            "/etc",
            "/sysroot",
            "/sysroot/ostree/deploy/default/var",
            "/var",
            "/var/home",
            "/boot",
            "/boot/efi"
        ]
    );
    let alias: Vec<Option<&str>> = ms
        .iter()
        .map(|m| m.get("alias_of").and_then(Value::as_str))
        .collect();
    assert_eq!(
        alias,
        vec![
            Some("/sysroot"),
            None,
            Some("/sysroot"),
            None,
            None,
            None,
            None
        ]
    );
    let src: Vec<(&str, &str, &str)> = arr(st, &["backup_sources"])
        .iter()
        .map(|x| {
            (
                x.get("path").and_then(Value::as_str).unwrap(),
                x.get("from").and_then(Value::as_str).unwrap(),
                x.get("device").and_then(Value::as_str).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        src,
        vec![
            ("/", "/sysroot", "vda3"),
            ("/boot", "/boot", "vda2"),
            ("/boot/efi", "/boot/efi", "vda1"),
            ("/home", "/var/home", "vda3"),
            ("/var", "/var", "vda3")
        ]
    );
    // Its paths are the mount points fstab gives, as load plans them.
    let mut fs: Vec<&str> = arr(st, &["fstab"])
        .iter()
        .map(|e| e.get("file").and_then(Value::as_str).unwrap())
        .collect();
    fs.sort();
    assert_eq!(src.iter().map(|x| x.0).collect::<Vec<_>>(), fs);
    assert_eq!(s(st, &["fstab", "0", "resolves_to"]), "vda3");
    // btrfs: subvolume root's properties from /sysroot (not the /etc bind),
    // and only the subvolumes' own mounts.
    let bt = st.at(&["btrfs", "0"]).unwrap();
    let msv: Vec<(&str, &str)> = arr(bt, &["mounted_subvolumes"])
        .iter()
        .map(|x| {
            (
                x.get("target").and_then(Value::as_str).unwrap(),
                x.get("subvol").and_then(Value::as_str).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        msv,
        vec![
            ("/sysroot", "/root"),
            ("/var", "/var"),
            ("/var/home", "/home")
        ]
    );
    for (i, path) in [(0, "var"), (1, "home"), (2, "root")] {
        assert_eq!(s(bt, &["subvolumes", &i.to_string(), "path"]), path);
        assert_eq!(
            s(bt, &["subvolumes", &i.to_string(), "properties", "ro"]),
            "false",
            "{path}"
        );
    }
    // Boot: GRUB through shim from Fedora's packages, bootupd's grub.cfg.
    let bo = v.get("boot").unwrap();
    assert_eq!(s(bo, &["loader", "name"]), "grub");
    assert_eq!(bo.at(&["loader", "via_shim"]), Some(&Value::Bool(true)));
    assert_eq!(s(bo, &["loader", "package"]), "grub2-efi-x64");
    assert_eq!(s(bo, &["loader", "shim_package"]), "shim-x64");
    assert_eq!(s(bo, &["grub", "dir"]), "/boot/grub2");
    assert!(
        bo.get("systemd_boot").unwrap().is_null(),
        "{}",
        bo.get("systemd_boot").unwrap().compact()
    );
    assert_eq!(s(bo, &["initramfs", "generator"]), "prebuilt");
    let k = arr(bo, &["kernels", "installed"]);
    assert_eq!(k.len(), 1);
    assert_eq!(s(&k[0], &["version"]), kv);
    assert_eq!(s(&k[0], &["dir"]), format!("/boot/ostree/default-{b}"));
    assert_eq!(k[0].get("running"), Some(&Value::Bool(true)));
    assert_eq!(u(&k[0], &["initrd_bytes"]), 24);
    assert_eq!(s(bo, &["packages", "grub2-efi-x64"]), "2.12-66.fc44");
    // boot.ostree.
    let o = bo.get("ostree").unwrap();
    assert_eq!(o.get("booted"), Some(&Value::Bool(true)));
    assert_eq!(s(o, &["karg"]), format!("/ostree/boot.1/default/{b}/0"));
    assert_eq!(s(o, &["physical_root"]), "/sysroot");
    assert_eq!(s(o, &["stateroot"]), "default");
    assert_eq!(
        s(o, &["booted_deployment"]),
        format!("/ostree/deploy/default/deploy/{c}.1")
    );
    let d = arr(o, &["deployments"]);
    assert_eq!(d.len(), 2);
    assert_eq!(
        (u(&d[0], &["serial"]), d[0].get("booted")),
        (0, Some(&Value::Bool(false)))
    );
    assert_eq!(
        (u(&d[1], &["serial"]), d[1].get("booted")),
        (1, Some(&Value::Bool(true)))
    );
    assert_eq!(s(&d[1], &["checksum"]), c);
    assert_eq!(
        s(&d[1], &["origin"]),
        "ostree-unverified-registry:quay.io/fedora/fedora-kinoite:44"
    );
    assert_eq!(d[0].get("has_etc"), Some(&Value::Bool(true)));
    let e = arr(o, &["entries"]);
    assert_eq!(
        (
            s(&e[0], &["file"]),
            s(&e[0], &["version"]),
            s(&e[0], &["deployment"])
        ),
        (
            "ostree-1.conf",
            "1",
            format!("/ostree/deploy/default/deploy/{c}.0").as_str()
        )
    );
    assert_eq!(
        (
            s(&e[1], &["file"]),
            s(&e[1], &["version"]),
            s(&e[1], &["deployment"])
        ),
        (
            "ostree-2.conf",
            "2",
            format!("/ostree/deploy/default/deploy/{c}.1").as_str()
        )
    );
    assert!(s(&e[1], &["options"]).ends_with(" rw bko.rollback=1"));
    assert_eq!(
        s(&e[1], &["linux"]),
        format!("/ostree/default-{b}/vmlinuz-{kv}")
    );
    assert_eq!(s(o, &["boot_loader"]), "loader.1");
    assert_eq!(s(o, &["boot_links", "boot.1"]), "boot.1.1");
    assert_eq!(s(o, &["prepare_root", "composefs"]), "yes");
    assert_eq!(s(o, &["prepare_root", "readonly"]), "true");
    assert_eq!(
        s(o, &["prepare_root", "files", "0"]),
        "/usr/lib/ostree/prepare-root.conf"
    );
    assert_eq!(s(o, &["repo", "mode"]), "bare");
    assert_eq!(s(o, &["repo", "sysroot_readonly"]), "true");
    assert_eq!(s(o, &["repo", "sysroot_bootloader"]), "none");
    assert!(o.at(&["repo", "ex_fsverity"]).unwrap().is_null());
    assert_eq!(o.get("bootupd_state"), Some(&Value::Bool(true)));
    assert_eq!(s(o, &["grubenv", "boot_success"]), "1");
    assert!(o.at(&["grubenv", "boot_counter"]).unwrap().is_null());
    assert_eq!(
        s(o, &["image", "image"]),
        "quay.io/fedora/fedora-kinoite:44"
    );
    assert_eq!(
        s(o, &["image", "digest"]),
        "sha256:c5e91226b7c92214a5fff04ca2836504663bb8025792ad77c9c70b9c5ace3b19"
    );
}

/// The same tree as Bazzite names itself, and with composefs left to
/// prepare-root.conf in /etc and fs-verity required by the repository:
/// what load's plan problems will read.  Without /run/ostree-booted it's
/// still told by its composefs `/` and its ostree= karg.
#[test]
fn bazzite_ostree_guest() {
    let t = kinoite_ostree();
    std::fs::remove_file(t.p("/run/ostree-booted")).unwrap();
    std::fs::remove_file(t.p("/usr/lib/os-release")).unwrap();
    t.file(
        "/usr/lib/os-release",
        "NAME=\"Bazzite\"\nID=bazzite\nID_LIKE=\"fedora\"\nVERSION_ID=44\nVARIANT_ID=bazzite\n",
    )
    .file(
        "/etc/ostree/prepare-root.conf",
        "[composefs]\nenabled = verity\n",
    )
    .file(
        "/sysroot/ostree/repo/config",
        "[core]\nmode=bare\n[ex-fsverity]\nrequired=true\n",
    );
    let v = run(&t, true, kinoite_runner());
    assert_eq!(s(&v, &["os", "id"]), "bazzite");
    let o = v.at(&["boot", "ostree"]).unwrap();
    assert_eq!(o.get("booted"), Some(&Value::Bool(false)));
    assert_eq!(s(o, &["prepare_root", "composefs"]), "verity");
    // /etc's file replaces /usr/lib's whole: its readonly = true is gone.
    assert!(o.at(&["prepare_root", "readonly"]).unwrap().is_null());
    assert_eq!(arr(o, &["prepare_root", "files"]).len(), 2);
    assert_eq!(s(o, &["repo", "ex_fsverity", "required"]), "true");
    assert!(o.at(&["repo", "sysroot_bootloader"]).unwrap().is_null());
    // Without ostree's markers, the same tree is an ordinary system.
    std::fs::remove_file(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        "52 1 0:37 /root /sysroot ro - btrfs /dev/vda3 rw,subvolid=258,subvol=/root\n",
    )
    .file("/proc/cmdline", "root=UUID=x rw\n");
    let v = run(&t, true, kinoite_runner());
    assert!(v.at(&["boot", "ostree"]).is_none());
    assert_eq!(
        s(&v, &["storage", "backup_sources", "0", "path"]),
        "/sysroot"
    );
}

/// On ostree, a mount no fstab entry matched is said, not left for restore
/// to find: here fstab's `/` names a subvolume that isn't the one at
/// /sysroot (as when its UUID resolves to another btrfs member), and then
/// /etc/fstab can't be read at all.
#[test]
fn ostree_unmatched_fstab_warns() {
    let t = kinoite_ostree();
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    std::fs::remove_file(t.p("/etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        fstab
            .replace(" / btrfs subvol=root,", " / btrfs subvol=root2,")
            .replace(" /home btrfs subvol=home,", " /home btrfs subvol=home2,"),
    );
    let v = run(&t, true, kinoite_runner());
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(w[0].starts_with("ostree: no running mount matched these fstab entries by device and subvol=: / (UUID=b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf -> vda3), /home (UUID="), "{}", w[0]);
    assert!(
        w[1].starts_with(
            "ostree: no running mount matched fstab's `/`, so backup_sources has no `/`"
        ),
        "{}",
        w[1]
    );
    let st = v.get("storage").unwrap();
    assert!(st.get("physical_root").unwrap().is_null());
    let paths: Vec<&str> = arr(st, &["backup_sources"])
        .iter()
        .map(|x| x.get("path").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(
        paths,
        vec!["/boot", "/boot/efi", "/sysroot", "/var", "/var/home"]
    );
    // boot.ostree still reads the physical root at /sysroot.
    assert_eq!(s(&v, &["boot", "ostree", "physical_root"]), "/sysroot");
    assert_eq!(arr(&v, &["boot", "ostree", "deployments"]).len(), 2);
    // No fstab: only the missing `/` is said.
    std::fs::remove_file(t.p("/etc/fstab")).unwrap();
    let v = run(&t, true, kinoite_runner());
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert_eq!(
        w,
        vec![
            "ostree: /etc/fstab could not be read, so backup_sources has no `/`, storage.physical_root is null and boot.ostree read /sysroot"
        ]
    );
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

const GENTOO_KV: &str = "6.18.63-gentoo-dist-bin";
const GENTOO_ESP: &str = "4e5f6a7b-1111-4222-8333-944455556666";

/// The Thinkpad's Gentoo in small, as the gentoo guest copies it: UEFI,
/// GPT with a 1 GiB ESP at /efi (here 35 MiB), a swap partition and an LVM
/// PV holding vg0 (root ext4, home XFS); `OpenRC`, merged /usr, Portage's
/// database, gentoo-kernel-bin installed by installkernel[dracut,grub]
/// (its install.conf, the .old copies `emerge --config` left), GRUB as
/// `gentoo` from NVRAM.
fn gentoo_thinkpad() -> Tree {
    use crate::efi::GLOBAL;
    const LVM_PV: &str = "e6d6d379-f507-44c2-a23c-238f2a3df928";
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-gentoo");
    let k = GENTOO_KV;
    let mut img = vec![0u8; 48 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000eeee",
            parts: vec![
                (ESP, GENTOO_ESP, 2048, 73727, 0, ""),
                (
                    SWAP,
                    "4e5f6a7b-1111-4222-8333-944455557777",
                    73728,
                    81919,
                    0,
                    "",
                ),
                (
                    LVM_PV,
                    "4e5f6a7b-1111-4222-8333-944455558888",
                    81920,
                    90111,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1234_abcd, ""));
    put(&mut img, 73728, &misc::sample::swap(1024, ""));
    let meta = lvm::sample::METADATA
        .replace("swap_1 {", "home {")
        .replace("sw4p00-", "h0me00-")
        .replace("\"debian\"", "\"thinkpad\"");
    put(&mut img, 81920, &lvm::sample::pv_with(512, 1 << 20, &meta));
    let vgid = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";
    let root_uuid = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let home_uuid = "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf";
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 71680, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 73728, 8192, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, 81920, 8192, &img)
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-1", "")
        .disk("dm-0", "253:0", &ext::sample::image(0x4 | 0x8 | 0x10 | 0x20, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x2 | 0x400, ""), 512)
        .file("/sys/block/dm-0/dm/name", "vg0-root\n")
        .file("/sys/block/dm-0/dm/uuid", format!("LVM-{vgid}r00t00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
        .disk("dm-1", "253:1", &crate::probe::xfs::sample::image(""), 512)
        .file("/sys/block/dm-1/dm/name", "vg0-home\n")
        .file("/sys/block/dm-1/dm/uuid", format!("LVM-{vgid}h0me00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-1/slaves/nvme0n1p3", "")
        .symlink("/dev/mapper/vg0-root", "../dm-0")
        .symlink("/dev/mapper/vg0-home", "../dm-1")
        .symlink(&format!("/dev/disk/by-partuuid/{GENTOO_ESP}"), "../../nvme0n1p1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001"), efi_load_option("gentoo", 1, 2048, 71680, GENTOO_ESP, "\\EFI\\gentoo\\grubx64.efi"))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            "26 1 253:0 / / rw,noatime shared:1 - ext4 /dev/mapper/vg0-root rw\n27 26 259:1 / /efi rw,relatime shared:2 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077\n28 26 253:1 / /home rw,noatime shared:3 - xfs /dev/mapper/vg0-home rw,attr2,inode64\n",
        )
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/nvme0n1p2                          partition\t4096\t\t0\t\t-2\n")
        .file(
            "/etc/fstab",
            format!("UUID={root_uuid}  /      ext4  defaults,noatime  0 1\nUUID={home_uuid}  /home  xfs   defaults,noatime  0 2\nUUID=1234-ABCD  /efi   vfat  umask=0077        0 2\nUUID={swap_uuid}  none   swap  sw                0 0\n"),
        )
        .file("/etc/os-release", "NAME='Gentoo'\nID='gentoo'\nPRETTY_NAME='Gentoo Linux'\nVERSION='2.18'\nVERSION_ID='2.18'\nHOME_URL='https://www.gentoo.org/'\n")
        .file("/etc/gentoo-release", "Gentoo Base System release 2.18\n")
        .symlink("/lib", "usr/lib")
        .file("/usr/lib/kernel/install.conf", "# This file is managed by sys-kernel/installkernel\nlayout=grub\ninitrd_generator=dracut\nuki_generator=none\n")
        .dir("/etc/kernel/postinst.d")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initramfs-{k}.img"), "i")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file(&format!("/boot/vmlinuz-{k}.old"), "k")
        .file(&format!("/boot/initramfs-{k}.img.old"), "i")
        .file(&format!("/boot/config-{k}.old"), "")
        .file(&format!("/boot/System.map-{k}.old"), "")
        .file("/boot/amd-uc.img", "u")
        .file("/boot/intel-uc.img", "u")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("insmod part_gpt\ninsmod lvm\ninsmod ext2\nmenuentry 'Gentoo GNU/Linux' {{\n\tlinux\t/boot/vmlinuz-{k} root=UUID={root_uuid} ro\n\tinitrd\t/boot/intel-uc.img /boot/amd-uc.img /boot/initramfs-{k}.img\n}}\n"),
        )
        .file("/etc/default/grub", "GRUB_DISTRIBUTOR=\"Gentoo\"\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .symlink(&format!("/usr/lib/modules/{k}/vmlinuz"), &format!("../../../src/linux-{k}/arch/x86/boot/bzImage"))
        .file("/efi/EFI/gentoo/grubx64.efi", vec![2u8; 400])
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "thinkpad\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} root=UUID={root_uuid} ro\n"));
    gentoo_packages(
        &t,
        &[
            ("sys-boot", "grub-2.16-r1", "device-mapper fonts nls"),
            ("sys-boot", "grub-themes-gentoo-1.0-r2", ""),
            ("sys-boot", "efibootmgr-18-r2", ""),
            ("sys-kernel", "dracut-112", ""),
            (
                "sys-kernel",
                "gentoo-kernel-bin-6.18.63",
                "abi_x86_64 amd64 elibc_glibc initramfs kernel_linux",
            ),
            ("sys-kernel", "installkernel-70-r1", "dracut grub"),
            ("sys-kernel", "linux-firmware-20261019", ""),
            ("sys-fs", "lvm2-2.03.39", "lvm"),
            ("sys-fs", "xfsprogs-7.2.1", ""),
            ("sys-fs", "e2fsprogs-1.47.4", ""),
            ("sys-fs", "dosfstools-4.2", ""),
            ("sys-apps", "systemd-utils-258.3", "udev"),
            ("media-fonts", "font-adobe-100dpi-1.0.4", ""),
            ("acct-group", "avahi-0-r3", ""),
            ("net-dns", "avahi-0.8-r10", ""),
        ],
    );
    // A merge under way isn't installed.
    t.file(
        "/var/db/pkg/sys-kernel/-MERGING-gentoo-kernel-bin-6.18.64/PF",
        "gentoo-kernel-bin-6.18.64\n",
    );
    t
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

/// The Thinkpad's Gentoo read back and planned: Portage's packages by bare
/// name, dracut from installkernel's install.conf, the .old copies apart
/// from the kernels; load remakes the initramfs by its installkernel name,
/// installs GRUB in /efi as `gentoo` and notes the .old copies.
#[test]
fn gentoo_thinkpad_guest() {
    let k = GENTOO_KV;
    let v = run(&gentoo_thinkpad(), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "gentoo");
    assert_eq!(s(&v, &["os", "version_id"]), "2.18");
    assert_eq!(s(&v, &["os", "pretty_name"]), "Gentoo Linux");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "packages", "grub"]), "2.16-r1");
    assert_eq!(s(&v, &["boot", "packages", "dracut"]), "112");
    assert_eq!(s(&v, &["boot", "packages", "gentoo-kernel-bin"]), "6.18.63");
    assert_eq!(s(&v, &["boot", "packages", "installkernel"]), "70-r1");
    assert_eq!(s(&v, &["boot", "packages", "lvm2"]), "2.03.39");
    assert_eq!(s(&v, &["boot", "packages", "systemd-utils"]), "258.3");
    assert!(v.at(&["boot", "packages", "grub-themes-gentoo"]).is_none());
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    // Not in detect_loader's UEFI list, as on Arch: harmless.
    assert!(l.get("package").unwrap().is_null());
    assert!(
        l.get("evidence")
            .unwrap()
            .compact()
            .contains("\\\\EFI\\\\gentoo\\\\grubx64.efi"),
        "{}",
        l.compact()
    );
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/efi");
    assert_eq!(s(&v, &["boot", "esps", "0", "device"]), "nvme0n1p1");
    let i = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(i, &["generator"]), "dracut");
    assert_eq!(
        s(i, &["installkernel", "conf"]),
        "/usr/lib/kernel/install.conf"
    );
    assert_eq!(s(i, &["installkernel", "layout"]), "grub");
    assert_eq!(s(i, &["installkernel", "uki_generator"]), "none");
    let ev: Vec<&str> = arr(i, &["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        ev,
        vec![
            "/usr/lib/kernel/install.conf says initrd_generator=dracut",
            "gentoo-kernel-bin-6.18.63 is built with USE=initramfs"
        ]
    );
    assert!(arr(i, &["lib_modules_initrd"]).is_empty());
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(
        kernels.len(),
        1,
        "{}",
        v.at(&["boot", "kernels"]).unwrap().compact()
    );
    assert_eq!(s(&kernels[0], &["version"]), k);
    assert_eq!(u(&kernels[0], &["initrd_bytes"]), 1);
    assert_eq!(
        kernels[0].get("modules_installed"),
        Some(&Value::Bool(true))
    );
    let old: Vec<&str> = arr(&v, &["boot", "kernels", "old_copies"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        old,
        vec![
            format!("System.map-{k}.old"),
            format!("config-{k}.old"),
            format!("initramfs-{k}.img.old"),
            format!("vmlinuz-{k}.old")
        ]
    );
    let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
    assert_eq!(s(vg, &["name"]), "vg0");
    assert_eq!(s(vg, &["logical_volumes", "1", "name"]), "home");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let plan = |v: Value| {
        let l = Layout::from_json(v).unwrap();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("nvme0n1".into(), "vda".into())],
                ..Mapping::default()
            },
        )
    };
    let b = plan(v.clone());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    // With the restored image's modules, resume, mode and owner
    // (DRACUT_ONE_IMAGE_KEEP_MODE).
    let dracut = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {} sh {k} /boot/initramfs-{k}.img\n",
            crate::load::shell_quote(commands::DRACUT_ONE_IMAGE_KEEP_MODE)
        ))
        .expect(&bt);
    // The image's mode and owner, read before dracut and put back after
    // (GF1: dracut's umask would leave it 0600).
    assert!(
        bt.contains("o=$(stat -c '\\''%a %u:%g'\\'' \"$i\")")
            && bt.contains("chown \"${o#* }\" \"$i\" && chmod \"${o%% *}\" \"$i\""),
        "{bt}"
    );
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/efi --bootloader-id=gentoo --no-nvram\n").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vda --part 1 --label gentoo --loader '\\EFI\\gentoo\\grubx64.efi'\n").expect(&bt);
    assert!(dracut < install && install < cfg && cfg < nvram, "{bt}");
    assert!(
        !bt.contains("update-initramfs")
            && !bt.contains("update-grub")
            && !bt.contains("dracut --force --kver")
            && !bt.contains(".old"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n == &format!("Gentoo: installkernel's .old copies in /boot (System.map-{k}.old, config-{k}.old, initramfs-{k}.img.old, vmlinuz-{k}.old) came back as they were: grub-mkconfig lists them, and this stage doesn't remake them")), "{:?}", b.notes);
    let mnt: String = b
        .stage(Stage::Mount)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(mnt.contains("/mnt/bko-target/efi\n"), "{mnt}");

    // With a crypttab, the script that keeps its lines in the image too, and
    // whose warnings reach the terminal (docs/design/centos.md).
    assert_eq!(dracut_warns(&b), [false]);
    let mut tab = v.clone();
    set_at(&mut tab, &["storage", "crypttab"], crypttab_swap());
    let tab = plan(tab);
    assert_eq!(dracut_warns(&tab), [true]);
    assert_eq!(
        tab.stage(Stage::Boot)
            .iter()
            .map(commands::Cmd::shell)
            .collect::<String>(),
        bt.replace(
            &crate::load::shell_quote(commands::DRACUT_ONE_IMAGE_KEEP_MODE),
            &crate::load::shell_quote(commands::DRACUT_ONE_IMAGE_KEEP_MODE_TAB)
        )
    );

    // Each refusal names what it refuses.
    let with = |path: &[&str], val: Value| {
        let mut w = v.clone();
        set_at(&mut w, path, val);
        plan(w).problems
    };
    let p = with(&["boot", "initramfs", "generator"], "genkernel".into());
    assert_eq!(
        p,
        vec!["Gentoo: the initramfs is genkernel's; bko-holt load remakes only dracut's (or none)"]
    );
    // ugrd is remade (scenarios/ugrd.rs), by the ugrd installed: here none is.
    assert!(with(&["boot", "initramfs", "generator"], "ugrd".into())[0].contains("sys-kernel/ugrd isn't installed"));
    assert!(
        with(&["boot", "initramfs", "generator"], "mkinitcpio".into())[0]
            .contains("initramfs generator mkinitcpio isn't one")
    );
    let p = with(
        &["boot", "initramfs", "installkernel", "uki_generator"],
        "ukify".into(),
    );
    assert_eq!(
        p,
        vec![
            "Gentoo: /usr/lib/kernel/install.conf says uki_generator=ukify; bko-holt load doesn't make unified kernel images"
        ]
    );
    let p = with(
        &["boot", "initramfs", "installkernel", "layout"],
        "bls".into(),
    );
    // bls on GRUB: systemd-boot's layout (scenarios/gentoo_bls.rs) with
    // another loader.
    assert!(p.len() == 1 && p[0].contains("layout=bls with boot loader grub: bko-holt load supports that layout only with systemd-boot"), "{p:?}");
    let p = with(
        &["boot", "initramfs", "installkernel", "layout"],
        "efistub".into(),
    );
    assert!(p.len() == 1 && p[0].contains("says layout=efistub; bko-holt load supports only installkernel's grub and compat layouts"), "{p:?}");
    assert!(
        with(
            &["boot", "initramfs", "installkernel", "layout"],
            "compat".into()
        )
        .is_empty()
    );
    assert!(
        with(
            &["boot", "initramfs", "installkernel", "layout"],
            Value::Null
        )[0]
        .contains("names no layout")
    );
    let p = with(&["boot", "initramfs", "lib_modules_initrd"], vec![k].into());
    assert_eq!(
        p,
        vec![format!(
            "Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, where bko-holt load doesn't make one"
        )]
    );
    let p = with(&["boot", "loader", "via_shim"], true.into());
    assert!(
        p.len() == 1 && p[0].starts_with("Gentoo through shim (Secure Boot, grub)"),
        "{p:?}"
    );
    // none: nothing made, said.
    let mut w = v.clone();
    set_at(&mut w, &["boot", "initramfs", "generator"], "none".into());
    let b = plan(w);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(!bt.contains("dracut"), "{bt}");
    // The kernel still has its image in /boot: the note says so (GF1),
    // not that it boots without one.
    assert!(
        b.notes.iter().any(|n| n == &format!("Gentoo: installkernel's initrd_generator=none, but /boot still has an initramfs for {k}: nothing is made, and the restored images stay as they were (grub-mkconfig still lists them)")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("boot without one")),
        "{:?}",
        b.notes
    );
    // With no image in /boot, they boot without one.
    let (_, b) = gentoo_plan(|t| {
        t.file(
            "/usr/lib/kernel/install.conf",
            "layout=grub\ninitrd_generator=none\nuki_generator=none\n",
        );
        for f in [
            format!("/boot/initramfs-{k}.img"),
            format!("/boot/initramfs-{k}.img.old"),
        ] {
            std::fs::remove_file(t.p(&f)).unwrap();
        }
    });
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Gentoo: no initramfs generator") && n.ends_with("the kernels boot without one, as on the source")),
        "{:?}",
        b.notes
    );
}

/// Gentoo's plan for a Thinkpad tree changed by `change`, and its dump.
fn gentoo_plan(change: impl Fn(&Tree)) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let t = gentoo_thinkpad();
    change(&t);
    let v = run(&t, true, FakeRunner::default());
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
                pairs: vec![("nvme0n1".into(), "vda".into())],
                ..Mapping::default()
            },
        ),
    )
}

const GENTOO_BTRFS_KV: &str = "6.18.65-gentoo-dist-bin";
const GENTOO_BTRFS_ESP: &str = "4e5f6a7b-2222-4222-8333-944455556666";
/// The btrfs (`btrfs::sample::image`'s UUID).
const GENTOO_BTRFS_ROOT: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";

/// The A100's OpenRC Gentoo on btrfs in small (gentoo-finish.md GF2; run
/// `gentoo-2.18-20261201-140722`, `gentoo-bootstrap.sh --init openrc
/// --layout btrfs`, gentoo.sh's `efi-btrfs`): UEFI, GPT with the ESP at
/// /efi, a swap partition and one btrfs whose subvolume @ is / (/boot in
/// it, no /boot of its own) and @home /home, `defaults,noatime`, no
/// compression; gentoo-kernel-bin by installkernel[dracut,grub], whose
/// grub-mkconfig names the kernel /@/boot/... with rootflags=subvol=@;
/// lvm2 only for GRUB's device-mapper (no lvm service), btrfs-progs; GRUB
/// as `gentoo` from NVRAM.
fn gentoo_btrfs() -> Tree {
    use crate::efi::GLOBAL;
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-gentoo-btrfs");
    let k = GENTOO_BTRFS_KV;
    let root = GENTOO_BTRFS_ROOT;
    let mut img = vec![0u8; 112 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000ffff",
            parts: vec![
                (ESP, GENTOO_BTRFS_ESP, 2048, 73727, 0, ""),
                (
                    SWAP,
                    "4e5f6a7b-2222-4222-8333-944455557777",
                    73728,
                    81919,
                    0,
                    "",
                ),
                (
                    LINUX,
                    "4e5f6a7b-2222-4222-8333-944455558888",
                    81920,
                    204_766,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x5678_abcd, ""));
    put(&mut img, 73728, &misc::sample::swap(1024, ""));
    put(
        &mut img,
        81920,
        &btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    let opts = "rw,noatime,ssd,discard=async,space_cache=v2";
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 71680, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 73728, 8192, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, 81920, 122_847, &img)
        .symlink(&format!("/dev/disk/by-partuuid/{GENTOO_BTRFS_ESP}"), "../../nvme0n1p1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001"), efi_load_option("gentoo", 1, 2048, 71680, GENTOO_BTRFS_ESP, "\\EFI\\gentoo\\grubx64.efi"))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            format!("26 1 0:25 /@ / {opts} shared:1 - btrfs /dev/nvme0n1p3 rw,ssd,discard=async,space_cache=v2,subvolid=256,subvol=/@\n27 26 0:25 /@home /home {opts} shared:2 - btrfs /dev/nvme0n1p3 rw,ssd,discard=async,space_cache=v2,subvolid=257,subvol=/@home\n28 26 259:1 / /efi rw,relatime shared:3 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077\n"),
        )
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/nvme0n1p2                          partition\t4096\t\t0\t\t-2\n")
        .file(
            "/etc/fstab",
            format!("UUID={root}  /      btrfs  defaults,noatime,subvol=@      0 0\nUUID={root}  /home  btrfs  defaults,noatime,subvol=@home  0 0\nUUID=5678-ABCD  /efi   vfat  umask=0077        0 2\nUUID={swap_uuid}  none   swap  sw                0 0\n"),
        )
        .file("/etc/os-release", "NAME='Gentoo'\nID='gentoo'\nPRETTY_NAME='Gentoo Linux'\nVERSION='2.18'\nVERSION_ID='2.18'\nHOME_URL='https://www.gentoo.org/'\n")
        .file("/etc/gentoo-release", "Gentoo Base System release 2.18\n")
        .symlink("/lib", "usr/lib")
        .symlink("/bin", "usr/bin")
        .file("/usr/lib/kernel/install.conf", "# This file is managed by sys-kernel/installkernel\nlayout=grub\ninitrd_generator=dracut\nuki_generator=none\n")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initramfs-{k}.img"), "i")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/grub/x86_64-efi/btrfs.mod", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("insmod part_gpt\ninsmod btrfs\nsearch --no-floppy --fs-uuid --set=root {root}\nmenuentry 'Gentoo GNU/Linux' {{\n\tlinux\t/@/boot/vmlinuz-{k} root=UUID={root} ro rootflags=subvol=@ \n\tinitrd\t/@/boot/initramfs-{k}.img\n}}\n"),
        )
        .file("/etc/default/grub", "GRUB_DISTRIBUTOR=\"Gentoo\"\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel/fs/btrfs"))
        .file("/efi/EFI/gentoo/grubx64.efi", vec![2u8; 400])
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "thinkpad\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/@/boot/vmlinuz-{k} root=UUID={root} ro rootflags=subvol=@\n"));
    gentoo_packages(
        &t,
        &[
            ("sys-boot", "grub-2.16-r2", "device-mapper fonts nls"),
            ("sys-boot", "efibootmgr-18-r2", ""),
            ("sys-kernel", "dracut-112", ""),
            (
                "sys-kernel",
                "gentoo-kernel-bin-6.18.65",
                "abi_x86_64 amd64 elibc_glibc initramfs kernel_linux",
            ),
            ("sys-kernel", "installkernel-70-r1", "dracut grub"),
            ("sys-kernel", "linux-firmware-20261127", ""),
            ("sys-fs", "lvm2-2.03.39", ""),
            ("sys-fs", "btrfs-progs-6.17", ""),
            ("sys-fs", "e2fsprogs-1.47.4", ""),
            ("sys-fs", "dosfstools-4.2", ""),
            ("sys-apps", "systemd-utils-258.3", "udev"),
            ("sys-apps", "openrc-0.63", ""),
        ],
    );
    t
}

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

/// GF2: the A100's OpenRC Gentoo on btrfs, read back and planned.  The dump
/// has @ and @home, /boot inside @ (no mount of its own), rootflags=subvol=@
/// and dracut from installkernel.  The plan makes both subvolumes, mounts @
/// as the target's / and @home in it, and /efi; then, in the chroot over @,
/// remakes the initramfs by installkernel's name with the restored image's
/// kernel modules (btrfs among them; host-only dracut over a btrfs / takes
/// its `btrfs` module, gentoo.sh's root_module check), installs GRUB in /efi
/// as `gentoo`, and runs grub-mkconfig, which on @ names the kernel
/// /@/boot/... and puts rootflags=subvol=@ on its line (gentoo.sh checks
/// both after its own); then the NVRAM entry.  No LVM, no reformat rewrite
/// of rootflags, no defragment (no compression).
#[test]
fn gentoo_btrfs_subvolumes() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let k = GENTOO_BTRFS_KV;
    let root = GENTOO_BTRFS_ROOT;
    let v = run(&gentoo_btrfs(), true, gentoo_btrfs_runner());
    assert_eq!(s(&v, &["os", "id"]), "gentoo");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/efi");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    assert_eq!(s(&v, &["boot", "packages", "btrfs-progs"]), "6.17");
    // The last word of /proc/cmdline keeps its newline (shell_words splits
    // on blanks only); load trims the words it reads.
    assert_eq!(
        s(&v, &["boot", "cmdline", "storage", "rootflags"]).trim(),
        "subvol=@"
    );
    let subs: Vec<&str> = arr(&v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| s(x, &["path"]))
        .collect();
    assert_eq!(subs, vec!["<FS_TREE>/@", "<FS_TREE>/@home"]);
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(kernels.len(), 1);
    assert_eq!(s(&kernels[0], &["version"]), k);
    assert!(v.at(&["storage", "lvm", "volume_groups", "0"]).is_none());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "vda".into())],
            ..Mapping::default()
        },
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let sh = |st: Stage| -> String { b.stage(st).iter().map(commands::Cmd::shell).collect() };
    let (f, m, bt) = (sh(Stage::Format), sh(Stage::Mount), sh(Stage::Boot));
    let top = format!("{RUN_DIR}/btrfs/{root}");
    assert!(
        f.contains(&format!("btrfs subvolume create {top}/@\n"))
            && f.contains(&format!("btrfs subvolume create {top}/@home\n")),
        "{f}"
    );
    // @ is the target's /, /boot in it (no mount of its own), so the
    // chroot's grub-probe sees /boot at /@/boot on the btrfs.
    let at = m
        .find("mount -t btrfs -o noatime,subvol=@ /dev/vda3 /mnt/bko-target\n")
        .expect(&m);
    let efi = m
        .find("mount -t vfat -o umask=0077 /dev/vda1 /mnt/bko-target/efi\n")
        .expect(&m);
    let home = m
        .find("mount -t btrfs -o noatime,subvol=@home /dev/vda3 /mnt/bko-target/home\n")
        .expect(&m);
    assert!(at < efi && at < home, "{m}");
    assert!(!m.contains("/mnt/bko-target/boot"), "{m}");
    // The source's atime options on / before dracut, then dracut by
    // installkernel's name with the restored image's modules (btrfs's
    // among them) over the btrfs /, which host-only dracut gives its
    // `btrfs` module; GRUB into /efi; grub-mkconfig over @ (its /@/boot
    // paths and rootflags=subvol=@); the NVRAM entry.
    let remount = bt
        .find("mount -o remount,noatime /mnt/bko-target\n")
        .expect(&bt);
    let dracut = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {} sh {k} /boot/initramfs-{k}.img\n",
            crate::load::shell_quote(commands::DRACUT_ONE_IMAGE_KEEP_MODE)
        ))
        .expect(&bt);
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/efi --bootloader-id=gentoo --no-nvram\n").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vda --part 1 --label gentoo --loader '\\EFI\\gentoo\\grubx64.efi'\n").expect(&bt);
    assert!(
        remount < dracut && dracut < install && install < cfg && cfg < nvram,
        "{bt}"
    );
    assert_eq!(bt.matches(" dracut ").count(), 1, "{bt}");
    assert!(
        !bt.contains("defragment")
            && !bt.contains("vgchange")
            && !bt.contains("update-grub")
            && !bt.contains("/@/boot")
            && !bt.contains("rootflags=subvol"),
        "{bt}"
    );
    assert!(b.notes.is_empty(), "{:?}", b.notes);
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

/// One dracut command per kernel with an initramfs, in version order; a
/// kernel with an initramfs but no /lib/modules/K keeps its restored image,
/// with a note; only dracut with no initramfs at all is refused; an image
/// at /lib/modules/K/initrd (through merged /usr's /lib) is found and
/// refused.
#[test]
fn gentoo_dracut_per_kernel() {
    use crate::load::{Stage, commands::Cmd};
    let k = GENTOO_KV;
    let (k2, k3) = ("6.18.9-gentoo-dist-bin", "6.19.1-gentoo-dist-bin");
    let no_modules = |kv: &str| {
        format!(
            "Gentoo: kernel {kv} has no /lib/modules/{kv}, so dracut can't remake its initramfs; the restored one stays"
        )
    };
    let dracut = |b: &crate::load::commands::Built| {
        b.stage(Stage::Boot)
            .iter()
            .map(Cmd::shell)
            .collect::<String>()
            .lines()
            .filter(|l| l.contains(" dracut "))
            .map(|l| format!("{l}\n"))
            .collect::<Vec<_>>()
    };
    let line = |kv: &str| {
        format!(
            "chroot /mnt/bko-target sh -c {} sh {kv} /boot/initramfs-{kv}.img\n",
            crate::load::shell_quote(crate::load::commands::DRACUT_ONE_IMAGE_KEEP_MODE)
        )
    };

    // Three kernels: k2 and k with modules, k3 without.
    let (v, b) = gentoo_plan(|t| {
        t.file(&format!("/boot/vmlinuz-{k2}"), "k")
            .file(&format!("/boot/initramfs-{k2}.img"), "i")
            .dir(&format!("/usr/lib/modules/{k2}/kernel"));
        t.file(&format!("/boot/vmlinuz-{k3}"), "k")
            .file(&format!("/boot/initramfs-{k3}.img"), "i");
    });
    let kernels: Vec<String> = arr(&v, &["boot", "kernels", "installed"])
        .iter()
        .map(|x| s(x, &["version"]).to_string())
        .collect();
    assert_eq!(kernels, vec![k2, k, k3]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(dracut(&b), vec![line(k2), line(k)]);
    assert!(b.notes.contains(&no_modules(k3)), "{:?}", b.notes);

    // The only kernel has an initramfs but no modules: it keeps its image,
    // and that isn't a refusal.
    let (v, b) =
        gentoo_plan(|t| std::fs::remove_dir_all(t.p(&format!("/usr/lib/modules/{k}"))).unwrap());
    assert_eq!(
        arr(&v, &["boot", "kernels", "installed"])[0].get("modules_installed"),
        Some(&Value::Bool(false))
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(dracut(&b).is_empty());
    assert!(b.notes.contains(&no_modules(k)), "{:?}", b.notes);

    // install.conf says dracut, but no kernel has an initramfs.
    let (v, b) = gentoo_plan(|t| {
        for f in [
            format!("/boot/initramfs-{k}.img"),
            format!("/boot/initramfs-{k}.img.old"),
        ] {
            std::fs::remove_file(t.p(&f)).unwrap();
        }
    });
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    assert_eq!(
        b.problems,
        vec![
            "Gentoo: the initramfs generator is dracut, but no kernel in /boot has an initramfs to remake"
        ]
    );

    // systemd's kernel-install (installkernel[systemd], layout grub) names
    // the kernel kernel-K: the same kernel, its .old copy apart.
    let (v, b) = gentoo_plan(|t| {
        for (from, to) in [
            (format!("/boot/vmlinuz-{k}"), format!("/boot/kernel-{k}")),
            (
                format!("/boot/vmlinuz-{k}.old"),
                format!("/boot/kernel-{k}.old"),
            ),
        ] {
            std::fs::rename(t.p(&from), t.p(&to)).unwrap();
        }
    });
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(kernels.len(), 1);
    assert_eq!(u(&kernels[0], &["vmlinuz_bytes"]), 1);
    assert!(
        arr(&v, &["boot", "kernels", "old_copies"])
            .iter()
            .any(|x| x.as_str() == Some(format!("kernel-{k}.old").as_str()))
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(dracut(&b), vec![line(k)]);

    // /lib/modules/K/initrd, read through /lib -> usr/lib.
    let (v, b) = gentoo_plan(|t| {
        t.file(&format!("/usr/lib/modules/{k}/initrd"), "i");
    });
    let lmi: Vec<&str> = arr(&v, &["boot", "initramfs", "lib_modules_initrd"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(lmi, vec![k]);
    assert_eq!(
        b.problems,
        vec![format!(
            "Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, where bko-holt load doesn't make one"
        )]
    );
}

/// A Gentoo without installkernel's configuration: none when /boot has no
/// initramfs, genkernel when it's installed, else dracut; and a hand-built
/// kernel without an initramfs plans no initramfs step.
#[test]
fn gentoo_generator_without_installkernel() {
    let k = GENTOO_KV;
    let t = gentoo_thinkpad();
    std::fs::remove_file(t.p("/usr/lib/kernel/install.conf")).unwrap();
    let detect = |t: &Tree| {
        let v = run(t, true, FakeRunner::default());
        let i = v.at(&["boot", "initramfs"]).unwrap().clone();
        (
            s(&i, &["generator"]).to_string(),
            arr(&i, &["evidence"])
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect::<Vec<_>>(),
            i.get("installkernel").unwrap().is_null(),
            v,
        )
    };
    let (g, ev, no_ik, _) = detect(&t);
    assert_eq!(g, "dracut");
    assert!(no_ik);
    assert_eq!(
        ev[0],
        "no installkernel configuration (/etc/kernel/install.conf, /usr/lib/kernel/install.conf)"
    );
    assert_eq!(ev[1], "/boot has initramfs-* and genkernel isn't installed");
    // An install.conf that names no initrd_generator: the /boot rules
    // decide, and the file is kept as evidence.
    t.file("/usr/lib/kernel/install.conf", "layout=grub\n");
    let (g, ev, no_ik, v) = detect(&t);
    assert_eq!(g, "dracut");
    assert!(!no_ik);
    assert_eq!(
        s(&v, &["boot", "initramfs", "installkernel", "layout"]),
        "grub"
    );
    assert!(
        v.at(&["boot", "initramfs", "installkernel", "initrd_generator"])
            .unwrap()
            .is_null()
    );
    assert_eq!(
        ev[..2],
        [
            "/usr/lib/kernel/install.conf names no initrd_generator".to_string(),
            "/boot has initramfs-* and genkernel isn't installed".to_string()
        ]
    );
    std::fs::remove_file(t.p("/usr/lib/kernel/install.conf")).unwrap();
    t.file(
        "/var/db/pkg/sys-kernel/genkernel-4.3.17/PF",
        "genkernel-4.3.17\n",
    );
    assert_eq!(detect(&t).0, "genkernel");
    for f in [
        format!("/boot/initramfs-{k}.img"),
        format!("/boot/initramfs-{k}.img.old"),
    ] {
        std::fs::remove_file(t.p(&f)).unwrap();
    }
    std::fs::write(
        t.p("/var/db/pkg/sys-kernel/gentoo-kernel-bin-6.18.63/USE"),
        "abi_x86_64 amd64 elibc_glibc kernel_linux\n",
    )
    .unwrap();
    let (g, ev, _, v) = detect(&t);
    assert_eq!(g, "none");
    assert_eq!(
        ev[1..],
        [
            "/boot has no initramfs-*".to_string(),
            "gentoo-kernel-bin-6.18.63 is built without USE=initramfs".to_string()
        ]
    );
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "vda".into())],
            ..Mapping::default()
        },
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(
        !bt.contains("dracut") && !bt.contains("update-initramfs") && bt.contains("grub-install"),
        "{bt}"
    );
    // installkernel's install.conf in /etc wins over /usr/lib's.
    t.file(
        "/etc/kernel/install.conf",
        "layout=compat\ninitrd_generator=ugrd\nuki_generator=none\n",
    );
    let (g, ev, _, _) = detect(&t);
    assert_eq!(g, "ugrd");
    assert_eq!(ev[0], "/etc/kernel/install.conf says initrd_generator=ugrd");
}

/// GF1 (g): genkernel 3's leftovers in /boot (kernel-genkernel-ARCH-K,
/// initramfs-genkernel-ARCH-K, System.map-genkernel-ARCH-K) aren't a
/// kernel named genkernel-ARCH-K: the kernels and the plan are as without
/// them.
#[test]
fn gentoo_genkernel_leftovers_are_no_kernel() {
    let k = GENTOO_KV;
    let (v, b) = gentoo_plan(|t| {
        for f in ["kernel", "initramfs", "System.map"] {
            t.file(&format!("/boot/{f}-genkernel-x86_64-6.6.13-gentoo"), "g");
        }
    });
    let kernels: Vec<&str> = arr(&v, &["boot", "kernels", "installed"])
        .iter()
        .map(|x| s(x, &["version"]))
        .collect();
    assert_eq!(kernels, vec![k]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        !b.notes.iter().any(|n| n.contains("genkernel")),
        "{:?}",
        b.notes
    );
}

/// GF1 (f), D4: what Gentoo's support leaves out is said at plan time.
/// The dump's boot.gentoo has the packages' CHOST and whether /usr is
/// split; load refuses split-usr and a ZFS root, and notes a musl CHOST as
/// untested.  A merged-usr glibc Gentoo on ext4 gets none of them.
#[test]
fn gentoo_out_of_scope_at_plan_time() {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let none_of_them = |b: &commands::Built| {
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            !b.notes.iter().any(|n| n.contains("musl")),
            "{:?}",
            b.notes
        );
    };
    let (v, b) = gentoo_plan(|_| {});
    assert_eq!(s(&v, &["boot", "gentoo", "chost"]), "x86_64-pc-linux-gnu");
    assert_eq!(
        v.at(&["boot", "gentoo", "split_usr"]),
        Some(&Value::Bool(false))
    );
    none_of_them(&b);
    // Merged-usr's /bin -> usr/bin.
    let (v, b) = gentoo_plan(|t| {
        t.symlink("/bin", "usr/bin").dir("/usr/bin");
    });
    assert_eq!(
        v.at(&["boot", "gentoo", "split_usr"]),
        Some(&Value::Bool(false))
    );
    none_of_them(&b);
    // split-usr: /bin a directory of its own.
    let (v, b) = gentoo_plan(|t| {
        t.dir("/bin");
    });
    assert_eq!(
        v.at(&["boot", "gentoo", "split_usr"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        b.problems,
        vec![
            "Gentoo with split /usr (/bin isn't a link into /usr) isn't supported by bko-holt load: only merged-usr, the 23.0 profiles' layout"
        ]
    );
    // musl: a note, not a refusal.
    let (v, b) = gentoo_plan(|t| {
        for cat in std::fs::read_dir(t.p("/var/db/pkg")).unwrap() {
            for pf in std::fs::read_dir(cat.unwrap().path()).unwrap() {
                let c = pf.unwrap().path().join("CHOST");
                if c.exists() {
                    std::fs::write(c, "x86_64-gentoo-linux-musl\n").unwrap();
                }
            }
        }
    });
    assert_eq!(
        s(&v, &["boot", "gentoo", "chost"]),
        "x86_64-gentoo-linux-musl"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.contains(
            &"Gentoo on musl (CHOST x86_64-gentoo-linux-musl): untested; bko-holt load plans it as it plans a glibc Gentoo".to_string()
        ),
        "{:?}",
        b.notes
    );
    // A ZFS root.
    let (v, _) = gentoo_plan(|_| {});
    let j = v.compact();
    let root = "\"target\":\"/\",\"source\":\"/dev/mapper/vg0-root\",\"fstype\":\"ext4\"";
    assert!(j.contains(root), "{j}");
    let z = crate::json::parse(&j.replacen(
        root,
        "\"target\":\"/\",\"source\":\"rpool/ROOT/gentoo\",\"fstype\":\"zfs\"",
        1,
    ))
    .unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &Layout::from_json(z).unwrap(),
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "vda".into())],
            ..Mapping::default()
        },
    );
    assert!(
        b.problems.contains(
            &"Gentoo on a ZFS root isn't supported by bko-holt load (its plan would be dracut and the generic ZFS path, which no Gentoo has been tested on)".to_string()
        ),
        "{:?}",
        b.problems
    );
}

/// GF1 (c), D3: a Gentoo whose firmware has Secure Boot on and that boots
/// without shim (the owner's own keys) is refused, as through shim is;
/// with Secure Boot off it plans.
#[test]
fn gentoo_secure_boot_own_keys_refused() {
    use crate::efi::GLOBAL;
    let sb = format!("/sys/firmware/efi/efivars/SecureBoot-{GLOBAL}");
    let (v, b) = gentoo_plan(|t| {
        t.file(&sb, [6u8, 0, 0, 0, 1]);
    });
    assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(true)));
    assert_eq!(
        v.at(&["boot", "loader", "via_shim"]),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        b.problems,
        vec![
            "Gentoo with Secure Boot on and no shim (grub signed with the owner's own keys, as sbctl or SECUREBOOT_SIGN_KEY do): bko-holt load would write an unsigned boot loader that the firmware won't start under Secure Boot, and doesn't support it"
        ]
    );
    let (v, b) = gentoo_plan(|_| {});
    assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(false)));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// GF1 (b): with no install.conf, initramfs images in /boot and no
/// genkernel, the generator is dracut only when dracut is installed;
/// without it, unknown, which load refuses by name instead of putting a
/// dracut image (or a failing dracut) in the place of another's.
#[test]
fn gentoo_generator_unknown_without_dracut() {
    let (v, b) = gentoo_plan(|t| {
        std::fs::remove_file(t.p("/usr/lib/kernel/install.conf")).unwrap();
    });
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    let ev = arr(&v, &["boot", "initramfs", "evidence"]);
    assert_eq!(ev[2].as_str(), Some("dracut is installed"));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (v, b) = gentoo_plan(|t| {
        std::fs::remove_file(t.p("/usr/lib/kernel/install.conf")).unwrap();
        std::fs::remove_dir_all(t.p("/var/db/pkg/sys-kernel/dracut-112")).unwrap();
    });
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "unknown");
    let ev: Vec<&str> = arr(&v, &["boot", "initramfs", "evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        ev[1..3],
        [
            "/boot has initramfs-* and genkernel isn't installed",
            "dracut isn't installed either"
        ]
    );
    assert_eq!(
        b.problems,
        vec![
            "Gentoo: /boot has initramfs images, but no installkernel install.conf names their generator and neither dracut nor genkernel is installed: bko-holt load can't tell what made them (a hand-made cpio, better-initramfs, ugrd without installkernel?) and remakes only dracut's (or none)"
        ]
    );
    let bt: String = b
        .stage(crate::load::Stage::Boot)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect();
    assert!(!bt.contains("dracut --force"), "{bt}");
}

const PIKA_KV: &str = "7.3.3-pikaos";
const PIKA_ESP: &str = "5a6b7c8d-1111-4222-8333-944455556666";
/// The root's XFS (`xfs::sample::image`'s UUID).
const PIKA_ROOT: &str = "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf";

/// `PikaOS` 4 as its installer (pikainstall) lays it out, in small (the ESP
/// is 512 MiB there, /boot 1 GiB): GPT with a vfat ESP "EFI" at /boot/efi,
/// an ext4 /boot "`PikaBoot`" on an XBOOTLDR partition with no loader
/// entries, / XFS "`PikaRoot`"; rEFInd in EFI/refind and at the fallback
/// path with its theme and ext4 driver, `refind_linux.conf` in /boot;
/// booster's images (and a dpkg backup) beside kernel-pika's kernel,
/// initramfs-tools installed too; rEFInd booted from its NVRAM entry.
fn pikaos() -> Tree {
    use crate::efi::GLOBAL;
    use crate::parttable::XBOOTLDR;
    let t = Tree::new("scn-pikaos");
    let k = PIKA_KV;
    let mut img = vec![0u8; 48 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "7a1c2c3d-0000-4000-8000-00000000eeee",
            parts: vec![
                (ESP, PIKA_ESP, 2048, 34815, 0, "ESP"),
                (
                    XBOOTLDR,
                    "5a6b7c8d-1111-4222-8333-944455557777",
                    34816,
                    67583,
                    0,
                    "boot",
                ),
                (
                    LINUX,
                    "5a6b7c8d-1111-4222-8333-944455558888",
                    67584,
                    96255,
                    0,
                    "root",
                ),
            ],
        },
    );
    put(
        &mut img,
        2048,
        &fat::sample::fat32(32768, 0x1234_abcd, "EFI"),
    );
    put(
        &mut img,
        34816,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "PikaBoot",
        ),
    );
    put(
        &mut img,
        67584,
        &crate::probe::xfs::sample::image("PikaRoot"),
    );
    let boot_uuid = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let refind = vec![3u8; 300];
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 32768, &img)
        .partition("vda", "vda2", "254:2", 2, 34816, 32768, &img)
        .partition("vda", "vda3", "254:3", 3, 67584, 28672, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{PIKA_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001"), efi_load_option("rEFInd Boot Manager", 1, 2048, 32768, PIKA_ESP, "\\EFI\\refind\\refind_x64.efi"))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            "26 1 254:3 / / rw,relatime shared:1 - xfs /dev/vda3 rw,attr2,inode64\n27 26 254:2 / /boot rw,relatime shared:2 - ext4 /dev/vda2 rw\n28 27 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n",
        )
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/zram0                              partition\t4096\t\t0\t\t100\n")
        .file("/etc/fstab", format!("UUID={PIKA_ROOT} / xfs defaults 0 1\nUUID={boot_uuid} /boot ext4 defaults 0 2\nUUID=1234-ABCD /boot/efi vfat umask=0077 0 2\n"))
        .file("/etc/os-release", "PRETTY_NAME=\"PikaOS 4\"\nNAME=\"PikaOS\"\nVERSION_ID=\"4\"\nVERSION=\"4\"\nVERSION_CODENAME=nest\nID=pika\nID_LIKE=debian\nDEBIAN_CODENAME=sid\n")
        .file("/etc/debian_version", "forky/sid\n")
        .symlink("/lib", "usr/lib")
        .file("/etc/booster.yaml", "# written by pikainstall\nvconsole: true\nextra_files: busybox\nenable_lvm: true\nmodules: usbhid,hid_generic\nmodules_force_load: usbhid,hid_generic\ncompression: lz4\nstrip: true\nenable_plymouth: true\n")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/booster.img-{k}"), "bi")
        .file(&format!("/boot/booster.img-{k}.dpkg-bak"), "old")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file(
            "/boot/refind_linux.conf",
            format!("\"Boot with standard options\"  \"nowatchdog rootflags=rw,relatime root=UUID={PIKA_ROOT} quiet splash ---\"\n\"Boot with logging\"          \"nowatchdog rootflags=rw,relatime root=UUID={PIKA_ROOT} ---\"\n\"Boot with safe graphics\"    \"nowatchdog rootflags=rw,relatime root=UUID={PIKA_ROOT} nomodeset ---\"\n"),
        )
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/boot/efi/EFI/refind/refind_x64.efi", &refind)
        .file("/boot/efi/EFI/refind/refind.conf", "timeout 5\ninclude refind-dark/refind-dark.conf\n")
        .file("/boot/efi/EFI/refind/drivers_x64/ext4_x64.efi", vec![4u8; 100])
        .file("/boot/efi/EFI/refind/refind-dark/refind-dark.conf", "banner refind-dark/background.png\n")
        .file("/boot/efi/EFI/BOOT/bootx64.efi", &refind)
        .file("/boot/efi/EFI/BOOT/refind.conf", "timeout 5\ninclude refind-dark/refind-dark.conf\n")
        .file("/boot/efi/EFI/BOOT/drivers_x64/ext4_x64.efi", vec![4u8; 100])
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "pika-pc\n")
        .file("/proc/cmdline", format!("initrd=\\booster.img-{k} nowatchdog rootflags=rw,relatime root=UUID={PIKA_ROOT} quiet splash ---\n"));
    let pkgs = [
        ("booster", "0.12.1-100pika1"),
        ("kernel-pika", "7.3.3-101pika1"),
        ("kernel-pika-runtime", "7.3.3-101pika1"),
        ("linux-image-7.3.3-pikaos", "7.3.3-101pika1"),
        ("linux-headers-7.3.3-pikaos", "7.3.3-101pika1"),
        ("refind", "0.14.2-100pika2"),
        ("pika-refind-theme", "1.0-100pika1"),
        ("refind-btrfs", "0.6.0-100pika1"),
        ("zram-tools", "0.3.5-1"),
        ("initramfs-tools", "0.148.3"),
        ("efibootmgr", "18-2"),
        ("xfsprogs", "6.17.0-1"),
        ("e2fsprogs", "1.47.3-1"),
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

/// `PikaOS`'s plan from a tree, the source disk vda going to vdb.
fn pikaos_plan(t: &Tree) -> (Value, crate::load::commands::Built) {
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

/// `PikaOS` read back and planned (docs/design/pikaos.md): booster over
/// initramfs-tools, with booster.yaml's keys; booster.img-K as K's image
/// and its .dpkg-bak apart; rEFInd from `BootCurrent`, and the XBOOTLDR /boot
/// not taken for systemd-boot's; `refind_linux.conf` recorded.  load remakes
/// booster's image for each kernel, installs no loader and runs neither
/// refind-install nor update-initramfs, and makes rEFInd's boot entry.
#[test]
fn pikaos_guest() {
    use crate::load::{Stage, commands::Cmd};
    let k = PIKA_KV;
    let (v, b) = pikaos_plan(&pikaos());
    assert_eq!(s(&v, &["os", "id"]), "pika");
    assert_eq!(s(&v, &["os", "pretty_name"]), "PikaOS 4");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    for (p, ver) in [
        ("booster", "0.12.1-100pika1"),
        ("kernel-pika", "7.3.3-101pika1"),
        ("kernel-pika-runtime", "7.3.3-101pika1"),
        ("pika-refind-theme", "1.0-100pika1"),
        ("refind-btrfs", "0.6.0-100pika1"),
        ("zram-tools", "0.3.5-1"),
        ("refind", "0.14.2-100pika2"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert!(
        v.at(&["boot", "packages", "linux-image-7.3.3-pikaos"])
            .is_none()
    );
    let i = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(i, &["generator"]), "booster");
    assert_eq!(
        i.get("booster").unwrap().compact(),
        r#"{"conf":"/etc/booster.yaml","universal":null,"enable_lvm":true,"modules":"usbhid,hid_generic","modules_force_load":"usbhid,hid_generic","compression":"lz4"}"#
    );
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(
        kernels.len(),
        1,
        "{}",
        v.at(&["boot", "kernels"]).unwrap().compact()
    );
    assert_eq!(s(&kernels[0], &["version"]), k);
    assert_eq!(u(&kernels[0], &["initrd_bytes"]), 2);
    assert_eq!(
        kernels[0].get("modules_installed"),
        Some(&Value::Bool(true))
    );
    let old: Vec<&str> = arr(&v, &["boot", "kernels", "old_copies"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(old, vec![format!("booster.img-{k}.dpkg-bak")]);
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "refind");
    assert_eq!(s(l, &["package"]), "refind");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    assert!(
        v.at(&["boot", "systemd_boot"]).unwrap().is_null(),
        "{}",
        v.at(&["boot", "systemd_boot"]).unwrap().compact()
    );
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/boot/efi");
    let rc = v.at(&["boot", "refind", "linux_conf"]).unwrap();
    assert_eq!(s(rc, &["path"]), "/boot/refind_linux.conf");
    let lines = arr(rc, &["lines"]);
    assert_eq!(lines.len(), 3);
    assert_eq!(s(&lines[0], &["title"]), "Boot with standard options");
    assert_eq!(
        s(&lines[0], &["options"]),
        format!("nowatchdog rootflags=rw,relatime root=UUID={PIKA_ROOT} quiet splash ---")
    );
    assert_eq!(s(&lines[2], &["title"]), "Boot with safe graphics");
    let labels: Vec<&str> = arr(&v, &["storage", "disks", "0", "partitions"])
        .iter()
        .map(|p| s(p, &["content", "label"]))
        .collect();
    assert_eq!(labels, vec!["EFI", "PikaBoot", "PikaRoot"]);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let booster: Vec<&str> = bt.lines().filter(|l| l.contains("booster build")).collect();
    assert_eq!(
        booster,
        vec![
            r#"chroot /mnt/bko-target sh -c 'n=0; for k in /lib/modules/*; do [ -d "$k/kernel" ] || continue; k=${k##*/}; booster build --force --kernel-version "$k" "/boot/booster.img-$k" || exit; n=$((n + 1)); done; [ "$n" -gt 0 ]'"#
        ],
        "{bt}"
    );
    assert!(
        !bt.contains("update-initramfs")
            && !bt.contains("refind-install")
            && !bt.contains("grub")
            && !bt.contains("bootctl"),
        "{bt}"
    );
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'rEFInd Boot Manager' --loader '\\EFI\\refind\\refind_x64.efi'\n").expect(&bt);
    assert!(bt.find("booster build").unwrap() < nvram, "{bt}");
    assert!(b.notes.iter().any(|n| n == "rEFInd: its EFI files, drivers, theme and refind.conf came back with the ESP, and refind_linux.conf with /boot; nothing to install"), "{:?}", b.notes);
    let mnt: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        mnt.find("/mnt/bko-target/boot\n").unwrap()
            < mnt.find("/mnt/bko-target/boot/efi\n").unwrap(),
        "{mnt}"
    );
}

/// `PikaOS` in "BOOTX64 mode" (or OVMF with blank variables): the firmware
/// booted the fallback path, which names no loader; the ESP's rEFInd files
/// say it's rEFInd.  The firmware's own entry is the one recreated.
#[test]
fn pikaos_fallback_boot() {
    use crate::efi::GLOBAL;
    use crate::load::{Stage, commands::Cmd};
    let t = pikaos();
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    std::fs::remove_file(t.p(&v_("Boot0001"))).unwrap();
    t.file(
        &v_("Boot0002"),
        efi_load_option(
            "UEFI Misc Device",
            1,
            2048,
            32768,
            PIKA_ESP,
            "\\EFI\\BOOT\\BOOTX64.EFI",
        ),
    )
    .file(&v_("BootOrder"), [7u8, 0, 0, 0, 2, 0])
    .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 2, 0]);
    let (v, b) = pikaos_plan(&t);
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "refind");
    let ev = l.get("evidence").unwrap().compact();
    assert!(
        ev.contains("that is the removable-media fallback path")
            && ev.contains("an ESP holds rEFInd's refind_x64.efi or refind.conf"),
        "{ev}"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("refind-install") && !bt.contains("refind_x64.efi"),
        "{bt}"
    );
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'UEFI Misc Device' --loader '\\EFI\\BOOT\\BOOTX64.EFI'\n"), "{bt}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("rEFInd: its EFI files")),
        "{:?}",
        b.notes
    );
    // Only the fallback copy (refind.conf beside bootx64.efi) is enough.
    for f in [
        "refind_x64.efi",
        "refind.conf",
        "drivers_x64/ext4_x64.efi",
        "refind-dark/refind-dark.conf",
    ] {
        std::fs::remove_file(t.p(&format!("/boot/efi/EFI/refind/{f}"))).unwrap();
    }
    let (v, _) = pikaos_plan(&t);
    assert_eq!(s(&v, &["boot", "loader", "name"]), "refind");
}

/// fstab mounts the ESP at /efi, but this boot didn't: said, since the dump
/// then has no ESP and a backup none of its files.
#[test]
fn unmounted_esp_warns() {
    let t = gentoo_thinkpad();
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    std::fs::write(
        t.p("/proc/self/mountinfo"),
        mi.lines()
            .filter(|l| !l.contains(" /efi "))
            .map(|l| format!("{l}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let v = run(&t, true, FakeRunner::default());
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        w,
        vec![
            "fstab mounts a vfat /efi (UUID=1234-ABCD), but nothing is mounted there: this dump has no ESP and a backup would have none of its files; mount /efi and dump again"
        ]
    );
    assert!(arr(&v, &["boot", "esps"]).is_empty());
    // A /boot/efi too; a vfat mounted elsewhere, or not vfat, isn't one.
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", " /boot/efi ")).unwrap();
    let v = run(&t, true, FakeRunner::default());
    assert!(
        arr(&v, &["warnings"])[0]
            .as_str()
            .unwrap()
            .starts_with("fstab mounts a vfat /boot/efi (UUID=1234-ABCD)")
    );
    // A vfat /boot (gentoo-systemd's ESP) too (GF1).
    std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", " /boot ")).unwrap();
    let v = run(&t, true, FakeRunner::default());
    assert!(
        arr(&v, &["warnings"])[0]
            .as_str()
            .unwrap()
            .starts_with("fstab mounts a vfat /boot (UUID=1234-ABCD), but nothing is mounted there")
    );
    std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", " /mnt/stick ")).unwrap();
    assert!(arr(&run(&t, true, FakeRunner::default()), &["warnings"]).is_empty());
}

/// GF1 (d): a Gentoo whose fstab names an ESP (/efi, /boot/efi or a vfat
/// /boot) that the dump doesn't have is refused, not planned with
/// grub-install's --efi-directory=/boot/efi; with no ESP in fstab either,
/// the fallback stays.
#[test]
fn gentoo_missing_esp_refused() {
    let unmount = |t: &Tree, fstab_at: &str| {
        let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        std::fs::write(
            t.p("/proc/self/mountinfo"),
            mi.lines()
                .filter(|l| !l.contains(" /efi "))
                .map(|l| format!("{l}\n"))
                .collect::<String>(),
        )
        .unwrap();
        let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
        std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", &format!(" {fstab_at} "))).unwrap();
    };
    for at in ["/efi", "/boot/efi", "/boot"] {
        let (v, b) = gentoo_plan(|t| unmount(t, at));
        assert!(arr(&v, &["boot", "esps"]).is_empty());
        assert_eq!(
            b.problems,
            vec![format!(
                "Gentoo: fstab mounts a vfat {at} (UUID=1234-ABCD), but the dump has no ESP (nothing was mounted there): the backup has none of its files, and grub-install would go to the wrong place; mount {at}, dump and back up again"
            )]
        );
    }
    // No ESP in fstab either: the plan falls back to /boot/efi, as before.
    let (_, b) = gentoo_plan(|t| unmount(t, "/mnt/stick"));
    assert!(
        !b.problems.iter().any(|p| p.contains("but the dump has no ESP")),
        "{:?}",
        b.problems
    );
}

const BIGLINUX_ESP: &str = "b16b16b1-0000-4000-8000-000000000001";

/// `BigLinux` as its Calamares installs it (docs/design/biglinux.md): UEFI,
/// GPT with a 35 MiB ESP at /boot/efi and a btrfs whose @ and @home are /
/// and /home, mounted noatime,compress-force=zstd; GRUB as `BigLinux` from
/// NVRAM (EFI/BigLinux/grubx64.efi, the fallback EFI/boot/bootx64.efi);
/// mkinitcpio with faster-mkinitcpio's one preset; Timeshift with two
/// snapshots of @ in the top level's timeshift-btrfs/snapshots.
fn biglinux() -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-biglinux");
    let mut img = vec![0u8; 96 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000b16b",
            parts: vec![
                (ESP, BIGLINUX_ESP, 2048, 73727, 0, ""),
                (
                    LINUX,
                    "b16b16b1-0000-4000-8000-000000000002",
                    73728,
                    196_574,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x0b16_0b16, ""));
    put(
        &mut img,
        73728,
        &btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let opts = "rw,noatime,compress-force=zstd:3,discard=async,space_cache=v2";
    let pkg = |n: &str, ver: &str| {
        (
            format!("/var/lib/pacman/local/{n}-{ver}/desc"),
            format!("%NAME%\n{n}\n\n%VERSION%\n{ver}\n\n%ARCH%\nx86_64\n"),
        )
    };
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 122_847, &img)
        .symlink(&format!("/dev/disk/by-partuuid/{BIGLINUX_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option("BigLinux", 1, 2048, 71680, BIGLINUX_ESP, "\\EFI\\BigLinux\\grubx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            format!("26 1 0:25 /@ / {opts} shared:1 - btrfs /dev/vda2 rw,subvolid=256,subvol=/@\n27 26 0:25 /@home /home {opts} shared:2 - btrfs /dev/vda2 rw,subvolid=257,subvol=/@home\n28 26 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n"),
        )
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition 3984380 0 100\n")
        .file(
            "/etc/fstab",
            format!("UUID={root_uuid} / btrfs subvol=/@,defaults,noatime,compress-force=zstd,discard=async 0 0\nUUID={root_uuid} /home btrfs subvol=/@home,defaults,noatime,compress-force=zstd,discard=async 0 0\nUUID=0B16-0B16 /boot/efi vfat defaults,umask=0077 0 2\n"),
        )
        .file("/etc/os-release", "NAME=\"BigLinux based on Manjaro Linux\"\nPRETTY_NAME=\"BigLinux based on Manjaro Linux\"\nID=\"biglinux\"\nID_LIKE=arch\nBUILD_ID=rolling\n")
        .file("/etc/mkinitcpio.conf", "HOOKS=\"base systemd autodetect kms modconf plymouth block filesystems fsck\"\nCOMPRESSION=\"zstd\"\n")
        .file("/etc/mkinitcpio.d/linux618.preset", "ALL_kver=\"/boot/vmlinuz-6.18-x86_64\"\nPRESETS=('default')\ndefault_image=\"/boot/initramfs-6.18-x86_64.img\"\n")
        .file("/etc/default/grub", "GRUB_DISTRIBUTOR=\"BigLinux\"\nGRUB_DEFAULT=saved\nGRUB_DISABLE_OS_PROBER=false\n")
        .file("/etc/timeshift/timeshift.json", "{\"btrfs_mode\": \"true\", \"schedule_daily\": \"true\", \"btrfs_use_qgroup\": \"false\"}\n")
        .file("/boot/vmlinuz-6.18-x86_64", "k")
        .file("/boot/initramfs-6.18-x86_64.img", "i")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/grub/grub.cfg", format!("insmod part_gpt\ninsmod btrfs\nmenuentry 'BigLinux' {{\n\tlinux\t/@/boot/vmlinuz-6.18-x86_64 root=UUID={root_uuid} rw rootflags=subvol=@\n\tinitrd\t/@/boot/initramfs-6.18-x86_64.img\n}}\n"))
        .file("/boot/efi/EFI/BigLinux/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/boot/bootx64.efi", vec![2u8; 400])
        .dir("/usr/share/grub/themes/biglinux")
        .dir("/usr/lib/modules/6.18.49-1-MANJARO/kernel")
        .file("/proc/sys/kernel/osrelease", "6.18.49-1-MANJARO\n")
        .file("/proc/sys/kernel/hostname", "bigpc\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/@/boot/vmlinuz-6.18-x86_64 root=UUID={root_uuid} rw rootflags=subvol=@ quiet splash\n"));
    for (n, ver) in [
        ("grub", "2:2.14-1"),
        ("install-grub", "2.14-1"),
        ("update-grub", "2:2.14-1"),
        ("grub-btrfs", "4.14-1"),
        ("timeshift", "25.12-1"),
        ("grub-btrfs-timeshift", "1.0-1"),
        ("mkinitcpio", "41-1"),
        ("faster-mkinitcpio", "1.0-1"),
        ("plymouth", "24.004.60-12"),
        ("linux618", "6.18.49-1"),
        ("btrfs-progs", "6.17-1"),
        ("dosfstools", "4.2-5"),
        ("efibootmgr", "18-3"),
        ("biglinux-keyring", "2026.10-1"),
    ] {
        let (path, desc) = pkg(n, ver);
        t.file(&path, desc);
    }
    t
}

/// What btrfs answers on `BigLinux`: @ and @home, and two Timeshift snapshots
/// of @ (parent @), mounted nowhere.
fn biglinux_runner() -> FakeRunner {
    let u = |n: u32| format!("6c8a1b2c-0000-4000-8000-000000000{n}");
    FakeRunner::default()
        .with(
            "btrfs subvolume list -a -p -u -q /",
            &format!(
                "ID 256 gen 900 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/@\nID 257 gen 880 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/@home\nID 258 gen 610 parent 5 top level 5 parent_uuid {} uuid {} path <FS_TREE>/timeshift-btrfs/snapshots/2026-11-14_10-00-01/@\nID 259 gen 870 parent 5 top level 5 parent_uuid {} uuid {} path <FS_TREE>/timeshift-btrfs/snapshots/2026-11-15_10-00-01/@\n",
                u(256),
                u(257),
                u(256),
                u(258),
                u(256),
                u(259)
            ),
        )
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "")
        .with("btrfs property get -t s /", "ro=false\n")
        .with("btrfs property get -t i /", "")
        .with("btrfs property get -t s /home", "ro=false\n")
        .with("btrfs property get -t i /home", "")
}

/// `BigLinux` read back and planned: supported by its ID, its pacman
/// packages, GRUB as `BigLinux` (the source's spelling), mkinitcpio, the
/// Timeshift snapshots listed in the dump but left out by load with a note,
/// and /boot and /usr/share/grub defragmented uncompressed at the end.
#[test]
fn biglinux_guest() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let v = run(&biglinux(), true, biglinux_runner());
    assert_eq!(s(&v, &["os", "id"]), "biglinux");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitcpio");
    for (n, ver) in [
        ("grub-btrfs", "4.14-1"),
        ("grub-btrfs-timeshift", "1.0-1"),
        ("faster-mkinitcpio", "1.0-1"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", n]), ver);
    }
    // Names other guests have too stay out, so their fingerprints don't change.
    for n in [
        "biglinux-keyring",
        "timeshift",
        "plymouth",
        "install-grub",
        "update-grub",
    ] {
        assert!(v.at(&["boot", "packages", n]).is_none(), "{n}");
    }
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/boot/efi");
    let subs: Vec<&str> = arr(&v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| s(x, &["path"]))
        .collect();
    assert_eq!(
        subs,
        vec![
            "<FS_TREE>/@",
            "<FS_TREE>/@home",
            "<FS_TREE>/timeshift-btrfs/snapshots/2026-11-14_10-00-01/@",
            "<FS_TREE>/timeshift-btrfs/snapshots/2026-11-15_10-00-01/@"
        ]
    );

    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&[
        "l.json".to_string(),
        "--repo".into(),
        "/srv/repo".into(),
        "--password-file".into(),
        "/run/pw".into(),
    ]) else {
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
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all: String = [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
        Stage::Restore,
        Stage::Boot,
        Stage::Close,
    ]
    .iter()
    .flat_map(|st| b.stage(*st))
    .map(commands::Cmd::shell)
    .collect();
    let f: String = b
        .stage(Stage::Format)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    let top = format!("{RUN_DIR}/btrfs/{}", "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf");
    assert!(
        f.contains(&format!("btrfs subvolume create {top}/@\n"))
            && f.contains(&format!("btrfs subvolume create {top}/@home\n")),
        "{f}"
    );
    assert!(!all.contains("timeshift-btrfs"), "{all}");
    assert!(
        !all.lines().any(|l| l.contains("subvolume snapshot")),
        "{all}"
    );
    assert!(b.notes.iter().any(|n| n == "btrfs b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf: 2 Timeshift snapshots (2026-11-14_10-00-01, 2026-11-15_10-00-01) are not in the backup; not made"), "{:?}", b.notes);
    let m: String = b
        .stage(Stage::Mount)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(
        m.contains("compress-force=zstd") && m.contains("/mnt/bko-target/boot/efi\n"),
        "{m}"
    );
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    let mk = bt
        .find("chroot /mnt/bko-target mkinitcpio -P\n")
        .expect(&bt);
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=BigLinux --no-nvram\n").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    let d1 = bt
        .find("btrfs filesystem defragment --nocomp -r /mnt/bko-target/boot\n")
        .expect(&bt);
    let d2 = bt
        .find("btrfs filesystem defragment --nocomp -r /mnt/bko-target/usr/share/grub\n")
        .expect(&bt);
    let nvram = bt
        .find("--label BigLinux --loader '\\EFI\\BigLinux\\grubx64.efi'\n")
        .expect(&bt);
    assert!(
        mk < install && install < cfg && cfg < d1 && d1 < d2 && d2 < nvram,
        "{bt}"
    );
}

const GARUDA_ESP: &str = "9a2d0da0-0000-4000-8000-000000000001";
/// The btrfs (`btrfs::sample::image`'s UUID).
const GARUDA_ROOT: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
/// Calamares's seven subvolumes, all in the top level, where fstab mounts
/// them, and the garuda guest's IDs and generations for them
/// (holt/tests/corpus/garuda/src.json).
const GARUDA_SUBVOLS: [(&str, &str, u32, u32); 7] = [
    ("@", "/", 256, 167),
    ("@home", "/home", 257, 21),
    ("@root", "/root", 258, 164),
    ("@srv", "/srv", 259, 10),
    ("@cache", "/var/cache", 260, 164),
    ("@log", "/var/log", 261, 165),
    ("@tmp", "/var/tmp", 262, 165),
];
/// snap-pac's four read-only snapshots of @ in snapper's @/.snapshots (the
/// keyrings' pre/post pair, then the upgrade's): number, ID, generation.
const GARUDA_SNAPSHOTS: [(u32, u32, u32); 4] =
    [(1, 264, 42), (2, 265, 78), (3, 266, 91), (4, 267, 156)];

/// Garuda Linux as its Calamares installs it (docs/design/garuda.md, the
/// layout table and "What GA1 found"), in small: UEFI, GPT with a vfat ESP
/// "EFI" at /boot/efi (umask=0077) and one btrfs "garuda" whose seven
/// subvolumes are all in the top level, mounted defaults,noatime,
/// compress=zstd; snapper's .snapshots a subvolume nested in @; GRUB as
/// `--bootloader-id=Garuda` (EFI/Garuda/grubx64.efi, the same file at the
/// fallback EFI/boot/bootx64.efi); dracut through garuda-dracut-support,
/// /boot/initramfs-linux-garuda.img and -fallback.img; the chaotic-keyring.
/// As on the guest, OVMF booted it by its own entry for the disk (no file
/// in the device path), so NVRAM has no Garuda entry, and GRUB says so
/// through `LoaderInfo`.
fn garuda() -> Tree {
    use crate::efi::{GLOBAL, LOADER, real::unhex};
    let t = Tree::new("scn-garuda");
    let mut img = vec![0u8; 96 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "9a2d0da0-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, GARUDA_ESP, 2048, 73727, 0, "EFI"),
                (
                    LINUX,
                    "9a2d0da0-0000-4000-8000-000000000002",
                    73728,
                    196_574,
                    0,
                    "garuda",
                ),
            ],
        },
    );
    put(
        &mut img,
        2048,
        &fat::sample::fat32(71680, 0x9a2d_0001, "EFI"),
    );
    put(
        &mut img,
        73728,
        &btrfs::sample::image("", 0x1 | 0x10 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let root = GARUDA_ROOT;
    let pkg = |n: &str, ver: &str| {
        (
            format!("/var/lib/pacman/local/{n}-{ver}/desc"),
            format!("%NAME%\n{n}\n\n%VERSION%\n{ver}\n\n%ARCH%\nx86_64\n"),
        )
    };
    let var = |n: &str, vendor: &str| format!("/sys/firmware/efi/efivars/{n}-{vendor}");
    let utf16_var = |s: &str| -> Vec<u8> {
        [6u8, 0, 0, 0]
            .into_iter()
            .chain(s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes))
            .collect()
    };
    // The guest's Boot0001 as efivarfs shows it: OVMF's "UEFI Misc Device",
    // PciRoot(0x0)/Pci(0x3,0x0) and its 16 bytes of optional data.
    let misc = unhex(
        "07000000 010000001600550045004600490020004d006900730063002000440065007600690063006500000002010c00d041030a000000000101060000037fff04004eac0881119f594d850ee21a522c59b2",
    );
    let opts = "rw,noatime,compress=zstd:3,space_cache=v2";
    let mut mi = String::new();
    for (i, (sv, at, id, _)) in GARUDA_SUBVOLS.iter().enumerate() {
        let parent = if i == 0 { 1 } else { 26 };
        mi.push_str(&format!("{} {parent} 0:25 /{sv} {at} rw,noatime shared:{} - btrfs /dev/vda2 {opts},subvolid={id},subvol=/{sv}\n", 26 + i, 1 + i));
    }
    mi.push_str(
        "33 26 254:1 / /boot/efi rw,relatime shared:8 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n",
    );
    let mut fstab = String::new();
    for (sv, at, _, _) in GARUDA_SUBVOLS {
        fstab.push_str(&format!(
            "UUID={root} {at} btrfs subvol=/{sv},defaults,noatime,compress=zstd 0 0\n"
        ));
    }
    fstab.push_str("UUID=9A2D-0001 /boot/efi vfat umask=0077 0 2\n");
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 122_847, &img)
        .symlink(&format!("/dev/disk/by-partuuid/{GARUDA_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001", GLOBAL), misc)
        .file(&var("BootOrder", GLOBAL), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent", GLOBAL), [6u8, 0, 0, 0, 1, 0])
        .file(&var("LoaderInfo", LOADER), utf16_var("GRUB 2.16"))
        .file(&var("LoaderDevicePartUUID", LOADER), utf16_var(&GARUDA_ESP.to_uppercase()))
        .file("/proc/self/mountinfo", mi)
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition 1998844 0 100\n")
        .file("/etc/fstab", fstab)
        .file("/etc/os-release", "NAME=\"Garuda Linux\"\nPRETTY_NAME=\"Garuda Linux\"\nID=garuda\nID_LIKE=arch\nBUILD_ID=rolling\nANSI_COLOR=\"38;2;23;147;209\"\nHOME_URL=\"https://garudalinux.org/\"\nLOGO=garudalinux\n")
        .file(
            "/etc/default/grub",
            "GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=\"Garuda\"\nGRUB_CMDLINE_LINUX_DEFAULT=\"loglevel=3 quiet\"\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_THEME=\"/usr/share/grub/themes/garuda-dr460nized/theme.txt\"\nGRUB_DISABLE_OS_PROBER=false\n",
        )
        .file("/etc/snapper/configs/root", "SUBVOLUME=\"/\"\nFSTYPE=\"btrfs\"\nTIMELINE_CREATE=\"no\"\nNUMBER_LIMIT=\"10\"\n")
        .file("/boot/vmlinuz-linux-garuda", "k")
        .file("/boot/initramfs-linux-garuda.img", "i")
        .file("/boot/initramfs-linux-garuda-fallback.img", "f")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("insmod part_gpt\ninsmod btrfs\nsearch --no-floppy --fs-uuid --set=root {root}\nmenuentry 'Garuda Linux' {{\n\tlinux\t/@/boot/vmlinuz-linux-garuda root=UUID={root} rw rootflags=subvol=@ loglevel=3 quiet\n\tinitrd\t/@/boot/initramfs-linux-garuda.img\n}}\n"),
        )
        .file("/boot/efi/EFI/Garuda/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/boot/bootx64.efi", vec![2u8; 400])
        .file("/usr/lib/modules/7.3.4-1-garuda/pkgbase", "linux-garuda\n")
        .dir("/usr/lib/modules/7.3.4-1-garuda/kernel")
        .file("/proc/sys/kernel/osrelease", "7.3.4-1-garuda\n")
        .file("/proc/sys/kernel/hostname", "garuda\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/@/boot/vmlinuz-linux-garuda root=UUID={root} rw rootflags=subvol=@ loglevel=3 quiet\n"));
    for (n, ver) in [
        ("grub", "2:2.16-1"),
        ("grub-btrfs", "4.14-1"),
        ("dracut", "111-1.1"),
        ("garuda-dracut-support", "1.6.1-1"),
        ("linux-garuda", "7.3.4-1"),
        ("snapper", "0.13.2-2"),
        ("snap-pac", "3.0.1-3"),
        ("snapper-support", "1.1.2-4"),
        ("btrfs-progs", "7.3-1"),
        ("dosfstools", "4.2-5"),
        ("efibootmgr", "18-4"),
        ("chaotic-keyring", "20240925-1"),
    ] {
        let (path, desc) = pkg(n, ver);
        t.file(&path, desc);
    }
    t
}

/// What btrfs answers on Garuda: the seven top-level subvolumes, snapper's
/// @/.snapshots nested in @, and snap-pac's four read-only snapshots of @
/// in it, listed as the guest's btrfs-progs 7.3 lists them.
fn garuda_runner() -> FakeRunner {
    let u = |n: u32| format!("9a2d5b00-0000-4000-8000-000000000{n}");
    let mut list = String::new();
    for (sv, _, id, generation) in GARUDA_SUBVOLS {
        list.push_str(&format!("ID {id} gen {generation} parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/{sv}\n", u(id)));
    }
    list.push_str(&format!(
        "ID 263 gen 156 parent 256 top level 256 parent_uuid - uuid {} path @/.snapshots\n",
        u(263)
    ));
    let mut ro = String::new();
    for (n, id, generation) in GARUDA_SNAPSHOTS {
        list.push_str(&format!("ID {id} gen {generation} parent 263 top level 263 parent_uuid {} uuid {} path <FS_TREE>/@/.snapshots/{n}/snapshot\n", u(256), u(id)));
        ro.push_str(&format!(
            "ID {id} gen {generation} top level 263 path <FS_TREE>/@/.snapshots/{n}/snapshot\n"
        ));
    }
    let mut r = FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /", &list)
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", &ro);
    for (n, _, _) in GARUDA_SNAPSHOTS {
        let at = format!("/.snapshots/{n}/snapshot");
        r = r
            .with(&format!("btrfs property get -t s {at}"), "ro=true\n")
            .with(&format!("btrfs property get -t i {at}"), "");
    }
    for at in GARUDA_SUBVOLS.iter().map(|x| x.1).chain(["/.snapshots"]) {
        r = r
            .with(&format!("btrfs property get -t s {at}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {at}"), "");
    }
    r
}

/// A subvolume's ro property comes from `btrfs subvolume list -r`, the
/// list the dump runs anyway: one `btrfs property get` per subvolume (the
/// inode's), not two, and the same properties `property get -t s` gives
/// (ext-audit 014).  When that list fails, `-t s` is asked as before.
#[test]
fn btrfs_ro_from_the_read_only_list() {
    let dump = |inner: FakeRunner| {
        let (t, calls) = (garuda(), inner.calls.clone());
        let sys = Sys::new(t.root(), Box::new(inner), true);
        let os = crate::osrel::read(&sys);
        let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
        let subvols = v
            .at(&["storage", "btrfs", "0", "subvolumes"])
            .cloned()
            .unwrap();
        let calls = calls.borrow().clone();
        (subvols, calls)
    };
    let props = |subvols: &Value| -> Vec<(String, String)> {
        subvols
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                (
                    s(x, &["path"]).to_string(),
                    x.get("properties").unwrap().compact(),
                )
            })
            .collect()
    };
    let gets = |calls: &[String], kind: &str| {
        let p = format!("btrfs property get -t {kind} ");
        calls.iter().filter(|c| c.starts_with(&p)).count()
    };
    let (listed, calls) = dump(garuda_runner());
    let n = GARUDA_SUBVOLS.len() + GARUDA_SNAPSHOTS.len() + 1;
    assert_eq!(gets(&calls, "s"), 0, "{calls:#?}");
    assert_eq!(gets(&calls, "i"), n, "{calls:#?}");
    for x in listed.as_array().unwrap() {
        let snap = s(x, &["path"]).ends_with("/snapshot");
        assert_eq!(
            x.get("readonly"),
            Some(&Value::Bool(snap)),
            "{}",
            x.compact()
        );
        let ro = if snap { "true" } else { "false" };
        assert_eq!(s(x, &["properties", "ro"]), ro, "{}", x.compact());
    }
    // Without the read-only list: -t s per subvolume, the same properties.
    let mut r = garuda_runner();
    r.answers.remove("btrfs subvolume list -a -r /").unwrap();
    let (asked, calls) = dump(r);
    assert_eq!(gets(&calls, "s"), n, "{calls:#?}");
    assert_eq!(props(&asked), props(&listed));
}

/// Garuda read back and planned (docs/design/garuda.md, "What GA2 found"
/// and "What GA4 found"; holt/tests/corpus/garuda/plan.txt): supported by
/// its ID; GRUB from `LoaderInfo`, dracut as the generator through
/// garuda-dracut-support; the seven subvolumes and @/.snapshots made, and
/// snap-pac's snapshots restored as shared ones, a chain from @.  The boot
/// stage runs dracut-rebuild, grub-install as `Garuda` (the ESP
/// directory's case kept) and grub-mkconfig, and makes no NVRAM entry: the
/// source had none of its own.
#[test]
fn garuda_guest() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let v = run(&garuda(), true, garuda_runner());
    assert_eq!(s(&v, &["os", "id"]), "garuda");
    assert_eq!(s(&v, &["os", "pretty_name"]), "Garuda Linux");
    assert!(
        v.at(&["os", "version_id"])
            .and_then(Value::as_str)
            .is_none()
    );
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    assert!(
        l.get("evidence")
            .unwrap()
            .compact()
            .contains("LoaderInfo says \\\"GRUB 2.16\\\""),
        "{}",
        l.compact()
    );
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    for (n, ver) in [
        ("garuda-dracut-support", "1.6.1-1"),
        ("linux-garuda", "7.3.4-1"),
        ("snap-pac", "3.0.1-3"),
        ("snapper-support", "1.1.2-4"),
        ("snapper", "0.13.2-2"),
        ("grub-btrfs", "4.14-1"),
        ("dracut", "111-1.1"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", n]), ver, "{n}");
    }
    // The keyring stays out, as in the guest's dump.
    assert!(v.at(&["boot", "packages", "chaotic-keyring"]).is_none());
    assert!(v.at(&["boot", "packages", "mkinitcpio"]).is_none());
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(
        kernels
            .iter()
            .map(|k| s(k, &["version"]))
            .collect::<Vec<_>>(),
        vec!["linux-garuda"]
    );
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let files: Vec<(&str, Option<&str>)> = arr(esp, &["contents", "files"])
        .iter()
        .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
        .collect();
    assert_eq!(
        files,
        vec![
            ("EFI/Garuda/grubx64.efi", Some("EFI/boot/bootx64.efi")),
            ("EFI/boot/bootx64.efi", Some("EFI/Garuda/grubx64.efi"))
        ]
    );
    let subs: Vec<(&str, bool)> = arr(&v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| {
            (
                s(x, &["path"]),
                x.get("readonly") == Some(&Value::Bool(true)),
            )
        })
        .collect();
    let mut want: Vec<(String, bool)> = GARUDA_SUBVOLS
        .iter()
        .map(|x| (format!("<FS_TREE>/{}", x.0), false))
        .collect();
    want.push(("@/.snapshots".into(), false));
    want.extend(
        GARUDA_SNAPSHOTS
            .iter()
            .map(|(n, _, _)| (format!("<FS_TREE>/@/.snapshots/{n}/snapshot"), true)),
    );
    assert_eq!(
        subs,
        want.iter()
            .map(|(p, r)| (p.as_str(), *r))
            .collect::<Vec<_>>()
    );
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&[
        "l.json".to_string(),
        "--repo".into(),
        "/srv/repo".into(),
        "--password-file".into(),
        "/run/pw".into(),
    ]) else {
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
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let top = format!("{RUN_DIR}/btrfs/{GARUDA_ROOT}");
    // The seven subvolumes in the top level, then .snapshots in @; the
    // snapshots themselves wait for the restore.
    let f: String = b
        .stage(Stage::Format)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    let made: String = GARUDA_SUBVOLS
        .iter()
        .map(|x| format!("btrfs subvolume create {top}/{}\n", x.0))
        .collect();
    assert!(
        f.contains(&format!(
            "{made}mkdir -p {top}/@\nbtrfs subvolume create {top}/@/.snapshots\n"
        )),
        "{f}"
    );
    assert!(!f.contains("/.snapshots/1"), "{f}");
    let m: String = b
        .stage(Stage::Mount)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(
        m.contains("mount -t btrfs -o subvol=/@,noatime,compress=zstd /dev/vdb2 /mnt/bko-target\n"),
        "{m}"
    );
    assert!(m.contains("mount -t btrfs -o subvol=/@tmp,noatime,compress=zstd /dev/vdb2 /mnt/bko-target/var/tmp\n"), "{m}");
    assert!(
        m.contains("mount -t vfat -o umask=0077 /dev/vdb1 /mnt/bko-target/boot/efi\n"),
        "{m}"
    );
    // snap-pac's snapshots: left out of the main restore, then each a
    // snapshot of the one before (the first of @), made exact from the
    // backup with its extents shared, then read-only again.
    let r: String = b
        .stage(Stage::Restore)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    for (n, id, _) in GARUDA_SNAPSHOTS {
        let path = format!("@/.snapshots/{n}/snapshot");
        let from = if n == 1 {
            "@".to_string()
        } else {
            format!("@/.snapshots/{}/snapshot", n - 1)
        };
        assert!(
            r.contains(&format!("!/.snapshots/{n}/snapshot/**\n")),
            "{n}: {r}"
        );
        assert!(r.contains(&format!("# {path}: a snapshot of {from}, then made exact from the backup's /.snapshots/{n}/snapshot (ID {id}, as on the source)\n")), "{n}: {r}");
        // Its immutable and append-only entries (of @'s, the one before's)
        // lose those flags first: what the snapshot hasn't got goes in the
        // restore, which gives the rest back theirs (load/unflag.rs).
        assert!(r.contains(&format!("btrfs subvolume snapshot {top}/{from} \"$d\" && {} clear-restricting-flags \"$d\" && RUSTIC_STRICT_EXIT=true ", unflag_exe())), "{n}: {r}");
        assert!(
            r.contains(&format!(
                "--exact --clone-from /={top}/@ latest:/.snapshots/{n}/snapshot {top}/{path}"
            )),
            "{n}: {r}"
        );
        assert!(
            r.contains(&format!("btrfs property set -ts {top}/{path} ro true\n")),
            "{n}: {r}"
        );
    }
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    let rebuild = bt
        .find("chroot /mnt/bko-target dracut-rebuild\n")
        .expect(&bt);
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=Garuda --no-nvram\n").expect(&bt);
    let off = bt.find("[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    assert!(rebuild < install && install < off && off < cfg, "{bt}");
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("efibootmgr")
            && !bt.contains("mkinitcpio")
            && !bt.contains("dracut --force")
            && !bt.contains("defragment"),
        "{bt}"
    );
}

const ANDUINOS_KV: &str = "7.0.0-38-generic";
const ANDUINOS_ESP: &str = "a2d00105-0000-4000-8000-000000000001";
/// The btrfs (`btrfs::sample::image`'s UUID).
const ANDUINOS_ROOT: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
/// The six subvolumes the installer makes, and where fstab mounts them.
const ANDUINOS_SUBVOLS: [(&str, &str); 6] = [
    ("@root", "/"),
    ("@home", "/home"),
    ("@log", "/var/log"),
    ("@snapshots", "/.snapshots"),
    ("@containers", "/var/lib/containers"),
    ("@libvirt", "/var/lib/libvirt/images"),
];
/// The Disk Snapshots Manager's two read-only "New OS" baselines, in its own
/// tree in @snapshots (anduinos2's layout): System's of @root, Home's of
/// @home, each under a directory named by its record's id.
const ANDUINOS_BASELINES: [(&str, &str, u32); 2] = [
    (
        "@snapshots/anduinos-btrfs-snapshots-manager/deployments/a2d0d3b1-0000-4000-8000-000000000001/root",
        "@root",
        256,
    ),
    (
        "@snapshots/anduinos-btrfs-snapshots-manager/personal/snapshots/a2d0d3b1-0000-4000-8000-000000000002/home",
        "@home",
        257,
    ),
];

/// `AnduinOS` 2.0.5 as its installer lays it out for "erase disk"
/// (docs/design/anduinos.md, "What A1 found"), in small (the ESP is 1 GiB
/// there): GPT with a 2 MiB BIOS boot partition holding GRUB's i386-pc core
/// (boot.img in the protective MBR: the installer runs grub-install
/// --target=i386-pc too), a vfat ESP at /boot/efi, a swap partition and one
/// btrfs whose six subvolumes are mounted defaults,subvol=@X,compress=zstd:3,
/// noatime, with the Disk Snapshots Manager's read-only baselines of @root
/// and @home in @snapshots; dracut's /boot/initrd.img-K (Debian's dracut.conf.d
/// names it so); `AnduinOS`'s GRUB, signed with the machine's MOK, behind
/// shim in EFI/AnduinOS and at the fallback path (shim, GRUB and
/// `MokManager`); booted from NVRAM's shim entry with Secure Boot on.
fn anduinos() -> Tree {
    use crate::efi::GLOBAL;
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-anduinos");
    let k = ANDUINOS_KV;
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "a2d00105-0000-4000-8000-00000000d15c",
            parts: vec![
                (
                    BIOS_BOOT,
                    "a2d00105-0000-4000-8000-000000000004",
                    2048,
                    6143,
                    0,
                    "bios-boot",
                ),
                (ESP, ANDUINOS_ESP, 6144, 77823, 0, "efi-system"),
                (
                    SWAP,
                    "a2d00105-0000-4000-8000-000000000002",
                    77824,
                    86015,
                    0,
                    "swap",
                ),
                (
                    LINUX,
                    "a2d00105-0000-4000-8000-000000000003",
                    86016,
                    204_766,
                    0,
                    "root",
                ),
            ],
        },
    );
    // grub-install --target=i386-pc: boot.img's code in the protective MBR,
    // core.img in the BIOS boot partition.
    img[..440].copy_from_slice(&grub::grub2_boot_img(2048)[..440]);
    put(&mut img, 2048, &grub::grub2_diskboot_img());
    put(&mut img, 6144, &fat::sample::fat32(71680, 0xa2d0_0105, ""));
    put(&mut img, 77824, &misc::sample::swap(1024, ""));
    put(
        &mut img,
        86016,
        &btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let mut mountinfo = String::new();
    let mut fstab = String::new();
    for (i, (sv, at)) in ANDUINOS_SUBVOLS.iter().enumerate() {
        let parent = if *at == "/" { 1 } else { 26 };
        mountinfo.push_str(&format!("{} {parent} 0:25 /{sv} {at} rw,noatime shared:{} - btrfs /dev/vda4 rw,compress=zstd:3,space_cache=v2,subvolid={},subvol=/{sv}\n", 26 + i, i + 1, 256 + i));
        fstab.push_str(&format!(
            "UUID={ANDUINOS_ROOT} {at} btrfs defaults,subvol={sv},compress=zstd:3,noatime 0 {}\n",
            if *at == "/" { 1 } else { 2 }
        ));
    }
    mountinfo.push_str(
        "40 26 254:2 / /boot/efi rw,relatime shared:9 - vfat /dev/vda2 rw,fmask=0077,dmask=0077\n",
    );
    fstab.push_str(&format!(
        "UUID=A2D0-0105 /boot/efi vfat umask=0077 0 1\nUUID={swap_uuid} none swap sw 0 0\n"
    ));
    let (shim, grub, mm) = (vec![1u8; 300], vec![2u8; 400], vec![3u8; 200]);
    let stub = format!(
        "search.fs_uuid {ANDUINOS_ROOT} root \nset prefix=($root)'/@root/boot/grub'\nconfigfile $prefix/grub.cfg\n"
    );
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 4096, &img)
        .partition("vda", "vda2", "254:2", 2, 6144, 71680, &img)
        .partition("vda", "vda3", "254:3", 3, 77824, 8192, &img)
        .partition("vda", "vda4", "254:4", 4, 86016, 118_751, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{ANDUINOS_ESP}"), "../../vda2")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option("AnduinOS", 2, 6144, 71680, ANDUINOS_ESP, "\\EFI\\AnduinOS\\shimx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 1])
        .file("/proc/self/mountinfo", mountinfo)
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/vda3                               partition\t4096\t\t0\t\t-2\n/dev/zram0                              partition\t2048\t\t0\t\t100\n")
        .file("/etc/fstab", fstab)
        .file("/usr/lib/os-release", "PRETTY_NAME=\"AnduinOS 2.0.5\"\nNAME=\"AnduinOS\"\nVERSION_ID=\"2.0.5\"\nVERSION=\"2.0.5 (Resolute Ringtail)\"\nVERSION_CODENAME=resolute\nID=anduinos\nID_LIKE=debian\nUBUNTU_CODENAME=resolute\n")
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "forky/sid\n")
        .symlink("/lib", "usr/lib")
        .file("/etc/dracut.conf.d/01-debian.conf", "initrdname=\"initrd.img-${kernel}\"\n")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initrd.img-{k}"), "dracut")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .symlink("/boot/vmlinuz", &format!("vmlinuz-{k}"))
        .symlink("/boot/initrd.img", &format!("initrd.img-{k}"))
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/grub/i386-pc/normal.mod", "x")
        .file("/boot/grub/i386-pc/core.img", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("insmod part_gpt\ninsmod btrfs\nsearch --no-floppy --fs-uuid --set=root {ANDUINOS_ROOT}\nmenuentry 'AnduinOS' {{\n\tlinux\t/@root/boot/vmlinuz-{k} root=UUID={ANDUINOS_ROOT} ro rootflags=subvol=@root quiet splash\n\tinitrd\t/@root/boot/initrd.img-{k}\n}}\n"),
        )
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_DISTRIBUTOR=`( . /etc/os-release; echo ${NAME:-AnduinOS} ) 2>/dev/null || echo AnduinOS`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/boot/efi/EFI/AnduinOS/shimx64.efi", &shim)
        .file("/boot/efi/EFI/AnduinOS/grubx64.efi", &grub)
        .file("/boot/efi/EFI/AnduinOS/mmx64.efi", &mm)
        .file("/boot/efi/EFI/AnduinOS/grub.cfg", &stub)
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/grubx64.efi", &grub)
        .file("/boot/efi/EFI/BOOT/mmx64.efi", &mm)
        .file("/var/lib/shim-signed/mok/MOK.der", b"0\x82\x03\x1fAnduinOS Secure Boot MOK (test)")
        .file("/var/lib/shim-signed/mok/MOK.priv", "not for the dump")
        .dir("/var/lib/anduinos-btrfs-snapshots-manager")
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "anduinos-pc\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/@root/boot/vmlinuz-{k} root=UUID={ANDUINOS_ROOT} ro rootflags=subvol=@root quiet splash\n"));
    let pkgs = [
        ("anduinos-grub", "2.0.5+repack1-2"),
        ("anduinos-shim-signed", "1.61+15.8-0ubuntu1+anduinos1"),
        ("anduinos-secureboot-toolkit", "2.0.5-4"),
        ("anduinos-btrfs-snapshots-manager", "2.0.5-3"),
        ("mokutil", "0.7.2-1"),
        ("sbsigntool", "0.9.4-3.2"),
        ("dracut", "110-11ubuntu0.1"),
        ("linux-generic-hwe-26.04", "7.0.0-38.38"),
        ("linux-image-7.0.0-38-generic", "7.0.0-38.38"),
        ("efibootmgr", "18-2"),
        ("btrfs-progs", "6.17.1-1"),
        ("dosfstools", "4.2-1.2"),
        ("e2fsprogs", "1.47.3-1"),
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

/// What btrfs answers on `AnduinOS`: the six subvolumes, and the snapshot
/// manager's two read-only "New OS" baselines (of @root and @home) in its
/// tree in @snapshots.
fn anduinos_runner() -> FakeRunner {
    let u = |n: u32| format!("a2d0b7f5-0000-4000-8000-000000000{n}");
    let mut list = String::new();
    for (i, (sv, _)) in ANDUINOS_SUBVOLS.iter().enumerate() {
        let id = 256 + i as u32;
        list.push_str(&format!(
            "ID {id} gen 900 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/{sv}\n",
            u(id)
        ));
    }
    let mut ro = String::new();
    for (i, (path, _, parent)) in ANDUINOS_BASELINES.iter().enumerate() {
        let id = 262 + i as u32;
        list.push_str(&format!("ID {id} gen 640 parent 259 top level 259 parent_uuid {} uuid {} path <FS_TREE>/{path}\n", u(*parent), u(id)));
        ro.push_str(&format!(
            "ID {id} gen 640 top level 259 path <FS_TREE>/{path}\n"
        ));
    }
    let mut r = FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /", &list)
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", &ro);
    for (path, _, _) in ANDUINOS_BASELINES {
        let at = format!("/.snapshots{}", &path["@snapshots".len()..]);
        r = r
            .with(&format!("btrfs property get -t s {at}"), "ro=true\n")
            .with(&format!("btrfs property get -t i {at}"), "");
    }
    for (_, at) in ANDUINOS_SUBVOLS {
        r = r
            .with(&format!("btrfs property get -t s {at}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {at}"), "");
    }
    r
}

/// `AnduinOS`'s plan from a tree, the source disk vda going to vdb.
fn anduinos_plan(t: &Tree) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let v = run(t, true, anduinos_runner());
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

/// `AnduinOS` read back and planned (docs/design/anduinos.md): supported by
/// its ID; GRUB through shim from `BootCurrent`, the ESP directory's case
/// kept; boot.loader.mok with the certificate's SHA-256; dracut as the
/// generator; the six subvolumes and the read-only snapshot.  load runs
/// dracut's loop, no grub-install (the MOK-signed GRUB is the restored
/// ESP's), update-grub with os-prober off, makes shim's boot entry, and
/// notes the MOK and the snapshot manager's records.
#[test]
fn anduinos_guest() {
    use crate::load::{Stage, commands::Cmd};
    let k = ANDUINOS_KV;
    let (v, b) = anduinos_plan(&anduinos());
    assert_eq!(s(&v, &["os", "id"]), "anduinos");
    assert_eq!(s(&v, &["os", "version_id"]), "2.0.5");
    assert_eq!(s(&v, &["os", "pretty_name"]), "AnduinOS 2.0.5");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(true)));
    for (p, ver) in [
        ("anduinos-grub", "2.0.5+repack1-2"),
        ("anduinos-shim-signed", "1.61+15.8-0ubuntu1+anduinos1"),
        ("anduinos-secureboot-toolkit", "2.0.5-4"),
        ("anduinos-btrfs-snapshots-manager", "2.0.5-3"),
        ("mokutil", "0.7.2-1"),
        ("dracut", "110-11ubuntu0.1"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(s(l, &["package"]), "anduinos-grub");
    assert_eq!(s(l, &["shim_package"]), "anduinos-shim-signed");
    assert_eq!(s(l, &["mok", "cert"]), "/var/lib/shim-signed/mok/MOK.der");
    let fp = crate::bytes::sha256_hex(b"0\x82\x03\x1fAnduinOS Secure Boot MOK (test)");
    assert_eq!(s(l, &["mok", "sha256"]), fp);
    assert!(!v.compact().contains("not for the dump"));
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(
        kernels.len(),
        1,
        "{}",
        v.at(&["boot", "kernels"]).unwrap().compact()
    );
    assert_eq!(s(&kernels[0], &["version"]), k);
    assert_eq!(u(&kernels[0], &["initrd_bytes"]), 6);
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let files: Vec<(&str, Option<&str>)> = arr(esp, &["contents", "files"])
        .iter()
        .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
        .collect();
    assert!(
        files.contains(&("EFI/BOOT/BOOTX64.EFI", Some("EFI/AnduinOS/shimx64.efi"))),
        "{files:?}"
    );
    assert_eq!(files.len(), 7, "{files:?}");
    let subs: Vec<(String, bool)> = arr(&v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| {
            (
                s(x, &["path"]).to_string(),
                x.get("readonly") == Some(&Value::Bool(true)),
            )
        })
        .collect();
    let mut want: Vec<(String, bool)> = ANDUINOS_SUBVOLS
        .iter()
        .map(|(sv, _)| (format!("<FS_TREE>/{sv}"), false))
        .collect();
    want.extend(
        ANDUINOS_BASELINES
            .iter()
            .map(|(p, _, _)| (format!("<FS_TREE>/{p}"), true)),
    );
    assert_eq!(subs, want);
    // The BIOS boot partition and GRUB's i386-pc core in it: the installer's
    // BIOS install beside the UEFI one.
    let disk = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(disk, &["partitions", "0", "type_name"]), "BIOS boot");
    assert_eq!(s(disk, &["boot_code", "kind"]), "grub2");
    assert_eq!(
        disk.at(&["boot_code", "grub_core_present"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(s(disk, &["boot_code", "grub_core_in"]), "partition");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    let top = format!("{RUN_DIR}/btrfs/{ANDUINOS_ROOT}");
    for (sv, _) in ANDUINOS_SUBVOLS {
        assert!(
            f.contains(&format!("btrfs subvolume create {top}/{sv}\n")),
            "{sv}: {f}"
        );
    }
    let p: String = b.stage(Stage::Partition).iter().map(Cmd::shell).collect();
    assert!(
        p.contains("/dev/vdb1 : start=2048, size=4096, type=21686148-6449-6E6F-744E-656564454649"),
        "{p}"
    );
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        m.contains("subvol=@libvirt,compress=zstd:3,noatime")
            && m.contains("/mnt/bko-target/var/lib/libvirt/images\n")
            && m.contains("/mnt/bko-target/boot/efi\n"),
        "{m}"
    );
    // Both baselines come back as snapshots of their parents, made exact
    // from the backup (extents shared), then read-only again.
    let r: String = {
        use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&[
            "l.json".to_string(),
            "--repo".into(),
            "/srv/repo".into(),
            "--password-file".into(),
            "/run/pw".into(),
        ]) else {
            unreachable!()
        };
        let rb = commands::build(
            &Layout::from_json(v.clone()).unwrap(),
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        );
        assert!(rb.problems.is_empty(), "{:?}", rb.problems);
        rb.stage(Stage::Restore).iter().map(Cmd::shell).collect()
    };
    for (path, parent, _) in ANDUINOS_BASELINES {
        let at = &path["@snapshots".len()..];
        let from = if parent == "@root" { "/" } else { "/home" };
        // BackShot2's btrfs-1 content, chattr +i and +a in @root's /srv
        // and not in the deployment's snapshot of it: off in the snapshot
        // before its exact restore removes them.
        assert!(r.contains(&format!("btrfs subvolume snapshot {top}/{parent} \"$d\" && {} clear-restricting-flags \"$d\" && RUSTIC_STRICT_EXIT=true ", unflag_exe())), "{parent}: {r}");
        assert!(
            r.contains(&format!(
                "--exact --clone-from {from}={top}/{parent} latest:/.snapshots{at} {top}/{path}"
            )),
            "{path}: {r}"
        );
        assert!(
            r.contains(&format!("btrfs property set -ts {top}/{path} ro true\n")),
            "{path}: {r}"
        );
    }
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let dracut = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            crate::load::shell_quote(crate::load::commands::DRACUT_EACH_KERNEL)
        ))
        .expect(&bt);
    let off = bt.find("[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C update-grub\n")
        .expect(&bt);
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 2 --label AnduinOS --loader '\\EFI\\AnduinOS\\shimx64.efi'\n").expect(&bt);
    // The BIOS install made again (only the MBR, the BIOS boot partition
    // and /boot/grub/i386-pc), before update-grub; no EFI grub-install.
    let bios = bt
        .find("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n")
        .expect(&bt);
    assert!(
        dracut < off && off < cfg && cfg < nvram && dracut < bios && bios < cfg,
        "{bt}"
    );
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("--target=x86_64-efi")
            && !bt.contains("update-initramfs")
            && !bt.contains("grub-mkconfig")
            && !bt.contains("mokutil")
            && !bt.contains("anduinos-grub-update"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(&format!("AnduinOS: shim, MokManager and AnduinOS's GRUB, signed with the MOK /var/lib/shim-signed/mok/MOK.der (SHA-256 {fp}), are the restored ESP's; grub-install --target=x86_64-efi isn't run"))
            && n.ends_with("enroll it again (`mokutil --import /var/lib/shim-signed/mok/MOK.der`, then confirm it at MokManager on the next boot) or turn Secure Boot off")),
        "{:?}",
        b.notes
    );
    assert!(b.notes.iter().any(|n| n.starts_with("AnduinOS: the Disk Snapshots Manager's records name each snapshot by its Btrfs subvolume UUID")), "{:?}", b.notes);
}

/// `AnduinOS` booted at the fallback path (no NVRAM entry, OVMF with blank
/// variables), Secure Boot off and no MOK variables: EFI/BOOT/BOOTX64.EFI
/// is a copy of shim, so it's through shim still; and without the MOK in
/// the dump, shim and anduinos-grub alone keep the ESP as restored.
#[test]
fn anduinos_fallback_boot() {
    use crate::efi::GLOBAL;
    use crate::load::{Stage, commands::Cmd};
    let t = anduinos();
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    std::fs::remove_file(t.p(&var("Boot0001"))).unwrap();
    t.file(
        &var("Boot0002"),
        efi_load_option(
            "UEFI Misc Device",
            2,
            6144,
            71680,
            ANDUINOS_ESP,
            "\\EFI\\BOOT\\BOOTX64.EFI",
        ),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
    .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0]);
    let (v, b) = anduinos_plan(&t);
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert!(
        l.get("evidence")
            .unwrap()
            .compact()
            .contains("EFI/BOOT/BOOTX64.EFI is a copy of EFI/AnduinOS/shimx64.efi"),
        "{}",
        l.compact()
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("--target=x86_64-efi")
            && bt.contains("grub-install --target=i386-pc /dev/vdb\n")
            && bt.contains("update-grub\n"),
        "{bt}"
    );
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 2 --label 'UEFI Misc Device' --loader '\\EFI\\BOOT\\BOOTX64.EFI'\n"), "{bt}");
    std::fs::remove_file(t.p("/var/lib/shim-signed/mok/MOK.der")).unwrap();
    let (v, b) = anduinos_plan(&t);
    assert!(v.at(&["boot", "loader", "mok"]).is_none());
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("--target=x86_64-efi")
            && bt.contains("grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.contains(
            "signed with the MOK /var/lib/shim-signed/mok/MOK.der (its fingerprint not in the dump)"
        )),
        "{:?}",
        b.notes
    );
}

/// Kali's kernel (linux-image-amd64 7.1.5-1kali1).
const KALI_KV: &str = "7.1.5+kali-amd64";
/// The ESP's PARTUUID.
const KALI_ESP: &str = "ca11ca11-0000-4000-8000-000000000001";
/// Kali 2026.3's /usr/lib/os-release (base-files 2026.3.1).
const KALI_OS_RELEASE: &str = "PRETTY_NAME=\"Kali GNU/Linux Rolling\"\nNAME=\"Kali GNU/Linux\"\nVERSION_ID=\"2026.3\"\nVERSION=\"2026.3\"\nVERSION_CODENAME=kali-rolling\nID=kali\nID_LIKE=debian\nHOME_URL=\"https://www.kali.org/\"\nSUPPORT_URL=\"https://forums.kali.org/\"\nBUG_REPORT_URL=\"https://bugs.kali.org/\"\nANSI_COLOR=\"1;31\"\n";

/// Kali 2026.3 as d-i's guided "use entire disk" lays it out on UEFI
/// (docs/design/kali.md, "What K1 found"), in small: GPT with a vfat ESP at
/// /boot/efi, an ext4 root and a swap partition; initramfs-tools'
/// /boot/initrd.img-K; GRUB unsigned (grub-efi-amd64, no shim-signed, Secure
/// Boot off) in EFI/kali and, from force-efi-extra-removable, its copy at
/// the fallback path; booted from NVRAM's "kali" entry, as a real PC is.
fn kali() -> Tree {
    use crate::efi::GLOBAL;
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-kali");
    let k = KALI_KV;
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "ca11ca11-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, KALI_ESP, 2048, 73727, 0, ""),
                (
                    LINUX,
                    "ca11ca11-0000-4000-8000-000000000002",
                    73728,
                    196_607,
                    0,
                    "",
                ),
                (
                    SWAP,
                    "ca11ca11-0000-4000-8000-000000000003",
                    196_608,
                    204_766,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0xca11_0001, ""));
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    put(&mut img, 196_608, &misc::sample::swap(1024, ""));
    let (root, swap) = (
        "10111213-1415-1617-1819-1a1b1c1d1e1f",
        "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf",
    );
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let grub = vec![2u8; 400];
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 122_880, &img)
        .partition("vda", "vda3", "254:3", 3, 196_608, 8159, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{KALI_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option("kali", 1, 2048, 71680, KALI_ESP, "\\EFI\\kali\\grubx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw,errors=remount-ro\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/vda3                               partition\t4076\t\t0\t\t-2\n")
        .file("/etc/fstab", format!("UUID={root} / ext4 errors=remount-ro 0 1\nUUID=CA11-0001 /boot/efi vfat umask=0077 0 1\nUUID={swap} none swap sw 0 0\n"))
        .file("/usr/lib/os-release", KALI_OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "kali-rolling\n")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initrd.img-{k}"), "initramfs-tools")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("insmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {root}\nmenuentry 'Kali GNU/Linux' {{\n\tlinux\t/boot/vmlinuz-{k} root=UUID={root} ro quiet\n\tinitrd\t/boot/initrd.img-{k}\n}}\n"),
        )
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet\"\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/boot/efi/EFI/kali/grubx64.efi", &grub)
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &grub)
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "kali\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} root=UUID={root} ro quiet\n"));
    let pkgs = [
        ("grub-efi-amd64", "2.14-2+kali1"),
        ("grub-efi-amd64-bin", "2.14-2+kali1"),
        ("grub-efi-amd64-unsigned", "2.14-2+kali1"),
        ("grub-common", "2.14-2+kali1"),
        ("grub2-common", "2.14-2+kali1"),
        ("linux-image-amd64", "7.1.5-1kali1"),
        ("linux-image-7.1.5+kali-amd64", "7.1.5-1kali1"),
        ("initramfs-tools", "0.151"),
        ("efibootmgr", "18-2"),
        ("os-prober", "1.84"),
        ("e2fsprogs", "1.47.3-1"),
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

/// Kali read back and planned (docs/design/kali.md, K2): supported by its
/// ID; GRUB unsigned in EFI/kali (no shim) from `BootCurrent`, the fallback
/// copy beside it; initramfs-tools as the generator.  load runs
/// update-initramfs, grub-install into EFI/kali with no NVRAM write,
/// update-grub (not grub-mkconfig) with os-prober off, and makes the "kali"
/// entry again.  The plan is the one the same machine gets as Debian 13.
#[test]
fn kali_guest() {
    use crate::load::{Stage, commands::Cmd};
    let k = KALI_KV;
    let (v, b) = kali_plan(&kali());
    assert_eq!(s(&v, &["os", "id"]), "kali");
    assert_eq!(s(&v, &["os", "version_id"]), "2026.3");
    assert_eq!(s(&v, &["os", "version_codename"]), "kali-rolling");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(
        v.at(&["firmware", "secure_boot"]),
        Some(&Value::Bool(false))
    );
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    assert_eq!(s(l, &["package"]), "grub-efi-amd64");
    assert!(
        l.get("shim_package").is_none_or(Value::is_null),
        "{}",
        l.compact()
    );
    for (p, ver) in [
        ("grub-efi-amd64", "2.14-2+kali1"),
        ("linux-image-amd64", "7.1.5-1kali1"),
        ("initramfs-tools", "0.151"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert!(v.at(&["boot", "packages", "shim-signed"]).is_none());
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(
        kernels.len(),
        1,
        "{}",
        v.at(&["boot", "kernels"]).unwrap().compact()
    );
    assert_eq!(s(&kernels[0], &["version"]), k);
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let files: Vec<(&str, Option<&str>)> = arr(esp, &["contents", "files"])
        .iter()
        .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
        .collect();
    assert!(
        files.contains(&("EFI/BOOT/BOOTX64.EFI", Some("EFI/kali/grubx64.efi"))),
        "{files:?}"
    );
    assert_eq!(files.len(), 2, "{files:?}");
    let disk = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(disk, &["partition_table", "type"]), "gpt");
    assert_eq!(s(disk, &["partitions", "0", "type_name"]), "EFI System");
    assert_eq!(s(disk, &["partitions", "1", "content", "type"]), "ext4");
    assert_eq!(s(disk, &["partitions", "2", "content", "type"]), "swap");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(
        f.contains("mke2fs ") && f.contains("mkswap ") && f.contains("mkfs.fat "),
        "{f}"
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let i = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            crate::load::shell_quote(crate::load::commands::UPDATE_INITRAMFS_RESUME)
        ))
        .expect(&bt);
    let g = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=kali --no-nvram\n").expect(&bt);
    let off = bt.find("[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C update-grub\n")
        .expect(&bt);
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label kali --loader '\\EFI\\kali\\grubx64.efi'\n").expect(&bt);
    assert!(i < g && g < off && off < cfg && cfg < nvram, "{bt}");
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub-mkconfig")
            && !bt.contains("--removable")
            && !bt.contains("i386-pc")
            && !bt.contains("dracut"),
        "{bt}"
    );

    // The same machine as Debian 13: the same plan, word for word (the ESP
    // still says EFI/kali, so --bootloader-id is kali there too).
    let t = kali();
    std::fs::remove_file(t.p("/etc/os-release")).unwrap();
    std::fs::remove_file(t.p("/usr/lib/os-release")).unwrap();
    t.debian13();
    let (dv, db) = kali_plan(&t);
    assert_eq!(s(&dv, &["os", "id"]), "debian");
    assert!(db.problems.is_empty(), "{:?}", db.problems);
    assert_eq!(plan_text(&b), plan_text(&db));
    assert_eq!(b.notes, db.notes);
}

/// Kali under vm-run: blank OVMF variables, so the firmware booted the
/// fallback path, whose BOOTX64.EFI is a copy of EFI/kali's GRUB.  Still
/// GRUB without shim, still EFI/kali (from the ESP), and the firmware's
/// own entry made again.
#[test]
fn kali_fallback_boot() {
    use crate::efi::GLOBAL;
    use crate::load::{Stage, commands::Cmd};
    let t = kali();
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    std::fs::remove_file(t.p(&var("Boot0001"))).unwrap();
    t.file(
        &var("Boot0002"),
        efi_load_option(
            "UEFI Misc Device",
            1,
            2048,
            71680,
            KALI_ESP,
            "\\EFI\\BOOT\\BOOTX64.EFI",
        ),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0]);
    let (v, b) = kali_plan(&t);
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(bt.contains("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=kali --no-nvram\n") && bt.contains("env LANG=C update-grub\n"), "{bt}");
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'UEFI Misc Device' --loader '\\EFI\\BOOT\\BOOTX64.EFI'\n"), "{bt}");
    assert!(!bt.contains("grub-mkconfig"), "{bt}");
}

/// KDE neon's running kernel, and the one before it (linux-generic-hwe-24.04).
const NEON_KV: &str = "7.0.0-43-generic";
const NEON_KV_OLD: &str = "7.0.0-38-generic";
/// The ESP's PARTUUID, its vfat volume ID, and the root's UUID (`ext::sample`'s).
const NEON_ESP: &str = "bc000000-0000-4000-8000-000000000002";
const NEON_ESP_ID: &str = "BC00-0001";
const NEON_ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
/// KDE neon User Edition's /etc/os-release (neon's base-files).
const NEON_OS_RELEASE: &str = "PRETTY_NAME=\"KDE neon User Edition\"\nNAME=\"KDE neon\"\nVERSION_ID=\"24.04\"\nVERSION=\"User Edition\"\nVERSION_CODENAME=noble\nID=neon\nID_LIKE=\"ubuntu debian\"\nUBUNTU_CODENAME=noble\nLOGO=start-here-kde-neon\n";

/// KDE neon 24.04 User Edition as Calamares lays out "Erase disk" on UEFI
/// (the neon24 guest, docs/design/kde-neon.md; its dump is
/// tests/corpus/neon24), in small (the ESP is 300 MiB there): GPT with a
/// vfat ESP "EFI" at /boot/efi and an ext4 root, swap a 512 MiB /swapfile
/// that fstab names; initramfs-tools' /boot/initrd.img-K for two kernels;
/// Ubuntu's shim and signed GRUB in EFI/neon (with Ubuntu's stub grub.cfg,
/// and a copy of it in EFI/ubuntu), shim and fbx64.efi at the fallback
/// path.  Booted from NVRAM's "KDE neon User Edition" entry with Secure
/// Boot on and shim's MOK variables set, as a real PC is.
fn neon() -> Tree {
    use crate::efi::{GLOBAL, SHIM};
    let t = Tree::new("scn-neon");
    let (k, old) = (NEON_KV, NEON_KV_OLD);
    let root = NEON_ROOT;
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "bc000000-0000-4000-8000-000000000001",
            parts: vec![
                (ESP, NEON_ESP, 2048, 73727, 0, ""),
                (
                    LINUX,
                    "bc000000-0000-4000-8000-000000000003",
                    73728,
                    204_766,
                    0,
                    "",
                ),
            ],
        },
    );
    put(
        &mut img,
        2048,
        &fat::sample::fat32(71680, 0xbc00_0001, "EFI"),
    );
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let (shim, grub, mm) = (vec![1u8; 300], vec![2u8; 400], vec![3u8; 200]);
    let stub = format!(
        "search.fs_uuid {root} root \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n"
    );
    let entry = |kv: &str| {
        format!(
            "\tlinux\t/boot/vmlinuz-{kv} root=UUID={root} ro quiet splash\n\tinitrd\t/boot/initrd.img-{kv}\n"
        )
    };
    let grub_cfg = format!(
        "insmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {root}\nmenuentry 'KDE neon User Edition GNU/Linux' {{\n{}}}\nsubmenu 'Advanced options for KDE neon User Edition GNU/Linux' {{\n\tmenuentry 'KDE neon User Edition GNU/Linux, with Linux {k}' {{\n{}\t}}\n\tmenuentry 'KDE neon User Edition GNU/Linux, with Linux {old}' {{\n{}\t}}\n}}\n",
        entry(k),
        entry(k),
        entry(old)
    );
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 131_039, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{NEON_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0006"), efi_load_option("KDE neon User Edition", 1, 2048, 71680, NEON_ESP, "\\EFI\\neon\\shimx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 6, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 6, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 1])
        .file(&format!("/sys/firmware/efi/efivars/MokListRT-{SHIM}"), [0u8; 8])
        .file("/proc/self/mountinfo", "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/swapfile                               file\t\t524284\t\t0\t\t-2\n")
        .file("/etc/fstab", format!("UUID={root} / ext4 defaults 0 1\nUUID={NEON_ESP_ID} /boot/efi vfat defaults 0 2\n/swapfile swap swap defaults 0 0\n"))
        .file("/usr/lib/os-release", NEON_OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "trixie/sid\n")
        .symlink("/lib", "usr/lib")
        .symlink("/boot/vmlinuz", &format!("vmlinuz-{k}"))
        .symlink("/boot/initrd.img", &format!("initrd.img-{k}"))
        .file("/boot/grub/grub.cfg", &grub_cfg)
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_TIMEOUT=0\nGRUB_DISTRIBUTOR=\"KDE neon User Edition\"\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_THEME=\"/boot/grub/themes/breeze/theme.txt\"\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .file("/boot/efi/EFI/neon/shimx64.efi", &shim)
        .file("/boot/efi/EFI/neon/grubx64.efi", &grub)
        .file("/boot/efi/EFI/neon/mmx64.efi", &mm)
        .file("/boot/efi/EFI/neon/BOOTX64.CSV", "shimx64.efi,neon,,This is the boot entry for neon\n")
        .file("/boot/efi/EFI/neon/grub.cfg", &stub)
        .file("/boot/efi/EFI/ubuntu/grub.cfg", &stub)
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/fbx64.efi", vec![4u8; 100])
        .file("/boot/efi/EFI/BOOT/mmx64.efi", &mm)
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "neon\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} root=UUID={root} ro quiet splash\n"));
    for kv in [k, old] {
        t.file(&format!("/boot/vmlinuz-{kv}"), "k")
            .file(&format!("/boot/initrd.img-{kv}"), "initramfs-tools")
            .file(&format!("/boot/config-{kv}"), "")
            .file(&format!("/boot/System.map-{kv}"), "")
            .dir(&format!("/usr/lib/modules/{kv}/kernel"));
    }
    let pkgs = [
        ("shim-signed", "1.58+15.8-0ubuntu1"),
        ("grub-efi-amd64-signed", "1.202.5+2.12-1ubuntu7.3"),
        ("grub-efi-amd64-bin", "2.12-1ubuntu7.3"),
        ("grub-pc", "2.12-1ubuntu7.3"),
        ("grub-pc-bin", "2.12-1ubuntu7.3"),
        ("grub-common", "2.12-1ubuntu7.3"),
        ("grub2-common", "2.12-1ubuntu7.3"),
        ("mokutil", "0.6.0-2build3"),
        ("linux-generic-hwe-24.04", "7.0.0-43.43~24.04.1"),
        ("linux-image-7.0.0-43-generic", "7.0.0-43.43~24.04.1"),
        ("linux-image-7.0.0-38-generic", "7.0.0-38.38~24.04.1"),
        ("initramfs-tools", "0.142ubuntu25.8"),
        ("efibootmgr", "18-1build2"),
        ("os-prober", "1.81ubuntu4"),
        ("e2fsprogs", "1.47.0-2.4~exp1ubuntu4.1"),
        ("dosfstools", "4.2-1.1build1"),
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

/// KDE neon read back and planned (docs/design/kde-neon.md): supported by
/// its ID; GRUB through shim in EFI/neon from `BootCurrent`, the fallback
/// shim beside it; the swap file, not a partition; initramfs-tools as the
/// generator.  load runs update-initramfs, Ubuntu's grub-install into
/// EFI/neon with no NVRAM write, update-grub (not grub-mkconfig) with
/// os-prober off, and makes the shim entry again: the boot stage
/// tests/corpus/neon24/plan.txt has.
#[test]
fn neon_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = kali_plan(&neon());
    assert_eq!(s(&v, &["os", "id"]), "neon");
    assert_eq!(s(&v, &["os", "version_id"]), "24.04");
    assert_eq!(s(&v, &["os", "version_codename"]), "noble");
    assert_eq!(s(&v, &["os", "pretty_name"]), "KDE neon User Edition");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(true)));
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(s(l, &["package"]), "grub-efi-amd64-signed");
    assert_eq!(s(l, &["shim_package"]), "shim-signed");
    for (p, ver) in [
        ("grub-efi-amd64-signed", "1.202.5+2.12-1ubuntu7.3"),
        ("shim-signed", "1.58+15.8-0ubuntu1"),
        ("initramfs-tools", "0.142ubuntu25.8"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    let kernels: Vec<&str> = arr(&v, &["boot", "kernels", "installed"])
        .iter()
        .map(|x| s(x, &["version"]))
        .collect();
    assert_eq!(
        kernels,
        vec![NEON_KV_OLD, NEON_KV],
        "{}",
        v.at(&["boot", "kernels"]).unwrap().compact()
    );
    assert_eq!(
        arr(&v, &["boot", "grub", "installed_platforms"])[0].as_str(),
        Some("x86_64-efi")
    );
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp, &["device"]), "vda1");
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let files: Vec<(&str, Option<&str>)> = arr(esp, &["contents", "files"])
        .iter()
        .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
        .collect();
    assert!(
        files.contains(&("EFI/BOOT/BOOTX64.EFI", Some("EFI/neon/shimx64.efi"))),
        "{files:?}"
    );
    for f in [
        "EFI/neon/shimx64.efi",
        "EFI/neon/grubx64.efi",
        "EFI/neon/mmx64.efi",
        "EFI/neon/BOOTX64.CSV",
        "EFI/neon/grub.cfg",
        "EFI/ubuntu/grub.cfg",
        "EFI/BOOT/fbx64.efi",
        "EFI/BOOT/mmx64.efi",
    ] {
        assert!(files.iter().any(|(p, _)| *p == f), "{f}: {files:?}");
    }
    assert_eq!(files.len(), 9, "{files:?}");
    let disk = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(disk, &["partition_table", "type"]), "gpt");
    assert_eq!(arr(disk, &["partitions"]).len(), 2);
    assert_eq!(s(disk, &["partitions", "0", "type_name"]), "EFI System");
    assert_eq!(s(disk, &["partitions", "0", "content", "type"]), "vfat");
    assert_eq!(
        s(disk, &["partitions", "0", "content", "uuid"]),
        NEON_ESP_ID
    );
    assert_eq!(s(disk, &["partitions", "1", "content", "type"]), "ext4");
    let swaps = arr(&v, &["storage", "swaps"]);
    assert_eq!(swaps.len(), 1, "{swaps:?}");
    assert_eq!(s(&swaps[0], &["file"]), "/swapfile");
    assert_eq!(s(&swaps[0], &["type"]), "file");
    let fstab = arr(&v, &["storage", "fstab"]);
    assert_eq!(s(&fstab[0], &["resolves_to"]), "vda2");
    assert_eq!(s(&fstab[1], &["resolves_to"]), "vda1");
    assert_eq!(s(&fstab[2], &["spec"]), "/swapfile");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(
        f.contains("mke2fs ") && f.contains("mkfs.fat ") && !f.contains("mkswap "),
        "{f}"
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    // The corpus plan's boot lines, in its order (/dev/sdq there, /dev/vdb here).
    let lines = [
        "chroot /mnt/bko-target update-initramfs -u -k all\n",
        "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=neon --no-nvram\n",
        "[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober",
        "chroot /mnt/bko-target env LANG=C update-grub\n",
        // (bko-holt by its own path: the test binary's here)
        " efi-dedupe /dev/vdb 1 '\\EFI\\neon\\shimx64.efi'\n",
        "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'KDE neon User Edition' --loader '\\EFI\\neon\\shimx64.efi'\n",
    ];
    let mut at = 0;
    for l in lines {
        let i = bt[at..]
            .find(l)
            .unwrap_or_else(|| panic!("{l} not after {at}: {bt}"))
            + at;
        at = i + l.len();
    }
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub-mkconfig")
            && !bt.contains("--removable")
            && !bt.contains("i386-pc")
            && !bt.contains("dracut"),
        "{bt}"
    );
}

/// KDE neon under vm-run, as the neon24 dump has it: OVMF booted the disk
/// from "UEFI Misc Device" (a `PciRoot` path, no file) while NVRAM still
/// lists the installer's entry first in `BootOrder`.  Still EFI/neon (from
/// `BootOrder`), and only the installer's entry, the one with a file, made
/// again.
#[test]
fn neon_fallback_boot() {
    use crate::efi::GLOBAL;
    use crate::efi::real::unhex;
    use crate::load::{Stage, commands::Cmd};
    let t = neon();
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    // Boot0001 of the neon24 dump, its load_option_hex.
    t.file(&var("Boot0001"), unhex("07000000 010000001600550045004600490020004d006900730063002000440065007600690063006500000002010c00d041030a000000000101060000037fff04004eac0881119f594d850ee21a522c59b2"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 6, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
    let (v, b) = kali_plan(&t);
    assert_eq!(s(&v, &["boot", "efi", "boot_current"]), "0001");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(bt.contains("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=neon --no-nvram\n") && bt.contains("env LANG=C update-grub\n"), "{bt}");
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'KDE neon User Edition' --loader '\\EFI\\neon\\shimx64.efi'\n"), "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert!(
        !bt.contains("UEFI Misc Device") && !bt.contains("grub-mkconfig"),
        "{bt}"
    );
}

const ELEMENTARY_KV: &str = "6.14.0-37-generic";
/// The ESP's PARTUUID, and its vfat volume ID.
const ELEMENTARY_ESP: &str = "e1e0e1e0-0000-4000-8000-000000000001";
const ELEMENTARY_ESP_ID: &str = "E1E0-0008";
/// elementary OS 8.1's /etc/os-release (the elementary8 guest, docs/design/elementary.md).
const ELEMENTARY_OS_RELEASE: &str = "PRETTY_NAME=\"elementary OS 8\"\nNAME=\"elementary OS\"\nVERSION_ID=\"8\"\nVERSION=\"8.1\"\nVERSION_CODENAME=circe\nID=elementary\nID_LIKE=\"ubuntu debian\"\nUBUNTU_CODENAME=noble\nUBUNTU_VERSION_ID=\"24.04\"\nUBUNTU_CODENAME=noble\n";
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

/// elementary OS's plan from a tree, the source disk vda going to vdb.
fn elementary_plan(t: &Tree) -> (Value, crate::load::commands::Built) {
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

/// elementary OS 8 read back and planned (docs/design/elementary.md, E2):
/// supported by its ID; GRUB through shim in EFI/ubuntu from `BootCurrent`;
/// the ESP's distinst layout (the stub, its grub/ directory, the fallback
/// shim); the `data` VG on the PV, `root` on /.  load makes the PV and the
/// group again with their UUIDs, runs update-initramfs, Ubuntu's
/// grub-install into EFI/ubuntu with no NVRAM write (shim and the signed
/// GRUB again, and a stub that points at /boot/grub), update-grub (not
/// grub-mkconfig) with os-prober off, and makes the shim entry again.
#[test]
fn elementary_guest() {
    use crate::load::{Stage, commands::Cmd};
    let k = ELEMENTARY_KV;
    for luks in [false, true] {
        let (v, b) = elementary_plan(&elementary(luks));
        assert_eq!(s(&v, &["os", "id"]), "elementary");
        assert_eq!(s(&v, &["os", "version_id"]), "8");
        assert_eq!(s(&v, &["os", "version_codename"]), "circe");
        assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
        assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(true)));
        let l = v.at(&["boot", "loader"]).unwrap();
        assert_eq!(s(l, &["name"]), "grub");
        assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
        assert_eq!(s(l, &["package"]), "grub-efi-amd64-signed");
        assert_eq!(s(l, &["shim_package"]), "shim-signed");
        assert_eq!(s(&v, &["boot", "grub", "dir"]), "/boot/grub");
        assert_eq!(
            s(&v, &["boot", "initramfs", "generator"]),
            "initramfs-tools"
        );
        let kernels = arr(&v, &["boot", "kernels", "installed"]);
        assert_eq!(
            kernels.len(),
            1,
            "{}",
            v.at(&["boot", "kernels"]).unwrap().compact()
        );
        assert_eq!(s(&kernels[0], &["version"]), k);
        let esp = v.at(&["boot", "esps", "0"]).unwrap();
        assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
        let files: Vec<(&str, Option<&str>)> = arr(esp, &["contents", "files"])
            .iter()
            .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
            .collect();
        assert!(
            files.contains(&("EFI/BOOT/BOOTX64.EFI", Some("EFI/ubuntu/shimx64.efi"))),
            "{files:?}"
        );
        for f in [
            "EFI/ubuntu/grub.cfg",
            "EFI/ubuntu/grub/grub.cfg",
            "EFI/ubuntu/BOOTX64.CSV",
            "EFI/BOOT/fbx64.efi",
        ] {
            assert!(files.iter().any(|(p, _)| *p == f), "{f}: {files:?}");
        }
        let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
        assert_eq!(s(vg, &["name"]), "data");
        assert_eq!(
            s(vg, &["physical_volumes", "0", "device"]),
            if luks { "dm-0" } else { "vda2" }
        );
        assert_eq!(s(vg, &["logical_volumes", "0", "name"]), "root");
        assert_eq!(s(vg, &["logical_volumes", "1", "name"]), "swap");
        let fstab = arr(&v, &["storage", "fstab"]);
        let root = fstab.iter().find(|e| s(e, &["file"]) == "/").unwrap();
        assert_eq!(s(root, &["spec"]), "/dev/mapper/data-root");
        assert_eq!(
            s(root, &["resolves_to"]),
            if luks { "dm-1" } else { "dm-0" }
        );
        if luks {
            assert_eq!(s(&v, &["storage", "crypttab", "0", "name"]), "cryptdata");
            assert_eq!(s(&v, &["storage", "crypttab", "0", "resolves_to"]), "vda3");
        }
        assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
        let pv = if luks {
            "/dev/mapper/cryptdata"
        } else {
            "/dev/vdb2"
        };
        let lvm = |rest: &str| format!("--devicesfile '' --devices {pv} {rest}\n");
        let lines = [
            format!(
                "pvcreate {}",
                lvm(&format!(
                    "--uuid Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff --restorefile {RUN_DIR}/lvm/data.vg {pv}"
                ))
            ),
            format!(
                "vgcfgrestore {}",
                lvm(&format!("--file {RUN_DIR}/lvm/data.vg data"))
            ),
            format!("vgchange {}", lvm("--activate y data")),
        ];
        let mut at = 0;
        for l in &lines {
            let i = asm[at..]
                .find(l.as_str())
                .unwrap_or_else(|| panic!("{l} not after {at}: {asm}"))
                + at;
            at = i + l.len();
        }
        if luks {
            let open = asm
                .find("cryptsetup open --persistent --allow-discards /dev/vdb3 cryptdata\n# LUKS2 on /dev/vdb3: cryptsetup open exits 0 even when it can't make the flags persistent\n# check: /dev/vdb3's LUKS2 header has exactly the source's persistent flags (allow-discards) (read back by bko-holt's own probe)\n")
                .expect(&asm);
            assert!(
                asm.contains("cryptsetup luksFormat ")
                    && asm.contains(" --uuid=e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a /dev/vdb3\n")
                    && open < asm.find("pvcreate ").unwrap(),
                "{asm}"
            );
        }
        let f: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
        assert!(
            f.contains("/dev/mapper/data-root\n")
                && f.contains("mkswap ")
                && f.contains("mkfs.fat "),
            "{f}"
        );
        let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
        let i = bt
            .find(&format!(
                "chroot /mnt/bko-target sh -c {}\n",
                crate::load::shell_quote(crate::load::commands::UPDATE_INITRAMFS_RESUME)
            ))
            .expect(&bt);
        let g = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram\n").expect(&bt);
        let off = bt.find("[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober").expect(&bt);
        let cfg = bt
            .find("chroot /mnt/bko-target env LANG=C update-grub\n")
            .expect(&bt);
        let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'elementary OS 8' --loader '\\EFI\\ubuntu\\shimx64.efi'\n").expect(&bt);
        assert!(i < g && g < off && off < cfg && cfg < nvram, "{bt}");
        assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
        assert!(
            !bt.contains("grub-mkconfig")
                && !bt.contains("--removable")
                && !bt.contains("i386-pc")
                && !bt.contains("dracut"),
            "{bt}"
        );
    }
}

/// crypttab opening the container with a key file in the restored tree
/// (Manjaro's Calamares "Encrypt system": the passphrase in one keyslot,
/// /`crypto_keyfile.bin` in another, embedded in the initramfs).  Without
/// --key-file: made with a temporary key, which the boot stage swaps for
/// the restored key file.  With it (`BackShot1`'s `layout_keys)`: made with
/// --key-file's key, which keeps its keyslot, and the restored key file
/// added beside it, before the initramfs is made, unless it opens the
/// container already.  A key in systemd's path:device form is on another
/// device: nothing added.
#[test]
fn luks_restored_key_file_with_and_without_key_file() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let plan = |key: &str, opts: &str, extra: &[&str]| {
        let t = elementary(true);
        t.file(
            "/etc/crypttab",
            format!("cryptdata UUID=e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a {key} {opts}\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(s(&v, &["storage", "crypttab", "0", "key_file"]), key);
        let l = Layout::from_json(v).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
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
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm = plan_text_of(b.stage(Stage::Assemble));
        let bt = plan_text_of(b.stage(Stage::Boot));
        (asm, bt)
    };
    let initramfs = format!(
        "chroot /mnt/bko-target sh -c {}\n",
        crate::load::shell_quote(commands::UPDATE_INITRAMFS_RESUME)
    );
    // No --key-file: the temporary key, replaced.
    let (asm, bt) = plan("/crypto_keyfile.bin", "luks", &[]);
    assert!(
        asm.contains(&format!(
            "dd if=/dev/urandom of={RUN_DIR}/keys/cryptdata bs=64 count=1 status=none\n"
        )),
        "{asm}"
    );
    assert!(
        asm.contains(&format!(" --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3\n")),
        "{asm}"
    );
    let add = bt.find(&format!("# cryptdata: the restored key file /crypto_keyfile.bin, unless it opens /dev/vdb3 already\nsh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n# cryptdata: the temporary key, removed while it still opens /dev/vdb3\nsh -c '[ ! -e {RUN_DIR}/keys/cryptdata ] || {{ cryptsetup open --test-passphrase --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {RUN_DIR}/keys/cryptdata ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; }}'\n")).expect(&bt);
    assert!(add < bt.find(&initramfs).expect(&bt), "{bt}");
    // --key-file: its key made it and stays; the restored key file joins it.
    let (asm, bt) = plan(
        "/crypto_keyfile.bin",
        "luks",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(
        !asm.contains("/dev/urandom") && !asm.contains(&format!("{RUN_DIR}/keys/")),
        "{asm}"
    );
    assert!(
        asm.contains(" --key-file=/root/disk-passphrase /dev/vdb3\n")
            && asm
                .contains("cryptsetup open --key-file=/root/disk-passphrase --persistent --allow-discards /dev/vdb3 cryptdata\n# LUKS2 on /dev/vdb3: cryptsetup open exits 0 even when it can't make the flags persistent\n# check: /dev/vdb3's LUKS2 header has exactly the source's persistent flags (allow-discards) (read back by bko-holt's own probe)\n"),
        "{asm}"
    );
    let add = bt
        .find(
            "# cryptdata: the restored key file /crypto_keyfile.bin, a keyslot beside --key-file's, unless it opens /dev/vdb3 already\n\
             sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n",
        )
        .expect(&bt);
    assert!(add < bt.find(&initramfs).expect(&bt), "{bt}");
    assert!(
        !bt.contains("luksRemoveKey"),
        "--key-file's keyslot stays: {bt}"
    );
    // A key on another device (systemd's path:device): nothing to add.
    let (_, bt) = plan(
        "/backshot1/keys/disk-passphrase:LABEL=BKOBACKUP",
        "luks",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(
        !bt.contains("luksAddKey")
            && !bt.contains("luksRemoveKey")
            && !bt.contains("--test-passphrase"),
        "{bt}"
    );
    // A raw key device (a USB stick's by-id name) isn't in the restored
    // tree either: nothing added, the boot stage doesn't stop on it.
    let (_, bt) = plan(
        "/dev/disk/by-id/usb-Stick_0001-0:0",
        "luks,keyfile-size=4096",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(
        !bt.contains("luksAddKey") && !bt.contains("--test-passphrase"),
        "{bt}"
    );
    // keyfile-offset= and keyfile-size=: the keyslot is those bytes, both ways.
    let (_, bt) = plan(
        "/etc/keys/root.key",
        "luks,keyfile-offset=512,keyfile-size=4096",
        &[],
    );
    assert!(bt.contains(&format!("sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/etc/keys/root.key --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 /mnt/bko-target/etc/keys/root.key ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n")), "{bt}");
    let (_, bt) = plan(
        "/etc/keys/root.key",
        "luks,keyfile-offset=512,keyfile-size=4096",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(
        bt.contains("sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/etc/keys/root.key --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 /mnt/bko-target/etc/keys/root.key ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n"),
        "{bt}"
    );
}

/// Audit 2026-12-14 crypto-4: a second disk, a LUKS2 data container that
/// crypttab opens with no key field (`none`) and whose key file systemd
/// finds by name, /etc/cryptsetup-keys.d/data.key: the source unlocks it
/// unattended.  The restore makes a new passphrase's keyslot; the key file
/// must get its keyslot too, or load must say it won't open the container.
#[test]
#[ignore = "crypto-4: a systemd-found key file gets no keyslot"]
fn a_key_file_systemd_finds_by_name_is_not_left_without_its_keyslot_silently() {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let root_uuid = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let data_uuid = "da7ada7a-0000-4000-8000-000000000004";
    let t = elementary(true);
    let fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    t.disk("vdc", "254:32", &luks::sample::luks2_plain(data_uuid, ""), 512)
        .file("/sys/block/vdc/device/model", "")
        .disk("dm-3", "253:3", &fs, 512)
        .file("/sys/block/dm-3/dm/name", "data\n")
        .file(
            "/sys/block/dm-3/dm/uuid",
            format!("CRYPT-LUKS2-{}-data\n", data_uuid.replace('-', "")),
        )
        .file("/sys/block/dm-3/slaves/vdc", "")
        .file("/sys/block/vdc/holders/dm-3", "")
        .symlink("/dev/mapper/data", "../dm-3")
        .file(
            "/etc/crypttab",
            format!("cryptdata UUID={root_uuid} none luks\ndata UUID={data_uuid} none luks\n"),
        )
        .file("/etc/cryptsetup-keys.d/data.key", "0123456789abcdef");
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(s(&v, &["storage", "crypttab", "1", "resolves_to"]), "vdc");
    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into()), ("vdc".into(), "vdd".into())],
            ..Mapping::default()
        },
    );
    let steps: String = b.stages.iter().map(|(_, c)| plan_text_of(c)).collect();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        steps
            .lines()
            .any(|l| l.starts_with("cryptsetup luksFormat ") && l.ends_with(" /dev/vdd")),
        "{steps}"
    );
    let all = format!("{steps}{}", b.notes.join("\n"));
    assert!(
        all.contains("cryptsetup-keys.d") || all.contains("data.key"),
        "no keyslot for /etc/cryptsetup-keys.d/data.key, and nothing said: notes {:?}\n{steps}",
        b.notes
    );
}

/// OG4 C-LOAD: `luks_restored_key_file_with_and_without_key_file` on a
/// LUKS1 container (Manjaro's Calamares pattern: the passphrase in slot 0,
/// /crypto_keyfile.bin in slot 1, the key file in the initramfs, GRUB's
/// cryptodisk), its header as guix15-lvm's dump records one.  luksFormat
/// is LUKS1's (--type=luks1, the source's PBKDF2 iterations, the volume
/// key made with the source's digest iterations), never argon2 (GRUB reads
/// a LUKS1 container's PBKDF2 keyslots only); the restored key file's
/// keyslot is added (and the temporary key removed) before the initramfs
/// is made and before grub-install, and nothing touches the restored
/// /etc/default/grub's GRUB_ENABLE_CRYPTODISK=y.
#[test]
fn luks1_restored_key_file_with_and_without_key_file() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let uuid = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let plan = |key: &str, opts: &str, extra: &[&str]| {
        let t = elementary_with(true, true);
        t.file(
            "/etc/crypttab",
            format!("cryptdata UUID={uuid} {key} {opts}\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(s(&v, &["storage", "crypttab", "0", "key_file"]), key);
        // The header as dump reads it: guix15-lvm's fields.
        let c = v
            .at(&["storage", "disks", "0", "partitions", "2", "content"])
            .cloned()
            .unwrap();
        for (k, want) in [
            ("type", "\"crypto_LUKS\""),
            ("version", "\"1\""),
            ("cipher", "\"aes-xts-plain64\""),
            ("hash", "\"sha256\""),
            ("key_bits", "512"),
            ("data_offset_bytes", "2097152"),
            ("keyslots_active", "2"),
            ("mk_iterations", "452753"),
            ("keyslot_iterations", "7598376"),
        ] {
            assert_eq!(
                c.get(k).map(Value::compact).as_deref(),
                Some(want),
                "{k}: {}",
                c.compact()
            );
        }
        assert_eq!(
            s(
                &v,
                &["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"]
            ),
            "y"
        );
        let l = Layout::from_json(v).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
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
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm = plan_text_of(b.stage(Stage::Assemble));
        let bt = plan_text_of(b.stage(Stage::Boot));
        for t in [&asm, &bt] {
            assert!(
                !t.contains("argon2") && !t.contains("--pbkdf=") && !t.contains("--type=luks2"),
                "LUKS1 is PBKDF2's only: {t}"
            );
            assert!(!t.contains("GRUB_ENABLE_CRYPTODISK"), "{t}");
        }
        (asm, bt)
    };
    let initramfs = format!(
        "chroot /mnt/bko-target sh -c {}\n",
        crate::load::shell_quote(commands::UPDATE_INITRAMFS_RESUME)
    );
    let ordered = |bt: &str, add: usize| {
        let i = bt.find(&initramfs).expect(bt);
        let g = bt.find("grub-install").expect(bt);
        assert!(
            add < i && add < g,
            "the keyslot before the initramfs and GRUB: {bt}"
        );
    };
    let vk = format!("{RUN_DIR}/keys/cryptdata.volume-key");
    let format_luks1 = |key: &str| {
        format!(
            "cryptsetup luksFormat --batch-mode --type=luks1 --volume-key-file={vk} --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 --offset=4096 --pbkdf-force-iterations=7598376 --uuid={uuid} --key-file={key} /dev/vdb3\n"
        )
    };
    let digest = |asm: &str| {
        assert!(
            asm.contains(&format!(
                "dd if=/dev/urandom of={vk} bs=64 count=1 status=none\n"
            )) && asm.contains(&format!(" luks1-digest /dev/vdb3 {vk} 452753\n"))
                && asm.contains(&format!("rm -f {vk}\n")),
            "{asm}"
        );
    };
    // No --key-file: the temporary key, replaced.
    let (asm, bt) = plan("/crypto_keyfile.bin", "luks", &[]);
    assert!(
        asm.contains(&format!(
            "dd if=/dev/urandom of={RUN_DIR}/keys/cryptdata bs=64 count=1 status=none\n"
        )),
        "{asm}"
    );
    assert!(
        asm.contains(&format_luks1(&format!("{RUN_DIR}/keys/cryptdata"))),
        "{asm}"
    );
    digest(&asm);
    let add = bt.find(&format!("# cryptdata: the restored key file /crypto_keyfile.bin, unless it opens /dev/vdb3 already\nsh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n# cryptdata: the temporary key, removed while it still opens /dev/vdb3\nsh -c '[ ! -e {RUN_DIR}/keys/cryptdata ] || {{ cryptsetup open --test-passphrase --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {RUN_DIR}/keys/cryptdata ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; }}'\n")).expect(&bt);
    ordered(&bt, add);
    // --key-file (the typed passphrase): its key made it and stays; the
    // restored key file joins it.
    let (asm, bt) = plan(
        "/crypto_keyfile.bin",
        "luks",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(
        !asm.contains(&format!("of={RUN_DIR}/keys/cryptdata ")),
        "no temporary key: {asm}"
    );
    assert!(
        asm.contains(&format_luks1("/root/disk-passphrase")),
        "{asm}"
    );
    assert!(
        asm.contains("cryptsetup open --key-file=/root/disk-passphrase /dev/vdb3 cryptdata\n"),
        "{asm}"
    );
    digest(&asm);
    let add = bt
        .find(
            "# cryptdata: the restored key file /crypto_keyfile.bin, a keyslot beside --key-file's, unless it opens /dev/vdb3 already\n\
             sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n",
        )
        .expect(&bt);
    ordered(&bt, add);
    assert!(
        !bt.contains("luksRemoveKey"),
        "--key-file's keyslot stays: {bt}"
    );
    // keyfile-offset= and keyfile-size=: the keyslot is those bytes, both ways.
    let (_, bt) = plan(
        "/etc/keys/root.key",
        "luks,keyfile-offset=512,keyfile-size=4096",
        &[],
    );
    let add = bt.find(&format!("sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/etc/keys/root.key --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 /mnt/bko-target/etc/keys/root.key ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n# cryptdata: the temporary key, removed while it still opens /dev/vdb3\nsh -c '[ ! -e {RUN_DIR}/keys/cryptdata ] || {{ cryptsetup open --test-passphrase --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {RUN_DIR}/keys/cryptdata ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; }}'\n")).expect(&bt);
    ordered(&bt, add);
    let (_, bt) = plan(
        "/etc/keys/root.key",
        "luks,keyfile-offset=512,keyfile-size=4096",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    let add = bt.find("sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/etc/keys/root.key --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 /mnt/bko-target/etc/keys/root.key ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n").expect(&bt);
    ordered(&bt, add);
}

/// OG4 C-LOAD, user item cload-1: Manjaro's Calamares pattern whole, /boot
/// inside the LUKS1 root and `GRUB_ENABLE_CRYPTODISK=y`, restored without
/// --key-file.  GRUB asks for a passphrase to read /boot before any
/// initramfs runs, and it can't use `/crypto_keyfile.bin`, which is inside
/// the container.  load once made the container with a temporary key,
/// added the restored key file and removed the temporary key: the key file
/// was the container's only keyslot, no passphrase opened it, and the
/// restored system stopped at GRUB's prompt.
///
/// Now the temporary key still makes it, and assemble asks for a new
/// passphrase (cryptsetup luksAddKey on the terminal, at the temporary
/// key's cost: the source's first keyslot's), which stays beside the
/// restored key file's keyslot, as the source had both; its key is a
/// `passphrase` to ask for (plan.json's keys, bko-rescue asks for it), and
/// under --json, where nothing prompts, a `key_needed` problem until
/// --key-file gives it.  With --key-file the plan is as before: its keyslot
/// stays and the key file joins it.  Also: /boot on a LUKS1 container of
/// its own (only that one asks; the root's, unlocked by the initramfs,
/// doesn't); /boot on a plain partition with `GRUB_ENABLE_CRYPTODISK=y`
/// (`luks1_restored_key_file_with_and_without_key_file`), and /boot inside
/// without it, are as before.
#[test]
fn luks1_grub_cryptodisk_boot_inside_needs_a_passphrase() {
    use crate::load::{
        Parsed, Stage, codes::ProblemCode, commands, layout::Layout, target::Mapping,
    };
    let uuid = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let boot_uuid = "b0b01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    // The dump: /boot inside the root's container (BOOT_INSIDE), else on
    // vda2 as elementary has it, plain or (SEPARATE) a LUKS1 container of
    // its own, cryptboot, whose key file the restored root holds; without
    // CRYPTODISK, /etc/default/grub's GRUB_ENABLE_CRYPTODISK is n.
    let dump_v = |boot_inside: bool, separate: bool, cryptodisk: bool| {
        let t = elementary_with(true, true);
        t.file(
            "/etc/crypttab",
            format!("cryptdata UUID={uuid} /crypto_keyfile.bin luks\n"),
        );
        if boot_inside {
            t.file(
                "/proc/self/mountinfo",
                "26 1 253:1 / / rw,noatime shared:1 - ext4 /dev/mapper/data-root rw,errors=remount-ro\n28 26 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n",
            )
            .file(
                "/etc/fstab",
                format!("UUID={ELEMENTARY_ESP_ID}  /boot/efi  vfat  umask=0077  0  0\n/dev/mapper/data-root  /  ext4  noatime,errors=remount-ro  0  0\n/dev/mapper/data-swap  none  swap  defaults  0  0\n"),
            );
        }
        let mut v = run(&t, true, FakeRunner::default());
        assert_eq!(
            s(
                &v,
                &["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"]
            ),
            "y"
        );
        let boot_mount = v
            .at(&["storage", "mounts"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .position(|m| m.get("target").and_then(Value::as_str) == Some("/boot"));
        assert_eq!(boot_mount.is_none(), boot_inside, "/boot is the root's");
        if !cryptodisk {
            v.at_mut(&["boot", "grub", "default_grub"])
                .unwrap()
                .put("GRUB_ENABLE_CRYPTODISK", "n");
        }
        if separate {
            // vda2 the LUKS1 container (the root's header, its own UUID),
            // its ext4 on dm-9, cryptboot.
            let parts = ["storage", "disks", "0", "partitions"];
            let mut luks = v
                .at(&[&parts[..], &["2", "content"]].concat())
                .cloned()
                .unwrap();
            luks.put("uuid", boot_uuid);
            let ext = v
                .at(&[&parts[..], &["1", "content"]].concat())
                .cloned()
                .unwrap();
            let mut dm = v.at(&["storage", "dm_devices", "0"]).cloned().unwrap();
            assert_eq!(dm.at(&["dm", "dm_name"]).and_then(Value::as_str), Some("cryptdata"));
            dm.put("name", "dm-9");
            dm.put("path", "/dev/dm-9");
            dm.put("slaves", Value::Arr(vec!["vda2".into()]));
            dm.put("holders", Value::Arr(vec![]));
            dm.put("links", Value::Arr(vec![]));
            dm.put("content", ext);
            let size = v
                .at(&[&parts[..], &["1", "size_bytes"]].concat())
                .and_then(Value::as_u64)
                .unwrap();
            dm.put("size_bytes", size - 2 * 1024 * 1024);
            let d = dm.get_mut("dm").unwrap();
            d.put("dm_name", "cryptboot");
            d.put("mapper_path", "/dev/mapper/cryptboot");
            if d.get("luks_uuid").is_some() {
                d.put("luks_uuid", boot_uuid);
            }
            if d.get("uuid").is_some() {
                d.put("uuid", format!("CRYPT-LUKS1-{}-cryptboot", boot_uuid.replace('-', "")));
            }
            let p1 = v.at_mut(&[&parts[..], &["1"]].concat()).unwrap();
            p1.put("content", luks);
            p1.put("holders", Value::Arr(vec!["dm-9".into()]));
            v.at_mut(&["storage", "dm_devices"])
                .and_then(Value::as_array_mut)
                .unwrap()
                .push(dm);
            let m = &mut v
                .at_mut(&["storage", "mounts"])
                .and_then(Value::as_array_mut)
                .unwrap()[boot_mount.unwrap()];
            m.put("device", "dm-9");
            m.put("source", "/dev/mapper/cryptboot");
            for f in v
                .at_mut(&["storage", "fstab"])
                .and_then(Value::as_array_mut)
                .unwrap()
            {
                if f.get("file").and_then(Value::as_str) == Some("/boot") {
                    f.put("resolves_to", "dm-9");
                }
            }
            let mut tab = v.at(&["storage", "crypttab", "0"]).cloned().unwrap();
            tab.put("name", "cryptboot");
            tab.put("device", format!("UUID={boot_uuid}"));
            tab.put("key_file", "/etc/keys/boot.key");
            tab.put("resolves_to", "vda2");
            v.at_mut(&["storage", "crypttab"])
                .and_then(Value::as_array_mut)
                .unwrap()
                .push(tab);
        }
        v
    };
    let dump = |boot_inside: bool, separate: bool, cryptodisk: bool| {
        Layout::from_json(dump_v(boot_inside, separate, cryptodisk)).unwrap()
    };
    let plan = |l: &Layout, extra: &[&str]| {
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
            unreachable!()
        };
        let b = commands::build(
            l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        );
        let keys: Vec<(String, &str, bool)> = b
            .keys
            .iter()
            .map(|k| (k.names[0].clone(), k.unlock, k.given))
            .collect();
        (
            b.coded_problems(),
            keys,
            plan_text_of(b.stage(Stage::Assemble)),
            plan_text_of(b.stage(Stage::Boot)),
        )
    };
    let tmp = format!("{RUN_DIR}/keys/cryptdata");
    let ask = format!(
        "# cryptdata: GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y) and asks for a passphrase before crypttab's key file /crypto_keyfile.bin can be read: asks for the new passphrase, a keyslot beside the key file's, as the source had\ncryptsetup luksAddKey --key-file={tmp} --pbkdf-force-iterations=7598376 /dev/vdb3\n"
    );
    let replaced = format!(
        "sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file={tmp} /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac'\n# cryptdata: the temporary key, removed while it still opens /dev/vdb3\nsh -c '[ ! -e {tmp} ] || {{ cryptsetup open --test-passphrase --key-file={tmp} /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {tmp} ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; }}'\n"
    );
    // A container GRUB reads: the same, or, with the temporary key gone
    // (a reboot cleared RUN_DIR), the passphrase asked for instead.
    let fallback = |tmp: &str, dev: &str, file: &str| {
        format!(
            "cryptsetup open --test-passphrase --key-file=/mnt/bko-target{file} {dev} 2>/dev/null; s=$?; case $s in 0) : ;; 2) if [ -e {tmp} ]; then cryptsetup luksAddKey --key-file={tmp} {dev} /mnt/bko-target{file}; else cryptsetup luksAddKey {dev} /mnt/bko-target{file}; fi || exit ;; *) echo \"cryptsetup open --test-passphrase on {dev}: exit $s\" >&2; exit $s ;; esac; [ ! -e {tmp} ] || {{ cryptsetup open --test-passphrase --key-file={tmp} {dev} 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey {dev} {tmp} ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on {dev}: exit $s\" >&2; exit $s ;; esac; }}"
        )
    };
    let l = dump(true, false, true);
    // Text mode: the temporary key makes it, the passphrase is asked for
    // (after the volume key's digest, before open), and boot replaces the
    // temporary key with the key file: the passphrase's keyslot stays.
    let (p, keys, asm, bt) = plan(&l, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(
        asm.contains(&format!("of={tmp} bs=64 count=1 status=none\n"))
            && asm.contains(&format!(" --key-file={tmp} /dev/vdb3\n")),
        "{asm}"
    );
    let at = asm.find(&ask).expect(&asm);
    let digest = asm.find(" luks1-digest /dev/vdb3 ").expect(&asm);
    let open = asm
        .find(&format!("cryptsetup open --key-file={tmp} /dev/vdb3 cryptdata\n"))
        .expect(&asm);
    assert!(digest < at && at < open, "{asm}");
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    assert!(
        bt.contains(&fallback(&tmp, "/dev/vdb3", "/crypto_keyfile.bin")),
        "{bt}"
    );
    assert!(!bt.contains(&replaced), "{bt}");
    // --json: nothing prompts, so the passphrase is a key_needed problem
    // that says what to give.
    let (p, keys, _, _) = plan(&l, &["--json"]);
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    let k: Vec<_> = p
        .iter()
        .filter(|x| x.code == ProblemCode::KeyNeeded)
        .collect();
    assert_eq!(k.len(), 1, "{p:?}");
    assert_eq!(k[0].str_field("name"), Some("cryptdata"));
    assert!(
        k[0].text.contains("GRUB") && k[0].text.contains("--key-file cryptdata=FILE"),
        "{}",
        k[0].text
    );
    // With --key-file (text or --json) the plan is as before: its key makes
    // it and stays, the key file joins it, nothing asks.
    for json in [false, true] {
        let mut a = vec!["--key-file", "cryptdata=/root/disk-passphrase"];
        if json {
            a.push("--json");
        }
        let (p, keys, asm, bt) = plan(&l, &a);
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(keys, [("cryptdata".to_string(), "passphrase", true)]);
        assert!(!asm.contains("luksAddKey") && !asm.contains(&format!("of={tmp} ")), "{asm}");
        assert!(bt.contains(" 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin ;; "), "{bt}");
        assert!(!bt.contains("luksRemoveKey"), "{bt}");
    }
    // /boot on a plain partition, or GRUB not reading /boot through LUKS:
    // as before, the key file the only key.
    for (inside, cryptodisk) in [(false, true), (true, false)] {
        let (p, keys, asm, bt) = plan(&dump(inside, false, cryptodisk), &[]);
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(keys, [("cryptdata".to_string(), "temporary", false)]);
        assert!(!asm.contains("luksAddKey"), "{asm}");
        assert!(bt.contains(&replaced), "{bt}");
    }
    // /boot on cryptboot, a LUKS1 container of its own: GRUB reads that
    // one, so it asks; the root's is the initramfs's, as before.
    let l = dump(false, true, true);
    let (p, keys, asm, bt) = plan(&l, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(
        keys,
        [
            ("cryptdata".to_string(), "temporary", false),
            ("cryptboot".to_string(), "passphrase", false)
        ]
    );
    let boot_tmp = format!("{RUN_DIR}/keys/cryptboot");
    assert!(
        asm.contains(&format!("# cryptboot: GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y) and asks for a passphrase before crypttab's key file /etc/keys/boot.key can be read: asks for the new passphrase, a keyslot beside the key file's, as the source had\ncryptsetup luksAddKey --key-file={boot_tmp} --pbkdf-force-iterations=7598376 /dev/vdb2\n")),
        "{asm}"
    );
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    assert!(bt.contains(&replaced), "{bt}");
    assert!(
        bt.contains(&fallback(&boot_tmp, "/dev/vdb2", "/etc/keys/boot.key")),
        "{bt}"
    );
    let (p, _, _, _) = plan(&l, &["--json"]);
    let k: Vec<_> = p
        .iter()
        .filter(|x| x.code == ProblemCode::KeyNeeded)
        .filter_map(|x| x.str_field("name"))
        .collect();
    assert_eq!(k, ["cryptboot"], "{p:?}");
    // GRUB_ENABLE_CRYPTODISK=y left in /etc/default/grub under another
    // loader (moved to systemd-boot): GRUB reads nothing, as before.
    let mut v = dump_v(true, false, true);
    v.at_mut(&["boot", "loader"]).unwrap().put("name", "systemd-boot");
    let (p, keys, asm, bt) = plan(&Layout::from_json(v).unwrap(), &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "temporary", false)]);
    assert!(!asm.contains("luksAddKey"), "{asm}");
    assert!(bt.contains(&replaced), "{bt}");
    // A /boot mount whose device isn't recorded: not judged by /'s.
    let mut v = dump_v(false, true, true);
    for m in v
        .at_mut(&["storage", "mounts"])
        .and_then(Value::as_array_mut)
        .unwrap()
    {
        if m.get("target").and_then(Value::as_str) == Some("/boot") {
            m.put("device", Value::Null);
        }
    }
    let (_, keys, asm, _) = plan(&Layout::from_json(v).unwrap(), &[]);
    assert!(keys.iter().all(|k| k.1 == "temporary"), "{keys:?}");
    assert!(!asm.contains("luksAddKey"), "{asm}");
    // /boot's btrfs over cryptboot and the root's LV (cryptdata's): GRUB
    // reads both containers, so both ask.
    let mut v = dump_v(false, true, true);
    let root = v
        .at(&["storage", "mounts"])
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|m| m.get("target").and_then(Value::as_str) == Some("/"))
        .and_then(|m| m.get("device").and_then(Value::as_str))
        .unwrap()
        .to_string();
    let fs = crate::json::parse(&format!(
        r#"{{"uuid": "5e5e5e5e-0000-4000-8000-000000000001", "devices": ["dm-9", "{root}"], "subvolumes": []}}"#
    ))
    .unwrap();
    match v.at_mut(&["storage", "btrfs"]) {
        Some(Value::Arr(a)) => a.push(fs),
        _ => v.at_mut(&["storage"]).unwrap().put("btrfs", Value::Arr(vec![fs])),
    }
    let (_, keys, _, _) = plan(&Layout::from_json(v).unwrap(), &[]);
    assert_eq!(
        keys,
        [
            ("cryptdata".to_string(), "passphrase", false),
            ("cryptboot".to_string(), "passphrase", false)
        ]
    );
}

/// pearOS NiceC0re 2026.11 (docs/design/pearos.md, "Real run"): its
/// Calamares makes a LUKS1 root holding /boot (GRUB_ENABLE_CRYPTODISK=y)
/// with the passphrase in slot 0 and /crypto_keyfile.bin in slot 1, but
/// writes crypttab's key field as `none`; mkinitcpio's FILES carries the
/// key file and the stock encrypt hook opens GRUB's `cryptdevice=` with it
/// by itself.  The restore once made the passphrase's keyslot only, and
/// the restored initramfs asked for the passphrase again.
///
/// Now the dump records the hook's key file (`boot.initramfs.encrypt_key`)
/// and load gives it its keyslot back, as for crypttab's (Manjaro's): the
/// temporary key makes the container, assemble asks for the new
/// passphrase beside it, boot adds the restored key file and removes the
/// temporary key; with --key-file its keyslot stays and the key file
/// joins it.  A crypttab key file stays crypttab's, the plan unchanged by
/// the new field; a key file missing at the dump, another container's
/// cryptdevice=, sd-encrypt or an older dump (no field): no keyslot added.
#[test]
fn luks1_mkinitcpio_files_key_file_pearos() {
    use crate::load::{
        Parsed, Stage, codes::ProblemCode, commands, layout::Layout, target::Mapping,
    };
    let uuid = "e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let pear_conf = "MODULES=()\nBINARIES=()\nFILES=(/crypto_keyfile.bin)\nHOOKS=(base udev autodetect microcode kms modconf block keyboard keymap consolefont plymouth encrypt filesystems fsck)\n";
    // The dump: /boot inside the root's container (BOOT_INSIDE), crypttab's
    // key field KEY, mkinitcpio.conf CONF, GRUB's cryptdevice= CRYPTDEVICE,
    // the key file on the disk when KEYFILE.
    // An empty CRYPTDEVICE: GRUB's line has none, and /proc/cmdline (the
    // running kernel's) has the pearOS one, which the dump doesn't read.
    let dump_with = |luks1: bool, boot_inside: bool, key: &str, conf: &str, cryptdevice: &str, keyfile: bool| {
        let t = elementary_with(true, luks1);
        t.file("/etc/crypttab", format!("cryptdata UUID={uuid} {key} luks\n"))
            .file("/etc/mkinitcpio.conf", conf);
        if boot_inside {
            t.file(
                "/proc/self/mountinfo",
                "26 1 253:1 / / rw,noatime shared:1 - ext4 /dev/mapper/data-root rw,errors=remount-ro\n28 26 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n",
            )
            .file(
                "/etc/fstab",
                format!("UUID={ELEMENTARY_ESP_ID}  /boot/efi  vfat  umask=0077  0  0\n/dev/mapper/data-root  /  ext4  noatime,errors=remount-ro  0  0\n/dev/mapper/data-swap  none  swap  defaults  0  0\n"),
            );
        }
        if keyfile {
            t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        }
        if cryptdevice.is_empty() {
            t.file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-linux cryptdevice=UUID={uuid}:cryptdata root=/dev/mapper/data-root rw\n"));
        } else {
            let grub = std::fs::read_to_string(t.p("/etc/default/grub")).unwrap();
            t.file(
                "/etc/default/grub",
                format!("{grub}GRUB_CMDLINE_LINUX='cryptdevice={cryptdevice} root=/dev/mapper/data-root'\n"),
            );
        }
        let status = std::fs::read_to_string(t.p("/var/lib/dpkg/status")).unwrap();
        t.file(
            "/var/lib/dpkg/status",
            format!("{status}Package: mkinitcpio\nStatus: install ok installed\nArchitecture: amd64\nVersion: 42.2-1\n\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitcpio");
        v
    };
    let dump = |boot_inside: bool, key: &str, conf: &str, cryptdevice: &str, keyfile: bool| {
        dump_with(true, boot_inside, key, conf, cryptdevice, keyfile)
    };
    let pear = |boot_inside: bool| {
        dump(boot_inside, "none", pear_conf, &format!("UUID={uuid}:cryptdata"), true)
    };
    let plan = |v: &Value, extra: &[&str]| {
        let l = Layout::from_json(v.clone()).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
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
        let keys: Vec<(String, &str, bool)> = b
            .keys
            .iter()
            .map(|k| (k.names[0].clone(), k.unlock, k.given))
            .collect();
        (
            b.coded_problems(),
            keys,
            plan_text_of(b.stage(Stage::Assemble)),
            plan_text_of(b.stage(Stage::Boot)),
            b.notes.clone(),
        )
    };
    let without_field = |v: &Value| {
        let mut v = v.clone();
        let i = v.at(&["boot", "initramfs"]).unwrap();
        let mut o = crate::json::Obj::new();
        if let Value::Obj(m) = i {
            for (k, x) in m.iter().filter(|(k, _)| k.as_str() != "encrypt_key") {
                o.put(k, x.clone());
            }
        }
        v.at_mut(&["boot"]).unwrap().put("initramfs", o.build());
        v
    };
    let tmp = format!("{RUN_DIR}/keys/cryptdata");
    let v = pear(true);
    assert_eq!(
        v.at(&["boot", "initramfs", "encrypt_key"]).map(Value::compact).as_deref(),
        Some(format!(r#"{{"file":"/crypto_keyfile.bin","present":true,"cryptdevice":["UUID={uuid}:cryptdata"]}}"#).as_str())
    );
    // Without --key-file: the temporary key makes it, the new passphrase
    // is asked for beside it, and boot replaces the temporary key with the
    // restored key file, before the initramfs and GRUB.
    let (p, keys, asm, bt, _) = plan(&v, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(
        asm.contains(&format!("# cryptdata: mkinitcpio's encrypt hook unlocks it with the key file /crypto_keyfile.bin (FILES=) on the restored system; until that's restored, a temporary key, and a new passphrase beside it\ndd if=/dev/urandom of={tmp} bs=64 count=1 status=none\n")),
        "{asm}"
    );
    assert!(
        asm.contains(&format!(" --pbkdf-force-iterations=7598376 --uuid={uuid} --key-file={tmp} /dev/vdb3\n"))
            && !asm.contains("asks for the new passphrase\ncryptsetup luksFormat"),
        "{asm}"
    );
    let ask = asm
        .find(&format!("# cryptdata: crypttab gives it no key file, and mkinitcpio's encrypt hook opens it with /crypto_keyfile.bin (FILES=): asks for the new passphrase, a keyslot beside the key file's, as the source had\ncryptsetup luksAddKey --key-file={tmp} --pbkdf-force-iterations=7598376 /dev/vdb3\n"))
        .expect(&asm);
    let open = asm
        .find(&format!("cryptsetup open --key-file={tmp} /dev/vdb3 cryptdata\n"))
        .expect(&asm);
    assert!(ask < open, "{asm}");
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    let add = format!(
        "# cryptdata: the restored key file /crypto_keyfile.bin (mkinitcpio's FILES=, which its encrypt hook opens it with), a keyslot beside the new passphrase (unless it opens /dev/vdb3 already), added with the temporary key, which is then removed (or, with it gone, with that passphrase, asked for)\nsh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) if [ -e {tmp} ]; then cryptsetup luksAddKey --key-file={tmp} /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin; else cryptsetup luksAddKey /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin; fi || exit ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; [ ! -e {tmp} ] || {{ cryptsetup open --test-passphrase --key-file={tmp} /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup luksRemoveKey /dev/vdb3 {tmp} ;; 2) : ;; *) echo \"cryptsetup open --test-passphrase on /dev/vdb3: exit $s\" >&2; exit $s ;; esac; }}'\n"
    );
    let at = bt.find(&add).expect(&bt);
    assert_eq!(bt.matches("luksAddKey --key-file=").count(), 1, "{bt}");
    let i = bt.find("mkinitcpio -P").expect(&bt);
    let g = bt.find("grub-install").expect(&bt);
    assert!(at < i && at < g, "the keyslot before the initramfs and GRUB: {bt}");
    // --json: nothing prompts; the new passphrase is the one key_needed.
    let (p, _, _, _, _) = plan(&v, &["--json"]);
    let k: Vec<_> = p.iter().filter(|x| x.code == ProblemCode::KeyNeeded).collect();
    assert_eq!(k.len(), 1, "{p:?}");
    assert_eq!(k[0].str_field("name"), Some("cryptdata"));
    // --key-file (text or --json): its key makes it and stays, the key
    // file joins it, nothing asks.
    for json in [false, true] {
        let mut a = vec!["--key-file", "cryptdata=/root/disk-passphrase"];
        if json {
            a.push("--json");
        }
        let (p, keys, asm, bt, _) = plan(&v, &a);
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(keys, [("cryptdata".to_string(), "passphrase", true)]);
        assert!(!asm.contains("luksAddKey") && !asm.contains(&format!("of={tmp} ")), "{asm}");
        assert!(
            bt.contains("# cryptdata: the restored key file /crypto_keyfile.bin (mkinitcpio's FILES=, which its encrypt hook opens it with), a keyslot beside --key-file's, unless it opens /dev/vdb3 already\nsh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb3 2>/dev/null; s=$?; case $s in 0) : ;; 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin ;; "),
            "{bt}"
        );
        assert!(!bt.contains("luksRemoveKey"), "{bt}");
    }
    // An older dump (no encrypt_key): as before, the passphrase only.
    let old = plan(&without_field(&v), &[]);
    assert!(old.0.is_empty(), "{:?}", old.0);
    assert_eq!(old.1, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(old.2.contains("asks for the new passphrase\ncryptsetup luksFormat"), "{}", old.2);
    assert!(!old.2.contains("luksAddKey") && !old.3.contains("luksAddKey") && !old.2.contains(&format!("of={tmp} ")), "{}{}", old.2, old.3);
    // /boot outside the container (no GRUB cryptodisk): the same keyslots,
    // the source's passphrase kept beside the key file's.
    let (p, keys, asm, bt, _) = plan(&pear(false), &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert_eq!(asm.matches("luksAddKey --key-file=").count(), 1, "{asm}");
    assert!(bt.contains(&add), "{bt}");
    // cryptdevice= naming it by its UUID under another name: the same.
    let (_, _, _, bt, _) = plan(&dump(true, "none", pear_conf, &format!("UUID={uuid}:luks-{uuid}"), true), &[]);
    assert!(bt.contains(&add), "{bt}");
    // The same container by PARTUUID= beside UUID=: one container, the same.
    let mut two = v.clone();
    two.at_mut(&["boot", "initramfs", "encrypt_key"]).unwrap().put(
        "cryptdevice",
        Value::Arr(vec![format!("UUID={uuid}:cryptdata").into(), "PARTUUID=e1e0e1e0-0000-4000-8000-000000000003:luks".into()]),
    );
    assert!(plan(&two, &[]).3.contains(&add));
    // A stale entry with another UUID and this container's mapper name:
    // the name isn't trusted, nothing is added.
    let stale = dump(true, "none", pear_conf, "UUID=0ddc0ffe-0000-4000-8000-000000000002:cryptdata", true);
    let (_, _, asm, bt, notes) = plan(&stale, &[]);
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(!notes.iter().any(|n| n.contains("mkinitcpio")), "{notes:?}");
    // Only /proc/cmdline (the running kernel's) names it: not read, no field.
    assert!(dump(true, "none", pear_conf, "", true).at(&["boot", "initramfs", "encrypt_key"]).is_none());
    // One keyslot in the source's header (the key file had none there):
    // nothing added, a note.
    let mut one = v.clone();
    one.at_mut(&["storage", "disks", "0", "partitions", "2", "content"]).unwrap().put("keyslots_active", 1u64);
    let (p, keys, asm, bt, notes) = plan(&one, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(asm.contains("asks for the new passphrase\ncryptsetup luksFormat"), "{asm}");
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(notes.iter().any(|n| n == "cryptdata: mkinitcpio's FILES= carries /crypto_keyfile.bin for its encrypt hook, but the source's LUKS header had 1 keyslot no token holds, so the key file had none of its own there: no keyslot of it is added, and the restored initramfs asks for the passphrase, as the source's did"), "{notes:?}");
    // Two containers under / (/'s btrfs over cryptdata's LV and a second
    // LUKS1 container, cryptboot on vda2), each named by a cryptdevice=:
    // the stock hook opens one, so neither gets a keyslot, and a note.
    let uuid2 = "b0b01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
    let mut w = v.clone();
    let parts = ["storage", "disks", "0", "partitions"];
    let mut luks = w.at(&[&parts[..], &["2", "content"]].concat()).cloned().unwrap();
    luks.put("uuid", uuid2);
    let ext = w.at(&[&parts[..], &["1", "content"]].concat()).cloned().unwrap();
    let mut dm = w.at(&["storage", "dm_devices", "0"]).cloned().unwrap();
    assert_eq!(dm.at(&["dm", "dm_name"]).and_then(Value::as_str), Some("cryptdata"));
    dm.put("name", "dm-9");
    dm.put("path", "/dev/dm-9");
    dm.put("slaves", Value::Arr(vec!["vda2".into()]));
    dm.put("holders", Value::Arr(vec![]));
    dm.put("links", Value::Arr(vec![]));
    dm.put("content", ext);
    let size = w.at(&[&parts[..], &["1", "size_bytes"]].concat()).and_then(Value::as_u64).unwrap();
    dm.put("size_bytes", size - 2 * 1024 * 1024);
    let d = dm.get_mut("dm").unwrap();
    d.put("dm_name", "cryptboot");
    d.put("mapper_path", "/dev/mapper/cryptboot");
    if d.get("luks_uuid").is_some() {
        d.put("luks_uuid", uuid2);
    }
    if d.get("uuid").is_some() {
        d.put("uuid", format!("CRYPT-LUKS1-{}-cryptboot", uuid2.replace('-', "")));
    }
    let p1 = w.at_mut(&[&parts[..], &["1"]].concat()).unwrap();
    p1.put("content", luks);
    p1.put("holders", Value::Arr(vec!["dm-9".into()]));
    w.at_mut(&["storage", "dm_devices"]).and_then(Value::as_array_mut).unwrap().push(dm);
    let root = w
        .at(&["storage", "mounts"])
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|m| m.get("target").and_then(Value::as_str) == Some("/"))
        .and_then(|m| m.get("device").and_then(Value::as_str))
        .unwrap()
        .to_string();
    let fs = crate::json::parse(&format!(
        r#"{{"uuid": "5e5e5e5e-0000-4000-8000-000000000001", "devices": ["dm-9", "{root}"], "subvolumes": []}}"#
    ))
    .unwrap();
    match w.at_mut(&["storage", "btrfs"]) {
        Some(Value::Arr(a)) => a.push(fs),
        _ => w.at_mut(&["storage"]).unwrap().put("btrfs", Value::Arr(vec![fs])),
    }
    // cryptboot alone named: it is the hook's (its own key file record).
    let mut alone = w.clone();
    alone.at_mut(&["boot", "initramfs", "encrypt_key"]).unwrap().put("cryptdevice", Value::Arr(vec![format!("UUID={uuid2}:cryptboot").into()]));
    let (_, _, _, bt, _) = plan(&alone, &[]);
    assert!(bt.contains("# cryptboot: the restored key file /crypto_keyfile.bin (mkinitcpio's FILES=, which its encrypt hook opens it with), a keyslot beside the new passphrase"), "{bt}");
    assert!(!bt.contains("# cryptdata: the restored key file"), "{bt}");
    w.at_mut(&["boot", "initramfs", "encrypt_key"]).unwrap().put(
        "cryptdevice",
        Value::Arr(vec![format!("UUID={uuid}:cryptdata").into(), format!("UUID={uuid2}:cryptboot").into()]),
    );
    let (_, _, asm, bt, notes) = plan(&w, &[]);
    assert!(!bt.contains("/mnt/bko-target/crypto_keyfile.bin") && !asm.contains("(FILES=)"), "{asm}{bt}");
    for n in ["cryptdata", "cryptboot"] {
        let want = format!("{n}: the boot entries name more than one container under / (cryptdevice=UUID={uuid2}:cryptboot, cryptdevice=UUID={uuid}:cryptdata), and mkinitcpio's encrypt hook opens one: no keyslot of its key file /crypto_keyfile.bin (FILES=) is added");
        assert!(notes.contains(&want), "{want}\n{notes:?}");
    }
    // LUKS2 (pearOS makes LUKS1; a LUKS2 container the hook opens is the
    // same): the sample header's one keyslot is systemd-tpm2's token's, so
    // no keyslot a passphrase or key file opens besides: a note, nothing
    // added; with two keyslots and no token, the key file's is added.
    let v2 = dump_with(false, true, "none", pear_conf, &format!("UUID={uuid}:cryptdata"), true);
    let (_, _, asm, bt, notes) = plan(&v2, &[]);
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(notes.iter().any(|n| n.contains("the source's LUKS header had 0 keyslots no token holds")), "{notes:?}");
    let mut v2 = v2;
    let c = v2.at_mut(&["storage", "disks", "0", "partitions", "2", "content"]).unwrap();
    let mut k1 = c.at(&["keyslots", "0"]).cloned().unwrap();
    k1.put("id", "1");
    c.get_mut("keyslots").and_then(Value::as_array_mut).unwrap().push(k1);
    c.put("tokens", Value::Arr(vec![]));
    let (p, keys, asm, bt, _) = plan(&v2, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert_eq!(asm.matches("luksAddKey --key-file=").count(), 1, "{asm}");
    assert!(asm.contains("--type=luks2") && asm.contains("--pbkdf=argon2id"), "{asm}");
    assert!(bt.contains("# cryptdata: the restored key file /crypto_keyfile.bin (mkinitcpio's FILES=, which its encrypt hook opens it with), a keyslot beside the new passphrase"), "{bt}");
    // Another container's cryptdevice=: not this one's key file.
    let other = dump(true, "none", pear_conf, "UUID=0ddc0ffe-0000-4000-8000-000000000001:other", true);
    assert!(other.at(&["boot", "initramfs", "encrypt_key"]).is_some());
    let (_, _, asm, bt, notes) = plan(&other, &[]);
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(!notes.iter().any(|n| n.contains("mkinitcpio")), "{notes:?}");
    // The key file missing when the dump was made: no keyslot, a note.
    let missing = dump(true, "none", pear_conf, &format!("UUID={uuid}:cryptdata"), false);
    assert_eq!(
        missing.at(&["boot", "initramfs", "encrypt_key", "present"]),
        Some(&Value::Bool(false))
    );
    let (p, keys, asm, bt, notes) = plan(&missing, &[]);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(keys, [("cryptdata".to_string(), "passphrase", false)]);
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    assert!(notes.iter().any(|n| n == "cryptdata: mkinitcpio's FILES= names /crypto_keyfile.bin for its encrypt hook, but there was no such file when the dump was made: no keyslot of it is added, and the restored initramfs asks for the passphrase, as the source's did"), "{notes:?}");
    // sd-encrypt: systemd's initramfs never uses it by itself; no field.
    let sd = dump(true, "none", "FILES=(/crypto_keyfile.bin)\nHOOKS=(base systemd autodetect block sd-encrypt filesystems fsck)\n", &format!("UUID={uuid}:cryptdata"), true);
    assert!(sd.at(&["boot", "initramfs", "encrypt_key"]).is_none());
    let (_, _, asm, bt, _) = plan(&sd, &[]);
    assert!(!asm.contains("luksAddKey") && !bt.contains("luksAddKey"), "{asm}{bt}");
    // Manjaro's: crypttab names the key file; the encrypt hook's field is
    // there too, and changes nothing in the plan.
    let mj = dump(true, "/crypto_keyfile.bin", pear_conf, &format!("UUID={uuid}:cryptdata"), true);
    assert!(mj.at(&["boot", "initramfs", "encrypt_key"]).is_some());
    for extra in [&[][..], &["--key-file", "cryptdata=/root/disk-passphrase"][..]] {
        let (a, b) = (plan(&mj, extra), plan(&without_field(&mj), extra));
        assert_eq!((&a.1, &a.2, &a.3, &a.4), (&b.1, &b.2, &b.3, &b.4));
        assert!(!a.3.contains("mkinitcpio's FILES="), "{}", a.3);
    }
}

/// A LUKS name bko-holt can't keep a temporary key under (`..`) and a
/// crypttab key file: `..` can't be a name under /dev/mapper either, so
/// the plan refuses it (ext-audit 002) whether it is the container's own
/// name or crypttab's for it, with or without --key-file, and nothing
/// opens or keys it.  Boot's restored key file still says
/// `key_name_unusable` with the name.
#[test]
fn luks_name_without_a_temporary_key_is_refused() {
    use crate::load::{
        Parsed, Stage, codes::ProblemCode, commands, layout::Layout, target::Mapping,
    };
    let plan = |v: &Value, extra: &[&str]| {
        let l = Layout::from_json(v.clone()).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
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
        (b.coded_problems(), plan_text_of(b.stage(Stage::Assemble)))
    };
    let t = elementary(true);
    t.file(
        "/etc/crypttab",
        "cryptdata UUID=e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a /etc/keys/root.key luks\n",
    );
    let v = run(&t, true, FakeRunner::default());
    let want = "..: a LUKS name bko-holt can't keep a temporary key under: give --key-file ..=FILE";
    let refused = "LUKS device dm-0: \"..\" can't be its name under /dev/mapper (empty, . or .., a / or control character, a leading -, or over 127 bytes)";
    let check = |problems: &[crate::load::codes::Problem]| {
        assert!(problems.iter().any(|p| p.text == refused), "{problems:?}");
        assert!(
            problems
                .iter()
                .any(|p| (p.code, p.text.as_str(), p.str_field("name"))
                    == (ProblemCode::KeyNameUnusable, want, Some(".."))),
            "{problems:?}"
        );
    };
    let unopened = |asm: &str| {
        assert!(
            !asm.contains("cryptsetup ")
                && !asm.contains("/dev/urandom")
                && !asm.contains(&format!("{RUN_DIR}/keys/")),
            "nothing opened, no temporary key: {asm}"
        );
    };
    // The container opened as `..`: the format stage refuses its temporary key.
    let dotdot = crate::json::parse(&v.compact().replace("cryptdata", "..")).unwrap();
    let (problems, asm) = plan(&dotdot, &[]);
    check(&problems);
    unopened(&asm);
    // crypttab's name for it `..` (found by its UUID): boot's restored key
    // file can't be added in the temporary key's place.
    let mut tab = v.clone();
    set_in(
        &mut tab,
        &["storage", "crypttab", "0", "name"],
        Value::from(".."),
    );
    let (problems, asm) = plan(&tab, &[]);
    check(&problems);
    unopened(&asm);
    // --key-file doesn't make `..` a device name: still refused, nothing
    // opened.
    let (problems, asm) = plan(&dotdot, &["--key-file", "..=/root/disk-passphrase"]);
    assert!(problems.iter().any(|p| p.text == refused), "{problems:?}");
    unopened(&asm);
}

/// A crypttab key the restore doesn't bring back (systemd's path:device
/// form, a key device under /dev, Debian keyscript='s name in the key
/// field) and no --key-file: refused at plan time, never a container whose
/// only keyslot is the temporary key.  With --key-file, or Debian's
/// keyscript name beside it, the plan goes ahead as before.
#[test]
fn luks_key_not_restored_needs_key_file() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let plan = |key: &str, opts: &str, extra: &[&str]| {
        let t = elementary(true);
        t.file(
            "/etc/crypttab",
            format!("cryptdata UUID=e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a {key} {opts}\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        let l = Layout::from_json(v).unwrap();
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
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
        (
            b.coded_problems(),
            plan_text_of(b.stage(Stage::Assemble)),
            plan_text_of(b.stage(Stage::Boot)),
        )
    };
    for key in [
        "/backshot1/keys/disk-passphrase:LABEL=BKOBACKUP",
        "/dev/disk/by-id/usb-Stick_0001-0:0",
        "/dev/disk/by-label/KEYSTICK",
        "cryptroot",
    ] {
        let (problems, asm, bt) = plan(key, "luks", &[]);
        assert_eq!(
            problems,
            vec![format!(
                "cryptdata: crypttab's key {key:?} isn't a file the restore brings back (it's on another device, or not a path in the restored tree): give --key-file cryptdata=FILE"
            )],
            "{key}"
        );
        assert_eq!(
            (
                problems[0].code,
                problems[0].str_field("name"),
                problems[0].str_field("key_file")
            ),
            (
                crate::load::codes::ProblemCode::KeyFileUnrestorable,
                Some("cryptdata"),
                Some(key)
            )
        );
        assert!(
            !asm.contains("/dev/urandom") && !asm.contains(&format!("{RUN_DIR}/keys/")),
            "{key}: no temporary key: {asm}"
        );
        assert!(
            !bt.contains("luksAddKey") && !bt.contains("luksRemoveKey"),
            "{bt}"
        );
    }
    // A path that climbs out of the target: refused too.
    let (problems, _, _) = plan("/etc/../../root.key", "luks", &[]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let (problems, _, _) = plan(
        "/etc/../../root.key",
        "luks",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert_eq!(
        problems,
        vec![
            "cryptdata: crypttab key file \"/etc/../../root.key\" isn't a path under the target"
                .to_string()
        ]
    );
    // Debian's keyscript=decrypt_keyctl: a name, not a file; --key-file's
    // keyslot opens it, nothing added, no problem (as before).
    let (problems, _, bt) = plan(
        "cryptroot",
        "luks,keyscript=decrypt_keyctl",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(problems.is_empty(), "{problems:?}");
    assert!(
        !bt.contains("luksAddKey") && !bt.contains("--test-passphrase"),
        "{bt}"
    );
}

fn plan_text_of(cmds: &[crate::load::commands::Cmd]) -> String {
    cmds.iter().map(crate::load::commands::Cmd::shell).collect()
}

const PVE_KV: &str = "7.0.4-1-pve";
/// Each disk's ESP: its PARTUUID and its vfat volume ID (as a serial).
const PVE_ESPS: [(&str, u32, &str); 2] = [
    (
        "e5e5e5e5-0000-4000-8000-000000000001",
        0x1234_abcd,
        "1234-ABCD",
    ),
    (
        "e5e5e5e5-0000-4000-8000-000000000002",
        0x5678_ef01,
        "5678-EF01",
    ),
];

/// Proxmox VE 9.2 as its installer lays out ZFS root (docs/design/proxmox.md):
/// Debian 13's os-release, on each disk a BIOS boot partition, a 32 MiB ESP
/// that nothing mounts and a ZFS partition; `rpool` on one disk or a mirror
/// of two; proxmox-boot-tool in systemd-boot mode with one ESP a disk in
/// /etc/kernel/proxmox-boot-uuids, the kernels and loader entries on each;
/// pmxcfs at /etc/pve; a zvol in rpool/data.  The ESPs' files are in the
/// tree where dump mounts them (/run/bko-holt/esp-ID), the mount itself
/// answered by the runner.
fn proxmox(mirror: bool) -> (Tree, FakeRunner) {
    use crate::efi::{GLOBAL, LOADER};
    let t = Tree::new(if mirror { "scn-pve-mirror" } else { "scn-pve" });
    t.debian13();
    let k = PVE_KV;
    let disks: Vec<(&str, &str)> = if mirror {
        vec![("vda", "254:0"), ("vdb", "254:16")]
    } else {
        vec![("vda", "254:0")]
    };
    let leaf = |n: &str, i: u64| {
        format!(
            r#"{{"type": "disk", "id": {i}, "guid": {}, "path": "/dev/{n}3", "whole_disk": 0}}"#,
            11 + i
        )
    };
    let tree = if mirror {
        format!(
            r#"{{"type": "mirror", "id": 0, "guid": 10, "ashift": 12, "children": [{}, {}]}}"#,
            leaf("vda", 0),
            leaf("vdb", 1)
        )
    } else {
        r#"{"type": "disk", "id": 0, "guid": 11, "path": "/dev/vda3", "whole_disk": 0, "ashift": 12}"#.to_string()
    };
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let sd = vec![5u8; 300];
    let entry = format!(
        "title    Proxmox Virtual Environment\nversion  {k}\noptions  root=ZFS=rpool/ROOT/pve-1 boot=zfs\nlinux    /EFI/proxmox/{k}/vmlinuz-{k}\ninitrd   /EFI/proxmox/{k}/initrd.img-{k}\n"
    );
    let mut order = vec![7u8, 0, 0, 0];
    for (i, (d, devno)) in disks.iter().enumerate() {
        let (partuuid, serial, id) = PVE_ESPS[i];
        let mut img = vec![0u8; 96 * MIB];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: if i == 0 {
                    "9e9e9e9e-0000-4000-8000-00000000000a"
                } else {
                    "9e9e9e9e-0000-4000-8000-00000000000b"
                },
                parts: vec![
                    (
                        BIOS_BOOT,
                        if i == 0 {
                            "9e9e9e9e-1111-4000-8000-00000000000a"
                        } else {
                            "9e9e9e9e-1111-4000-8000-00000000000b"
                        },
                        34,
                        2047,
                        0,
                        "",
                    ),
                    (ESP, partuuid, 2048, 67583, 0, ""),
                    (
                        "6a898cc3-1dd2-11b2-99a6-080020c9b98d",
                        if i == 0 {
                            "9e9e9e9e-3333-4000-8000-00000000000a"
                        } else {
                            "9e9e9e9e-3333-4000-8000-00000000000b"
                        },
                        67584,
                        184_319,
                        0,
                        "",
                    ),
                ],
            },
        );
        put(&mut img, 2048, &fat::sample::fat32(65536, serial, ""));
        let cfg = format!(
            r#"{{"version": 5000, "name": "rpool", "state": 0, "txg": 4, "pool_guid": 999, "hostname": "pve", "hostid": 305419896, "top_guid": {}, "guid": {},
                "vdev_children": 1, "vdev_tree": {tree}, "features_for_read": {{"com.delphix:hole_birth": true}}}}"#,
            if mirror { 10 } else { 11 },
            11 + i
        );
        put(
            &mut img,
            67584,
            &zfs::pack::vdev(116_736 * 512, &crate::json::parse(&cfg).unwrap()),
        );
        let major = devno.split(':').next().unwrap();
        let minor: u32 = devno.split(':').nth(1).unwrap().parse().unwrap();
        t.disk(d, devno, &img, 512)
            .partition(
                d,
                &format!("{d}1"),
                &format!("{major}:{}", minor + 1),
                1,
                34,
                2014,
                &img,
            )
            .partition(
                d,
                &format!("{d}2"),
                &format!("{major}:{}", minor + 2),
                2,
                2048,
                65536,
                &img,
            )
            .partition(
                d,
                &format!("{d}3"),
                &format!("{major}:{}", minor + 3),
                3,
                67584,
                116_736,
                &img,
            )
            .symlink(
                &format!("/dev/disk/by-partuuid/{partuuid}"),
                &format!("../../{d}2"),
            )
            .symlink(&format!("/dev/disk/by-uuid/{id}"), &format!("../../{d}2"))
            .file(
                &var(&format!("Boot000{i}")),
                efi_load_option(
                    "Linux Boot Manager",
                    2,
                    2048,
                    65536,
                    partuuid,
                    "\\EFI\\systemd\\systemd-bootx64.efi",
                ),
            );
        order.extend([i as u8, 0]);
        let esp = format!("/run/bko-holt/esp-{id}");
        t.file(&format!("{esp}/EFI/systemd/systemd-bootx64.efi"), &sd)
            .file(&format!("{esp}/EFI/BOOT/BOOTX64.EFI"), &sd)
            .file(&format!("{esp}/EFI/proxmox/{k}/vmlinuz-{k}"), "k")
            .file(&format!("{esp}/EFI/proxmox/{k}/initrd.img-{k}"), "i")
            .file(
                &format!("{esp}/loader/loader.conf"),
                "timeout 3\ndefault proxmox-*\n",
            )
            .file(&format!("{esp}/loader/entries/proxmox-{k}.conf"), &entry);
    }
    let mut loader_info = vec![6u8, 0, 0, 0];
    for c in "systemd-boot 257.9-1~deb13u1".encode_utf16().chain([0]) {
        loader_info.extend(c.to_le_bytes());
    }
    let ids: String = PVE_ESPS[..disks.len()]
        .iter()
        .map(|(_, _, id)| format!("{id}\n"))
        .collect();
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("BootOrder"), order)
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 0, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(&format!("/sys/firmware/efi/efivars/LoaderInfo-{LOADER}"), loader_info)
        .file(
            "/proc/self/mountinfo",
            "26 1 0:24 / / rw,relatime shared:1 - zfs rpool/ROOT/pve-1 rw,xattr,posixacl\n\
             27 26 0:25 / /rpool rw,relatime shared:2 - zfs rpool rw,xattr,posixacl\n\
             28 27 0:26 / /rpool/data rw,relatime shared:3 - zfs rpool/data rw,xattr,posixacl\n\
             29 26 0:27 / /var/lib/vz rw,relatime shared:4 - zfs rpool/var-lib-vz rw,xattr,posixacl\n\
             30 26 0:50 / /etc/pve rw,nosuid,nodev,relatime shared:5 - fuse /dev/fuse rw,user_id=0,group_id=0,default_permissions,allow_other\n\
             31 26 0:51 / /var/lib/lxcfs rw,nosuid,nodev,relatime shared:6 - fuse.lxcfs lxcfs rw,user_id=0,group_id=0,allow_other\n",
        )
        .file("/etc/fstab", "# <file system> <mount point> <type> <options> <dump> <pass>\nproc /proc proc defaults 0 0\n")
        .file("/etc/hostid", [0x78u8, 0x56, 0x34, 0x12])
        .file("/etc/zfs/zpool.cache", zfs::pack::packed(&crate::json::parse(r#"{"rpool": {"name": "rpool", "pool_guid": 999}}"#).unwrap()))
        .file("/etc/kernel/proxmox-boot-uuids", ids)
        .file("/etc/kernel/cmdline", "root=ZFS=rpool/ROOT/pve-1 boot=zfs\n")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initrd.img-{k}"), "i")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .symlink("/lib", "usr/lib")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "pve\n")
        .file("/proc/cmdline", format!("initrd=\\EFI\\proxmox\\{k}\\initrd.img-{k} root=ZFS=rpool/ROOT/pve-1 boot=zfs\n"));
    let pkgs = [
        ("proxmox-ve", "9.2.0"),
        ("pve-manager", "9.2.3"),
        ("pve-cluster", "9.0.6"),
        ("proxmox-kernel-helper", "9.0.4"),
        ("proxmox-default-kernel", "2.0.0"),
        ("proxmox-kernel-7.0.4-1-pve-signed", "7.0.4-1"),
        ("zfsutils-linux", "2.4.1-pve1"),
        ("zfs-initramfs", "2.4.1-pve1"),
        ("initramfs-tools", "0.148.3"),
        ("systemd-boot", "257.9-1~deb13u1"),
        ("systemd-boot-efi", "257.9-1~deb13u1"),
        ("efibootmgr", "18-2"),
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
    let vdevs = if mirror {
        r#"{"mirror-0": {"name": "mirror-0", "vdev_type": "mirror", "vdevs": {"/dev/vda3": {"name": "/dev/vda3", "vdev_type": "disk", "path": "/dev/vda3"}, "/dev/vdb3": {"name": "/dev/vdb3", "vdev_type": "disk", "path": "/dev/vdb3"}}}}"#
    } else {
        r#"{"/dev/vda3": {"name": "/dev/vda3", "vdev_type": "disk", "path": "/dev/vda3"}}"#
    };
    let fs = |name: &str, mp: &str, canmount: &str, mounted: &str| {
        format!(
            "{name}\tfilesystem\t900\t2000\t96\t{mp}\t{canmount}\t{mounted}\toff\t-\tnone\tnone\t-\t-\ton\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\t-\n"
        )
    };
    let mut runner = FakeRunner::default()
        .with("zpool list -H -o name", "rpool\n")
        .with(
            "zpool get -H -p -o property,value,source all rpool",
            "size\t62277025792\t-\nashift\t12\tlocal\ncachefile\t-\tdefault\nfree\t1\t-\nfeature@encryption\tenabled\tlocal\nfeature@async_destroy\tenabled\tlocal\n",
        )
        .with(
            "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot",
            &[
                fs("rpool", "/rpool", "on", "yes"),
                fs("rpool/ROOT", "/rpool/ROOT", "on", "no"),
                fs("rpool/ROOT/pve-1", "/", "on", "yes"),
                fs("rpool/data", "/rpool/data", "on", "yes"),
                "rpool/data/vm-100-disk-0\tvolume\t67108864\t2000\t56\t-\t-\t-\toff\t-\tnone\tnone\t-\t-\ton\t-\t67108864\t16384\toff\t-\t-\t-\t-\t-\t-\t-\t1\t-\n".to_string(),
                fs("rpool/var-lib-vz", "/var/lib/vz", "on", "yes"),
            ]
            .concat(),
        )
        .with(
            "zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all",
            "rpool\tcompression\ton\tlocal\nrpool\tacltype\tposix\tlocal\nrpool\txattr\tsa\tlocal\nrpool\tmountpoint\t/rpool\tlocal\nrpool/ROOT/pve-1\tmountpoint\t/\tlocal\nrpool/var-lib-vz\tmountpoint\t/var/lib/vz\tlocal\nrpool/data/vm-100-disk-0\tvolsize\t67108864\tlocal\n",
        )
        .with(
            "zpool status -j --json-int -P rpool",
            &format!(r#"{{"output_version": {{"command": "zpool status", "vers_major": 0, "vers_minor": 1}}, "pools": {{"rpool": {{"name": "rpool", "state": "ONLINE", "vdevs": {{"rpool": {{"name": "rpool", "vdev_type": "root", "vdevs": {vdevs}}}}}}}}}}}"#),
        );
    for (i, (d, _)) in disks.iter().enumerate() {
        let at = format!("/run/bko-holt/esp-{}", PVE_ESPS[i].2);
        runner = runner
            .with(
                &format!("mount -t vfat -o ro,noexec,nodev,nosuid /dev/{d}2 {at}"),
                "",
            )
            .with(&format!("umount {at}"), "");
    }
    (t, runner)
}

/// Proxmox VE's plan from a tree, the source disks vda (and vdb) going to
/// sda (and sdb); `extra`, more of load's arguments.
fn proxmox_plan(
    t: &Tree,
    runner: FakeRunner,
    mirror: bool,
    extra: &[&str],
) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let v = run(t, true, runner);
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let mut pairs = vec![("vda".to_string(), "sda".to_string())];
    if mirror {
        pairs.push(("vdb".into(), "sdb".into()));
    }
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs,
                ..Mapping::default()
            },
        ),
    )
}

/// Proxmox VE 9 on ZFS root, one disk: the unmounted ESP found from
/// proxmox-boot-uuids and read through a private read-only mount, its mode,
/// files and loader entries; pmxcfs not a backup source; os.product.
#[test]
fn proxmox_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (t, runner) = proxmox(false);
    let (v, b) = proxmox_plan(&t, runner, false, &[]);
    assert_eq!(s(&v, &["os", "id"]), "debian");
    assert_eq!(s(&v, &["os", "version_id"]), "13");
    assert_eq!(s(&v, &["os", "product"]), "Proxmox VE 9.2");
    for (p, ver) in [
        ("proxmox-kernel-helper", "9.0.4"),
        ("proxmox-default-kernel", "2.0.0"),
        ("proxmox-ve", "9.2.0"),
        ("pve-manager", "9.2.3"),
        ("zfs-initramfs", "2.4.1-pve1"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    let pb = v.at(&["boot", "proxmox_boot"]).unwrap();
    assert_eq!(pb.get("uuids").unwrap().compact(), r#"["1234-ABCD"]"#);
    let e = &arr(pb, &["esps"])[0];
    assert_eq!(s(e, &["uuid"]), "1234-ABCD");
    assert_eq!(s(e, &["device"]), "vda2");
    assert_eq!(s(e, &["mode"]), "systemd-boot");
    let files: Vec<&str> = arr(e, &["contents", "files"])
        .iter()
        .map(|f| s(f, &["path"]))
        .collect();
    for f in [
        "EFI/systemd/systemd-bootx64.efi",
        "EFI/BOOT/BOOTX64.EFI",
        &format!("EFI/proxmox/{PVE_KV}/vmlinuz-{PVE_KV}"),
        &format!("loader/entries/proxmox-{PVE_KV}.conf"),
    ] {
        assert!(files.contains(&f), "{f}: {files:?}");
    }
    assert_eq!(s(pb, &["cmdline"]), "root=ZFS=rpool/ROOT/pve-1 boot=zfs");
    assert!(pb.get("pin").unwrap().is_null() && pb.get("manual_kernels").unwrap().is_null());
    // The same ESP in boot.esps, mounted nowhere; systemd-boot's entries from it.
    let esps = arr(&v, &["boot", "esps"]);
    assert_eq!(esps.len(), 1);
    assert_eq!(s(&esps[0], &["device"]), "vda2");
    assert!(esps[0].get("mounted_at").unwrap().is_null());
    assert_eq!(s(&v, &["boot", "loader", "name"]), "systemd-boot");
    assert_eq!(
        s(&v, &["boot", "systemd_boot", "entries", "0", "file"]),
        format!("proxmox-{PVE_KV}.conf")
    );
    // pmxcfs isn't one of the layout's mounts, nor a backup source; lxcfs neither.
    let paths: Vec<&str> = arr(&v, &["storage", "backup_sources"])
        .iter()
        .map(|b| s(b, &["path"]))
        .collect();
    assert!(
        !paths.contains(&"/etc/pve") && !paths.contains(&"/var/lib/lxcfs") && paths.contains(&"/"),
        "{paths:?}"
    );
    assert!(
        !arr(&v, &["storage", "mounts"])
            .iter()
            .any(|m| s(m, &["target"]) == "/etc/pve")
    );
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        w,
        vec![
            "/etc/pve is Proxmox VE's pmxcfs (FUSE), not a file system to back up: its data is /var/lib/pve-cluster/config.db, a file on /, and comes back with /"
        ]
    );

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| -> String { b.stage(st).iter().map(Cmd::shell).collect() };
    // The ESP, unmounted on the source, made again with its volume ID.
    let fmt = text(Stage::Format);
    assert_eq!(
        fmt.lines().filter(|l| l.starts_with("mkfs.fat ")).count(),
        1,
        "{fmt}"
    );
    assert!(
        fmt.lines().any(|l| l.starts_with("mkfs.fat ")
            && l.contains("-i 1234ABCD")
            && l.ends_with("/dev/sda2")),
        "{fmt}"
    );
    let bt = text(Stage::Boot);
    let initramfs = bt
        .find("chroot /mnt/bko-target update-initramfs -u -k all\n")
        .expect(&bt);
    let init = bt
        .find("chroot /mnt/bko-target proxmox-boot-tool init /dev/disk/by-uuid/1234-ABCD\n")
        .expect(&bt);
    let refresh = bt
        .find("chroot /mnt/bko-target proxmox-boot-tool refresh\n")
        .expect(&bt);
    let list = bt
        .find("cat > /mnt/bko-target/etc/kernel/proxmox-boot-uuids <<'EOF'\n1234-ABCD\nEOF\n")
        .expect(&bt);
    assert!(initramfs < init && init < refresh && refresh < list, "{bt}");
    assert_eq!(bt.matches("proxmox-boot-tool init").count(), 1, "{bt}");
    assert_eq!(bt.matches("proxmox-boot-tool refresh").count(), 1, "{bt}");
    assert!(
        !bt.contains("bootctl install") && !bt.contains("grub-install"),
        "{bt}"
    );
    // bootctl install (in init) makes "Linux Boot Manager" again.
    assert!(!bt.contains("efibootmgr --quiet --create"), "{bt}");
    assert!(b.notes.iter().any(|n| n == "UEFI entry \"Linux Boot Manager\" (vda2, \\EFI\\systemd\\systemd-bootx64.efi): proxmox-boot-tool init's bootctl install makes it again; not recreated"), "{:?}", b.notes);
    assert!(b.notes.iter().any(|n| n == "Proxmox: proxmox-boot-tool rebuilt 1 ESP (systemd-boot); their old content isn't in the archive"), "{:?}", b.notes);
    assert!(b.notes.iter().any(|n| n == "ZFS volume rpool/data/vm-100-disk-0: made empty; archivers back up files, not zvols; Proxmox: VM disks are vzdump's or Proxmox Backup Server's to back up"), "{:?}", b.notes);
    assert!(text(Stage::Close).contains("zpool export rpool"));
    // --no-nvram: init's bootctl over an empty tmpfs in efivarfs' place
    // (unmounting it made bootctl fail: pve6-1..4).
    let (t, runner) = proxmox(false);
    let (_, b) = proxmox_plan(&t, runner, false, &["--no-nvram"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(bt.contains("unshare --mount --propagation private sh -c 'mount -t tmpfs -o mode=0755 bko-novars /mnt/bko-target/sys/firmware/efi/efivars && exec chroot /mnt/bko-target proxmox-boot-tool init /dev/disk/by-uuid/1234-ABCD'\n"), "{bt}");
    assert!(
        !bt.contains("umount /mnt/bko-target/sys/firmware/efi/efivars"),
        "{bt}"
    );
    assert!(!bt.contains("efibootmgr"), "{bt}");
}

/// Proxmox VE 9 on a ZFS mirror: two unmounted ESPs, both formatted with
/// their volume IDs, both initialised in proxmox-boot-uuids' order, one
/// refresh.
#[test]
fn proxmox_mirror_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (t, runner) = proxmox(true);
    let (v, b) = proxmox_plan(&t, runner, true, &[]);
    let pb = v.at(&["boot", "proxmox_boot"]).unwrap();
    assert_eq!(
        pb.get("uuids").unwrap().compact(),
        r#"["1234-ABCD","5678-EF01"]"#
    );
    let devs: Vec<&str> = arr(pb, &["esps"])
        .iter()
        .map(|e| s(e, &["device"]))
        .collect();
    assert_eq!(devs, vec!["vda2", "vdb2"]);
    assert!(
        arr(pb, &["esps"])
            .iter()
            .all(|e| s(e, &["mode"]) == "systemd-boot")
    );
    assert_eq!(arr(&v, &["boot", "esps"]).len(), 2);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| -> String { b.stage(st).iter().map(Cmd::shell).collect() };
    let asm = text(Stage::Assemble);
    assert!(
        asm.lines()
            .any(|l| l.starts_with("zpool create ")
                && l.contains("rpool mirror /dev/sda3 /dev/sdb3")),
        "{asm}"
    );
    let fmt = text(Stage::Format);
    let fats: Vec<&str> = fmt.lines().filter(|l| l.starts_with("mkfs.fat ")).collect();
    assert_eq!(fats.len(), 2, "{fmt}");
    assert!(
        fats[0].contains("-i 1234ABCD")
            && fats[0].ends_with("/dev/sda2")
            && fats[1].contains("-i 5678EF01")
            && fats[1].ends_with("/dev/sdb2"),
        "{fats:?}"
    );
    let bt = text(Stage::Boot);
    let a = bt
        .find("chroot /mnt/bko-target proxmox-boot-tool init /dev/disk/by-uuid/1234-ABCD\n")
        .expect(&bt);
    let c = bt
        .find("chroot /mnt/bko-target proxmox-boot-tool init /dev/disk/by-uuid/5678-EF01\n")
        .expect(&bt);
    let r = bt
        .find("chroot /mnt/bko-target proxmox-boot-tool refresh\n")
        .expect(&bt);
    assert!(a < c && c < r, "{bt}");
    assert_eq!(bt.matches("proxmox-boot-tool refresh").count(), 1, "{bt}");
    assert!(bt.contains("cat > /mnt/bko-target/etc/kernel/proxmox-boot-uuids <<'EOF'\n1234-ABCD\n5678-EF01\nEOF\n"), "{bt}");
    assert!(
        !bt.contains("bootctl install") && !bt.contains("efibootmgr --quiet --create"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n == "Proxmox: proxmox-boot-tool rebuilt 2 ESPs (systemd-boot); their old content isn't in the archive"), "{:?}", b.notes);
}

/// What load refuses on Proxmox: GRUB's modes (and shim), an ESP in the list
/// that no partition has, a release other than 9; unprivileged, dump mounts
/// nothing and the mode is unknown.
#[test]
fn proxmox_refusals() {
    // GRUB on BIOS: grub/i386-pc on the ESP, no systemd-boot.
    let (t, runner) = proxmox(false);
    let esp = "/run/bko-holt/esp-1234-ABCD";
    std::fs::remove_dir_all(t.p(&format!("{esp}/EFI/systemd"))).unwrap();
    std::fs::remove_dir_all(t.p(&format!("{esp}/loader"))).unwrap();
    t.dir(&format!("{esp}/grub/i386-pc"));
    let (v, b) = proxmox_plan(&t, runner, false, &[]);
    assert_eq!(
        s(&v, &["boot", "proxmox_boot", "esps", "0", "mode"]),
        "grub-bios"
    );
    assert!(b.problems.iter().any(|p| p == "Proxmox: ESP 1234-ABCD (vda2) is in proxmox-boot-tool's GRUB mode (grub-bios); bko-holt load supports only its systemd-boot mode (GRUB's isn't tested)"), "{:?}", b.problems);
    let bt: String = b
        .stage(crate::load::Stage::Boot)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect();
    assert!(
        bt.contains(
            "chroot /mnt/bko-target proxmox-boot-tool init /dev/disk/by-uuid/1234-ABCD grub\n"
        ),
        "{bt}"
    );
    // GRUB on UEFI.
    let (t, runner) = proxmox(false);
    std::fs::remove_file(t.p(&format!("{esp}/EFI/systemd/systemd-bootx64.efi"))).unwrap();
    t.file(&format!("{esp}/EFI/proxmox/grubx64.efi"), vec![6u8; 200]);
    let (v, b) = proxmox_plan(&t, runner, false, &[]);
    assert_eq!(
        s(&v, &["boot", "proxmox_boot", "esps", "0", "mode"]),
        "grub-efi"
    );
    assert!(
        b.problems
            .iter()
            .any(|p| p.contains("GRUB mode (grub-efi)")),
        "{:?}",
        b.problems
    );
    // An ID in the list that nothing has.
    let (t, runner) = proxmox(false);
    t.file("/etc/kernel/proxmox-boot-uuids", "1234-ABCD\nDEAD-BEEF\n");
    let (v, b) = proxmox_plan(&t, runner, false, &[]);
    assert!(
        v.at(&["boot", "proxmox_boot", "esps", "1", "device"])
            .unwrap()
            .is_null()
    );
    assert!(arr(&v, &["warnings"]).iter().any(|w| w.as_str() == Some("/etc/kernel/proxmox-boot-uuids lists ESP DEAD-BEEF, but no file system here has that volume ID (proxmox-boot-tool status says the same)")));
    assert_eq!(b.problems, vec!["Proxmox: /etc/kernel/proxmox-boot-uuids lists ESP DEAD-BEEF, which no partition on the source has; proxmox-boot-tool couldn't rebuild it".to_string()]);
    // Proxmox VE 8.
    let (t, runner) = proxmox(false);
    let st = std::fs::read_to_string(t.p("/var/lib/dpkg/status")).unwrap();
    t.file(
        "/var/lib/dpkg/status",
        st.replace("Version: 9.2.3", "Version: 8.4.1"),
    );
    let (v, b) = proxmox_plan(&t, runner, false, &[]);
    assert_eq!(s(&v, &["os", "product"]), "Proxmox VE 8.4");
    assert_eq!(b.problems, vec!["Proxmox: the source is Proxmox VE 8.4; bko-holt load rebuilds proxmox-boot-tool's ESPs on Proxmox VE 9 only".to_string()]);
    // Not root: no mount, so no mode; load says so.
    let (t, runner) = proxmox(false);
    let sys = Sys::new(t.root(), Box::new(runner), false);
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    let e = v.at(&["boot", "proxmox_boot", "esps", "0"]).unwrap();
    assert!(
        e.get("mode").unwrap().is_null() && e.get("contents").unwrap().is_null(),
        "{}",
        e.compact()
    );
    // Without proxmox-kernel-helper the list is nobody's.
    let (t, runner) = proxmox(false);
    let st = std::fs::read_to_string(t.p("/var/lib/dpkg/status")).unwrap();
    t.file(
        "/var/lib/dpkg/status",
        st.replace(
            "Package: proxmox-kernel-helper",
            "Package: proxmox-kernel-helper-gone",
        ),
    );
    let v = run(&t, true, runner);
    assert!(v.at(&["boot", "proxmox_boot"]).is_none());
    assert!(arr(&v, &["boot", "esps"]).is_empty());
}

const GUIX_OS_RELEASE: &str = "NAME=\"Guix System\"\nID=guix\nPRETTY_NAME=\"Guix System\"\nLOGO=guix-icon\nHOME_URL=\"https://guix.gnu.org\"\n";
/// The ext4 root (`ext::sample::image`'s UUID) and the btrfs root's label.
const GUIX_ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
const GUIX_LABEL: &str = "guixroot";
const GUIX_ESP: &str = "9a1c0000-0000-4000-8000-000000000001";

/// A Guix System's store and boot files in `t`, as `guix system init` and
/// one `reconfigure` leave them (docs/design/guix.md): two generations,
/// system-1-link and system-2-link (the current one), each a store item
/// with its boot parameters (`root` its root device: `(uuid ext4
/// #vu8(...))` or `(file-system-label "L")`) and a profile whose manifest
/// lists `pkgs`; each generation's kernel and initrd in the store;
/// grub.cfg as 1.5.0 writes it (the installation ISO's, read on Chopin): a
/// top-level `search`, the serial terminal, a commented-out search for the locales, entries
/// that `search` again and boot with root=`arg`, gnu.system= and gnu.load=
/// (the store's paths under `prefix`, a btrfs subvolume's); `loader` the
/// parameters' bootloader-name.  Generation 2's parameters are 1.5.0's
/// (version 1, only the configuration's kernel arguments); generation 1's
/// an older Guix's (version 0, with --root=, --system= and --load=).
fn guix_store(
    t: &Tree,
    root: &str,
    arg: &str,
    search: &str,
    prefix: &str,
    loader: &str,
    pkgs: &[(&str, &str, &str)],
) {
    let h = |c: char| c.to_string().repeat(32);
    let manifest: String = pkgs
        .iter()
        .map(|(n, v, p)| {
            format!(
                "     (\"{n}\" \"{v}\" \"out\" \"{p}\" (propagated-inputs ()) (search-paths ()))\n"
            )
        })
        .collect();
    let mut cfg = format!(
        "# This file was generated from your Guix configuration.  Any changes\n# will be lost upon reboot or reconfiguration.\n\n{search}\nserial --unit=0 --speed=115200\nterminal_input console serial\nterminal_output console serial\n# search --file --set /gnu/store/{}-grub-locales/en@quot.mo\n",
        h('l')
    );
    for (n, k, c) in [(2u32, "6.17.9", 't'), (1, "6.17.7", 's')] {
        let sys = format!("/gnu/store/{}-system", h(c));
        let kernel = format!(
            "/gnu/store/{}-linux-libre-{k}/bzImage",
            h(if n == 2 { 'k' } else { 'j' })
        );
        let initrd = format!(
            "/gnu/store/{}-raw-initrd/initrd.cpio.gz",
            h(if n == 2 { 'i' } else { 'h' })
        );
        let prof = format!("/gnu/store/{}-profile", h(if n == 2 { 'p' } else { 'q' }));
        let (version, args) = if n == 2 {
            (1, "\"console=tty0\" \"console=ttyS0,115200n8\"".to_string())
        } else {
            (
                0,
                format!(
                    "\"--root={arg}\" \"--system={sys}\" \"--load={sys}/boot\" \"console=ttyS0,115200n8\""
                ),
            )
        };
        t.file(&kernel, "k")
            .file(&initrd, "i")
            .file(&format!("{prof}/manifest"), format!(";; This file was automatically generated.\n(manifest\n  (version 4)\n  (packages\n    (\n{manifest}    )))\n"))
            .file(
                &format!("{sys}/parameters"),
                format!("(boot-parameters (version {version}) (label \"GNU with Linux-Libre {k}\") (root-device {root}) (kernel \"{kernel}\") (kernel-arguments ({args})) (initrd \"{initrd}\") (multiboot-modules ()) (locale \"en_US.utf8\") (store (device {root}) (mount-point \"/\") (directory-prefix #f) (crypto-devices ())) (bootloader-name {loader}) (bootloader-menu-entries ()))\n"),
            )
            .symlink(&format!("{sys}/profile"), &prof)
            .symlink(&format!("{sys}/kernel"), kernel.trim_end_matches("/bzImage"))
            .symlink(&format!("/var/guix/profiles/system-{n}-link"), &sys);
        let entry = format!(
            "  {search}\n  linux {prefix}{kernel} root={arg} gnu.system={sys} gnu.load={sys}/boot console=tty0 console=ttyS0,115200n8\n  initrd {prefix}{initrd}\n}}\n"
        );
        if n == 2 {
            cfg.push_str(&format!("menuentry \"GNU with Linux-Libre {k}\" {{\n{entry}submenu \"GNU system, old configurations...\" {{\n"));
        } else {
            cfg.push_str(&format!(
                "menuentry \"GNU with Linux-Libre {k} (#1, 2026-11-14 10:00)\" {{\n{entry}}}\n"
            ));
        }
    }
    t.symlink("/var/guix/profiles/system", "system-2-link")
        .file("/var/guix/db/db.sqlite", "SQLite format 3")
        .file("/etc/os-release", GUIX_OS_RELEASE)
        .file("/boot/grub/grub.cfg", cfg)
        .file("/proc/sys/kernel/osrelease", "6.17.9-gnu\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE={prefix}/gnu/store/{}-linux-libre-6.17.9/bzImage root={arg} gnu.system=/gnu/store/{}-system gnu.load=/gnu/store/{}-system/boot console=ttyS0,115200n8\n", h('k'), h('t'), h('t')));
}

/// guix15 in small: UEFI, GPT with the ESP at /boot/efi and / ext4 by
/// UUID; grub-efi-bootloader's EFI/Guix/grubx64.efi from NVRAM; the
/// store's read-only bind mount over /gnu/store.
fn guix_uefi() -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-guix-uefi");
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "9a1c0000-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, GUIX_ESP, 2048, 73727, 0, ""),
                (
                    LINUX,
                    "9a1c0000-0000-4000-8000-000000000002",
                    73728,
                    131_038,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1234_abcd, ""));
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 57311, &img)
        .symlink(&format!("/dev/disk/by-partuuid/{GUIX_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option("Guix", 1, 2048, 71680, GUIX_ESP, "\\EFI\\Guix\\grubx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022\n28 26 254:2 /gnu/store /gnu/store ro,relatime shared:3 - ext4 /dev/vda2 rw\n",
        )
        .file("/etc/fstab", format!("# This file was generated from your Guix configuration.  Any changes\n# will be lost upon reboot or reconfiguration.\n\nUUID={GUIX_ROOT}\t/\text4\tdefaults\t0\t1\nUUID=1234-ABCD\t/boot/efi\tvfat\tdefaults\t0\t2\n"))
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/efi/EFI/Guix/grubx64.efi", vec![2u8; 400])
        .dir("/gnu/store/gggggggggggggggggggggggggggggggg-grub-efi-2.12/lib/grub/x86_64-efi")
        .file("/proc/sys/kernel/hostname", "guix15\n");
    guix_store(
        &t,
        "(uuid ext4 #vu8(16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31))",
        GUIX_ROOT,
        &format!("search --fs-uuid --set {GUIX_ROOT}"),
        "",
        "grub-efi",
        &[
            (
                "e2fsprogs",
                "1.47.2",
                "/gnu/store/eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee-e2fsprogs-1.47.2",
            ),
            (
                "shepherd",
                "1.0.9",
                "/gnu/store/dddddddddddddddddddddddddddddddd-shepherd-1.0.9",
            ),
        ],
    );
    t
}

/// guix15-bios in small, as the real guest is (Guix 1.5.0): BIOS, GPT with
/// a BIOS boot partition (GRUB's core; boot.img in the protective MBR), a
/// swap partition (by UUID in config.scm only, not in fstab) and one btrfs
/// by label, subvolumes @ (/), @gnu (/gnu, compressed; the store's
/// read-only bind mount over /gnu/store) and @home; no GRUB in the store
/// (guix system init ran the installer's), grub-install's boot.img and
/// core.img in /boot/grub/i386-pc; grub.cfg by label with a serial
/// terminal, its store paths under /@gnu, root= the bare label.
fn guix_bios() -> Tree {
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-guix-bios");
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "9a1c0000-0000-4000-8000-00000000b105",
            parts: vec![
                (
                    BIOS_BOOT,
                    "9a1c0000-0000-4000-8000-000000000011",
                    2048,
                    6143,
                    0,
                    "",
                ),
                (
                    SWAP,
                    "9a1c0000-0000-4000-8000-000000000013",
                    6144,
                    14335,
                    0,
                    "swap",
                ),
                (
                    LINUX,
                    "9a1c0000-0000-4000-8000-000000000012",
                    14336,
                    131_038,
                    0,
                    "",
                ),
            ],
        },
    );
    img[..440].copy_from_slice(&grub::grub2_boot_img(2048)[..440]);
    put(&mut img, 2048, &grub::grub2_diskboot_img());
    put(&mut img, 6144, &misc::sample::swap(1024, "swap"));
    put(
        &mut img,
        14336,
        &btrfs::sample::image(GUIX_LABEL, 0x1 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let mut mountinfo = String::new();
    let mut fstab = String::from(
        "# This file was generated from your Guix configuration.  Any changes\n# will be lost upon reboot or reconfiguration.\n\n",
    );
    for (i, (sv, at, opt)) in GUIX_SUBVOLS.iter().enumerate() {
        let parent = if *at == "/" { 1 } else { 26 };
        let kopt = if opt.is_empty() {
            String::new()
        } else {
            format!("{opt}:3,")
        };
        mountinfo.push_str(&format!("{} {parent} 0:25 /{sv} {at} rw,noatime shared:{} - btrfs /dev/vda3 rw,{kopt}space_cache=v2,subvolid={},subvol=/{sv}\n", 26 + i, i + 1, 256 + i));
        fstab.push_str(&format!(
            "LABEL={GUIX_LABEL}\t{at}\tbtrfs\tsubvol={sv}{}\t\n",
            if opt.is_empty() {
                String::new()
            } else {
                format!(",{opt}")
            }
        ));
    }
    mountinfo.push_str("29 27 0:25 /@gnu/store /gnu/store ro,noatime shared:4 - btrfs /dev/vda3 rw,compress=zstd:3,space_cache=v2,subvolid=257,subvol=/@gnu\n");
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 4096, &img)
        .partition("vda", "vda2", "254:2", 2, 6144, 8192, &img)
        .partition("vda", "vda3", "254:3", 3, 14336, 116_703, &img)
        .file("/proc/self/mountinfo", mountinfo)
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/vda2                               partition\t4096\t\t0\t\t-2\n")
        .file("/etc/fstab", fstab)
        .file("/boot/grub/i386-pc/normal.mod", "x")
        .file("/boot/grub/i386-pc/boot.img", vec![0u8; 512])
        .file("/boot/grub/i386-pc/core.img", include_bytes!("../tests/fixtures/lzma/core-gpt3.img"))
        .dir("/gnu/store/llllllllllllllllllllllllllllllll-grub-locales")
        .file("/gnu/store/gggggggggggggggggggggggggggggggg-grub-image.png", "png")
        .file("/proc/sys/kernel/hostname", "guix15-bios\n");
    guix_store(
        &t,
        &format!("(file-system-label \"{GUIX_LABEL}\")"),
        GUIX_LABEL,
        &format!("search --label --set {GUIX_LABEL}"),
        "/@gnu",
        "grub",
        &[
            (
                "btrfs-progs",
                "6.17",
                "/gnu/store/cccccccccccccccccccccccccccccccc-btrfs-progs-6.17",
            ),
            (
                "shepherd",
                "1.0.9",
                "/gnu/store/dddddddddddddddddddddddddddddddd-shepherd-1.0.9",
            ),
        ],
    );
    t
}

/// guix15-bios's subvolumes in fstab's order, where it mounts them, and
/// their options.
const GUIX_SUBVOLS: [(&str, &str, &str); 3] = [
    ("@", "/", ""),
    ("@gnu", "/gnu", "compress=zstd"),
    ("@home", "/home", ""),
];

/// What btrfs answers on guix15-bios (from /run/current-system/profile/sbin).
fn guix_bios_runner() -> FakeRunner {
    let mut list = String::new();
    for (i, (sv, _, _)) in GUIX_SUBVOLS.iter().enumerate() {
        list.push_str(&format!("ID {} gen 90 parent 5 top level 5 parent_uuid - uuid 9a1cb7f5-0000-4000-8000-00000000025{i} path <FS_TREE>/{sv}\n", 256 + i));
    }
    let mut r = FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /", &list)
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "");
    for (_, at, opt) in GUIX_SUBVOLS {
        r = r
            .with(&format!("btrfs property get -t s {at}"), "ro=false\n")
            .with(
                &format!("btrfs property get -t i {at}"),
                if opt.is_empty() {
                    ""
                } else {
                    "compression=zstd:3\n"
                },
            );
    }
    r
}

/// A Guix dump planned, vda going to vdb, with load's `args`.
fn guix_plan(v: &Value, args: &[&str]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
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

/// guix15 read back and planned (docs/design/guix.md, GX2): supported by
/// ID=guix alone; the packages from the system profile's manifest; both
/// generations' boot parameters and grub.cfg's searches in boot.store.
/// load rebuilds nothing, runs nothing in the chroot, makes the NVRAM
/// entry (and, with --removable, the fallback copy), and says why.
#[test]
fn guix_uefi_guest() {
    use crate::load::{Stage, commands::Cmd};
    let v = run(&guix_uefi(), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "guix");
    assert!(v.at(&["os", "version_id"]).unwrap().is_null());
    assert_eq!(s(&v, &["os", "pretty_name"]), "Guix System");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(s(&v, &["boot", "packages", "shepherd"]), "1.0.9");
    assert_eq!(s(&v, &["boot", "packages", "e2fsprogs"]), "1.47.2");
    assert!(arr(&v, &["boot", "kernels", "installed"]).is_empty());
    let st = v.at(&["boot", "store"]).unwrap();
    assert_eq!(s(st, &["system"]), "guix");
    assert_eq!(u(st, &["current"]), 2);
    let g = arr(st, &["generations"]);
    assert_eq!(
        g.iter().map(|x| u(x, &["number"])).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(s(&g[1], &["root_device", "kind"]), "uuid");
    assert_eq!(s(&g[1], &["root_device", "value"]), GUIX_ROOT);
    assert_eq!(s(&g[1], &["bootloader_name"]), "grub-efi");
    assert_eq!(s(&g[1], &["title"]), "GNU with Linux-Libre 6.17.9");
    assert!(s(&g[0], &["kernel"]).ends_with("-linux-libre-6.17.7/bzImage"));
    // 1.5.0's: only the configuration's arguments; the older one's --root=.
    assert_eq!(
        arr(&g[1], &["kernel_arguments"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>(),
        vec!["console=tty0", "console=ttyS0,115200n8"]
    );
    assert_eq!(s(&g[1], &["version"]), "1");
    assert_eq!(
        s(&g[0], &["kernel_arguments", "0"]),
        format!("--root={GUIX_ROOT}")
    );
    assert_eq!(s(&g[1], &["store_device", "value"]), GUIX_ROOT);
    assert!(st.get("grub").unwrap().is_null());
    assert_eq!(s(st, &["grub_cfg", "searches", "0", "kind"]), "fs-uuid");
    assert_eq!(s(st, &["grub_cfg", "searches", "0", "value"]), GUIX_ROOT);
    assert_eq!(arr(st, &["grub_cfg", "searches"]).len(), 1);
    assert_eq!(s(st, &["grub_cfg", "roots", "0"]), GUIX_ROOT);
    // The read-only store bind mount is an alias of /, not a file system
    // of its own or a backup source.
    let m = arr(&v, &["storage", "mounts"]);
    assert!(
        m.iter()
            .filter(|m| s(m, &["target"]) == "/gnu/store")
            .all(|m| m.get("alias_of").and_then(Value::as_str) == Some("/")),
        "{}",
        v.at(&["storage", "mounts"]).unwrap().compact()
    );
    assert!(
        !arr(&v, &["storage", "backup_sources"])
            .iter()
            .any(|x| s(x, &["path"]) == "/gnu/store")
    );

    let b = guix_plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let others: String = b
        .stage(Stage::Boot)
        .iter()
        .filter(|c| c.argv.get(1).map(String::as_str) != Some("grub-prefix"))
        .map(Cmd::shell)
        .collect();
    for no in [
        "grub-install",
        "grub-mkconfig",
        "update-grub",
        "update-initramfs",
        "dracut",
        "mkinitcpio",
        "setfiles",
        "BOOTX64.EFI",
    ] {
        assert!(!others.contains(no), "{no}: {bt}");
    }
    assert!(!bt.contains("grub-install"), "{bt}");
    assert!(
        !b.stage(Stage::Boot)
            .iter()
            .any(|c| c.argv.first().map(String::as_str) == Some("chroot")
                && c.argv.get(2).is_some_and(|x| x.contains("grub"))),
        "{bt}"
    );
    // The image's prefix, "(,gpt3)/boot/grub" on guix15, set to /'s partition
    // by its number in the layout (load/grubprefix.rs): a no-op here, where /
    // is partition 2 still.  This ESP has no fallback loader: only the image.
    let pfx: Vec<&Cmd> = b
        .stage(Stage::Boot)
        .iter()
        .filter(|c| c.argv.get(1).map(String::as_str) == Some("grub-prefix"))
        .collect();
    assert_eq!(pfx.len(), 1, "{bt}");
    assert_eq!(
        pfx[0].argv[2..],
        ["gpt2", "/mnt/bko-target/boot/efi/EFI/Guix/grubx64.efi"],
        "{bt}"
    );
    assert!(
        pfx[0].why.as_deref().unwrap_or("").contains("by number"),
        "{:?}",
        pfx[0].why
    );
    // The fallback loader too when the dump says it is a copy of the image
    // (guix15's, made by grub-install's removable copy); never when it is
    // another file: on an ESP shared with another system it can be that
    // system's GRUB, whose prefix names its own partition (the review of
    // e8cbfd4).
    let pfx_of = |fallback: Vec<u8>| -> Vec<String> {
        let t = guix_uefi();
        t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", fallback);
        let v = run(&t, true, FakeRunner::default());
        let b = guix_plan(&v, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let p: Vec<&Cmd> = b
            .stage(Stage::Boot)
            .iter()
            .filter(|c| c.argv.get(1).map(String::as_str) == Some("grub-prefix"))
            .collect();
        assert_eq!(p.len(), 1);
        p[0].argv[2..].to_vec()
    };
    assert_eq!(
        pfx_of(vec![2u8; 400]),
        [
            "gpt2",
            "/mnt/bko-target/boot/efi/EFI/Guix/grubx64.efi",
            "/mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI"
        ]
    );
    assert_eq!(
        pfx_of(vec![3u8; 400]),
        ["gpt2", "/mnt/bko-target/boot/efi/EFI/Guix/grubx64.efi"]
    );
    // / renumbered (BackShot2's guix15 cases): the new number.
    let ren = crate::json::parse(
        &v.compact()
            .replace("\"vda2\"", "\"vda7\"")
            .replace("/dev/vda2", "/dev/vda7"),
    )
    .unwrap();
    let mut ren = ren;
    let Some(Value::Arr(disks)) = ren.at(&["storage", "disks"]).cloned() else {
        panic!()
    };
    let mut disks = disks;
    for d in &mut disks {
        let Some(Value::Arr(ps)) = d.get("partitions").cloned() else {
            continue;
        };
        let ps: Vec<Value> = ps
            .into_iter()
            .map(|mut p| {
                if p.get("name").and_then(Value::as_str) == Some("vda7") {
                    set_at(&mut p, &["number"], 7u64.into());
                }
                p
            })
            .collect();
        set_at(d, &["partitions"], Value::Arr(ps));
    }
    set_at(&mut ren, &["storage", "disks"], Value::Arr(disks));
    let rb = guix_plan(&ren, &[]);
    assert!(rb.problems.is_empty(), "{:?}", rb.problems);
    let pfx: Vec<String> = rb
        .stage(Stage::Boot)
        .iter()
        .filter(|c| c.argv.get(1).map(String::as_str) == Some("grub-prefix"))
        .map(|c| c.argv[2].clone())
        .collect();
    assert_eq!(pfx, vec!["gpt7"]);
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label Guix --loader '\\EFI\\Guix\\grubx64.efi'\n"), "{bt}");
    assert!(b.notes.iter().any(|n| n == "Guix System: each generation's kernel and initrd are store items, restored with /, where grub.cfg names them; nothing to rebuild"), "{:?}", b.notes);
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Guix System: UEFI GRUB's EFI image came back with the ESP")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|n| n.starts_with("NixOS")),
        "{:?}",
        b.notes
    );
    // --removable: the ESP's GRUB at the fallback path too, outside the chroot.
    let bt: String = guix_plan(&v, &["--removable"])
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(bt.contains("cp /mnt/bko-target/boot/efi/EFI/Guix/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI"), "{bt}");
    assert!(
        bt.find(" grub-prefix gpt2 ").unwrap() < bt.find("cp /mnt/bko-target").unwrap(),
        "the prefix before the copy: {bt}"
    );
    assert!(!bt.contains("grub-install"), "{bt}");

    // grub.cfg searching for a file system the layout doesn't make, and a
    // generation booting a root it doesn't have, are problems.
    let mut w = v.clone();
    set_at(&mut w, &["boot", "store", "grub_cfg", "searches"], crate::json::parse(r#"[{"kind": "fs-uuid", "value": "deadbeef-0000-4000-8000-000000000000"}, {"kind": "file", "value": "/gnu/store/x/bzImage"}]"#).unwrap());
    let p = guix_plan(&w, &[]).problems;
    assert_eq!(
        p,
        vec![
            "Guix System: /boot/grub/grub.cfg searches --fs-uuid deadbeef-0000-4000-8000-000000000000, which no file system in the layout has; the restored GRUB couldn't find it"
        ],
        "{p:?}"
    );
    let mut w = v.clone();
    set_at(
        &mut w,
        &["boot", "store", "grub_cfg", "roots"],
        vec!["no-such-label", "/dev/vda2"].into(),
    );
    let Some(Value::Arr(gens)) = w.at(&["boot", "store", "generations"]).cloned() else {
        panic!()
    };
    let mut g0 = gens[0].clone();
    set_at(
        &mut g0,
        &["kernel_arguments"],
        vec!["--root=other-label", "--system=/gnu/store/x"].into(),
    );
    set_at(
        &mut w,
        &["boot", "store", "generations"],
        Value::Arr(vec![g0, gens[1].clone()]),
    );
    let p = guix_plan(&w, &[]).problems;
    assert_eq!(
        p,
        vec![
            "Guix System: /boot/grub/grub.cfg boots with root no-such-label, which no file system in the layout has as its UUID or label; the restored initrd couldn't find its root",
            "Guix System: generation 1 boots with root other-label, which no file system in the layout has as its UUID or label; its initrd couldn't find its root",
        ],
        "{p:?}"
    );
    // 1.5.0's root: the generation's root device.
    let mut w = v.clone();
    let Some(Value::Arr(gens)) = w.at(&["boot", "store", "generations"]).cloned() else {
        panic!()
    };
    let mut g1 = gens[1].clone();
    set_at(
        &mut g1,
        &["root_device", "value"],
        "deadbeef-0000-4000-8000-000000000001".into(),
    );
    set_at(
        &mut w,
        &["boot", "store", "generations"],
        Value::Arr(vec![gens[0].clone(), g1]),
    );
    assert_eq!(
        guix_plan(&w, &[]).problems,
        vec![
            "Guix System: generation 2's root device is UUID deadbeef-0000-4000-8000-000000000001, which no file system in the layout has; its initrd couldn't find its root"
        ]
    );
}

/// guix15-bios read back and planned: the subvolume list (btrfs from the
/// profile), no GRUB in the store but grub-install's images in
/// /boot/grub/i386-pc, the swap partition fstab doesn't name; load makes
/// the three subvolumes and the swap, and writes the source's own boot.img
/// and core.img once per MBR with the rescue's grub-bios-setup, keeps
/// grub.cfg, and says why.  Without the images, a problem.
#[test]
fn guix_bios_guest() {
    use crate::load::{Stage, commands::Cmd};
    let v = run(&guix_bios(), true, guix_bios_runner());
    assert_eq!(s(&v, &["os", "id"]), "guix");
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(s(&v, &["boot", "packages", "btrfs-progs"]), "6.17");
    assert_eq!(
        s(&v, &["storage", "disks", "0", "boot_code", "kind"]),
        "grub2"
    );
    let st = v.at(&["boot", "store"]).unwrap();
    assert!(st.get("grub").unwrap().is_null());
    assert_eq!(st.get("boot_img"), Some(&Value::Bool(true)));
    assert_eq!(st.get("core_img"), Some(&Value::Bool(true)));
    // core.img's prefix, "(,gpt3)/@/boot/grub" (load/grubprefix.rs core_prefix).
    assert_eq!(s(st, &["core_img_part"]), "gpt3");
    for g in 0..2 {
        let g = &arr(st, &["generations"])[g];
        assert_eq!(s(g, &["root_device", "kind"]), "label");
        assert_eq!(s(g, &["root_device", "value"]), GUIX_LABEL);
        assert_eq!(s(g, &["bootloader_name"]), "grub");
    }
    assert_eq!(s(st, &["grub_cfg", "searches", "0", "kind"]), "label");
    assert_eq!(arr(st, &["grub_cfg", "searches"]).len(), 1);
    assert_eq!(s(st, &["grub_cfg", "roots", "0"]), GUIX_LABEL);
    assert_eq!(arr(&v, &["storage", "btrfs", "0", "subvolumes"]).len(), 3);
    assert!(
        arr(&v, &["warnings"])
            .iter()
            .all(|w| !w.as_str().unwrap_or("").contains("subvolume list")),
        "{:?}",
        v.get("warnings")
    );
    let m = arr(&v, &["storage", "mounts"]);
    assert!(
        m.iter()
            .filter(|m| s(m, &["target"]) == "/gnu/store")
            .all(|m| m.get("alias_of").is_some()),
        "{}",
        v.at(&["storage", "mounts"]).unwrap().compact()
    );

    let b = guix_plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    for sv in ["@", "@home", "@gnu"] {
        assert!(
            f.contains(&format!(
                "btrfs subvolume create {RUN_DIR}/btrfs/b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf/{sv}\n"
            )),
            "{sv}: {f}"
        );
    }
    assert_eq!(f.matches("btrfs subvolume create").count(), 3, "{f}");
    assert!(
        f.contains(&format!("mkfs.btrfs")) && f.contains(&format!("-L {GUIX_LABEL}")),
        "{f}"
    );
    // The swap partition fstab doesn't name: made from its partition.
    assert!(
        f.lines().any(|l| l.starts_with("mkswap ")
            && l.contains("-L swap")
            && l.ends_with(" /dev/vdb2")),
        "{f}"
    );
    let mnt: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        mnt.contains("/mnt/bko-target/gnu\n") && !mnt.contains("/mnt/bko-target/gnu/store"),
        "{mnt}"
    );
    let boot = b.stage(Stage::Boot);
    let setups: Vec<&Cmd> = boot
        .iter()
        .filter(|c| c.argv.iter().any(|a| a.contains("grub-bios-setup")))
        .collect();
    assert_eq!(
        setups.len(),
        1,
        "{}",
        boot.iter().map(Cmd::shell).collect::<String>()
    );
    assert_eq!(
        setups[0].argv,
        vec![
            "sh".to_string(),
            "-c".into(),
            "d=/mnt/bko-target/boot/grub/i386-pc; [ -f \"$d/boot.img\" ] && [ -f \"$d/core.img\" ] || { echo \"$d: no boot.img or core.img (the source's, restored with /boot/grub) to write to /dev/vdb\" >&2; exit 1; }; grub-bios-setup --directory=\"$d\" /dev/vdb".into()
        ]
    );
    assert_eq!(
        setups[0].why.as_deref(),
        Some(
            "Guix System's own boot.img and core.img, restored in /boot/grub/i386-pc; the rescue's grub-bios-setup writes them to the new disk"
        )
    );
    let bt: String = boot.iter().map(Cmd::shell).collect();
    for no in [
        "grub-install",
        "gnu/store",
        "grub-mkconfig",
        "update-grub",
        "update-initramfs",
        "dracut",
        "efibootmgr",
        "setfiles",
    ] {
        assert!(!bt.contains(no), "{no}: {bt}");
    }
    assert!(b.notes.iter().any(|n| n == "Guix System: each generation's kernel and initrd are store items, restored with /, where grub.cfg names them; nothing to rebuild"), "{:?}", b.notes);
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Guix System: its store holds no GRUB to install with")),
        "{:?}",
        b.notes
    );
    // A source without grub-install's images: a problem.
    let mut w = v.clone();
    set_at(&mut w, &["boot", "store", "core_img"], false.into());
    assert_eq!(
        guix_plan(&w, &[]).problems,
        vec![
            "Guix System: the source's /boot/grub/i386-pc has no core.img, which grub-install leaves there and bko-holt load writes to the new disk's MBR and BIOS boot partition (its store has no GRUB to install with)"
        ]
    );
    // A label no file system has: a problem.
    let mut w = v.clone();
    set_at(
        &mut w,
        &["boot", "store", "grub_cfg", "searches"],
        crate::json::parse(r#"[{"kind": "label", "value": "other-root"}]"#).unwrap(),
    );
    assert_eq!(
        guix_plan(&w, &[]).problems,
        vec![
            "Guix System: /boot/grub/grub.cfg searches --label other-root, which no file system in the layout has; the restored GRUB couldn't find it"
        ]
    );
    // core.img names / by its number, gpt3, and load writes it back as it
    // is: a layout that renumbers / is refused (it would stop in grub
    // rescue), whether the layout or the core.img moved.
    let ren = crate::json::parse(
        &v.compact()
            .replace("\"vda3\"", "\"vda5\"")
            .replace("/dev/vda3", "/dev/vda5"),
    )
    .unwrap();
    let mut ren = ren;
    let Some(Value::Arr(disks)) = ren.at(&["storage", "disks"]).cloned() else {
        panic!()
    };
    let mut disks = disks;
    for d in &mut disks {
        let Some(Value::Arr(ps)) = d.get("partitions").cloned() else {
            continue;
        };
        let ps: Vec<Value> = ps
            .into_iter()
            .map(|mut p| {
                if p.get("name").and_then(Value::as_str) == Some("vda5") {
                    set_at(&mut p, &["number"], 5u64.into());
                }
                p
            })
            .collect();
        set_at(d, &["partitions"], Value::Arr(ps));
    }
    set_at(&mut ren, &["storage", "disks"], Value::Arr(disks));
    let want = "Guix System: the source's BIOS core.img, which bko-holt load writes back as it is (the store has no GRUB to make another), finds /boot/grub by partition number, (,gpt3), and this layout makes /'s file system vda5, gpt5: GRUB would stop in grub rescue. Keep it gpt3; bko-holt load can't remake a Guix core.img";
    assert_eq!(guix_plan(&ren, &[]).problems, vec![want.to_string()]);
    let mut w = v.clone();
    set_at(&mut w, &["boot", "store", "core_img_part"], "msdos3".into());
    assert_eq!(
        guix_plan(&w, &[]).problems.len(),
        1,
        "a GPT partition isn't msdos3"
    );
    // An older dump (no core_img_part), or a prefix by search: no refusal.
    for x in [Value::Null, Value::Str("gpt3".into())] {
        let mut w = ren.clone();
        set_at(&mut w, &["boot", "store", "core_img_part"], x.clone());
        let p = guix_plan(&w, &[]).problems;
        assert_eq!(p.is_empty(), x.is_null(), "{p:?}");
    }
    // A core.img whose prefix names no partition by number: none recorded.
    let t = guix_bios();
    t.file(
        "/boot/grub/i386-pc/core.img",
        include_bytes!("../tests/fixtures/lzma/core-root.img"),
    );
    let x = run(&t, true, guix_bios_runner());
    assert!(x.at(&["boot", "store", "core_img_part"]).unwrap().is_null());
    assert!(guix_plan(&x, &[]).problems.is_empty());
    // One that isn't GRUB's: none, and a warning.
    let t = guix_bios();
    t.file("/boot/grub/i386-pc/core.img", vec![0u8; 4096]);
    let x = run(&t, true, guix_bios_runner());
    assert!(x.at(&["boot", "store", "core_img_part"]).unwrap().is_null());
    assert!(
        arr(&x, &["warnings"]).iter().any(|w| w
            .as_str()
            .unwrap_or("")
            .starts_with("Guix: /boot/grub/i386-pc/core.img: ")),
        "{:?}",
        x.get("warnings")
    );
}

const SLACK_KV: &str = "5.15.161";
/// Slackware 15.0's /etc/os-release (aaa_base-15.0).
const SLACK_OS_RELEASE: &str = "NAME=Slackware\nVERSION=\"15.0\"\nID=slackware\nVERSION_ID=15.0\nPRETTY_NAME=\"Slackware 15.0 x86_64\"\nANSI_COLOR=\"0;34\"\nCPE_NAME=\"cpe:/o:slackware:slackware_linux:15.0\"\nHOME_URL=\"http://slackware.com/\"\nVERSION_CODENAME=stable\n";
const SLACK_ESP: &str = "51ac0000-0000-4000-8000-000000000001";

/// What Slackware's installer leaves on both guests: os-release and
/// slackware-version, pkgtools' database (series a's loaders, mkinitrd and
/// kernels), sysvinit's rc.d (rc.M and rc.sshd on, rc.bind off), the huge
/// and generic kernels with /boot's links, their modules, and `fstab`.
fn slackware_common(t: &Tree, fstab: &str) {
    let k = SLACK_KV;
    t.file("/etc/os-release", SLACK_OS_RELEASE)
        .file("/etc/slackware-version", "Slackware 15.0\n")
        .file("/etc/fstab", format!("{fstab}/dev/fd0         /mnt/floppy      auto        noauto,owner     0   0\ndevpts           /dev/pts         devpts      gid=5,mode=620   0   0\nproc             /proc            proc        defaults         0   0\ntmpfs            /dev/shm         tmpfs       nosuid,nodev     0   0\n"))
        .file("/etc/inittab", "id:3:initdefault:\nsi:S:sysinit:/etc/rc.d/rc.S\nrc:2345:wait:/etc/rc.d/rc.M\n")
        .file("/sbin/init", "sysvinit")
        .file(&format!("/boot/vmlinuz-huge-{k}"), "huge kernel")
        .file(&format!("/boot/vmlinuz-generic-{k}"), "generic kernel")
        .file(&format!("/boot/System.map-huge-{k}"), "")
        .file(&format!("/boot/config-huge-{k}.x64"), "")
        .symlink("/boot/vmlinuz", &format!("vmlinuz-huge-{k}"))
        .symlink("/boot/vmlinuz-huge", &format!("vmlinuz-huge-{k}"))
        .symlink("/boot/vmlinuz-generic", &format!("vmlinuz-generic-{k}"))
        .dir(&format!("/lib/modules/{k}/kernel"))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "darkstar\n");
    for f in ["rc.S", "rc.M", "rc.inet1", "rc.sshd", "rc.bind"] {
        t.file(&format!("/etc/rc.d/{f}"), "#!/bin/sh\n");
        let mode = if f == "rc.bind" { 0o644 } else { 0o755 };
        std::fs::set_permissions(
            t.p(&format!("/etc/rc.d/{f}")),
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(mode),
        )
        .unwrap();
    }
    for p in [
        "aaa_base-15.0-x86_64-3",
        "lilo-24.2-x86_64-6",
        "elilo-3.16-x86_64-6",
        "mkinitrd-1.4.11-x86_64-31",
        "kernel-huge-5.15.161-x86_64-1",
        "kernel-generic-5.15.161-x86_64-1",
        "kernel-modules-5.15.161-x86_64-1",
        "sysvinit-3.01-x86_64-1",
        "efibootmgr-17-x86_64-1",
        "grub-2.06-x86_64-5_slack15.0",
        "slackpkg-15.0.10-noarch-1",
        "e2fsprogs-1.46.5-x86_64-1",
        "xfsprogs-5.13.0-x86_64-3",
        "dosfstools-4.2-x86_64-1",
        "rpm-4.16.1.3-x86_64-3",
    ] {
        t.file(
            &format!("/var/lib/pkgtools/packages/{p}"),
            format!("PACKAGE NAME:     {p}\n"),
        );
    }
    // A full install's rpm (series ap) has its directory too.
    t.symlink("/var/log/packages", "../lib/pkgtools/packages")
        .dir("/var/lib/rpm");
}

/// The slackware15 guest (docs/design/slackware.md, decision 1), in small:
/// BIOS, MBR with vda1 swap and vda2 ext4 /, LILO's first stage in the MBR
/// and liloconfig's lilo.conf (boot=/dev/vda, the huge kernel by
/// /boot/vmlinuz, root by name), no initrd; fstab by device name.
fn slackware15() -> Tree {
    let t = Tree::new("scn-slackware15");
    let mut img = vec![0u8; 48 * MIB];
    img[..512].copy_from_slice(&crate::bootcode::samples::lilo_first_stage());
    img[440..444].copy_from_slice(&0x51ac_0015u32.to_le_bytes());
    mbr_entry(&mut img[..512], 0, 0, 0x82, 2048, 8192);
    mbr_entry(&mut img[..512], 1, 0x80, 0x83, 10240, 88064);
    put(&mut img, 2048, &misc::sample::swap(1024, ""));
    put(
        &mut img,
        10240,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "",
        ),
    );
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 8192, &img)
        .partition("vda", "vda2", "254:2", 2, 10240, 88064, &img)
        .file("/sys/block/vda/device/model", "")
        .file("/proc/self/mountinfo", "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/vda1                               partition\t4092\t\t0\t\t-2\n")
        .file("/proc/cmdline", "BOOT_IMAGE=Linux ro root=fe02 vt.default_utf8=0\n")
        .file(
            "/etc/lilo.conf",
            "# LILO configuration file\n# generated by 'liloconfig'\n#\n# Start LILO global section\n# Append any additional kernel parameters:\nappend=\" vt.default_utf8=0\"\nboot = /dev/vda\n\n#compact        # faster, but won't work on all systems.\n\n# Standard menu.\nmessage = /boot/boot_message.txt\nprompt\ntimeout = 50\n# Override dangerous defaults that rewrite the partition table:\nchange-rules\n  reset\n# Normal VGA console\nvga = normal\n# End LILO global section\n# Linux bootable partition config begins\nimage = /boot/vmlinuz\n  root = /dev/vda2\n  label = Linux\n  read-only\n# Linux bootable partition config ends\n",
        )
        .file("/boot/map", "lilo map")
        .file("/boot/boot_message.txt", "Welcome to the LILO Boot Loader!\n");
    slackware_common(
        &t,
        "/dev/vda1        swap             swap        defaults         0   0\n/dev/vda2        /                ext4        defaults         1   1\n",
    );
    t
}

/// The slackware15-uefi guest, in small: GPT with vda1 the ESP at
/// /boot/efi, vda2 swap and vda3 XFS /; the generic kernel with mkinitrd's
/// /boot/initrd.gz (made by the command `mkinitrd_command_generator.sh`
/// gives); eliloconfig's EFI/Slackware (elilo.efi, elilo.conf, the kernel
/// and the initrd, copies of /boot's) and the guest's fallback copy of it
/// in EFI/BOOT; booted at the fallback path under blank NVRAM, as vm-run
/// boots it.
fn slackware15_uefi() -> Tree {
    use crate::efi::GLOBAL;
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-slackware15-uefi");
    let k = SLACK_KV;
    let mut img = vec![0u8; 48 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "51ac0000-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, SLACK_ESP, 2048, 34815, 0, ""),
                (
                    SWAP,
                    "51ac0000-0000-4000-8000-000000000002",
                    34816,
                    43007,
                    0,
                    "",
                ),
                (
                    LINUX,
                    "51ac0000-0000-4000-8000-000000000003",
                    43008,
                    98270,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(32768, 0x51ac_0001, ""));
    put(&mut img, 34816, &misc::sample::swap(1024, ""));
    put(&mut img, 43008, &crate::probe::xfs::sample::image(""));
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let (elilo, kernel, initrd) = (
        vec![5u8; 300],
        b"generic kernel".to_vec(),
        b"mkinitrd's initrd".to_vec(),
    );
    let conf = "chooser=simple\ndelay=1\ntimeout=1\n#\nimage=vmlinuz\n        label=vmlinuz\n        initrd=initrd.gz\n        read-only\n        append=\"root=/dev/vda3 vga=normal ro\"\n";
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 32768, &img)
        .partition("vda", "vda2", "254:2", 2, 34816, 8192, &img)
        .partition("vda", "vda3", "254:3", 3, 43008, 55263, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{SLACK_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0002"), efi_load_option("UEFI Misc Device", 1, 2048, 32768, SLACK_ESP, "\\EFI\\BOOT\\BOOTX64.EFI"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", "26 1 254:3 / / rw,relatime shared:1 - xfs /dev/vda3 rw,attr2,inode64\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022,dmask=0022\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/vda2                               partition\t4092\t\t0\t\t-2\n")
        .file("/proc/cmdline", "BOOT_IMAGE=vmlinuz root=/dev/vda3 vga=normal ro\n")
        .file(crate::boot::ELILO_EFI, &elilo)
        .file(&format!("/boot/vmlinuz-generic-{k}"), &kernel)
        .file("/boot/initrd.gz", &initrd)
        .file("/boot/initrd-tree/command_line", format!("/sbin/mkinitrd -c -k {k} -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz\n"))
        .file("/boot/initrd-tree/init", "#!/bin/ash\n");
    for d in ["Slackware", "BOOT"] {
        let efi = if d == "BOOT" {
            "BOOTX64.EFI"
        } else {
            "elilo.efi"
        };
        t.file(&format!("/boot/efi/EFI/{d}/{efi}"), &elilo)
            .file(&format!("/boot/efi/EFI/{d}/elilo.conf"), conf)
            .file(&format!("/boot/efi/EFI/{d}/vmlinuz"), &kernel)
            .file(&format!("/boot/efi/EFI/{d}/initrd.gz"), &initrd);
    }
    slackware_common(
        &t,
        "/dev/vda2        swap             swap        defaults         0   0\n/dev/vda3        /                xfs         defaults         1   1\n/dev/vda1        /boot/efi        vfat        defaults         1   0\n",
    );
    // The generic kernel is /boot/vmlinuz here (eliloconfig copied it).
    std::fs::remove_file(t.p("/boot/vmlinuz")).unwrap();
    t.symlink("/boot/vmlinuz", &format!("vmlinuz-generic-{k}"));
    t
}

/// A Slackware plan: the source disk vda going to `to`, with load's `args`.
fn slackware_plan(t: &Tree, to: &str, args: &[&str]) -> (Value, crate::load::commands::Built) {
    slackware_plan_map(t, &[("vda", to)], args)
}

/// A Slackware plan with each (source disk, target disk) of `pairs`.
fn slackware_plan_map(
    t: &Tree,
    pairs: &[(&str, &str)],
    args: &[&str],
) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let v = run(t, true, FakeRunner::default());
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    // --reformat: the layout every stage works from, as load::run edits it.
    let l = crate::load::reformat::edited(&l, &o.reformats).unwrap_or(l);
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: pairs
                    .iter()
                    .map(|(s, t)| (s.to_string(), t.to_string()))
                    .collect(),
                ..Mapping::default()
            },
        ),
    )
}

/// slackware15 read back and planned (docs/design/slackware.md, S2):
/// pkgtools' packages, LILO from the MBR's first stage and lilo.conf, no
/// initrd, slackware-rc; fstab's /dev/vda2 resolved to vda2 and mounted as
/// the target's.  load runs lilo -t, then lilo, after the (empty) initrd
/// step; no GRUB, nothing for an initramfs; the device names are a note
/// on disks with the same names, a problem on others.
#[test]
fn slackware15_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = slackware_plan(&slackware15(), "vda", &[]);
    assert_eq!(s(&v, &["os", "id"]), "slackware");
    assert_eq!(s(&v, &["os", "version_id"]), "15.0");
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    assert_eq!(
        s(&v, &["storage", "disks", "0", "boot_code", "kind"]),
        "lilo"
    );
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "lilo");
    assert_eq!(s(l, &["package"]), "lilo");
    for (p, ver) in [
        ("lilo", "24.2-6"),
        ("elilo", "3.16-6"),
        ("mkinitrd", "1.4.11-31"),
        ("kernel-huge", "5.15.161-1"),
        ("kernel-modules", "5.15.161-1"),
        ("slackpkg", "15.0.10-1"),
        ("grub", "2.06-5_slack15.0"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "none");
    assert!(
        arr(&v, &["boot", "initramfs", "evidence"])
            .iter()
            .any(|e| e.as_str() == Some("no /boot/initrd.gz"))
    );
    assert!(v.at(&["boot", "initramfs", "mkinitrd"]).is_none());
    let lilo = v.at(&["boot", "lilo"]).unwrap();
    assert_eq!(s(lilo, &["conf"]), "/etc/lilo.conf");
    assert_eq!(s(lilo, &["boot"]), "/dev/vda");
    assert_eq!(s(lilo, &["append"]), " vt.default_utf8=0");
    assert_eq!(s(lilo, &["images", "0", "path"]), "/boot/vmlinuz");
    assert_eq!(s(lilo, &["images", "0", "root"]), "/dev/vda2");
    assert_eq!(s(lilo, &["images", "0", "label"]), "Linux");
    assert_eq!(
        lilo.at(&["images", "0", "exists"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(lilo.get("map_exists"), Some(&Value::Bool(true)));
    assert!(v.at(&["boot", "elilo"]).is_none());
    let sl = v.at(&["boot", "slackware"]).unwrap();
    assert_eq!(s(sl, &["version"]), "Slackware 15.0");
    assert_eq!(s(sl, &["init"]), "slackware-rc");
    let rc: Vec<&str> = arr(sl, &["rc_enabled"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(rc, ["rc.M", "rc.S", "rc.inet1", "rc.sshd"]);
    let ks: Vec<(&str, &str)> = arr(sl, &["kernels"])
        .iter()
        .map(|k| (s(k, &["flavor"]), s(k, &["version"])))
        .collect();
    assert_eq!(ks, [("generic", SLACK_KV), ("huge", SLACK_KV)]);
    assert_eq!(s(sl, &["links", "/boot/vmlinuz"]), "vmlinuz-huge-5.15.161");
    assert_eq!(s(&v, &["storage", "fstab", "0", "resolves_to"]), "vda1");
    assert_eq!(s(&v, &["storage", "fstab", "1", "resolves_to"]), "vda2");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        m.contains("mount -t ext4 -o defaults /dev/vda2 /mnt/bko-target\n"),
        "{m}"
    );
    let f: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(f.contains("mke2fs ") && f.contains("mkswap "), "{f}");
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    // lilo runs on a copy of lilo.conf that gives the kernel root= by
    // name (lilo writes /dev/vda2 as the rescue kernel's 254:2), and lilo
    // root= as the source's number for it (the source's command line's
    // root=fe02), then the copy goes; the restored lilo.conf isn't
    // written.  -S /dev/null: no /boot/boot.NNNN backup.
    let c = bt
        .find("cat > /mnt/bko-target/etc/lilo.conf.bko-holt <<'EOF'\n")
        .expect(&bt);
    let t = bt
        .find("chroot /mnt/bko-target lilo -C /etc/lilo.conf.bko-holt -S /dev/null -t -v\n")
        .expect(&bt);
    let w = bt
        .find("chroot /mnt/bko-target lilo -C /etc/lilo.conf.bko-holt -S /dev/null -v\n")
        .expect(&bt);
    let r = bt
        .find("rm -f /mnt/bko-target/etc/lilo.conf.bko-holt\n")
        .expect(&bt);
    assert!(c < t && t < w && w < r, "{bt}");
    // The copy is 0600 when written: lilo.conf can hold password=.
    assert!(
        b.stage(Stage::Boot).iter().any(|c| c.write.as_deref()
            == Some("/mnt/bko-target/etc/lilo.conf.bko-holt")
            && c.private),
        "{bt}"
    );
    assert!(bt.contains("\nimage=\"/boot/vmlinuz\"\n  root=\"0xfe02\"\n  label=\"Linux\"\n  read-only\n  append=\" vt.default_utf8=0 root=/dev/vda2\"\nEOF\n"), "{bt}");
    assert!(bt.contains("with root= as the device number the source's map has (Linux's root=/dev/vda2 as 0xfe02)"), "{bt}");
    assert!(bt.contains("\nappend=\" vt.default_utf8=0\"\nboot=\"/dev/vda\"\nmessage=\"/boot/boot_message.txt\"\nprompt\ntimeout=\"50\"\nchange-rules\nreset\nvga=\"normal\"\nimage="), "{bt}");
    assert!(
        !bt.contains("cat > /mnt/bko-target/etc/lilo.conf <<") && !bt.contains("lilo -t -v\n"),
        "{bt}"
    );
    assert!(
        !bt.contains("grub-")
            && !bt.contains("mkinitrd")
            && !bt.contains("update-initramfs")
            && !bt.contains("dracut")
            && !bt.contains("efibootmgr"),
        "{bt}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Slackware: no initrd")),
        "{:?}",
        b.notes
    );
    assert!(b.notes.iter().any(|n| n.starts_with("Slackware: lilo.conf, elilo.conf and fstab name devices by their kernel names (/dev/vda, /dev/vda2, /dev/vda1)")), "{:?}", b.notes);

    // Onto vdb, the rescue's own disk being vda (HoltTest2's rig): vdb is
    // the target's first vd disk, so it boots as vda, and the names hold
    // (decision 5, option (d)).  lilo, run in the rescue, is given vdb.
    let (_, b) = slackware_plan(&slackware15(), "vdb", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.notes.iter().any(|n| n.starts_with("Slackware: lilo.conf, elilo.conf and fstab name devices by their kernel names (/dev/vda, /dev/vda2, /dev/vda1), which the target's disks have at boot")), "{:?}", b.notes);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("\nboot=\"/dev/vdb\"\n") && !bt.contains("boot=\"/dev/vda\""),
        "{bt}"
    );
    assert!(bt.contains("\nimage=\"/boot/vmlinuz\"\n  root=\"0xfe02\"\n  label=\"Linux\"\n  read-only\n  append=\" vt.default_utf8=0 root=/dev/vda2\"\nEOF\n"), "{bt}");
    assert!(bt.contains("# LILO: /etc/lilo.conf copied with root= by name at the end of append= (Linux: root=/dev/vda2): "), "{bt}");
    assert!(bt.contains("and with the target's disks by the names the rescue gives them (boot=/dev/vda as /dev/vdb)"), "{bt}");
    assert!(bt.contains("and with root= as the device number the source's map has (Linux's root=/dev/vda2 as 0xfe02)"), "{bt}");
    // The source's command line's number wins over the source kernel's
    // (its devno, 254:2 here): lilo ran under another kernel there.  With
    // no image of BOOT_IMAGE's label, the devno's.
    let t = slackware15();
    t.file(
        "/proc/cmdline",
        "BOOT_IMAGE=Linux ro root=fd02 vt.default_utf8=0\n",
    );
    let bt: String = slackware_plan(&t, "vdb", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(bt.contains("\n  root=\"0xfd02\"\n"), "{bt}");
    t.file(
        "/proc/cmdline",
        "BOOT_IMAGE=Old ro root=fd02 vt.default_utf8=0\n",
    );
    let bt: String = slackware_plan(&t, "vdb", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(bt.contains("\n  root=\"0xfe02\"\n"), "{bt}");
    assert!(
        !b.stage(Stage::Boot)
            .iter()
            .any(|c| c.write.as_deref() == Some("/mnt/bko-target/etc/lilo.conf")),
        "{bt}"
    );
    assert!(
        !b.stage(Stage::Boot)
            .iter()
            .any(|c| c.write.as_deref() == Some("/mnt/bko-target/etc/fstab")),
        "{bt}"
    );

    // Onto an NVMe disk: another driver class, so every name is refused.
    let (_, b) = slackware_plan(&slackware15(), "nvme0n1", &[]);
    for want in [
        "/etc/lilo.conf's boot= names /dev/vda, which is /dev/nvme0n1 here, on a disk of the nvme class, where the source's was of the vd class, so the restored kernel will call it /dev/nvme0n1, not /dev/vda",
        "/etc/lilo.conf's root= names /dev/vda2, which is /dev/nvme0n1p2 here",
        "fstab's / names /dev/vda2",
        "fstab's swap names /dev/vda1, which is /dev/nvme0n1p1 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.contains(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    assert!(b.problems.iter().all(|p| p.ends_with("restore onto vd disks in the source's order (a future opt-in to rewrite them, --rename-devices, isn't built)")), "{:?}", b.problems);
    assert_eq!(b.problems.len(), 4, "{:?}", b.problems);

    // LILO in a partition's boot sector: refused by name.
    let t = slackware15();
    let conf = std::fs::read_to_string(t.p("/etc/lilo.conf")).unwrap();
    t.file(
        "/etc/lilo.conf",
        conf.replace("boot = /dev/vda\n", "boot = /dev/vda2\n"),
    );
    let (_, b) = slackware_plan(&t, "vda", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("LILO: /etc/lilo.conf has boot=/dev/vda2, partition vda2: LILO in a partition's boot sector")), "{:?}", b.problems);
}

/// slackware15 with a second disk, vdb1 ext4 at /data by name, and LILO's
/// disk= for vda (decision 5, option (d)).
fn slackware15_two_disks() -> Tree {
    let t = slackware15();
    let mut img = vec![0u8; 16 * MIB];
    img[440..444].copy_from_slice(&0x51ac_0016u32.to_le_bytes());
    mbr_entry(&mut img[..512], 0, 0, 0x83, 2048, 30720);
    put(
        &mut img,
        2048,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "",
        ),
    );
    t.disk("vdb", "254:16", &img, 512)
        .partition("vdb", "vdb1", "254:17", 1, 2048, 30720, &img)
        .file("/sys/block/vdb/device/model", "");
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        format!("{mi}27 26 254:17 / /data rw,relatime shared:2 - ext4 /dev/vdb1 rw\n"),
    );
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        format!("{fstab}/dev/vdb1        /data            ext4        defaults         1   2\n"),
    );
    let conf = std::fs::read_to_string(t.p("/etc/lilo.conf")).unwrap();
    t.file(
        "/etc/lilo.conf",
        conf.replace(
            "boot = /dev/vda\n",
            "boot = /dev/vda\ndisk = /dev/vda\n  bios = 0x80\n",
        ),
    );
    t
}

/// Decision 5, option (d), on two disks: a name holds when its target is
/// the same kind of disk in the same place among the target's, the
/// rescue's own disk (vda here, never a target) left out.  vda, vdb onto
/// vdb, vdc: they boot as vda, vdb, so no problem, and lilo in the rescue
/// is given vdb for boot= and disk=.  Swapped (vda onto vdc, vdb onto vdb):
/// they boot as each other's names, refused.
#[test]
fn slackware15_device_names_at_boot() {
    use crate::load::{Stage, commands::Cmd};
    let t = slackware15_two_disks();
    let (v, b) = slackware_plan_map(&t, &[("vda", "vdb"), ("vdb", "vdc")], &[]);
    assert_eq!(arr(&v, &["storage", "disks"]).len(), 2);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.notes.iter().any(|n| n.contains("kernel names (/dev/vda, /dev/vda2, /dev/vda1, /dev/vdb1), which the target's disks have at boot")), "{:?}", b.notes);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("\nboot=\"/dev/vdb\"\ndisk=\"/dev/vdb\"\nbios=\"0x80\"\n"),
        "{bt}"
    );
    assert!(
        bt.contains("boot=/dev/vda as /dev/vdb, disk=/dev/vda as /dev/vdb"),
        "{bt}"
    );
    assert!(
        bt.contains("  root=\"0xfe02\"\n")
            && bt.contains("append=\" vt.default_utf8=0 root=/dev/vda2\""),
        "{bt}"
    );
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(m.contains("/dev/vdc1 /mnt/bko-target/data\n"), "{m}");

    // Swapped: vdb boots as vda and vdc as vdb.
    let (_, b) = slackware_plan_map(&t, &[("vda", "vdc"), ("vdb", "vdb")], &[]);
    for want in [
        "Slackware: fstab's / names /dev/vda2, which is /dev/vdc2 here, on the second of the target's vd disks (the rescue's own disk and any that isn't a target left out), where the source's was the first, so the restored kernel will call it /dev/vdb2, not /dev/vda2",
        "Slackware: fstab's /data names /dev/vdb1, which is /dev/vdb1 here, on the first of the target's vd disks (the rescue's own disk and any that isn't a target left out), where the source's was the second, so the restored kernel will call it /dev/vda1, not /dev/vdb1",
        "Slackware: /etc/lilo.conf's disk= names /dev/vda, which is /dev/vdc here",
        "Slackware: /etc/lilo.conf's root= names /dev/vda2, which is /dev/vdc2 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.starts_with(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    assert_eq!(b.problems.len(), 6, "{:?}", b.problems);

    // The source's names exactly (vda, vdb onto vda, vdb): the plain lilo.
    let (_, b) = slackware_plan_map(&t, &[("vda", "vda"), ("vdb", "vdb")], &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("\nboot=\"/dev/vda\"\ndisk=\"/dev/vda\"\nbios=\"0x80\"\n")
            && !bt.contains("the names the rescue gives them"),
        "{bt}"
    );
}

/// ELILO under option (d): onto vdb (the rescue's vda left out), nothing
/// is refused and elilo.conf's append= root= is never rewritten: nothing
/// is written to the ESP's elilo.conf.
#[test]
fn slackware15_uefi_device_names_at_boot() {
    use crate::load::{Stage, commands::Cmd};
    let (_, b) = slackware_plan(&slackware15_uefi(), "vdb", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.iter().any(|n| n.contains(
            "kernel names (/dev/vda3, /dev/vda2, /dev/vda1), which the target's disks have at boot"
        )),
        "{:?}",
        b.notes
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("elilo.conf")
            && !bt.contains("/dev/vdb3")
            && !b.stage(Stage::Boot).iter().any(|c| c
                .write
                .as_deref()
                .is_some_and(|w| w.ends_with("elilo.conf"))),
        "{bt}"
    );
    // vda3 boots as vda3: the restored initrd stays.
    assert!(
        !bt.contains("mkinitrd")
            && b.notes.iter().any(|n| n.starts_with(
                "Slackware: mkinitrd's /boot/initrd.gz came back as the source made it"
            )),
        "{bt}"
    );
}

/// An other= section (a boot sector lilo chain-loads) with its table=:
/// lilo opens both in the rescue, so onto vdb the copy names them as the
/// rescue does, and they are judged by their names at boot like boot=:
/// onto an `NVMe` disk, refused.
#[test]
fn slackware15_lilo_other() {
    use crate::load::{Stage, commands::Cmd};
    let t = slackware15();
    let conf = std::fs::read_to_string(t.p("/etc/lilo.conf")).unwrap();
    t.file(
        "/etc/lilo.conf",
        format!("{conf}other = /dev/vda1\n  label = Other\n  table = /dev/vda\n"),
    );
    let (_, b) = slackware_plan(&t, "vdb", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("\nother=\"/dev/vdb1\"\n  label=\"Other\"\n  table=\"/dev/vdb\"\nEOF\n"),
        "{bt}"
    );
    assert!(bt.contains("(Other's other=/dev/vda1 as /dev/vdb1, Other's table=/dev/vda as /dev/vdb, boot=/dev/vda as /dev/vdb)"), "{bt}");
    let (_, b) = slackware_plan(&t, "nvme0n1", &[]);
    for want in [
        "Slackware: /etc/lilo.conf's other= names /dev/vda1, which is /dev/nvme0n1p1 here, on a disk of the nvme class",
        "Slackware: /etc/lilo.conf's table= names /dev/vda, which is /dev/nvme0n1 here, on a disk of the nvme class",
    ] {
        assert!(
            b.problems.iter().any(|p| p.starts_with(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    assert_eq!(b.problems.len(), 6, "{:?}", b.problems);
}

/// LILO's boot= and disk= by a link (/dev/disk/by-id/...): lilo would
/// resolve it on the rescue machine, perhaps to the source's disk, so it
/// is refused.
#[test]
fn slackware15_lilo_links() {
    let t = slackware15();
    let conf = std::fs::read_to_string(t.p("/etc/lilo.conf")).unwrap();
    t.file(
        "/etc/lilo.conf",
        conf.replace(
            "boot = /dev/vda\n",
            "boot = /dev/disk/by-id/virtio-src\ndisk = /dev/disk/by-id/virtio-src bios=0x80\n",
        ),
    );
    let (_, b) = slackware_plan(&t, "vda", &[]);
    for n in [
        "boot=/dev/disk/by-id/virtio-src",
        "disk=/dev/disk/by-id/virtio-src",
    ] {
        assert!(
            b.problems.iter().any(|p| p.starts_with(&format!(
                "LILO: /etc/lilo.conf has {n}, not a kernel device name"
            ))),
            "{n}: {:?}",
            b.problems
        );
    }
}

/// Slackware's stock fstab line `/dev/fd0 /mnt/floppy auto noauto,owner`
/// on a source with a floppy drive (fd0 an `other_device`, the line
/// resolved): noauto, on no disk of the source's, so no Problem, only the
/// mount stage's note; without noauto it would be mounted at boot, and it
/// is refused.  The vda lines are a note on disks with the same names.
#[test]
fn slackware15_fstab_floppy() {
    let t = slackware15();
    t.disk("fd0", "2:0", &[0u8; 4096], 512);
    let (v, b) = slackware_plan(&t, "vda", &[]);
    assert_eq!(s(&v, &["storage", "fstab", "2", "file"]), "/mnt/floppy");
    assert_eq!(s(&v, &["storage", "fstab", "2", "resolves_to"]), "fd0");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes
            .iter()
            .any(|n| n == "fstab's /mnt/floppy is on fd0, which isn't restored"),
        "{:?}",
        b.notes
    );
    assert!(b.notes.iter().any(|n| n.starts_with("Slackware: lilo.conf, elilo.conf and fstab name devices by their kernel names (/dev/vda, /dev/vda2, /dev/vda1)")), "{:?}", b.notes);

    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    t.file("/etc/fstab", fstab.replace("noauto,owner", "owner"));
    let (_, b) = slackware_plan(&t, "vda", &[]);
    assert_eq!(
        b.problems,
        [
            "Slackware: fstab's /mnt/floppy names /dev/fd0, which isn't on the layout's disks, so the restored system couldn't find it at boot"
        ],
        "{:?}",
        b.problems
    );
}

/// mkinitrd with -C (LUKS, out of scope) is refused by name, as is a root
/// on /dev/mapper; -h's resume device is checked as -r's root is.
#[test]
fn slackware15_uefi_mkinitrd_refusals() {
    use crate::load::{Stage, commands::Cmd};
    let t = slackware15_uefi();
    t.file("/boot/initrd-tree/command_line", "/sbin/mkinitrd -c -k 5.15.161 -f xfs -r /dev/mapper/cryptroot -C /dev/vda3 -m xfs -u -o /boot/initrd.gz\n");
    let (_, b) = slackware_plan(&t, "vda", &[]);
    assert!(
        b.problems.iter().any(|p| p.starts_with(
            "Slackware: mkinitrd's initrd unlocks LUKS (-C /dev/vda3, root /dev/mapper/cryptroot)"
        )),
        "{:?}",
        b.problems
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(!bt.contains("chroot /mnt/bko-target mkinitrd"), "{bt}");
    t.file("/boot/initrd-tree/command_line", "/sbin/mkinitrd -c -k 5.15.161 -f xfs -r /dev/mapper/cryptroot -m xfs -u -o /boot/initrd.gz\n");
    let (_, b) = slackware_plan(&t, "vda", &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("Slackware: mkinitrd's initrd unlocks LUKS")),
        "{:?}",
        b.problems
    );
    // Resume from swap: the name kept is a note; another is a problem.
    t.file("/boot/initrd-tree/command_line", "/sbin/mkinitrd -c -k 5.15.161 -f xfs -r /dev/vda3 -h /dev/vda2 -m xfs -u -o /boot/initrd.gz\n");
    let (v, b) = slackware_plan(&t, "vda", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "mkinitrd", "resumedev"]),
        "/dev/vda2"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (_, b) = slackware_plan(&t, "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.contains("mkinitrd's -h (the initrd's resume device) names /dev/vda2, which is /dev/nvme0n1p2 here")), "{:?}", b.problems);
}

/// GRUB on Slackware (decision 3): the generic BIOS arm, grub-install and
/// grub-mkconfig (not update-grub), with no guest.
#[test]
fn slackware15_grub() {
    use crate::load::{Stage, commands::Cmd};
    let t = slackware15();
    let mut img = std::fs::read(t.p("/dev/vda")).unwrap();
    img[..440].copy_from_slice(&grub::grub2_boot_img(1)[..440]);
    put(&mut img, 1, &grub::grub2_diskboot_img());
    std::fs::write(t.p("/dev/vda"), &img).unwrap();
    std::fs::remove_file(t.p("/etc/lilo.conf")).unwrap();
    t.file("/boot/grub/i386-pc/normal.mod", "x").file(
        "/boot/grub/grub.cfg",
        "menuentry 'Slackware 15.0' {\n\tlinux\t/boot/vmlinuz root=/dev/vda2 ro\n}\n",
    );
    let (v, b) = slackware_plan(&t, "vda", &[]);
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert!(v.at(&["boot", "lilo"]).is_none());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vda\n")
            && bt.contains(
                "chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"
            ),
        "{bt}"
    );
    assert!(!bt.contains("lilo") && !bt.contains("update-grub"), "{bt}");
}

/// --reformat /=TYPE of slackware15-uefi (docs/design/slackware.md): the
/// restored initrd mounts / as xfs, so it is made again by the source's own
/// command with -f and xfs's place in -m the new type's, and nothing else
/// changed; rewrite runs before it (fstab), the ESP's copies are the new
/// image, and rewrite --check reads the images back last.  What load can't
/// make again for the new type is refused at plan time.
#[test]
fn slackware15_uefi_reformat() {
    use crate::load::{Stage, commands::Cmd};
    let k = SLACK_KV;
    for to in ["ext4", "btrfs"] {
        let t = slackware15_uefi();
        t.file(
            "/var/lib/pkgtools/packages/btrfs-progs-5.16-x86_64-1",
            "PACKAGE NAME:     btrfs-progs-5.16-x86_64-1\n",
        );
        let arg = format!("/={to}");
        let (_, b) = slackware_plan(&t, "vda", &["--reformat", &arg]);
        assert!(b.problems.is_empty(), "{to}: {:?}", b.problems);
        let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
        let rw = bt
            .find(&format!(
                " rewrite l.json /mnt/bko-target --reformat /={to}\n"
            ))
            .expect(&bt);
        let mk = bt.find(&format!("chroot /mnt/bko-target mkinitrd -c -k {k} -f {to} -r /dev/vda3 -m {to} -u -o /boot/initrd.gz\n")).expect(&bt);
        assert!(bt.contains(&format!("for kernel {k}, with --reformat's / as {to}: -f {to}, and {to} for xfs in -m; made again because --reformat makes / {to}, and the initrd mounts it as xfs (its -f) with xfs's module\n")), "{bt}");
        let esp = bt.find("cp /mnt/bko-target/boot/initrd.gz /mnt/bko-target/boot/efi/EFI/Slackware/initrd.gz\n").expect(&bt);
        let check = bt
            .find(&format!(
                " rewrite l.json /mnt/bko-target --check --reformat /={to}\n"
            ))
            .expect(&bt);
        assert!(rw < mk && mk < esp && esp < check, "{bt}");
        assert_eq!(bt.matches("mkinitrd -c").count(), 1, "{bt}");
    }
    // The source's other modules and options stay as they were.
    let t = slackware15_uefi();
    t.file("/boot/initrd-tree/command_line", format!("/sbin/mkinitrd -c -k {k} -f xfs -r /dev/vda3 -m virtio_blk:virtio_pci:xfs -u -w 2 -o /boot/initrd.gz\n"));
    let bt: String = slackware_plan(&t, "vda", &["--reformat", "/=ext4"])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(bt.contains(&format!("chroot /mnt/bko-target mkinitrd -c -k {k} -f ext4 -r /dev/vda3 -m virtio_blk:virtio_pci:ext4 -u -w 2 -o /boot/initrd.gz\n")), "{bt}");
    // Refused: mkinitrd -F (its /etc/mkinitrd.conf names the old type), and
    // an elilo.conf append= with rootfstype= (not rewritten).
    let t = slackware15_uefi();
    t.file(
        "/boot/initrd-tree/command_line",
        format!("/sbin/mkinitrd -F -k {k}\n"),
    )
    .file(
        "/etc/mkinitrd.conf",
        "ROOTFS=\"xfs\"\nMODULE_LIST=\"xfs\"\n",
    );
    let b = slackware_plan(&t, "vda", &["--reformat", "/=ext4"]).1;
    assert!(b.problems.iter().any(|p| p.contains("--reformat /=ext4: Slackware's initrd has to be made again for the new type, and its command (mkinitrd -F) reads /etc/mkinitrd.conf")), "{:?}", b.problems);
    let t = slackware15_uefi();
    let conf = "image=vmlinuz\n        label=vmlinuz\n        initrd=initrd.gz\n        read-only\n        append=\"root=/dev/vda3 rootfstype=xfs ro\"\n";
    t.file("/boot/efi/EFI/Slackware/elilo.conf", conf);
    let b = slackware_plan(&t, "vda", &["--reformat", "/=ext4"]).1;
    assert!(
        b.problems.iter().any(|p| p.contains(
            "--reformat /=ext4: EFI/Slackware/elilo.conf's append= gives the kernel rootfstype=xfs"
        )),
        "{:?}",
        b.problems
    );
    // Without --reformat, as before: the restored initrd stays.
    let bt: String = slackware_plan(&slackware15_uefi(), "vda", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(
        !bt.contains("mkinitrd") && !bt.contains(" rewrite "),
        "{bt}"
    );
}

/// --reformat of slackware15 (BIOS, LILO, an ext4 /): with the huge
/// kernel and no initrd nothing is made (the huge kernel has ext4, xfs and
/// btrfs built in); with a mkinitrd initrd, its command as
/// `mkinitrd_command_generator.sh` writes one for ext4 (ext4's dependencies
/// first in -m), made again for xfs and btrfs: -f and ext4's place in -m
/// change, jbd2 and mbcache stay, and lilo maps the new image after it.
#[test]
fn slackware15_reformat() {
    use crate::load::{Stage, commands::Cmd};
    let k = SLACK_KV;
    let t = slackware15();
    let (_, b) = slackware_plan(&t, "vda", &["--reformat", "/=xfs"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("mkinitrd")
            && bt.contains(" rewrite l.json /mnt/bko-target --reformat /=xfs\n")
            && bt.contains("lilo -C /etc/lilo.conf.bko-holt -S /dev/null -v\n"),
        "{bt}"
    );
    for to in ["xfs", "btrfs"] {
        let t = slackware15();
        let lilo = std::fs::read_to_string(t.p("/etc/lilo.conf"))
            .unwrap()
            .replace(
                "  label = Linux\n",
                "  label = Linux\n  initrd = /boot/initrd.gz\n",
            );
        t.file("/etc/lilo.conf", lilo)
            .file("/boot/initrd.gz", "mkinitrd's initrd")
            .file("/boot/initrd-tree/command_line", format!("mkinitrd -c -k {k} -f ext4 -r /dev/vda2 -m mbcache:jbd2:ext4 -u -o /boot/initrd.gz\n"))
            .file("/var/lib/pkgtools/packages/btrfs-progs-5.16-x86_64-1", "PACKAGE NAME:     btrfs-progs-5.16-x86_64-1\n");
        let arg = format!("/={to}");
        let (v, b) = slackware_plan(&t, "vda", &["--reformat", &arg]);
        assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitrd");
        assert!(b.problems.is_empty(), "{to}: {:?}", b.problems);
        let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
        let mk = bt.find(&format!("chroot /mnt/bko-target mkinitrd -c -k {k} -f {to} -r /dev/vda2 -m mbcache:jbd2:{to} -u -o /boot/initrd.gz\n")).expect(&bt);
        let lilo = bt
            .find("lilo -C /etc/lilo.conf.bko-holt -S /dev/null -v\n")
            .expect(&bt);
        assert!(mk < lilo, "{bt}");
    }
}

/// slackware15-uefi read back and planned: ELILO from the ESP's files (the
/// fallback path booted), both elilo.conf copies with their kernel and
/// initrd copies of /boot's, mkinitrd with the source's command line.  load
/// remakes the initrd by that command for the kernel, copies it to
/// EFI/Slackware and EFI/BOOT, installs nothing, makes the firmware's entry
/// again and then eliloconfig's Slackware entry, first in `BootOrder`.
#[test]
fn slackware15_uefi_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = slackware_plan(&slackware15_uefi(), "vda", &[]);
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "elilo");
    assert_eq!(s(l, &["package"]), "elilo");
    assert!(v.at(&["boot", "lilo"]).is_none());
    let ini = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(ini, &["generator"]), "mkinitrd");
    let ev: Vec<&str> = arr(ini, &["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        ev.contains(&"EFI/BOOT/elilo.conf has initrd=initrd.gz")
            && ev.contains(&"/boot/initrd.gz exists")
            && ev.contains(&"no /etc/mkinitrd.conf"),
        "{ev:?}"
    );
    assert_eq!(
        s(ini, &["mkinitrd", "command_line"]),
        "/sbin/mkinitrd -c -k 5.15.161 -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz"
    );
    assert_eq!(arr(ini, &["mkinitrd", "kernels"]).len(), 1);
    assert_eq!(s(ini, &["mkinitrd", "kernels", "0"]), SLACK_KV);
    assert_eq!(s(ini, &["mkinitrd", "output"]), "/boot/initrd.gz");
    assert_eq!(s(ini, &["mkinitrd", "rootdev"]), "/dev/vda3");
    assert!(ini.at(&["mkinitrd", "conf"]).unwrap().is_null());
    let confs = arr(&v, &["boot", "elilo", "configs"]);
    assert_eq!(confs.len(), 2);
    for (c, dir, loader) in [
        (&confs[0], "EFI/BOOT", "EFI/BOOT/BOOTX64.EFI"),
        (&confs[1], "EFI/Slackware", "EFI/Slackware/elilo.efi"),
    ] {
        assert_eq!(s(c, &["dir"]), dir);
        assert_eq!(s(c, &["device"]), "vda1");
        assert_eq!(s(c, &["conf"]), format!("{dir}/elilo.conf"));
        assert_eq!(s(c, &["loader"]), loader);
        assert_eq!(c.get("loader_is_boot_elilo"), Some(&Value::Bool(true)));
        assert_eq!(s(c, &["images", "0", "file"]), format!("{dir}/vmlinuz"));
        assert_eq!(
            s(c, &["images", "0", "same_as"]),
            "/boot/vmlinuz-generic-5.15.161"
        );
        assert_eq!(
            s(c, &["images", "0", "initrd_file"]),
            format!("{dir}/initrd.gz")
        );
        assert_eq!(s(c, &["images", "0", "initrd_same_as"]), "/boot/initrd.gz");
        assert_eq!(
            s(c, &["images", "0", "append"]),
            "root=/dev/vda3 vga=normal ro"
        );
    }
    assert_eq!(s(&v, &["storage", "fstab", "1", "resolves_to"]), "vda3");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        m.contains("/dev/vda3 /mnt/bko-target\n")
            && m.contains("/dev/vda1 /mnt/bko-target/boot/efi\n"),
        "{m}"
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    // Nothing the initrd was made from changes (the root's name at boot,
    // its type, -k's kernel with its modules): the restored initrd.gz, its
    // tree and the ESP's copies stay as the source had them, and
    // mkinitrd's ldconfig doesn't touch the system's ld.so.cache.
    assert!(
        !bt.contains("mkinitrd")
            && !bt.contains("cp /mnt/bko-target/boot/initrd.gz")
            && !bt.contains("ld.so.cache"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with("Slackware: mkinitrd's /boot/initrd.gz came back as the source made it (/sbin/mkinitrd -c -k 5.15.161 -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz), and nothing it was made from changes")),
        "{:?}",
        b.notes
    );
    let fw = bt.find("efibootmgr --quiet --create --disk /dev/vda --part 1 --label 'UEFI Misc Device' --loader '\\EFI\\BOOT\\BOOTX64.EFI'\n").expect(&bt);
    let sl = bt.find("efibootmgr --quiet --create --disk /dev/vda --part 1 --label Slackware --loader '\\EFI\\Slackware\\elilo.efi'\n").expect(&bt);
    assert!(fw < sl, "{bt}");

    // Its command's -k names a kernel whose modules are gone too: made again,
    // in the source's words and order (-k where it was), the system's
    // ld.so.cache and the tree's /dev kept around it, the image packed
    // again from the source's /dev, then copied to the ESP.
    let r = RUN_DIR;
    let t = slackware15_uefi();
    t.file(
        "/boot/initrd-tree/command_line",
        "/sbin/mkinitrd -c -k 5.15.161:5.15.19 -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz\n",
    );
    let (_, b) = slackware_plan(&t, "vda", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let keep = bt.find(&format!("# the restored /etc/ld.so.cache and /var/cache/ldconfig/aux-cache, and their directories' times, kept: mkinitrd's ldconfig rewrites them, and its tree's /dev (/boot/initrd-tree/dev), which mkinitrd fills from the rescue's disks\nsh -c 'rm -rf {r}/slackware-initrd && ")).expect(&bt);
    assert!(bt.contains(&format!(" && touch -r /mnt/bko-target/etc {r}/slackware-initrd/etc.time && ")) && bt.contains(&format!("{{ [ ! -d /mnt/bko-target/boot/initrd-tree/dev ] || cp -a /mnt/bko-target/boot/initrd-tree/dev {r}/slackware-initrd/dev; }}'\n")), "{bt}");
    let mk = bt.find("chroot /mnt/bko-target mkinitrd -c -k 5.15.161 -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz\n").expect(&bt);
    assert!(bt.contains("for kernel 5.15.161; made again because its command's -k (5.15.161:5.15.19) isn't the kernels the dump found with modules (5.15.161)\n"), "{bt}");
    let dev = bt.find(&format!("rm -rf /mnt/bko-target/boot/initrd-tree/dev && cp -a {r}/slackware-initrd/dev /mnt/bko-target/boot/initrd-tree/dev && chroot /mnt/bko-target /bin/sh -c ")).expect(&bt);
    assert!(bt.contains("cd /boot/initrd-tree && rm -f /boot/initrd.gz && find . | cpio -o -H newc | gzip -9c > /boot/initrd.gz"), "{bt}");
    let back = bt.find(&format!("{{ if [ -e {r}/slackware-initrd/ld.so.cache ]; then cp -a {r}/slackware-initrd/ld.so.cache /mnt/bko-target/etc/ld.so.cache; else rm -f /mnt/bko-target/etc/ld.so.cache; fi; }}")).expect(&bt);
    let c1 = bt.find("cp /mnt/bko-target/boot/initrd.gz /mnt/bko-target/boot/efi/EFI/BOOT/initrd.gz\ntouch -r /mnt/bko-target/boot/initrd.gz /mnt/bko-target/boot/efi/EFI/BOOT/initrd.gz\n").expect(&bt);
    let c2 = bt
        .find(
            "cp /mnt/bko-target/boot/initrd.gz /mnt/bko-target/boot/efi/EFI/Slackware/initrd.gz\n",
        )
        .expect(&bt);
    let fw = bt
        .find("efibootmgr --quiet --create --disk /dev/vda --part 1 --label 'UEFI Misc Device'")
        .expect(&bt);
    assert!(
        keep < mk && mk < dev && dev < back && back < c1 && c1 < c2 && c2 < fw,
        "{bt}"
    );
    assert_eq!(
        bt.matches("chroot /mnt/bko-target mkinitrd").count(),
        1,
        "{bt}"
    );
    // With -P (a microcode image in front), the tree isn't packed again by
    // load; the ld.so.cache still kept.
    t.file("/boot/initrd-tree/command_line", "/sbin/mkinitrd -c -k 5.15.161:5.15.19 -f xfs -r /dev/vda3 -m xfs -u -P /boot/intel-ucode.cpio -o /boot/initrd.gz\n");
    let bt: String = slackware_plan(&t, "vda", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(
        bt.contains("mkinitrd -c -k 5.15.161 ")
            && !bt.contains("cpio -o -H")
            && !bt.contains("initrd-tree/dev")
            && bt.contains(&format!("cp -a {r}/slackware-initrd/ld.so.cache ")),
        "{bt}"
    );
    // The restored initrd isn't on record, or --reformat: made again too.
    let t = slackware15_uefi();
    std::fs::remove_file(t.p("/boot/initrd.gz")).unwrap();
    let bt: String = slackware_plan(&t, "vda", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(
        bt.contains(
            "made again because the dump doesn't say /boot/initrd.gz was there on the source\n"
        ),
        "{bt}"
    );
    assert!(
        !bt.contains("grub-")
            && !bt.contains(" lilo")
            && !bt.contains("update-initramfs")
            && !bt.contains("dracut")
            && !bt.contains("BOOTX64.EFI; }"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "ELILO: elilo.efi, elilo.conf, the kernel and the initrd came back with the ESP"
        )),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("kernel names (/dev/vda3, /dev/vda2, /dev/vda1)")),
        "{:?}",
        b.notes
    );

    // --removable: EFI/BOOT is there already, so the copy keeps it; NVRAM
    // with eliloconfig's own entry: made again, and not a second time.
    let t = slackware15_uefi();
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
    t.file(
        &var("Boot0001"),
        efi_load_option(
            "Slackware",
            1,
            2048,
            32768,
            SLACK_ESP,
            "\\EFI\\Slackware\\elilo.efi",
        ),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0, 2, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
    let (v, b) = slackware_plan(&t, "vda", &["--removable"]);
    assert_eq!(s(&v, &["boot", "loader", "name"]), "elilo");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert_eq!(bt.matches("--label Slackware").count(), 1, "{bt}");
    assert!(bt.contains("[ -e /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI ] || { mkdir -p /mnt/bko-target/boot/efi/EFI/BOOT && cp -r /mnt/bko-target/boot/efi/EFI/Slackware/. /mnt/bko-target/boot/efi/EFI/BOOT/ && mv /mnt/bko-target/boot/efi/EFI/BOOT/elilo.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI; }"), "{bt}");

    // The source upgraded its kernel without eliloconfig: EFI/Slackware's
    // kernel is no /boot kernel's copy, so its initrd isn't replaced when
    // the initrd is made again (its -k also names a kernel now gone).
    let t = slackware15_uefi();
    t.file("/boot/efi/EFI/Slackware/vmlinuz", "the old kernel");
    t.file(
        "/boot/initrd-tree/command_line",
        "/sbin/mkinitrd -c -k 5.15.161:5.15.19 -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz\n",
    );
    let (v, b) = slackware_plan(&t, "vda", &[]);
    assert!(
        v.at(&["boot", "elilo", "configs", "1", "images", "0", "same_as"])
            .unwrap()
            .is_null()
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("EFI/Slackware/initrd.gz") && bt.contains("EFI/BOOT/initrd.gz"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n.starts_with("ELILO: EFI/Slackware/elilo.conf's image EFI/Slackware/vmlinuz is a copy of no /boot kernel")), "{:?}", b.notes);

    // Without the command line, /etc/mkinitrd.conf's (mkinitrd -F); with
    // neither, the restored initrd stays.
    let t = slackware15_uefi();
    std::fs::remove_file(t.p("/boot/initrd-tree/command_line")).unwrap();
    t.file("/etc/mkinitrd.conf", "SOURCE_TREE=\"/boot/initrd-tree\"\nKERNEL_VERSION=\"5.15.161\"\nROOTDEV=\"/dev/vda3\"\nROOTFS=\"xfs\"\n");
    let (v, b) = slackware_plan(&t, "vda", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "mkinitrd", "conf"]),
        "/etc/mkinitrd.conf"
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("chroot /mnt/bko-target mkinitrd -F -k 5.15.161\n")
            && bt.contains("EFI/Slackware/initrd.gz"),
        "{bt}"
    );
    std::fs::remove_file(t.p("/etc/mkinitrd.conf")).unwrap();
    let (_, b) = slackware_plan(&t, "vda", &[]);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("mkinitrd") && !bt.contains("cp /mnt/bko-target/boot/initrd.gz"),
        "{bt}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Slackware: mkinitrd's command can't be found")),
        "{:?}",
        b.notes
    );

    // Onto an NVMe disk: elilo.conf's root=, mkinitrd's -r and fstab's
    // names are problems.
    let (_, b) = slackware_plan(&slackware15_uefi(), "nvme0n1", &[]);
    for want in [
        "EFI/Slackware/elilo.conf's root= in append= names /dev/vda3, which is /dev/nvme0n1p3 here",
        "EFI/BOOT/elilo.conf's root= in append= names /dev/vda3",
        "mkinitrd's -r (the initrd's root) names /dev/vda3",
        "fstab's /boot/efi names /dev/vda1, which is /dev/nvme0n1p1 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.contains(want)),
            "{want}: {:?}",
            b.problems
        );
    }
}

// ---- Slackware -current ---------------------------------------------------

const SLACK_CUR_KV: &str = "7.3.5";
/// Slackware64-current's /etc/os-release since `aaa_base` 16.0 (the
/// Thinkpad's pinned current-20261121).
const SLACK_CURRENT_OS_RELEASE: &str = "NAME=Slackware\nVERSION=\"16.0\"\nID=slackware\nVERSION_ID=16.0\nPRETTY_NAME=\"Slackware 15.0 x86_64 (post 15.0 -current)\"\nANSI_COLOR=\"0;34\"\nCPE_NAME=\"cpe:/o:slackware:slackware_linux:15.0\"\nHOME_URL=\"http://slackware.com/\"\nVERSION_CODENAME=current\n";
const SLACK_CUR_ESP: &str = "51ac0000-0000-4000-8000-0000000c0001";
/// /etc/default/geninitrd as mkinitrd 1.4.11-81 installs it (comments
/// left out), with the Thinkpad installer's `AUTO_UPDATE_GRUB=false`.
const GENINITRD_DEFAULT: &str = "# Default options for /usr/sbin/geninitrd:\n#GENINITRD_OVERRIDE_SCRIPT=/usr/local/sbin/geninitrd-custom\nKERNEL=/boot/vmlinuz-generic\nGENINITRD_NAMED_SYMLINK=true\nGENINITRD_INITRD_GZ_SYMLINK=true\nGENERATOR=mkinitrd\nDRACUT_OPTS=\"--force --hostonly --verbose\"\nAUTOGENERATE_INITRD=true\nAUTO_REMOVE_ORPHANED_INITRDS=true\nAUTO_REMOVE_INITRD_TREE=true\nAUTO_UPDATE_GRUB=false\nGENINITRD_DIALOG=false\nGENINITRD_COMMAND_OUTPUT=true\n#POST_INSTALL_SCRIPT=/usr/local/sbin/geninitrd-post-install\n";

/// The Thinkpad on Slackware64-current (docs/design/slackware.md,
/// "Slackware -current"), in small: GPT on nvme0n1 with p1 the ESP at
/// /boot/efi and p2 ext4 /; kernel-generic 7.3.5 as /boot/vmlinuz-7.3.5
/// (vmlinuz and vmlinuz-generic links to it, no huge kernel), geninitrd's
/// /boot/initrd-7.3.5.img (initrd-generic.img and initrd.gz links to it; no
/// initrd-tree, which geninitrd removes, and no mkinitrd.conf);
/// eliloconfig's EFI/Slackware and its copy in EFI/BOOT, the kernel and the
/// initrd copies of /boot's, booted by the Slackware NVRAM entry; dracut
/// installed but unused.
fn slackware_current() -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-slackware-current");
    let k = SLACK_CUR_KV;
    let mut img = vec![0u8; 48 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "51ac0000-0000-4000-8000-0000000cd15c",
            parts: vec![
                (ESP, SLACK_CUR_ESP, 2048, 34815, 0, ""),
                (
                    LINUX,
                    "51ac0000-0000-4000-8000-0000000c0002",
                    34816,
                    98270,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(32768, 0x51ac_00c1, ""));
    put(
        &mut img,
        34816,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "",
        ),
    );
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let (elilo, kernel, initrd) = (
        vec![5u8; 300],
        b"generic 7.3.5 kernel".to_vec(),
        b"geninitrd's initrd".to_vec(),
    );
    let conf = "chooser=simple\ndelay=1\ntimeout=1\n#\nimage=vmlinuz\n        label=vmlinuz\n        initrd=initrd.gz\n        read-only\n        append=\"root=/dev/nvme0n1p2 vga=normal ro\"\n";
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 32768, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 34816, 63455, &img)
        .file("/sys/block/nvme0n1/device/model", "SAMPLE NVME\n")
        .symlink(&format!("/dev/disk/by-partuuid/{SLACK_CUR_ESP}"), "../../nvme0n1p1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0019"), efi_load_option("Slackware", 1, 2048, 32768, SLACK_CUR_ESP, "\\EFI\\Slackware\\elilo.efi"))
        .file(&var("Boot001E"), efi_load_option("UEFI OS", 1, 2048, 32768, SLACK_CUR_ESP, "\\EFI\\BOOT\\BOOTX64.EFI"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 0x19, 0, 0x1e, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 0x19, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", "26 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n27 26 259:1 / /boot/efi rw,relatime shared:2 - vfat /dev/nvme0n1p1 rw,fmask=0022,dmask=0022\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n")
        .file("/proc/cmdline", "BOOT_IMAGE=dev002:\\EFI\\Slackware\\vmlinuz  root=/dev/nvme0n1p2 vga=normal ro ro\n")
        .file("/etc/os-release", SLACK_CURRENT_OS_RELEASE)
        .file("/etc/slackware-version", "Slackware 15.0+\n")
        .file(
            "/etc/fstab",
            "/dev/nvme0n1p2   /                ext4        defaults         1   1\n/dev/nvme0n1p1   /boot/efi        vfat        defaults         1   0\n#/dev/cdrom      /mnt/cdrom       auto        noauto,owner,ro,comment=x-gvfs-show 0   0\n/dev/fd0         /mnt/floppy      auto        noauto,owner     0   0\ndevpts           /dev/pts         devpts      gid=5,mode=620   0   0\nproc             /proc            proc        defaults         0   0\ntmpfs            /dev/shm         tmpfs       nosuid,nodev,noexec 0   0\n",
        )
        .file("/etc/inittab", "id:3:initdefault:\nsi:S:sysinit:/etc/rc.d/rc.S\nrc:2345:wait:/etc/rc.d/rc.M\n")
        .file("/sbin/init", "sysvinit")
        .file(crate::boot::ELILO_EFI, &elilo)
        .file(&format!("/boot/vmlinuz-{k}"), &kernel)
        .file(&format!("/boot/System.map-{k}"), "")
        .file(&format!("/boot/config-{k}.x64"), "")
        .file(&format!("/boot/initrd-{k}.img"), &initrd)
        .symlink("/boot/vmlinuz", &format!("vmlinuz-{k}"))
        .symlink("/boot/vmlinuz-generic", &format!("vmlinuz-{k}"))
        .symlink("/boot/System.map", &format!("System.map-{k}"))
        .symlink("/boot/config", &format!("config-{k}.x64"))
        .symlink("/boot/initrd-generic.img", &format!("initrd-{k}.img"))
        .symlink("/boot/initrd.gz", &format!("initrd-{k}.img"))
        .symlink("/boot/README.initrd", "/usr/doc/mkinitrd-1.4.11/README.initrd")
        .file(crate::boot::GENINITRD, "#!/bin/bash\n")
        .file(crate::boot::GENINITRD_SETUP, "#!/bin/bash\n")
        .file(crate::boot::MKINITRD_GENERATOR, "#!/bin/bash\n")
        .file("/etc/default/geninitrd", GENINITRD_DEFAULT)
        .file("/etc/mkinitrd.conf.sample", "#MODULE_LIST=\"ext4\"\n")
        .dir(&format!("/lib/modules/{k}/kernel"))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "thinkpad\n");
    for d in ["Slackware", "BOOT"] {
        let efi = if d == "BOOT" {
            "BOOTX64.EFI"
        } else {
            "elilo.efi"
        };
        t.file(&format!("/boot/efi/EFI/{d}/{efi}"), &elilo)
            .file(&format!("/boot/efi/EFI/{d}/elilo.conf"), conf)
            .file(&format!("/boot/efi/EFI/{d}/vmlinuz"), &kernel)
            .file(&format!("/boot/efi/EFI/{d}/initrd.gz"), &initrd);
    }
    for f in ["rc.S", "rc.M", "rc.inet1", "rc.sshd", "rc.bind"] {
        t.file(&format!("/etc/rc.d/{f}"), "#!/bin/sh\n");
        let mode = if f == "rc.bind" { 0o644 } else { 0o755 };
        std::fs::set_permissions(
            t.p(&format!("/etc/rc.d/{f}")),
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(mode),
        )
        .unwrap();
    }
    for p in [
        "aaa_base-16.0-x86_64-3",
        "lilo-24.2-x86_64-17",
        "elilo-3.16-x86_64-19",
        "mkinitrd-1.4.11-x86_64-81",
        "dracut-112-x86_64-2",
        "kernel-generic-7.3.5-x86_64-2",
        "kernel-firmware-20261117_6e26a24-noarch-1",
        "sysvinit-3.18-x86_64-3",
        "efibootmgr-18-x86_64-2",
        "grub-2.16-x86_64-5",
        "slackpkg-16.0.1-noarch-3",
        "e2fsprogs-1.47.4-x86_64-1",
        "dosfstools-4.2-x86_64-3",
    ] {
        t.file(
            &format!("/var/lib/pkgtools/packages/{p}"),
            format!("PACKAGE NAME:     {p}\n"),
        );
    }
    t.symlink("/var/log/packages", "../lib/pkgtools/packages");
    t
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
        run(&thin_lvm_tree(), true, thin_lvm_runner())
    }),
    ("vanilla", || {
        run(&vanilla_tree(true), true, vanilla_runner())
    }),
    ("kdelinux", kdelinux_dump),
    ("vanilla_fresh", || {
        run(&vanilla_tree(false), true, vanilla_runner())
    }),
    ("md_raid1", || {
        run(&md_raid1_tree(), true, FakeRunner::default())
    }),
    ("zfs_root", || {
        let (t, r) = zfs_root_tree();
        run(&t, true, r)
    }),
    ("whole_disk_fs", || {
        run(&misc_tree(), true, FakeRunner::default())
    }),
    ("kinoite_ostree", || {
        run(&kinoite_ostree(), true, kinoite_runner())
    }),
    ("gentoo_thinkpad", || {
        run(&gentoo_thinkpad(), true, FakeRunner::default())
    }),
    ("pikaos", || run(&pikaos(), true, FakeRunner::default())),
    ("biglinux", || run(&biglinux(), true, biglinux_runner())),
    ("anduinos", || run(&anduinos(), true, anduinos_runner())),
    ("kali", || run(&kali(), true, FakeRunner::default())),
    ("neon", || run(&neon(), true, FakeRunner::default())),
    ("elementary", || {
        run(&elementary(false), true, FakeRunner::default())
    }),
    ("elementary_luks", || {
        run(&elementary(true), true, FakeRunner::default())
    }),
    ("tuxedo", tuxedo::tuxedo_dump),
    ("slackware15", || {
        run(&slackware15(), true, FakeRunner::default())
    }),
    ("slackware15_uefi", || {
        run(&slackware15_uefi(), true, FakeRunner::default())
    }),
    ("slackware_current", || {
        run(&slackware_current(), true, FakeRunner::default())
    }),
    ("proxmox", || {
        let (t, r) = proxmox(false);
        run(&t, true, r)
    }),
    ("proxmox_mirror", || {
        let (t, r) = proxmox(true);
        run(&t, true, r)
    }),
    ("guix_uefi", || {
        run(&guix_uefi(), true, FakeRunner::default())
    }),
    ("guix_bios", || run(&guix_bios(), true, guix_bios_runner())),
    ("truenas", || {
        let (t, r) = truenas(false);
        run(&t, true, r)
    }),
    ("truenas_mirror", || {
        let (t, r) = truenas(true);
        run(&t, true, r)
    }),
    ("zfsbootmenu", || {
        let (t, r) = zfsbootmenu(false);
        run(&t, true, r)
    }),
    ("zfsbootmenu_enc", || {
        let (t, r) = zfsbootmenu(true);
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

// ---- TrueNAS Community Edition 25.10 --------------------------------------

/// `TrueNAS`'s kernel, as each BE's `truenas:kernel_version` names it.
const TN_KV: &str = "6.12.33-production+truenas";
/// The children of every `TrueNAS` boot environment (scale-build's fhs.py),
/// with their mountpoints.
const TN_CHILDREN: [(&str, &str); 15] = [
    ("audit", "/audit"),
    ("conf", "/conf"),
    ("data", "/data"),
    ("etc", "/etc"),
    ("home", "/home"),
    ("mnt", "/mnt"),
    ("opt", "/opt"),
    ("root", "/root"),
    ("usr", "/usr"),
    ("var", "/var"),
    ("var/ca-certificates", "/var/local/ca-certificates"),
    ("var/lib", "/var/lib"),
    ("var/lib/incus", "/var/lib/incus"),
    ("var/log", "/var/log"),
    ("var/log/journal", "/var/log/journal"),
];
/// The UUID in .system's netdata dataset's name.
const TN_UUID: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";
/// The datasets an update clones from the BE before it.
const TN_CLONED: [&str; 5] = ["audit", "data", "home", "root", "var/log"];
/// The datasets of a BE that are readonly=on (its root among them, "").
const TN_RO: [&str; 4] = ["", "conf", "opt", "usr"];

/// `TrueNAS` CE 25.10 as its installer and two updates leave it
/// (docs/design/truenas.md): Debian 12's os-release, /etc/version, the
/// middleware's marks; on each boot disk a BIOS boot partition, an ESP
/// (mkdosfs -F 32 -s 1 -n EFI) nothing mounts, and boot-pool's vdev.
/// `mirror` false: the truenas25 guest, UEFI, one disk, three BEs
/// (25.10.6 kept, 25.10.7, 25.10.8 booted and bootfs), .system on
/// boot-pool.  `mirror` true: truenas25-mirror, BIOS, boot-pool a mirror
/// of vda and vdb, two BEs (25.10.7, 25.10.8), and the data pool tank on
/// vdc holding .system.  Each update's audit, data, home, root and var/log
/// are clones of the BE before's.  The ESPs' files are where dump mounts
/// them (/run/bko-holt/esp-DEV), the inactive BEs' /etc/version where it
/// mounts their etc datasets; the runner answers those mounts.
fn truenas(mirror: bool) -> (Tree, FakeRunner) {
    use crate::efi::GLOBAL;
    const BF01: &str = "6a898cc3-1dd2-11b2-99a6-080020c9b98d";
    let t = Tree::new(if mirror { "scn-tn-mirror" } else { "scn-tn" });
    let bes: Vec<&str> = if mirror {
        vec!["25.10.7", "25.10.8"]
    } else {
        vec!["25.10.6", "25.10.7", "25.10.8"]
    };
    let active = "25.10.8";
    let disks: Vec<(&str, &str)> = if mirror {
        vec![("vda", "254:0"), ("vdb", "254:16")]
    } else {
        vec![("vda", "254:0")]
    };
    let leaf = |n: &str, i: u64| {
        format!(
            r#"{{"type": "disk", "id": {i}, "guid": {}, "path": "/dev/{n}3", "whole_disk": 0}}"#,
            21 + i
        )
    };
    let tree = if mirror {
        format!(
            r#"{{"type": "mirror", "id": 0, "guid": 20, "ashift": 12, "children": [{}, {}]}}"#,
            leaf("vda", 0),
            leaf("vdb", 1)
        )
    } else {
        r#"{"type": "disk", "id": 0, "guid": 21, "path": "/dev/vda3", "whole_disk": 0, "ashift": 12}"#.to_string()
    };
    let serials = [0x7e57_0001u32, 0x7e57_0002];
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let grubx64 = vec![7u8; 300];
    let mut order = vec![7u8, 0, 0, 0];
    for (i, (d, devno)) in disks.iter().enumerate() {
        let partuuid = format!("7e7e7e7e-2222-4000-8000-00000000000{i}");
        let mut img = vec![0u8; 96 * MIB];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: if i == 0 {
                    "7e7e7e7e-0000-4000-8000-00000000000a"
                } else {
                    "7e7e7e7e-0000-4000-8000-00000000000b"
                },
                parts: vec![
                    (
                        BIOS_BOOT,
                        if i == 0 {
                            "7e7e7e7e-1111-4000-8000-00000000000a"
                        } else {
                            "7e7e7e7e-1111-4000-8000-00000000000b"
                        },
                        34,
                        2047,
                        0,
                        "",
                    ),
                    (ESP, &partuuid, 2048, 67583, 0, ""),
                    (
                        BF01,
                        if i == 0 {
                            "7e7e7e7e-3333-4000-8000-00000000000a"
                        } else {
                            "7e7e7e7e-3333-4000-8000-00000000000b"
                        },
                        67584,
                        184_319,
                        0,
                        "",
                    ),
                ],
            },
        );
        put(
            &mut img,
            2048,
            &fat::sample::fat32(65536, serials[i], "EFI"),
        );
        let cfg = format!(
            r#"{{"version": 5000, "name": "boot-pool", "state": 0, "txg": 4, "pool_guid": 777, "hostname": "truenas", "hostid": 305419896, "top_guid": {}, "guid": {},
                "vdev_children": 1, "vdev_tree": {tree}, "features_for_read": {{"com.delphix:hole_birth": true}}}}"#,
            if mirror { 20 } else { 21 },
            21 + i
        );
        put(
            &mut img,
            67584,
            &zfs::pack::vdev(116_736 * 512, &crate::json::parse(&cfg).unwrap()),
        );
        let major = devno.split(':').next().unwrap();
        let minor: u32 = devno.split(':').nth(1).unwrap().parse().unwrap();
        t.disk(d, devno, &img, 512)
            .partition(
                d,
                &format!("{d}1"),
                &format!("{major}:{}", minor + 1),
                1,
                34,
                2014,
                &img,
            )
            .partition(
                d,
                &format!("{d}2"),
                &format!("{major}:{}", minor + 2),
                2,
                2048,
                65536,
                &img,
            )
            .partition(
                d,
                &format!("{d}3"),
                &format!("{major}:{}", minor + 3),
                3,
                67584,
                116_736,
                &img,
            )
            .symlink(
                &format!("/dev/disk/by-partuuid/{partuuid}"),
                &format!("../../{d}2"),
            );
        if !mirror {
            t.file(
                &var(&format!("Boot000{i}")),
                efi_load_option(
                    &format!("TrueNAS-{i}"),
                    2,
                    2048,
                    65536,
                    &partuuid,
                    "\\EFI\\debian\\grubx64.efi",
                ),
            );
            order.extend([i as u8, 0]);
        }
        let esp = format!("/run/bko-holt/esp-{d}2");
        t.file(&format!("{esp}/EFI/debian/grubx64.efi"), &grubx64)
            .file(&format!("{esp}/EFI/boot/bootx64.efi"), &grubx64);
    }
    if mirror {
        // The data pool: one GPT partition on vdc.
        let mut img = vec![0u8; 96 * MIB];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "7e7e7e7e-0000-4000-8000-00000000000c",
                parts: vec![(
                    BF01,
                    "7e7e7e7e-3333-4000-8000-00000000000c",
                    2048,
                    194_559,
                    0,
                    "",
                )],
            },
        );
        let cfg = r#"{"version": 5000, "name": "tank", "state": 0, "txg": 4, "pool_guid": 888, "hostname": "truenas", "hostid": 305419896, "top_guid": 31, "guid": 31,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 31, "path": "/dev/vdc1", "whole_disk": 0, "ashift": 12}, "features_for_read": {"com.delphix:hole_birth": true}}"#;
        put(
            &mut img,
            2048,
            &zfs::pack::vdev(192_512 * 512, &crate::json::parse(cfg).unwrap()),
        );
        t.disk("vdc", "254:32", &img, 512)
            .partition("vdc", "vdc1", "254:33", 1, 2048, 192_512, &img);
    } else {
        t.file("/sys/firmware/efi/fw_platform_size", "64\n")
            .file(&var("BootOrder"), order)
            .file(&var("BootCurrent"), [6u8, 0, 0, 0, 0, 0])
            .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0]);
    }
    // Mounts: the booted BE at / and its children, boot-pool/grub, .system.
    let mut mi = format!(
        "26 1 0:30 / / ro,relatime shared:1 - zfs boot-pool/ROOT/{active} ro,xattr,noacl\n"
    );
    let mut n = 31;
    for (c, mp) in TN_CHILDREN {
        mi += &format!(
            "{n} 26 0:{n} / {mp} rw,relatime shared:{n} - zfs boot-pool/ROOT/{active}/{c} rw,xattr,noacl\n"
        );
        n += 1;
    }
    let sys_pool = if mirror { "tank" } else { "boot-pool" };
    mi += &format!(
        "{n} 26 0:{n} / /boot/grub rw,relatime shared:{n} - zfs boot-pool/grub rw,xattr,noacl\n"
    );
    n += 1;
    if mirror {
        mi += &format!(
            "{n} 26 0:{n} / /mnt/tank rw,relatime shared:{n} - zfs tank rw,xattr,posixacl\n"
        );
        n += 1;
        mi += &format!(
            "{n} 26 0:{n} / /mnt/tank/share rw,relatime shared:{n} - zfs tank/share rw,xattr,posixacl\n"
        );
        n += 1;
    }
    mi += &format!(
        "{n} 26 0:{n} / /var/db/system rw,relatime shared:{n} - zfs {sys_pool}/.system rw,xattr,noacl\n"
    );
    n += 1;
    let cores = n;
    mi += &format!(
        "{n} 26 0:{n} / /var/db/system/cores rw,relatime shared:{n} - zfs {sys_pool}/.system/cores rw,xattr,noacl\n"
    );
    n += 1;
    // The netdata dataset at a path that isn't its name; cores again at
    // systemd's coredump directory (the same dataset, twice: the 25.10.6
    // guest's).
    mi += &format!(
        "{n} 26 0:{n} / /var/db/system/netdata rw,relatime shared:{n} - zfs {sys_pool}/.system/netdata-{TN_UUID} rw,xattr,noacl\n"
    );
    n += 1;
    mi += &format!(
        "{n} 26 0:{cores} / /var/lib/systemd/coredump rw,relatime shared:{n} - zfs {sys_pool}/.system/cores rw,xattr,noacl\n"
    );
    t.file("/etc/os-release", "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"12\"\nVERSION=\"12 (bookworm)\"\nVERSION_CODENAME=bookworm\nID=debian\n")
        .file("/etc/debian_version", "12.11\n")
        .file("/etc/version", format!("{active}\n"))
        .file("/data/freenas-v1.db", "SQLite format 3\0")
        .file("/usr/local/bin/truenas-grub.py", "#!/usr/bin/python3\n")
        .file("/proc/self/mountinfo", mi)
        .file("/etc/fstab", "boot-pool/grub\t/boot/grub\tzfs\trelatime,defaults\t0\t0\ntmpfs\t/run/lock\ttmpfs\tdefaults\t0\t0\n")
        .file("/etc/hostid", [0x78u8, 0x56, 0x34, 0x12])
        .file(&format!("/boot/vmlinuz-{TN_KV}"), "k")
        .file(&format!("/boot/initrd.img-{TN_KV}"), "i")
        .file(&format!("/boot/config-{TN_KV}"), "")
        .dir(&format!("/usr/lib/modules/{TN_KV}/kernel"))
        .symlink("/lib", "usr/lib")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\n")
        .file("/boot/grub/grub.cfg", format!("set default=0\nmenuentry \"TrueNAS Scale GNU/Linux {active}\" {{\n  linux /ROOT/{active}@/boot/vmlinuz-{TN_KV} root=ZFS=boot-pool/ROOT/{active} ro\n}}\n"))
        .file("/proc/sys/kernel/osrelease", format!("{TN_KV}\n"))
        .file("/proc/sys/kernel/hostname", "truenas\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/ROOT/{active}@/boot/vmlinuz-{TN_KV} root=ZFS=boot-pool/ROOT/{active} ro libata.allow_tpm=1\n"));
    let pkgs = [
        ("grub-pc", "2.06-13+deb12u1"),
        ("grub-efi-amd64-bin", "2.06-13+deb12u1"),
        ("grub-common", "2.06-13+deb12u1"),
        ("zfsutils-linux", "2.3.4-1"),
        ("zfs-initramfs", "2.3.4-1"),
        ("initramfs-tools", "0.142"),
        ("efibootmgr", "17-2"),
        ("dosfstools", "4.2-1"),
        ("middlewared", "25.10.8"),
        ("truenas", "25.10.8"),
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
    // zfs list's columns: name type used available referenced mountpoint
    // canmount mounted encryption encryptionroot keyformat keylocation
    // keystatus origin compression ... (report::zfs_tools_json).
    let fs = |name: &str, mp: &str, canmount: &str, mounted: &str, origin: &str| {
        format!(
            "{name}\tfilesystem\t900\t2000\t96\t{mp}\t{canmount}\t{mounted}\toff\t-\tnone\tnone\t-\t{origin}\ton\t131072\t-\t-\toff\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\t-\n"
        )
    };
    let mut list = fs("boot-pool", "none", "off", "no", "-")
        + &fs("boot-pool/ROOT", "none", "off", "no", "-")
        + &fs("boot-pool/grub", "legacy", "off", "yes", "-");
    let mut props = String::from(
        "boot-pool\tcanmount\toff\tlocal\nboot-pool\tmountpoint\tnone\tlocal\nboot-pool\tcompression\ton\tlocal\nboot-pool\tacltype\toff\tlocal\nboot-pool\txattr\tsa\tlocal\nboot-pool\trelatime\ton\tlocal\nboot-pool\tdevices\toff\tlocal\nboot-pool/ROOT\tcanmount\toff\tlocal\nboot-pool/ROOT\torg.zectl:bootloader\tgrub\tlocal\nboot-pool/grub\tmountpoint\tlegacy\tlocal\nboot-pool/grub\tcanmount\toff\tlocal\n",
    );
    for (bi, be) in bes.iter().enumerate() {
        let on = if *be == active { "yes" } else { "no" };
        let root = format!("boot-pool/ROOT/{be}");
        list += &fs(&root, "legacy", "on", on, "-");
        props += &format!(
            "{root}\tmountpoint\tlegacy\tlocal\n{root}\treadonly\ton\tlocal\n{root}\t{}\t{TN_KV}\tlocal\n{root}\tzectl:keep\t{}\tlocal\n",
            crate::truenas::KERNEL_PROP,
            if bi == 0 && !mirror { "True" } else { "False" }
        );
        for (c, mp) in TN_CHILDREN {
            let ds = format!("{root}/{c}");
            let origin = if bi > 0 && TN_CLONED.contains(&c) {
                format!("boot-pool/ROOT/{}/{c}@install-2026-09-0{bi}", bes[bi - 1])
            } else {
                "-".to_string()
            };
            list += &fs(&ds, mp, "noauto", on, &origin);
            props += &format!(
                "{ds}\tmountpoint\t{mp}\tlocal\n{ds}\tcanmount\tnoauto\tlocal\n{ds}\torg.zectl:bootloader\t\tlocal\n"
            );
            if TN_RO.contains(&c) {
                props += &format!("{ds}\treadonly\ton\tlocal\n");
            }
        }
        if *be != active {
            t.file(
                &format!("/run/bko-holt/truenas-be-{be}/version"),
                format!("{be}\n"),
            );
        }
    }
    for (ds, canmount) in [
        (format!("{sys_pool}/.system"), "on"),
        (format!("{sys_pool}/.system/cores"), "on"),
        (format!("{sys_pool}/.system/netdata-{TN_UUID}"), "noauto"),
    ] {
        list += &fs(&ds, "legacy", canmount, "yes", "-");
        props += &format!("{ds}\tmountpoint\tlegacy\tlocal\n");
        if canmount != "on" {
            props += &format!("{ds}\tcanmount\t{canmount}\tlocal\n");
        }
    }
    let mut pools = "boot-pool\n".to_string();
    if mirror {
        pools += "tank\n";
        list = fs("tank", "/mnt/tank", "on", "yes", "-")
            + &fs("tank/share", "/mnt/tank/share", "on", "yes", "-")
            + &list;
        props += "tank\tmountpoint\t/tank\tlocal\ntank/share\tmountpoint\t/tank/share\tinherited\n";
    }
    let vdevs = if mirror {
        r#"{"mirror-0": {"name": "mirror-0", "vdev_type": "mirror", "vdevs": {"/dev/vda3": {"name": "/dev/vda3", "vdev_type": "disk", "path": "/dev/vda3"}, "/dev/vdb3": {"name": "/dev/vdb3", "vdev_type": "disk", "path": "/dev/vdb3"}}}}"#
    } else {
        r#"{"/dev/vda3": {"name": "/dev/vda3", "vdev_type": "disk", "path": "/dev/vda3"}}"#
    };
    let status_of = |pool: &str, vdevs: &str| {
        format!(
            r#"{{"output_version": {{"command": "zpool status", "vers_major": 0, "vers_minor": 1}}, "pools": {{"{pool}": {{"name": "{pool}", "state": "ONLINE", "vdevs": {{"{pool}": {{"name": "{pool}", "vdev_type": "root", "vdevs": {vdevs}}}}}}}}}}}"#
        )
    };
    let mut runner = FakeRunner::default()
        .with("zpool list -H -o name", &pools)
        .with(
            "zpool get -H -p -o property,value,source all boot-pool",
            &format!("size\t31138512896\t-\nashift\t12\tlocal\ncachefile\tnone\tlocal\ncompatibility\tgrub2\tlocal\nbootfs\tboot-pool/ROOT/{active}\tlocal\nfree\t1\t-\nfeature@async_destroy\tenabled\tlocal\nfeature@lz4_compress\tactive\tlocal\n"),
        )
        .with(
            "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot",
            &list,
        )
        .with("zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all", &props)
        .with("zpool status -j --json-int -P boot-pool", &status_of("boot-pool", vdevs));
    if mirror {
        runner = runner
            .with("zpool get -H -p -o property,value,source all tank", "size\t98784247808\t-\nashift\t12\tlocal\nfeature@async_destroy\tenabled\tlocal\n")
            .with("zpool status -j --json-int -P tank", &status_of("tank", r#"{"/dev/vdc1": {"name": "/dev/vdc1", "vdev_type": "disk", "path": "/dev/vdc1"}}"#));
    }
    for (d, _) in &disks {
        let at = format!("/run/bko-holt/esp-{d}2");
        runner = runner
            .with(
                &format!("mount -t vfat -o ro,noexec,nodev,nosuid /dev/{d}2 {at}"),
                "",
            )
            .with(&format!("umount {at}"), "");
    }
    for be in bes.iter().filter(|b| **b != active) {
        let at = format!("/run/bko-holt/truenas-be-{be}");
        runner = runner
            .with(
                &format!(
                    "mount -t zfs -o ro,zfsutil,nodev,nosuid,noexec boot-pool/ROOT/{be}/etc {at}"
                ),
                "",
            )
            .with(&format!("umount {at}"), "");
    }
    (t, runner)
}

// ---- ZFSBootMenu on Void ----------------------------------------------------

/// Void's kernels in the void-zbm guest: the default series in both BEs,
/// mainline in the default BE only.
const ZBM_LTS: &str = "6.12.63_1";
const ZBM_MAINLINE: &str = "6.18.9_1";

/// The void-zbm guest (docs/design/zfsbootmenu.md) as `ZFSBootMenu`'s Void
/// UEFI guide leaves it, with the second BE its builder makes: GPT, the ESP
/// (vda1) at /boot/efi holding only `ZFSBootMenu`'s release image at
/// EFI/ZBM/VMLINUZ.EFI and its copy VMLINUZ-BACKUP.EFI, the pool zroot
/// (vda2, compatibility=openzfs-2.3-linux) with zroot/ROOT (the shared
/// org.zfsbootmenu:commandline), the BEs zroot/ROOT/void (bootfs, booted,
/// both kernel series) and zroot/ROOT/void-6.12 (a clone of
/// void@pre-mainline, not mounted, its own commandline with %{parent}),
/// zroot/home; NVRAM "`ZFSBootMenu` (Backup)" and "`ZFSBootMenu`", the latter
/// first and booted.  `enc`: void-zbm-enc, zroot an encryption root with a
/// passphrase read from /etc/zfs/zroot.key inside the BE, and
/// org.zfsbootmenu:keysource on zroot.  The inactive BE's /boot is where
/// dump mounts it (/run/bko-holt/zbm-be-void-6.12); the runner answers
/// that mount.
fn zfsbootmenu(enc: bool) -> (Tree, FakeRunner) {
    use crate::efi::GLOBAL;
    use crate::zfsbootmenu::sample;
    const BF00: &str = "6a898cc3-1dd2-11b2-99a6-080020c9b98d";
    const ESP_UUID: &str = "2bb0e0e1-1111-4000-8000-00000000000a";
    let t = Tree::new(if enc { "scn-zbm-enc" } else { "scn-zbm" });
    let mut img = vec![0u8; 96 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "2bb0e0e1-0000-4000-8000-00000000000a",
            parts: vec![
                (ESP, ESP_UUID, 2048, 73727, 0, ""),
                (
                    BF00,
                    "2bb0e0e1-2222-4000-8000-00000000000a",
                    73728,
                    190_463,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x2bb0_e0e1, ""));
    let cfg = crate::json::parse(
        r#"{"version": 5000, "name": "zroot", "state": 0, "txg": 4, "pool_guid": 999, "hostname": "void-zbm", "hostid": 305419896, "top_guid": 1, "guid": 1,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 1, "path": "/dev/vda2", "whole_disk": 0, "ashift": 12},
            "features_for_read": {"com.delphix:hole_birth": true}}"#,
    )
    .unwrap();
    put(&mut img, 73728, &zfs::pack::vdev(116_736 * 512, &cfg));
    let zbm = sample::uki(
        sample::RELEASE_OSREL,
        sample::RELEASE_CMDLINE,
        sample::RELEASE_KERNEL,
        true,
    );
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let pkgs = [
        ("base-system", "0.114_2"),
        ("dracut", "106_1"),
        ("efibootmgr", "18_2"),
        ("linux", "6.12_1"),
        ("linux6.12", ZBM_LTS),
        ("linux-mainline", "6.18_1"),
        ("linux6.18", ZBM_MAINLINE),
        ("zfs", "2.4.0_1"),
        ("dosfstools", "4.2_1"),
    ];
    let db: String = pkgs.iter().map(|(n, v)| format!("\t<key>{n}</key>\n\t<dict>\n\t\t<key>architecture</key>\n\t\t<string>x86_64</string>\n\t\t<key>pkgver</key>\n\t\t<string>{n}-{v}</string>\n\t</dict>\n")).collect();
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 116_736, &img)
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_UUID}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0000"), efi_load_option("ZFSBootMenu (Backup)", 1, 2048, 71680, ESP_UUID, "\\EFI\\ZBM\\VMLINUZ-BACKUP.EFI"))
        .file(&var("Boot0001"), efi_load_option("ZFSBootMenu", 1, 2048, 71680, ESP_UUID, "\\EFI\\ZBM\\VMLINUZ.EFI"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0, 0, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", "26 1 0:24 / / rw,relatime shared:1 - zfs zroot/ROOT/void rw,xattr,posixacl\n27 26 0:25 / /home rw,relatime shared:2 - zfs zroot/home rw,xattr,posixacl\n28 26 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0022\n")
        .file("/etc/fstab", "UUID=2BB0-E0E1 /boot/efi vfat defaults 0 0\n")
        .file("/etc/os-release", "NAME=\"Void\"\nID=\"void\"\nPRETTY_NAME=\"Void Linux\"\nHOME_URL=\"https://voidlinux.org/\"\n")
        .file("/etc/hostid", [0x78u8, 0x56, 0x34, 0x12])
        .file("/etc/dracut.conf.d/zol.conf", "nofsck=\"yes\"\nadd_dracutmodules+=\" zfs \"\nomit_dracutmodules+=\" btrfs \"\n")
        .file("/var/db/xbps/pkgdb-0.38.plist", format!("<?xml version=\"1.0\"?>\n<plist version=\"1.0\">\n<dict>\n{db}</dict>\n</plist>\n"))
        .symlink("/lib", "usr/lib")
        .file("/boot/efi/EFI/ZBM/VMLINUZ.EFI", &zbm)
        .file("/boot/efi/EFI/ZBM/VMLINUZ-BACKUP.EFI", &zbm)
        .file("/etc/bko-be", "void\n")
        .file("/proc/sys/kernel/osrelease", format!("{ZBM_MAINLINE}\n"))
        .file("/proc/sys/kernel/hostname", "void-zbm\n")
        .file("/proc/cmdline", "root=zfs:zroot/ROOT/void loglevel=4 console=tty0 console=ttyS0,115200n8\n");
    for k in [ZBM_LTS, ZBM_MAINLINE] {
        t.file(&format!("/boot/vmlinuz-{k}"), "k")
            .file(&format!("/boot/initramfs-{k}.img"), "i")
            .file(&format!("/boot/config-{k}"), "")
            .dir(&format!("/usr/lib/modules/{k}/kernel"));
    }
    // The inactive BE's /boot, where dump mounts it.
    let at = "/run/bko-holt/zbm-be-void-6.12";
    t.file(&format!("{at}/boot/vmlinuz-{ZBM_LTS}"), "k")
        .file(&format!("{at}/boot/initramfs-{ZBM_LTS}.img"), "i")
        .file(&format!("{at}/boot/config-{ZBM_LTS}"), "");
    if enc {
        t.file("/etc/zfs/zroot.key", "not-the-real-passphrase");
    }
    // zfs list's columns (report::zfs_tools_json): name type used available
    // referenced mountpoint canmount mounted encryption encryptionroot
    // keyformat keylocation keystatus origin compression ...
    let (e, er, kf) = if enc {
        ("aes-256-gcm", "zroot", "passphrase")
    } else {
        ("off", "-", "none")
    };
    let fs = |name: &str, mp: &str, canmount: &str, mounted: &str, keyloc: &str, origin: &str| {
        let ks = if enc { "available" } else { "-" };
        format!(
            "{name}\tfilesystem\t900\t2000\t96\t{mp}\t{canmount}\t{mounted}\t{e}\t{er}\t{kf}\t{keyloc}\t{ks}\t{origin}\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\t-\n"
        )
    };
    let rootloc = if enc {
        "file:///etc/zfs/zroot.key"
    } else {
        "none"
    };
    let list = fs("zroot", "none", "on", "no", rootloc, "-")
        + &fs("zroot/ROOT", "none", "on", "no", "none", "-")
        + &fs("zroot/ROOT/void", "/", "noauto", "yes", "none", "-")
        + &fs(
            "zroot/ROOT/void-6.12",
            "/",
            "noauto",
            "no",
            "none",
            "zroot/ROOT/void@pre-mainline",
        )
        + &fs("zroot/home", "/home", "on", "yes", "none", "-");
    let mut props = String::from(
        "zroot\tmountpoint\tnone\tlocal\nzroot\tcompression\tlz4\tlocal\nzroot\tacltype\tposix\tlocal\nzroot\txattr\tsa\tlocal\nzroot\trelatime\ton\tlocal\n\
         zroot/ROOT\tmountpoint\tnone\tlocal\nzroot/ROOT\torg.zfsbootmenu:commandline\tloglevel=4 console=tty0 console=ttyS0,115200n8\tlocal\n\
         zroot/ROOT/void\tmountpoint\t/\tlocal\nzroot/ROOT/void\tcanmount\tnoauto\tlocal\n\
         zroot/ROOT/void-6.12\tmountpoint\t/\tlocal\nzroot/ROOT/void-6.12\tcanmount\tnoauto\tlocal\nzroot/ROOT/void-6.12\torg.zfsbootmenu:commandline\t%{parent} bko.be=void-6.12\tlocal\n\
         zroot/home\tmountpoint\t/home\tlocal\n",
    );
    if enc {
        props += "zroot\tkeylocation\tfile:///etc/zfs/zroot.key\tlocal\nzroot\torg.zfsbootmenu:keysource\tzroot/ROOT/void\tlocal\n";
    }
    let runner = FakeRunner::default()
        .with("zpool list -H -o name", "zroot\n")
        .with(
            "zpool get -H -p -o property,value,source all zroot",
            &format!(
                "size\t59055800320\t-\nashift\t12\tlocal\nautotrim\ton\tlocal\ncompatibility\topenzfs-2.3-linux\tlocal\nbootfs\tzroot/ROOT/void\tlocal\nfree\t1\t-\nfeature@async_destroy\tenabled\tlocal\nfeature@lz4_compress\tactive\tlocal\n{}",
                if enc { "feature@encryption\tactive\tlocal\n" } else { "" }
            ),
        )
        .with(
            "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot",
            &list,
        )
        .with("zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all", &props)
        .with(
            "zpool status -j --json-int -P zroot",
            r#"{"output_version": {"command": "zpool status", "vers_major": 0, "vers_minor": 1}, "pools": {"zroot": {"name": "zroot", "state": "ONLINE",
               "vdevs": {"zroot": {"name": "zroot", "vdev_type": "root", "vdevs": {"/dev/vda2": {"name": "/dev/vda2", "vdev_type": "disk", "path": "/dev/vda2"}}}}}}}"#,
        )
        .with(&format!("mount -t zfs -o ro,zfsutil,nodev,nosuid,noexec zroot/ROOT/void-6.12 {at}"), "")
        .with(&format!("umount {at}"), "");
    (t, runner)
}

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

/// void-zbm dumped with its pool's bootfs on void-6.12, which was mounted
/// elsewhere (so `zfs list` says mounted and the dump gives it no source):
/// the dump warns that load makes the booted root the bootfs (audit
/// zfs-1).  The same bootfs with void-6.12's own source is no warning, nor
/// is void-zbm as it is.
#[test]
fn a_bootfs_the_backup_has_no_source_for_is_warned_of() {
    const LIST: &str = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot";
    const GET: &str = "zpool get -H -p -o property,value,source all zroot";
    let said = |v: &Value| {
        arr(v, &["warnings"])
            .iter()
            .filter_map(Value::as_str)
            .any(|w| w.starts_with("ZFS pool zroot: its bootfs is zroot/ROOT/void-6.12, but the booted root is zroot/ROOT/void, and a backup has no source for zroot/ROOT/void-6.12"))
    };
    let bootfs_other = |r: FakeRunner| {
        let get = r.answers[GET].replace(
            "bootfs\tzroot/ROOT/void\t",
            "bootfs\tzroot/ROOT/void-6.12\t",
        );
        r.with(GET, &get)
    };
    let (t, r) = zfsbootmenu(false);
    let r = bootfs_other(r);
    let list = r.answers[LIST].replace(
        "zroot/ROOT/void-6.12\tfilesystem\t900\t2000\t96\t/\tnoauto\tno\t",
        "zroot/ROOT/void-6.12\tfilesystem\t900\t2000\t96\t/\tnoauto\tyes\t",
    );
    assert_ne!(list, r.answers[LIST]);
    let v = run(&t, true, r.with(LIST, &list));
    assert!(said(&v), "{:?}", v.get("warnings"));
    let (t, r) = zfsbootmenu(false);
    let v = run(&t, true, bootfs_other(r));
    assert!(
        arr(&v, &["storage", "backup_sources"])
            .iter()
            .any(|b| b.get_str("path") == Some("/run/bko-be/void-6.12"))
    );
    assert!(!said(&v), "{:?}", v.get("warnings"));
    let (t, r) = zfsbootmenu(false);
    assert!(!said(&run(&t, true, r)));
}

/// Off Linux nothing of `crate::zfs_be` applies: FreeBSD's inactive bectl
/// BE (freebsd14's) gets no backup source at dump, and load, even given
/// one, mounts nothing under run/bko-be and leaves no /run behind.
#[test]
fn freebsd_bes_stay_empty() {
    use crate::load::{Stage, commands::Cmd};
    let mut v = corpus_dump("freebsd14");
    let tools = v.at(&["storage", "zfs", "tools"]).unwrap().clone();
    let (bes, src, w) = crate::zfs_be::dump_sources(Some(crate::other::Family::FreeBsd), &tools);
    assert!(bes.is_empty() && src.is_empty() && w.is_empty());
    // (On Linux the same pool would have one: the gate is what keeps it out.)
    let (_, src, _) = crate::zfs_be::dump_sources(None, &tools);
    assert_eq!(src.len(), 1);
    assert_eq!(src[0].path, "/run/bko-be/14.5-RELEASE_2026-11-06_085140");
    let hinted = src[0].to_json();
    let Value::Obj(st) = member(&mut v, "storage") else {
        unreachable!()
    };
    st.retain(|(k, _)| k != "backup_sources");
    st.push(("backup_sources".into(), Value::Arr(vec![hinted])));
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vtbd0".into(), "vtbd0".into())],
            ..Default::default()
        },
    );
    let all: String = b
        .stages
        .iter()
        .flat_map(|(_, c)| c.iter().map(Cmd::shell))
        .collect();
    assert!(!all.contains("bko-be"), "{all}");
    assert!(
        b.stage(Stage::Mount)
            .iter()
            .all(|c| !c.argv.iter().any(|a| a.contains("14.5-RELEASE")))
    );
}

/// --pools on a family other than Linux: the glob file the restore names
/// is written there too.
#[test]
fn freebsd_pools_glob_file() {
    use crate::load::{Stage, commands::Cmd};
    let mut v = corpus_dump("freebsd14");
    let z = member(member(&mut v, "storage"), "zfs");
    let Value::Obj(o) = z else { unreachable!() };
    o.push((
        "left_out_paths".into(),
        Value::Arr(vec![Value::from("/data")]),
    ));
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) =
        crate::load::parse_args(&["l.json".to_string(), "--repo".into(), "/r".into()])
    else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vtbd0".into(), "vtbd0".into())],
            ..Default::default()
        },
    );
    let rs = b.stage(Stage::Restore);
    let want_globs = format!("{RUN_DIR}/restore.globs");
    let w = rs
        .iter()
        .position(|c| c.write.as_deref() == Some(want_globs.as_str()))
        .expect("the glob file is written");
    // The pools' paths, then the backup tool's own files (open question
    // 15), the kept headers' copies too though this layout kept none.
    assert_eq!(
        rs[w].stdin.as_deref(),
        Some(
            "!/data/**\n!/.bko-holt/luks-headers/**\n!/.bko-holt/luks-headers\n!/.bko-holt/system.json\n!/.bko-holt/source-open.json\n!/.bko-holt/**\n!/.bko-holt\n"
        )
    );
    let r = rs
        .iter()
        .position(|c| c.argv.iter().any(|a| a.ends_with("restore.globs")) && c.write.is_none())
        .expect("the restore names it");
    assert!(w < r, "{}", rs.iter().map(Cmd::shell).collect::<String>());
}

/// The two kernels the solus49 guest keeps after its first update: the
/// ISO's and the newest, both linux-current (VER-REL; uname -r adds
/// .current).
const SOLUS_KVS: [&str; 2] = ["6.18.21-333", "7.3.4-373"];
/// The ESP's PARTUUID (`LoaderDevicePartUUID` names it).
const SOLUS_ESP: &str = "50105050-0000-4000-8000-000000000001";
/// The root's PARTUUID, which the loader entries' root= names.
const SOLUS_ROOT_PART: &str = "50105050-0000-4000-8000-000000000003";
/// The ext4 root (`ext::sample::image`'s UUID).
const SOLUS_ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
/// Solus 4.9's /usr/lib/os-release (the ISO's root).
const SOLUS_OS_RELEASE: &str = "NAME=\"Solus\"\nVERSION=\"4.9\"\nID=\"solus\"\nVERSION_CODENAME=serenity\nVERSION_ID=\"4.9\"\nPRETTY_NAME=\"Solus 4.9 Serenity\"\nANSI_COLOR=\"1;34\"\nHOME_URL=\"https://getsol.us\"\nSUPPORT_URL=\"https://help.getsol.us/docs/user/contributing/getting-involved\"\nBUG_REPORT_URL=\"https://issues.getsol.us/\"\nLOGO=\"distributor-logo-solus\"\n";

/// Solus 4.9 as the solus49 guest has it after its first update
/// (docs/design/solus.md, S1's facts), in small: GPT with the vfat ESP
/// first (GPT name `esp_name`, "EFI" there; no FAT label), mounted at
/// /boot and left out of fstab (`mounted` false: nothing mounted there,
/// as between clr-boot-manager runs), then the hybrid layout's BIOS boot
/// partition, then the ext4 root; fstab's / only; eopkg's database; both
/// kernels and their prebuilt initrds in /usr/lib64/kernel (/usr/lib a
/// link to lib64), default-current naming the newest; on the ESP,
/// clr-boot-manager's shim as EFI/com.solus-project/bootloaderx64.efi
/// (and its copy at the fallback path, with shim's fbx64.efi and no
/// grubx64.efi there), systemd-boot as grubx64.efi beside it, `MokManager`,
/// both kernels and initrds, and an entry for each, root= by PARTUUID;
/// booted from NVRAM's "Solus Linux Bootloader" entry (Boot0001) with
/// Secure Boot on, `LoaderInfo` systemd-boot's.
fn solus(mounted: bool, esp_name: &str) -> Tree {
    use crate::efi::{GLOBAL, LOADER};
    let t = Tree::new(&format!("scn-solus-{mounted}-{esp_name}"));
    let k = SOLUS_KVS[1];
    let mut img = vec![0u8; 96 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "50105050-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, SOLUS_ESP, 4096, 75775, 0, esp_name),
                (
                    BIOS_BOOT,
                    "50105050-0000-4000-8000-000000000002",
                    75776,
                    79871,
                    0,
                    "",
                ),
                (LINUX, SOLUS_ROOT_PART, 79872, 196_574, 0, ""),
            ],
        },
    );
    put(&mut img, 4096, &fat::sample::fat32(71680, 0x2949_1e0b, ""));
    put(
        &mut img,
        79872,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    let utf16 = |s: &str| -> Vec<u8> {
        let mut v = vec![6u8, 0, 0, 0];
        v.extend(s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        v
    };
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let mut mountinfo = "26 1 254:3 / / rw,noatime shared:1 - ext4 /dev/vda3 rw\n".to_string();
    if mounted {
        mountinfo.push_str(
            "40 26 254:1 / /boot rw,relatime shared:9 - vfat /dev/vda1 rw,fmask=0022,dmask=0022\n",
        );
    }
    let (shim, sd, mm, fb) = (
        vec![1u8; 300],
        vec![2u8; 400],
        vec![3u8; 200],
        vec![4u8; 100],
    );
    let opts = format!(
        "root=PARTUUID={SOLUS_ROOT_PART} rd.vconsole.keymap=us rd.vconsole.font=ter-v32b rw plymouth.use-simpledrm console=tty0 console=ttyS0,115200n8"
    );
    let ver = |n: &str, v: &str, r: &str| {
        (
            format!("/var/lib/eopkg/package/{n}-{v}-{r}/metadata.xml"),
            format!(
                "<PISI>\n    <Source>\n        <Name>{n}</Name>\n    </Source>\n    <Package>\n        <Name>{n}</Name>\n        <Architecture>x86_64</Architecture>\n    </Package>\n</PISI>\n"
            ),
        )
    };
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 4096, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 75776, 4096, &img)
        .partition("vda", "vda3", "254:3", 3, 79872, 116_703, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{SOLUS_ESP}"), "../../vda1")
        .symlink(&format!("/dev/disk/by-partuuid/{SOLUS_ROOT_PART}"), "../../vda3")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option("Solus Linux Bootloader", 1, 4096, 71680, SOLUS_ESP, "\\EFI\\com.solus-project\\bootloaderx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 1])
        .file(&format!("/sys/firmware/efi/efivars/LoaderInfo-{LOADER}"), utf16("systemd-boot 257.10"))
        .file(&format!("/sys/firmware/efi/efivars/LoaderDevicePartUUID-{LOADER}"), utf16(&SOLUS_ESP.to_uppercase()))
        .file("/proc/self/mountinfo", mountinfo)
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition 3984380 0 100\n")
        .file("/etc/fstab", format!("# /etc/fstab: static file system information.\nUUID={SOLUS_ROOT} / ext4 defaults,noatime 0 1\n"))
        .file("/usr/lib64/os-release", SOLUS_OS_RELEASE)
        .symlink("/usr/lib", "lib64")
        .symlink("/lib", "usr/lib64")
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .dir("/usr/lib64/kernel/cmdline.d")
        .symlink("/usr/lib64/kernel/default-current", &format!("com.solus-project.current.{k}"))
        .symlink("/usr/lib64/kernel/current-vmlinux", &format!("com.solus-project.current.{k}"))
        .symlink("/usr/lib64/kernel/current-initrd", &format!("initrd-com.solus-project.current.{k}"))
        .file("/usr/bin/clr-boot-manager", "")
        .file("/usr/lib64/systemd/boot/efi/systemd-bootx64.efi", &sd)
        .file("/usr/lib64/shim/shimx64.efi", &shim)
        .file("/proc/sys/kernel/osrelease", format!("{k}.current\n"))
        .file("/proc/sys/kernel/hostname", "solus49\n")
        .file("/proc/cmdline", format!("initrd=\\EFI\\com.solus-project\\initrd-com.solus-project.current.{k} {opts}\n"));
    for (i, v) in SOLUS_KVS.iter().enumerate() {
        let kernel = format!("com.solus-project.current.{v}");
        t.file(&format!("/usr/lib64/kernel/{kernel}"), vec![b'k'; 10 + i])
            .file(
                &format!("/usr/lib64/kernel/initrd-{kernel}"),
                vec![b'i'; 20 + i],
            )
            .file(
                &format!("/usr/lib64/kernel/cmdline-{v}.current"),
                "quiet splash\n",
            )
            .file(&format!("/usr/lib64/kernel/config-{v}.current"), "")
            .file(&format!("/usr/lib64/kernel/System.map-{v}.current"), "")
            .dir(&format!("/usr/lib64/modules/{v}.current/kernel"));
    }
    // The ESP's files, at /boot when it's mounted there; otherwise the
    // directory is empty, as on a booted Solus between updates.
    if mounted {
        t.file("/boot/EFI/com.solus-project/bootloaderx64.efi", &shim)
            .file("/boot/EFI/com.solus-project/grubx64.efi", &sd)
            .file("/boot/EFI/com.solus-project/mmx64.efi", &mm)
            .file(
                "/boot/EFI/com.solus-project/BOOTX64.CSV",
                "bootloaderx64.efi,Solus Linux Bootloader,,This is the boot entry for Solus\n",
            )
            .file("/boot/EFI/BOOT/BOOTX64.EFI", &shim)
            .file("/boot/EFI/BOOT/fbx64.efi", &fb)
            .file(
                "/boot/loader/loader.conf",
                format!("default Solus-current-{k}.conf\n"),
            )
            .file("/boot/solus-enroll-me.cer", "cert");
        for v in SOLUS_KVS {
            let kernel = format!("com.solus-project.current.{v}");
            t.file(&format!("/boot/EFI/com.solus-project/kernel-{kernel}"), "k")
                .file(&format!("/boot/EFI/com.solus-project/initrd-{kernel}"), "initrd")
                .file(
                    &format!("/boot/loader/entries/Solus-current-{v}.conf"),
                    format!("title Solus 4.9 Serenity\nlinux /EFI/com.solus-project/kernel-{kernel}\ninitrd /EFI/com.solus-project/initrd-{kernel}\noptions {opts}\n"),
                );
        }
    } else {
        t.dir("/boot");
    }
    for (n, v, r) in [
        ("clr-boot-manager", "3.6.0", "39"),
        ("shim-signed", "15.8", "7"),
        ("systemd", "257.10", "186"),
        ("linux-current", "7.3.4", "373"),
        ("dracut", "108", "44"),
        ("usysconf", "0.5.13", "49"),
        ("efibootmgr", "18", "3"),
        ("e2fsprogs", "1.47.3", "40"),
        ("dosfstools", "4.2", "9"),
    ] {
        let (p, m) = ver(n, v, r);
        t.file(&p, m);
    }
    t
}

/// Solus's plan from a tree, the source disk vda going to vdb.
fn solus_plan(v: &Value) -> crate::load::commands::Built {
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

/// Solus read back and planned (docs/design/solus.md): supported by its
/// ID; its eopkg packages; the ESP at /boot, out of fstab (`in_fstab` false)
/// with no unmounted-ESP warning; systemd-boot through clr-boot-manager's
/// shim from NVRAM's entry; the initrd prebuilt.  load keeps the restored
/// ESP whole: no bootctl, no initramfs rebuilt, no clr-boot-manager, only
/// the source's boot entry, and the three notes.
#[test]
fn solus_guest() {
    use crate::load::{Stage, commands::Cmd};
    let v = run(&solus(true, "EFI"), true, FakeRunner::default());
    assert_eq!(
        (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
        ("solus", "4.9")
    );
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    for (p, ver) in [
        ("clr-boot-manager", "3.6.0-39"),
        ("shim-signed", "15.8-7"),
        ("linux-current", "7.3.4-373"),
        ("dracut", "108-44"),
        ("usysconf", "0.5.13-49"),
        ("efibootmgr", "18-3"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert!(v.at(&["boot", "packages", "systemd"]).is_none());
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "systemd-boot");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(s(l, &["manager"]), "clr-boot-manager");
    assert_eq!(s(l, &["shim_package"]), "shim-signed");
    assert!(
        l.get("evidence")
            .unwrap()
            .compact()
            .contains("that is clr-boot-manager's shim"),
        "{}",
        l.compact()
    );
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "prebuilt");
    let esps = arr(&v, &["boot", "esps"]);
    assert_eq!(esps.len(), 1);
    assert_eq!(
        (s(&esps[0], &["device"]), s(&esps[0], &["mounted_at"])),
        ("vda1", "/boot")
    );
    assert_eq!(esps[0].get("in_fstab"), Some(&Value::Bool(false)));
    let files: Vec<(&str, Option<&str>)> = arr(&esps[0], &["contents", "files"])
        .iter()
        .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
        .collect();
    assert!(
        files.contains(&(
            "EFI/BOOT/BOOTX64.EFI",
            Some("EFI/com.solus-project/bootloaderx64.efi")
        )),
        "{files:?}"
    );
    // The guest's fallback path: shim's copy and its fbx64.efi, no grubx64.efi.
    assert!(
        files.contains(&("EFI/BOOT/fbx64.efi", None))
            && !files.iter().any(|(p, _)| *p == "EFI/BOOT/grubx64.efi"),
        "{files:?}"
    );
    assert_eq!(arr(&v, &["boot", "systemd_boot", "entries"]).len(), 2);
    assert_eq!(
        s(&v, &["boot", "systemd_boot", "loader_conf", "default"]),
        "Solus-current-7.3.4-373.conf"
    );
    // Both kernels clr-boot-manager keeps, from /usr/lib64/kernel, as
    // uname -r names them; default-current the newest.
    let kernels: Vec<(&str, bool, u64)> = arr(&v, &["boot", "kernels", "installed"])
        .iter()
        .map(|x| {
            (
                s(x, &["version"]),
                x.get("running") == Some(&Value::Bool(true)),
                u(x, &["initrd_bytes"]),
            )
        })
        .collect();
    assert_eq!(
        kernels,
        vec![
            ("6.18.21-333.current", false, 20),
            ("7.3.4-373.current", true, 21)
        ]
    );
    assert!(
        arr(&v, &["boot", "kernels", "installed"])
            .iter()
            .all(|x| x.get("modules_installed") == Some(&Value::Bool(true))
                && s(x, &["dir"]) == "/usr/lib64/kernel")
    );
    assert_eq!(
        s(
            &v,
            &[
                "boot",
                "kernels",
                "symlinks",
                "/usr/lib64/kernel/default-current"
            ]
        ),
        "com.solus-project.current.7.3.4-373"
    );
    assert!(v.at(&["boot", "cbm_esp_unmounted"]).is_none());
    assert!(crate::report::refusal(&v).is_none());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    // /boot is a backup source, though fstab has no line for it.
    assert!(
        arr(&v, &["storage", "backup_sources"])
            .iter()
            .any(|b| s(b, &["path"]) == "/boot")
    );
    // The BIOS boot partition is a partition like any other.
    assert_eq!(
        s(
            &v,
            &["storage", "disks", "0", "partitions", "1", "type_name"]
        ),
        "BIOS boot"
    );

    let b = solus_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let p: String = b.stage(Stage::Partition).iter().map(Cmd::shell).collect();
    assert!(p.contains("/dev/vdb1 : start=4096, size=71680, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=50105050-0000-4000-8000-000000000001, name=\"EFI\""), "{p}");
    assert!(
        p.contains("/dev/vdb2 : start=75776, size=4096, type=21686148-6449-6E6F-744E-656564454649"),
        "{p}"
    );
    // root=PARTUUID= in the entries: the root's partition GUID is kept.
    assert!(p.contains(&format!("/dev/vdb3 : start=79872, size=116703, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, uuid={SOLUS_ROOT_PART}")), "{p}");
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    // fstab has no /boot: the ESP is mounted there from the dump's mount,
    // after /.
    let root = m.find("/dev/vdb3 /mnt/bko-target\n").expect(&m);
    let esp = m
        .find("mount -t vfat -o rw,relatime /dev/vdb1 /mnt/bko-target/boot\n")
        .expect(&m);
    assert!(root < esp, "{m}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Solus: its ESP vda1 is mounted at /boot for the restore")),
        "{:?}",
        b.notes
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("bootctl")
            && !bt.contains("dracut")
            && !bt.contains("update-initramfs")
            && !bt.contains("clr-boot-manager")
            && !bt.contains("grub-install"),
        "{bt}"
    );
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Solus Linux Bootloader' --loader '\\EFI\\com.solus-project\\bootloaderx64.efi'\n"), "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    for n in [
        "Solus: clr-boot-manager's shim, MokManager, systemd-boot, kernels, initrds and loader entries are the restored ESP's",
        "Solus: clr-boot-manager isn't run: in the rescue system LoaderDevicePartUUID names the rescue stick's ESP",
        "Solus: on other hardware with Secure Boot on, Solus's key must be enrolled again: solus-enroll-me.cer",
        "Solus: each kernel's initrd came prebuilt in its package",
    ] {
        assert!(
            b.notes.iter().any(|x| x.starts_with(n)),
            "{n}: {:?}",
            b.notes
        );
    }
}

/// Solus booted at the fallback path with no NVRAM entry for its shim and
/// no `LoaderInfo` (on the guest, shim's fbx64.efi makes the entry from
/// BOOTX64.CSV on a fresh store and boots it, so this is firmware where
/// that didn't happen): EFI/BOOT/BOOTX64.EFI is a copy of
/// clr-boot-manager's shim, so it's systemd-boot through shim still, and
/// load makes clr-boot-manager's entry itself, after the source's own.
#[test]
fn solus_fallback_boot() {
    use crate::efi::{GLOBAL, LOADER};
    use crate::load::{Stage, commands::Cmd};
    let t = solus(true, "EFI");
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    std::fs::remove_file(t.p(&var("Boot0001"))).unwrap();
    std::fs::remove_file(t.p(&format!("/sys/firmware/efi/efivars/LoaderInfo-{LOADER}"))).unwrap();
    t.file(
        &var("Boot0002"),
        efi_load_option(
            "UEFI Misc Device",
            1,
            4096,
            71680,
            SOLUS_ESP,
            "\\EFI\\BOOT\\BOOTX64.EFI",
        ),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0]);
    let v = run(&t, true, FakeRunner::default());
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "systemd-boot");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(s(l, &["manager"]), "clr-boot-manager");
    assert!(l.get("evidence").unwrap().compact().contains("EFI/BOOT/BOOTX64.EFI is a copy of EFI/com.solus-project/bootloaderx64.efi, clr-boot-manager's shim"), "{}", l.compact());
    let b = solus_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(!bt.contains("bootctl") && !bt.contains("dracut"), "{bt}");
    let misc = bt
        .find("--label 'UEFI Misc Device' --loader '\\EFI\\BOOT\\BOOTX64.EFI'\n")
        .expect(&bt);
    let solus = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Solus Linux Bootloader' --loader '\\EFI\\com.solus-project\\bootloaderx64.efi'\n").expect(&bt);
    assert!(misc < solus, "{bt}");
    // --no-nvram: no entry at all.
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string(), "--no-nvram".into()])
    else {
        unreachable!()
    };
    let nb = commands::build(
        &Layout::from_json(v).unwrap(),
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    );
    assert!(
        !nb.stage(Stage::Boot)
            .iter()
            .map(Cmd::shell)
            .collect::<String>()
            .contains("efibootmgr --quiet --create")
    );
}

/// Solus with nothing mounted at /boot (between clr-boot-manager runs):
/// the ESP is found as clr-boot-manager finds it, and dump refuses,
/// saying how to mount it.  The fstab-keyed warning stays quiet: fstab has
/// no ESP line.
#[test]
fn solus_unmounted_esp_refuses() {
    use crate::efi::LOADER;
    let msg = "Solus keeps its ESP out of fstab, and nothing is mounted at /boot: run `clr-boot-manager mount-boot` (or `mount /dev/vda1 /boot`) and dump again";
    // By LoaderDevicePartUUID.
    let t = solus(false, "EFI");
    let v = run(&t, true, FakeRunner::default());
    assert!(arr(&v, &["boot", "esps"]).is_empty());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(s(&v, &["boot", "cbm_esp_unmounted", "device"]), "vda1");
    assert_eq!(
        s(&v, &["boot", "cbm_esp_unmounted", "found_by"]),
        format!("LoaderDevicePartUUID ({SOLUS_ESP})")
    );
    assert_eq!(crate::report::refusal(&v).as_deref(), Some(msg));
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    assert_eq!(crate::dump(&sys).unwrap_err(), msg);
    // Without the variable: by the partition name ESP, else by the ESP type
    // on the root's disk.
    for name in ["ESP", "EFI"] {
        let t = solus(false, name);
        std::fs::remove_file(t.p(&format!(
            "/sys/firmware/efi/efivars/LoaderDevicePartUUID-{LOADER}"
        )))
        .unwrap();
        let v = run(&t, true, FakeRunner::default());
        let how = if name == "ESP" {
            "its partition name, ESP"
        } else {
            "the ESP type, on the root file system's disk vda"
        };
        assert_eq!(s(&v, &["boot", "cbm_esp_unmounted", "found_by"]), how);
        assert_eq!(crate::report::refusal(&v).as_deref(), Some(msg));
    }
    // Mounted: no refusal (solus_guest); without clr-boot-manager, no
    // finding at all.
    let t = solus(false, "EFI");
    std::fs::remove_dir_all(t.p("/var/lib/eopkg/package/clr-boot-manager-3.6.0-39")).unwrap();
    let v = run(&t, true, FakeRunner::default());
    assert!(
        v.at(&["boot", "cbm_esp_unmounted"]).is_none()
            && v.at(&["boot", "loader", "manager"]).is_none()
    );
    assert!(crate::dump(&Sys::new(t.root(), Box::new(FakeRunner::default()), true)).is_ok());
}

/// A Solus dump from BIOS firmware (clr-boot-manager's GRUB2 backend) is
/// refused by load, by the firmware, whatever the partitions.
#[test]
fn solus_bios_refused() {
    let mut v = run(&solus(true, "EFI"), true, FakeRunner::default());
    set_at(&mut v, &["firmware", "mode"], Value::from("bios"));
    set_at(&mut v, &["boot", "loader", "firmware"], Value::from("bios"));
    set_at(&mut v, &["boot", "loader", "name"], Value::from("grub"));
    let b = solus_plan(&v);
    assert!(
        b.problems.iter().any(|p| p.starts_with(
            "Solus on BIOS (clr-boot-manager's GRUB2 backend) isn't supported by bko-holt load"
        )),
        "{:?}",
        b.problems
    );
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

/// `bios_btrfs`'s Debian with / on the btrfs top level itself (subvolid=5,
/// no subvolumes), made read-only as SteamOS's `holo-readonly enable`
/// does, and compressed with zstd by a mount fstab doesn't give
/// (docs/design/steamos.md, S3): FSTAB_OPTS is fstab's for /.
fn btrfs_top_level(fstab_opts: &str) -> (Tree, FakeRunner) {
    let t = bios_btrfs();
    let boot_uuid = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    let fs = format!("/sys/fs/btrfs/{root_uuid}");
    t.file("/proc/self/mountinfo", "26 1 0:25 / / ro,relatime shared:1 - btrfs /dev/vda6 ro,compress-force=zstd:3,space_cache=v2,subvolid=5,subvol=/\n27 26 254:1 / /boot rw,relatime shared:2 - ext4 /dev/vda1 rw\n28 26 0:5 / /dev rw - devtmpfs udev rw\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-6.12.48+deb13-amd64 root=UUID={root_uuid} ro quiet\n"))
        .file("/etc/fstab", format!("UUID={root_uuid} / btrfs {fstab_opts} 0 0\nUUID={boot_uuid} /boot ext4 defaults 0 2\nUUID={swap_uuid} none swap sw 0 0\n"))
        .file(&format!("{fs}/features/compress_zstd"), "0\n")
        .file(&format!("{fs}/features/no_holes"), "0\n")
        .dir(&format!("{fs}/allocation/data/single"))
        .dir(&format!("{fs}/allocation/metadata/dup"))
        .dir(&format!("{fs}/allocation/system/dup"));
    let r = FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /", "")
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "")
        .with("btrfs property get -t s /", "ro=true\n")
        .with("btrfs property get -t i /", "")
        .with("du -sxb /", "7340032\t/\n");
    (t, r)
}

fn btrfs_top_level_plan(v: &Value) -> crate::load::commands::Built {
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

/// A read-only btrfs top level (docs/design/steamos.md, S3), on a system
/// that isn't SteamOS: dump records subvolume 5's ro, its properties and
/// what its files take uncompressed; load sets ro back as the boot stage's
/// very last write, and, with nothing in fstab or a property saying how the
/// filesystem got its zstd, writes it through compress-force=zstd.
#[test]
fn btrfs_read_only_top_level() {
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let (t, r) = btrfs_top_level("defaults");
    let v = run(&t, true, r);
    let b = v.at(&["storage", "btrfs", "0"]).unwrap();
    assert_eq!(b.at(&["top_level", "readonly"]), Some(&Value::Bool(true)));
    assert_eq!(s(b, &["top_level", "properties", "ro"]), "true");
    assert_eq!(u(b, &["top_level", "uncompressed_bytes"]), 7_340_032);
    let built = btrfs_top_level_plan(&v);
    assert!(built.problems.is_empty(), "{:?}", built.problems);
    let text = plan_text(&built);
    assert!(
        text.contains("mount -t btrfs -o compress-force=zstd /dev/vdb6 /mnt/bko-target\n"),
        "{text}"
    );
    let boot: Vec<String> = built
        .stage(crate::load::Stage::Boot)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect();
    let top = format!("{RUN_DIR}/btrfs/{root_uuid}");
    let n = boot.len();
    assert_eq!(
        boot[n - 4..],
        [
            format!("mkdir -p {top}\n"),
            format!("mount -t btrfs -o subvolid=5 /dev/vdb6 {top}\n"),
            format!(
                "# the top level (subvolume 5) read-only, as the source's was\nbtrfs property set -ts {top} ro true\n"
            ),
            format!("umount {top}\n"),
        ],
        "{boot:?}"
    );
    assert!(boot[n - 5].contains("atimes"), "{}", boot[n - 5]);

    // fstab compresses: its options as they are, and ro still set.
    let (t, r) = btrfs_top_level("defaults,compress=zstd:1");
    let v = run(&t, true, r);
    let built = btrfs_top_level_plan(&v);
    let text = plan_text(&built);
    assert!(!text.contains("compress-force"), "{text}");
    assert!(
        text.contains("mount -t btrfs -o compress=zstd:1 /dev/vdb6 /mnt/bko-target\n"),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "btrfs property set -ts {RUN_DIR}/btrfs/{root_uuid} ro true\n"
        )),
        "{text}"
    );

    // A writable top level (dev mode): no ro line at all.
    let (t, r) = btrfs_top_level("defaults");
    let r = r.with("btrfs property get -t s /", "ro=false\n");
    let v = run(&t, true, r);
    assert_eq!(
        v.at(&["storage", "btrfs", "0", "top_level", "readonly"]),
        Some(&Value::Bool(false))
    );
    let text = plan_text(&btrfs_top_level_plan(&v));
    assert!(!text.contains("ro true"), "{text}");
    assert!(!text.contains("subvolid=5"), "{text}");
}

/// The doesn't-fit plan problem (S3): a top level whose files take more
/// uncompressed than the filesystem holds, where the restore wouldn't
/// compress them; at the source's ratio (compress-force=zstd) they fit.
#[test]
fn btrfs_top_level_that_cant_fit() {
    let (t, r) = btrfs_top_level("defaults");
    let mut v = run(&t, true, r.with("du -sxb /", "10737418240\t/\n"));
    // Forced to zstd: the source's bytes_used, which fits.
    assert!(btrfs_top_level_plan(&v).problems.is_empty());
    // No zstd anywhere: uncompressed, 10 GiB into 35 MiB.
    let Some(Value::Arr(fss)) = v.at_mut(&["storage", "btrfs"]) else {
        panic!("no storage.btrfs")
    };
    set_at(&mut fss[0], &["features"], Value::Arr(vec![]));
    let p = btrfs_top_level_plan(&v).problems;
    assert!(
        p.iter().any(|x| x.starts_with("btrfs b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf: its top level's files take 10 GiB uncompressed, and nothing would compress them, more than its ")),
        "{p:?}"
    );
}

/// KDE Linux (docs/design/kde-linux.md, K2): the `kdelinux` guest's shape,
/// GPT with the installer's ESP and `KDELinux` root-x86-64 partition, the
/// btrfs top level at /system, @system at /, /usr the erofs of the image
/// file (no loop device), the ESP at /boot behind gpt-auto's automount; two versions.  `esp_mounted`
/// false leaves /boot as the autofs alone (the automount expired and
/// listing it didn't mount it).
fn kdelinux_tree(esp_mounted: bool) -> Tree {
    kdelinux_tree_with(esp_mounted, false)
}

/// KDE Linux, its btrfs in a LUKS2 volume (the installer's "Encrypt
/// system": opened by gpt-auto as `root`, no crypttab) when LUKS.
fn kdelinux_tree_with(esp_mounted: bool, luks: bool) -> Tree {
    use crate::efi::LOADER;
    use crate::sysupdate::tests as kde;
    let t = Tree::new("scn-kdelinux");
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "7a1c2c3d-0000-4000-8000-000000000de1",
            parts: vec![
                (
                    ESP,
                    "1b5f04ed-e731-4ac6-933e-83ff25657722",
                    2048,
                    73727,
                    0,
                    "ESP",
                ),
                (
                    "4f68bce3-e8cd-4db1-96e7-fbcaf984b709",
                    "21112222-3333-4444-5555-666677778888",
                    73728,
                    131_038,
                    0,
                    "KDELinux",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1234_abcd, ""));
    // Simple quotas (incompat 0x10000), as KDE Linux's installer and
    // kde-linux-btrfs.service turn them on.
    let fs = btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200 | 0x10000);
    let luks_uuid = "5d1e0000-0000-4000-8000-00000000c0de";
    if luks {
        put(&mut img, 73728, &luks::sample::luks2(luks_uuid, ""));
    } else {
        put(&mut img, 73728, &fs);
    }
    let utf16 = |s: &str| {
        let mut b = vec![6u8, 0, 0, 0];
        for u in s.encode_utf16().chain([0]) {
            b.extend(u.to_le_bytes());
        }
        b
    };
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{LOADER}");
    kde::kde_files(&t);
    let root = if luks {
        "/dev/mapper/root"
    } else {
        "/dev/nvme0n1p2"
    };
    let mountinfo = if esp_mounted {
        kde::KDE_MOUNTINFO.replace("/dev/mapper/root", root)
    } else {
        kde::KDE_MOUNTINFO
            .replace("/dev/mapper/root", root)
            .lines()
            .filter(|l| !l.contains(" vfat "))
            .fold(String::new(), |mut a, l| {
                a.push_str(l);
                a.push('\n');
                a
            })
    };
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 71680, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 73728, 57311, &img)
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("LoaderInfo"), utf16("systemd-boot 262.1"))
        .file(
            &var("LoaderEntrySelected"),
            utf16(&format!("kde-linux_{}.efi", kde::V2)),
        )
        .file(&var("LoaderConfigTimeout"), utf16("0"))
        .file(&var("LoaderSystemToken"), [6u8, 0, 0, 0, 1, 2, 3])
        .symlink(
            "/dev/disk/by-partuuid/1b5f04ed-e731-4ac6-933e-83ff25657722",
            "../../nvme0n1p1",
        )
        .file("/proc/self/mountinfo", mountinfo);
    if luks {
        t.file("/sys/block/nvme0n1/nvme0n1p2/holders/dm-0", "")
            .disk("dm-0", "253:0", &fs, 512)
            .file("/sys/block/dm-0/dm/name", "root\n")
            .file(
                "/sys/block/dm-0/dm/uuid",
                format!("CRYPT-LUKS2-{}-root\n", luks_uuid.replace('-', "")),
            )
            .file("/sys/block/dm-0/slaves/nvme0n1p2", "")
            .symlink("/dev/mapper/root", "../dm-0");
    }
    t
}

#[test]
fn kdelinux_guest() {
    let t = kdelinux_tree(true);
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "kde-linux");
    assert_eq!(crate::sysupdate::refusal(&v), None);
    // The backup tree replaces the generic sources: / is the top level at
    // /system, the ESP is @system/boot; no @system entry, no /usr.
    let src = arr(&v, &["storage", "backup_sources"]);
    let paths: Vec<(&str, &str)> = src
        .iter()
        .map(|x| (s(x, &["path"]), s(x, &["from"])))
        .collect();
    assert_eq!(paths, [("/", "/system"), ("/@system/boot", "/boot")]);
    assert!(
        !src.iter()
            .any(|x| x.get("subvol").and_then(Value::as_str) == Some("/@system"))
    );
    assert_eq!(s(&v, &["storage", "physical_root"]), "/system");
    // /usr is a view of the image file: no layout mount; the overlay neither.
    let targets: Vec<&str> = arr(&v, &["storage", "mounts"])
        .iter()
        .map(|m| s(m, &["target"]))
        .collect();
    assert!(
        !targets.contains(&"/usr") && !targets.contains(&"/etc"),
        "{targets:?}"
    );
    // boot.sysupdate, the prebuilt initramfs, systemd-boot's Type #2 UKIs.
    assert_eq!(
        s(&v, &["boot", "sysupdate", "booted_version"]),
        crate::sysupdate::tests::V2
    );
    assert_eq!(arr(&v, &["boot", "sysupdate", "ukis"]).len(), 2);
    assert_eq!(
        s(&v, &["boot", "sysupdate", "kdelinux", "layout"]),
        "rootfsv3-etc-mstack"
    );
    assert_eq!(
        s(&v, &["boot", "sysupdate", "kdelinux", "usr_backing_file"]),
        format!("/system/kde-linux_{}.erofs", crate::sysupdate::tests::V2)
    );
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "prebuilt");
    assert_eq!(s(&v, &["boot", "initramfs", "in"]), "uki");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "systemd-boot");
    assert_eq!(v.at(&["boot", "loader", "type2"]), Some(&Value::Bool(true)));
    // The loader variables load doesn't restore, recorded.
    let li = v.at(&["boot", "efi", "loader_interface"]).unwrap();
    assert_eq!(s(li, &["loader_config_timeout"]), "0");
    assert_eq!(li.get("loader_system_token"), Some(&Value::Bool(true)));
    assert!(li.get("loader_entry_oneshot").is_none());
    let w = arr(&v, &["warnings"]);
    assert!(
        !w.iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("automount") || w.contains("KDE Linux") || w.contains("erofs")),
        "{w:?}"
    );
}

/// KDE Linux with /usr on a loop device (an initrd whose kernel or mount
/// options make one): the same dump.
#[test]
fn kdelinux_loop_mounted_usr() {
    use crate::sysupdate::tests as kde;
    let image = format!("/system/kde-linux_{}.erofs", kde::V2);
    let t = kdelinux_tree(true);
    t.disk("loop0", "7:0", &vec![0u8; 65536], 512)
        .file("/sys/block/loop0/loop/backing_file", format!("{image}\n"))
        .file(
            "/proc/self/mountinfo",
            kde::KDE_MOUNTINFO
                .replace("/dev/mapper/root", "/dev/nvme0n1p2")
                .replace(" 0:37 /usr", " 7:0 /usr")
                .replace(&format!("erofs /sysroot{image}"), "erofs /dev/loop0"),
        );
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(crate::sysupdate::refusal(&v), None);
    assert_eq!(
        s(&v, &["boot", "sysupdate", "kdelinux", "usr_backing_file"]),
        image
    );
    let paths: Vec<&str> = arr(&v, &["storage", "backup_sources"])
        .iter()
        .map(|x| s(x, &["path"]))
        .collect();
    assert_eq!(paths, ["/", "/@system/boot"]);
    let w = arr(&v, &["warnings"]);
    assert!(
        !w.iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("KDE Linux") || w.contains("erofs")),
        "{w:?}"
    );
}

/// KDE Linux's /usr mount source isn't trusted: when the path isn't a plain
/// erofs file reached without links or `..`, dump refuses.
#[test]
fn kdelinux_usr_source_is_validated() {
    use crate::sysupdate::tests as kde;
    // What's wrong, and how the tree is made so: the mount's source.
    type Case = (&'static str, fn(&Tree, &str) -> String);
    let image = format!("/system/kde-linux_{}.erofs", kde::V2);
    let cases: [Case; 7] = [
        ("missing", |t, i| {
            std::fs::remove_file(t.p(i)).unwrap();
            format!("/sysroot{i}")
        }),
        ("not an erofs", |t, i| {
            std::fs::remove_file(t.p(i)).unwrap();
            t.file(i, vec![2u8; 8192]);
            format!("/sysroot{i}")
        }),
        ("a link", |t, i| {
            std::fs::rename(t.p(i), t.p("/system/elsewhere")).unwrap();
            t.symlink(i, "elsewhere");
            format!("/sysroot{i}")
        }),
        ("under a link", |t, i| {
            t.symlink("/sys-link", "system");
            i.replace("/system/", "/sysroot/sys-link/")
        }),
        ("dotdot", |_, i| format!("/sysroot/srv/..{i}")),
        ("relative", |_, i| i.trim_start_matches('/').to_string()),
        ("not a prefix on a whole component", |_, i| {
            format!("/sysroot2{i}")
        }),
    ];
    for (what, f) in cases {
        let t = kdelinux_tree(true);
        let source = f(&t, &image);
        t.file(
            "/proc/self/mountinfo",
            kde::KDE_MOUNTINFO
                .replace("/dev/mapper/root", "/dev/nvme0n1p2")
                .replace(
                    &format!("erofs /sysroot{image}"),
                    &format!("erofs {source}"),
                ),
        );
        let v = run(&t, true, FakeRunner::default());
        assert!(
            crate::sysupdate::refusal(&v)
                .is_some_and(|r| r.contains("is not the erofs of an image file")),
            "{what}: {:?}",
            crate::sysupdate::refusal(&v)
        );
        assert!(
            arr(&v, &["warnings"])
                .iter()
                .filter_map(Value::as_str)
                .any(|w| w.starts_with("/usr is an erofs")),
            "{what}"
        );
    }
}

/// A file-backed erofs (no block device) is a view when its image is on a
/// backed-up filesystem, at the path the mount names (a real /sysroot's
/// file first: ostree's) or at that path on the running system (the
/// initrd's /sysroot taken off); one on a tmpfs, or whose file isn't there,
/// stays a layout mount and is warned about.  Only an erofs, and only with
/// no block device.
#[test]
fn file_backed_erofs_view() {
    let t = Tree::new("scn-erofs-file");
    t.debian13();
    let x = crate::probe::xfs::sample::image("bulk");
    let img = crate::sysupdate::tests::erofs_image(4096);
    t.disk("sdc", "8:32", &x, 4096)
        .disk("sdd", "8:48", &vec![0u8; 1 << 20], 512)
        .file("/srv/images/a.erofs", img.clone())
        .file("/srv/images/b.erofs", img.clone())
        .file("/srv/images/c.erofs", img.clone())
        .file("/sysroot/ostree/d.erofs", img.clone())
        .file("/dev/shm/e.erofs", img)
        .file(
            "/proc/self/mountinfo",
            "26 1 8:32 / / rw,relatime shared:1 - xfs /dev/sdc rw\n27 26 0:30 / /dev/shm rw shared:2 - tmpfs tmpfs rw\n31 26 0:41 / /opt/a ro shared:3 - erofs /srv/images/a.erofs ro\n32 26 0:42 / /opt/b ro shared:4 - erofs /sysroot/srv/images/b.erofs ro\n33 26 8:48 / /opt/c ro shared:5 - erofs /srv/images/c.erofs ro\n34 26 0:43 / /opt/d ro shared:6 - erofs /sysroot/ostree/d.erofs ro\n35 26 0:44 / /opt/e ro shared:7 - erofs /dev/shm/e.erofs ro\n36 26 0:45 / /opt/f ro shared:8 - erofs /srv/images/gone.erofs ro\n37 26 0:46 / /opt/g rw shared:9 - fuse.x /srv/images/a.erofs rw\n",
        );
    let v = run(&t, true, FakeRunner::default());
    let mut targets: Vec<&str> = arr(&v, &["storage", "mounts"])
        .iter()
        .map(|m| s(m, &["target"]))
        .collect();
    targets.sort_unstable();
    assert_eq!(targets, ["/", "/opt/c", "/opt/e", "/opt/f", "/opt/g"]);
    let warned: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|w| w.contains(" is an erofs ("))
        .map(|w| &w[..6])
        .collect();
    assert_eq!(warned, ["/opt/c", "/opt/e", "/opt/f"]);
}

/// The ESP's automount expired and listing /boot didn't mount it: warned
/// about, and dump refuses (no UKIs would be backed up).
#[test]
fn kdelinux_autofs_only_boot() {
    let t = kdelinux_tree(false);
    let v = run(&t, true, FakeRunner::default());
    let w = arr(&v, &["warnings"]);
    assert!(
        w.iter()
            .filter_map(Value::as_str)
            .any(|w| w.starts_with("/boot is an automount")),
        "{w:?}"
    );
    assert!(
        crate::sysupdate::refusal(&v).is_some_and(|r| r.contains("no ESP is mounted")),
        "{:?}",
        crate::sysupdate::refusal(&v)
    );
    // Not KDE Linux's tree: the generic sources stay.
    assert!(
        arr(&v, &["storage", "backup_sources"])
            .iter()
            .any(|x| s(x, &["path"]) == "/")
    );
}

/// A loop mount of a file on another mount is that file's: an alias, not
/// a backup source.
#[test]
fn loop_mount_of_a_file_is_an_alias() {
    let t = Tree::new("scn-loop-alias");
    t.debian13();
    let x = crate::probe::xfs::sample::image("bulk");
    t.disk("sdc", "8:32", &x, 4096)
        .disk("loop0", "7:0", &ext::sample::image(0x4, 0x2, 0x1, ""), 512)
        .file("/sys/block/loop0/loop/backing_file", "/srv/images/a.img\n")
        .file(
            "/proc/self/mountinfo",
            "26 1 8:32 / / rw,relatime shared:1 - xfs /dev/sdc rw\n27 26 7:0 / /mnt/img rw,relatime shared:2 - ext4 /dev/loop0 rw\n",
        );
    let v = run(&t, true, FakeRunner::default());
    let m = arr(&v, &["storage", "mounts"]);
    let img = m.iter().find(|m| s(m, &["target"]) == "/mnt/img").unwrap();
    assert_eq!(s(img, &["alias_of"]), "/");
    assert_eq!(s(img, &["backing_file"]), "/srv/images/a.img");
    let paths: Vec<&str> = arr(&v, &["storage", "backup_sources"])
        .iter()
        .map(|x| s(x, &["path"]))
        .collect();
    assert_eq!(paths, ["/"]);
}

/// A loop mount whose image isn't in the backup stays a source of its own
/// (review of K2, finding 1): the image on a tmpfs (/dev/shm, pseudo, so
/// no layout mount holds it, though `/` is a prefix of every path), or
/// deleted since `losetup` (the kernel's " (deleted)").
#[test]
fn loop_mount_of_a_file_not_backed_up_stays_a_source() {
    for (file, extra) in [
        (
            "/dev/shm/data.img",
            "28 26 0:30 / /dev/shm rw,nosuid,nodev shared:3 - tmpfs tmpfs rw\n",
        ),
        ("/srv/images/a.img (deleted)", ""),
    ] {
        let t = Tree::new("scn-loop-not-alias");
        t.debian13();
        let x = crate::probe::xfs::sample::image("bulk");
        t.disk("sdc", "8:32", &x, 4096)
            .disk("loop0", "7:0", &ext::sample::image(0x4, 0x2, 0x1, ""), 512)
            .file("/sys/block/loop0/loop/backing_file", format!("{file}\n"))
            .file(
                "/proc/self/mountinfo",
                format!("26 1 8:32 / / rw,relatime shared:1 - xfs /dev/sdc rw\n{extra}27 26 7:0 / /mnt/img rw,relatime shared:2 - ext4 /dev/loop0 rw\n"),
            );
        let v = run(&t, true, FakeRunner::default());
        let m = arr(&v, &["storage", "mounts"]);
        let img = m.iter().find(|m| s(m, &["target"]) == "/mnt/img").unwrap();
        assert!(img.get("alias_of").is_none(), "{file}: {img:?}");
        let paths: Vec<&str> = arr(&v, &["storage", "backup_sources"])
            .iter()
            .map(|x| s(x, &["path"]))
            .collect();
        assert_eq!(paths, ["/", "/mnt/img"], "{file}");
    }
}

/// erofs (review of K2, finding 5): a loop mount of an image file on a
/// backed-up filesystem is a view, left out of the layout's mounts, and so
/// is an erofs on dm-verity (GNOME OS's /usr); an erofs on a disk stays
/// one (load refuses it, as before), warned about.
#[test]
fn erofs_view_and_erofs_on_a_disk() {
    let t = Tree::new("scn-erofs");
    t.debian13();
    let x = crate::probe::xfs::sample::image("bulk");
    t.disk("sdc", "8:32", &x, 4096)
        .disk("sdd", "8:48", &vec![0u8; 1 << 20], 512)
        .disk("loop0", "7:0", &vec![0u8; 65536], 512)
        .file("/sys/block/loop0/loop/backing_file", "/srv/images/os.erofs\n")
        .disk("dm-1", "253:1", &vec![0u8; 65536], 512)
        .file("/sys/block/dm-1/dm/name", "usr\n")
        .file(
            "/sys/block/dm-1/dm/uuid",
            "CRYPT-VERITY-0123456789abcdef0123456789abcdef-usr\n",
        )
        .symlink("/dev/mapper/usr", "../dm-1")
        .file(
            "/proc/self/mountinfo",
            "26 1 8:32 / / rw,relatime shared:1 - xfs /dev/sdc rw\n27 26 7:0 / /opt/os ro,relatime shared:2 - erofs /dev/loop0 ro\n28 26 8:48 / /srv/ro ro,relatime shared:3 - erofs /dev/sdd ro\n30 26 253:1 / /usr ro,relatime shared:5 - erofs /dev/mapper/usr ro\n",
        );
    let v = run(&t, true, FakeRunner::default());
    let targets: Vec<&str> = arr(&v, &["storage", "mounts"])
        .iter()
        .map(|m| s(m, &["target"]))
        .collect();
    assert!(
        !targets.contains(&"/opt/os") && !targets.contains(&"/usr"),
        "{targets:?}"
    );
    assert!(targets.contains(&"/srv/ro"), "{targets:?}");
    let paths: Vec<&str> = arr(&v, &["storage", "backup_sources"])
        .iter()
        .map(|x| s(x, &["path"]))
        .collect();
    assert_eq!(paths, ["/", "/srv/ro"]);
    let w = arr(&v, &["warnings"]);
    assert!(
        w.iter()
            .filter_map(Value::as_str)
            .any(|w| w.starts_with("/srv/ro is an erofs (/dev/sdd)")),
        "{w:?}"
    );
    assert!(
        !w.iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("/opt/os") || w.starts_with("/usr ")),
        "{w:?}"
    );
}

/// The ESP automount is listed only while an ESP partition is present and
/// unmounted (review of K2, finding 6): an autofs /boot with no ESP device
/// (an fstab x-systemd.automount line for an absent disk) isn't listed, so
/// the dump never waits on systemd's device timeout.
#[test]
fn automount_without_an_esp_device_isnt_listed() {
    let t = Tree::new("scn-autofs-no-esp");
    t.debian13();
    let x = crate::probe::xfs::sample::image("bulk");
    t.disk("sdc", "8:32", &x, 4096).file(
        "/proc/self/mountinfo",
        "26 1 8:32 / / rw,relatime shared:1 - xfs /dev/sdc rw\n29 26 0:40 / /boot rw,relatime shared:4 - autofs systemd-1 rw,fd=50,pgrp=1,timeout=120,minproto=5,maxproto=5,direct\n",
    );
    let v = run(&t, true, FakeRunner::default());
    let w = arr(&v, &["warnings"]);
    assert!(
        !w.iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("automount")),
        "{w:?}"
    );
}

/// btrfs's view of KDE Linux's top level (docs/design/kde-linux.md, "What
/// KDE Linux is"): `@system`, its `/etc` subvolume and the first
/// migration's `.etc.<epoch>` snapshot of it, each version's
/// `etc_V.mstack` (V2's snapshotted forward from V1's), a home with
/// snapper's `.snapshots` and one read-only snapshot; simple quotas with
/// snapper's 1/0 over the home's snapshot.
fn kdelinux_runner() -> FakeRunner {
    let v1 = crate::sysupdate::tests::V1;
    let v2 = crate::sysupdate::tests::V2;
    let u = |n: u32| format!("4b0e0000-0000-4000-8000-{n:012}");
    let line = |id: u32, g: u32, parent: u32, puuid: Option<u32>, path: &str| {
        format!(
            "ID {id} gen {g} parent {parent} top level {parent} parent_uuid {} uuid {} path <FS_TREE>/{path}\n",
            puuid.map_or_else(|| "-".to_string(), u),
            u(id)
        )
    };
    let list = [
        line(256, 10, 5, None, "@system"),
        line(257, 11, 256, None, "@system/etc"),
        line(258, 20, 5, None, &format!("etc.mstack.v/etc_{v1}.mstack")),
        line(259, 21, 256, Some(257), "@system/.etc.1763990000"),
        line(260, 30, 256, None, "@system/home/tester"),
        line(261, 31, 260, None, "@system/home/tester/.snapshots"),
        line(
            262,
            32,
            261,
            Some(260),
            "@system/home/tester/.snapshots/1/snapshot",
        ),
        line(
            263,
            40,
            5,
            Some(258),
            &format!("etc.mstack.v/etc_{v2}.mstack"),
        ),
    ]
    .concat();
    let ro = line(
        262,
        32,
        261,
        Some(260),
        "@system/home/tester/.snapshots/1/snapshot",
    );
    FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /", &list)
        .with("btrfs subvolume list -a -r /", &ro)
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with(
            "btrfs qgroup show -p -r -e --raw /",
            "qgroupid rfer excl max_rfer max_excl parent\n-------- ---- ---- -------- -------- ------\n0/256 16384 16384 none none -\n0/260 16384 16384 none none 1/0\n0/262 16384 16384 none none 1/0\n1/0 32768 32768 1073741824 none -\n",
        )
}

/// KDE Linux's guest with its subvolumes, simple quotas on (sysfs).
fn kdelinux_full_tree() -> Tree {
    let t = kdelinux_tree(true);
    let fs = "/sys/fs/btrfs/b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    t.file(&format!("{fs}/features/simple_quota"), "1\n")
        .dir(&format!("{fs}/qgroups"));
    t
}

fn kdelinux_dump() -> Value {
    run(&kdelinux_full_tree(), true, kdelinux_runner())
}

fn kdelinux_plan(v: &Value, extra: &[&str]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

fn kdelinux_set(v: &mut Value, path: &[&str], key: &str, x: Value) {
    v.at_mut(path)
        .unwrap_or_else(|| panic!("{path:?}"))
        .put(key, x);
}

/// KDE Linux planned (K3): mkfs keeps simple quotas and nothing turns on
/// full qgroups; every subvolume is made, nested ones after the ones they
/// are in, snapper's read-only snapshot shared after the restore; the tree
/// is the top level at the target and the ESP at @system/boot; the boot
/// stage regenerates nothing (no chroot, bootctl or initramfs), checks
/// the tree, makes the UEFI entries and logs into @system/var/log.
#[test]
fn kdelinux_load_plan() {
    use crate::load::{Stage, commands::Cmd};
    let v = kdelinux_dump();
    assert_eq!(crate::sysupdate::refusal(&v), None);
    let subs = arr(&v, &["storage", "btrfs", "0", "subvolumes"]);
    assert_eq!(subs.len(), 8, "{subs:?}");
    assert_eq!(crate::other::restored_marker(&v), "@system/etc/machine-id");
    assert_eq!(
        v.at(&["boot", "sysupdate", "kdelinux", "restored_marker_present"]),
        Some(&Value::Bool(true))
    );
    let b = kdelinux_plan(&v, &["--repo", "/r"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| b.stage(st).iter().map(Cmd::shell).collect::<String>();
    let format = text(Stage::Format);
    assert!(format.contains(",squota,"), "{format}");
    assert!(!format.contains("^squota"), "{format}");
    assert!(!format.contains("quota enable"), "{format}");
    assert!(!format.contains("quota rescan"), "{format}");
    // Simple quotas: snapper's 1/0 and its limit in format; the home's
    // qgroup assigned there, the shared snapshot's after the restore.
    assert!(format.contains("btrfs qgroup create 1/0 "), "{format}");
    assert!(
        format.contains("btrfs qgroup assign --no-rescan 0/260 1/0 "),
        "{format}"
    );
    assert!(
        format.contains("btrfs qgroup limit 1073741824 1/0 "),
        "{format}"
    );
    assert!(!format.contains("0/262"), "{format}");
    let restore = text(Stage::Restore);
    assert!(
        restore.contains("btrfs qgroup assign --no-rescan 0/262 1/0 "),
        "{restore}"
    );
    assert!(
        !restore.contains("quota enable") && !restore.contains("quota rescan"),
        "{restore}"
    );
    assert!(!restore.contains("qgroup create"), "{restore}");
    // Subvolumes in ID order, each parent before what is nested in it;
    // the snapshots of another (the /etc layers' and snapper's) shared,
    // after the restore.
    let top = format!("{RUN_DIR}/btrfs/b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf");
    let at: Vec<usize> = [
        "@system",
        "@system/etc",
        "etc.mstack.v/etc_202611240254.mstack",
        "@system/home/tester",
        "@system/home/tester/.snapshots",
    ]
    .iter()
    .map(|p| {
        let c = format!("btrfs subvolume create {top}/{p}\n");
        format.find(&c).unwrap_or_else(|| panic!("{c}: {format}"))
    })
    .collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?} {format}");
    assert!(!format.contains(".bko-holt-nested-"), "{format}");
    // The restore gate's marker is a file no stage before the restore
    // makes (review of K3, finding 2): format makes etc.mstack.v (the
    // directory the /etc layers' subvolumes are in), so that can't be it.
    let marker = crate::load::kdelinux::MARKER;
    assert!(format.contains(&format!("{top}/etc.mstack.v")), "{format}");
    for st in [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
    ] {
        let x = text(st);
        assert!(
            !x.contains("machine-id") && !x.contains(marker),
            "{st:?}: {x}"
        );
    }
    for p in [
        "@system/.etc.1763990000",
        "etc.mstack.v/etc_202611270255.mstack",
        "@system/home/tester/.snapshots/1/snapshot",
    ] {
        assert!(!format.contains(&format!("{top}/{p}")), "{p}: {format}");
        assert!(restore.contains(p), "{p}: {restore}");
    }
    // The tree: the top level, then the ESP inside @system.
    let mount = text(Stage::Mount);
    let top = mount
        .find("mount -t btrfs -o subvol=/,compress=zstd:-4 /dev/vdb2 /mnt/bko-target\n")
        .unwrap_or_else(|| panic!("{mount}"));
    let esp = mount
        .find("mount -t vfat -o ")
        .unwrap_or_else(|| panic!("{mount}"));
    assert!(top < esp, "{mount}");
    assert!(
        mount.contains("/dev/vdb1 /mnt/bko-target/@system/boot"),
        "{mount}"
    );
    assert!(
        mount.contains("mkdir -p /mnt/bko-target/@system/boot"),
        "{mount}"
    );
    // Boot: nothing regenerated; the check; the log in @system.
    let boot = text(Stage::Boot);
    for no in ["chroot ", "bootctl ", "mkinitcpio", "dracut", "grub-"] {
        assert!(!boot.lines().any(|l| l.starts_with(no)), "{no}: {boot}");
    }
    assert!(boot.contains("kdelinux: $nuki UKIs"), "{boot}");
    assert!(
        boot.contains(
            " log-copy /mnt/bko-target/@system /mnt/bko-target/@system/var/log/bko-holt\n"
        ),
        "{boot}"
    );
    // Snapper's snapshot read-only again, by the restore stage that made it.
    assert!(restore.contains("snapshot ro true"), "{restore}");
    for n in [
        "LoaderConfigTimeout (the hidden boot menu) isn't restored",
        "LoaderSystemToken isn't restored",
        "the ESP, the UKIs, loader.conf, the image files and the /etc layers are restored as they were",
    ] {
        assert!(b.notes.iter().any(|x| x.contains(n)), "{n}: {:?}", b.notes);
    }
    assert!(
        !b.notes.iter().any(|x| x.contains("LoaderEntryDefault")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|x| x.contains("with a boot counter")),
        "{:?}",
        b.notes
    );
}

/// The plan problems of version 1 (spec, "Plan problems on KDE Linux"),
/// and the `LoaderEntryDefault` and boot-counter notes.
#[test]
fn kdelinux_load_problems() {
    let base = kdelinux_dump();
    let k = ["boot", "sysupdate", "kdelinux"];
    let has = |b: &crate::load::commands::Built, w: &str| b.problems.iter().any(|p| p.contains(w));
    let b = kdelinux_plan(&base, &["--new-uuids"]);
    assert!(
        has(&b, "KDE Linux with --new-uuids isn't restored"),
        "{:?}",
        b.problems
    );
    let b = kdelinux_plan(&base, &["--fit-largest", "50"]);
    assert!(
        has(&b, "KDE Linux with --fit-largest isn't restored"),
        "{:?}",
        b.problems
    );
    let mut v = base.clone();
    kdelinux_set(&mut v, &k, "variant_id", Value::from("stable"));
    assert!(has(
        &kdelinux_plan(&v, &[]),
        "restores the testing edition only; this is \"stable\""
    ));
    let mut v = base.clone();
    kdelinux_set(&mut v, &k, "restored_marker_present", Value::Bool(false));
    assert!(has(
        &kdelinux_plan(&v, &[]),
        "the source has no @system/etc/machine-id"
    ));
    let mut v = base.clone();
    kdelinux_set(&mut v, &k, "layout", Value::Null);
    assert!(has(
        &kdelinux_plan(&v, &[]),
        "RootFSv3 layout with etc-mstack only"
    ));
    let mut v = base.clone();
    kdelinux_set(
        &mut v,
        &k,
        "refusals",
        Value::Arr(vec![Value::from("an older layout")]),
    );
    assert!(has(
        &kdelinux_plan(&v, &[]),
        "the dump refused this system: an older layout"
    ));
    let mut v = base.clone();
    kdelinux_set(&mut v, &["firmware"], "mode", Value::from("bios"));
    kdelinux_set(&mut v, &["boot", "loader"], "firmware", Value::from("bios"));
    assert!(has(
        &kdelinux_plan(&v, &[]),
        "KDE Linux with BIOS boot isn't restored"
    ));
    // A half version: the booted one is a problem, another a note.
    let half = |booted: bool| {
        crate::json::parse(&format!(
            r#"[{{"version": "{}", "has": "uki", "missing": "x.erofs", "booted": {booted}}}]"#,
            crate::sysupdate::tests::V1
        ))
        .unwrap()
    };
    let mut v = base.clone();
    kdelinux_set(&mut v, &k, "half_versions", half(true));
    assert!(has(
        &kdelinux_plan(&v, &[]),
        "the booted version 202611240254 was half there"
    ));
    let mut v = base.clone();
    kdelinux_set(&mut v, &k, "half_versions", half(false));
    let b = kdelinux_plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("version 202611240254 was half there on the source")),
        "{:?}",
        b.notes
    );
    // An image bigger than the btrfs's partition.
    let mut v = base.clone();
    kdelinux_set(
        &mut v,
        &["boot", "sysupdate", "kdelinux", "images", "1"],
        "size",
        Value::UInt(1 << 40),
    );
    assert!(has(&kdelinux_plan(&v, &[]), "the image files take"));
    // ext-audit 011: image sizes summing past 2^64 bytes are the most
    // there is, still too big, not wrapped round to a small total.
    let mut v = base.clone();
    for i in ["0", "1"] {
        kdelinux_set(
            &mut v,
            &["boot", "sysupdate", "kdelinux", "images", i],
            "size",
            Value::UInt(u64::MAX),
        );
    }
    assert!(has(
        &kdelinux_plan(&v, &[]),
        &format!(
            "the image files take 16 EiB ({} bytes), more than",
            u64::MAX
        )
    ));
    // An active systemd-homed home.
    let mut v = base.clone();
    let mut ms = arr(&v, &["storage", "mounts"]).to_vec();
    ms.push(crate::json::parse(r#"{"target": "/home/alice", "source": "/dev/mapper/home-alice", "fstype": "btrfs", "root": "/"}"#).unwrap());
    kdelinux_set(&mut v, &["storage"], "mounts", Value::Arr(ms));
    assert!(has(
        &kdelinux_plan(&v, &[]),
        "/home/alice is an active systemd-homed home"
    ));
    // LoaderEntryDefault: a note, not restored.
    let mut v = base.clone();
    kdelinux_set(
        &mut v,
        &["boot", "efi", "loader_interface"],
        "loader_entry_default",
        Value::from("kde-linux_202611240254.efi"),
    );
    let b = kdelinux_plan(&v, &[]);
    assert!(
        b.notes.iter().any(|n| n.contains(
            "systemd-boot default was set to kde-linux_202611240254.efi (LoaderEntryDefault"
        )),
        "{:?}",
        b.notes
    );
    // The booted version's UKI still counted: a note.
    let mut v = base.clone();
    kdelinux_set(
        &mut v,
        &k,
        "booted_version",
        Value::from(crate::sysupdate::tests::V1),
    );
    let b = kdelinux_plan(&v, &[]);
    assert!(
        b.notes.iter().any(|n| n.contains(
            "the booted version's UKI is still kde-linux_202611240254+3.efi, with a boot counter"
        )),
        "{:?}",
        b.notes
    );
}

/// KDE Linux in LUKS2 (spec, "LUKS"): no crypttab; the generic LUKS path
/// makes a new header with the source's UUID and parameters, opens it as
/// gpt-auto's `root`, and the tree is mounted from it.
#[test]
fn kdelinux_luks_plan() {
    use crate::load::{Stage, commands::Cmd};
    let t = kdelinux_tree_with(true, true);
    let v = run(&t, true, kdelinux_runner());
    assert_eq!(crate::sysupdate::refusal(&v), None);
    assert!(
        v.at(&["storage", "crypttab"])
            .is_none_or(|c| c.is_null() || c.as_array().is_some_and(Vec::is_empty))
    );
    assert_eq!(
        s(&v, &["boot", "sysupdate", "kdelinux", "top_device"]),
        "dm-0"
    );
    let b = kdelinux_plan(&v, &["--key-file", "root=/k", "--repo", "/r"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| b.stage(st).iter().map(Cmd::shell).collect::<String>();
    let asm = text(Stage::Assemble);
    assert!(asm.contains("cryptsetup luksFormat"), "{asm}");
    assert!(
        asm.contains("--uuid=5d1e0000-0000-4000-8000-00000000c0de"),
        "{asm}"
    );
    assert!(asm.contains("--sector-size=4096"), "{asm}");
    assert!(asm.contains(" root"), "{asm}");
    let mount = text(Stage::Mount);
    assert!(
        mount.contains(
            "mount -t btrfs -o subvol=/,compress=zstd:-4 /dev/mapper/root /mnt/bko-target\n"
        ),
        "{mount}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("KDE Linux: the LUKS volume (gpt-auto's root, no crypttab)")),
        "{:?}",
        b.notes
    );
    // The shared snapshots are planned by the backup's tree on LUKS too
    // (the btrfs's device and the top level's named alike): made after
    // the restore, sharing their extents, not full copies by format.
    let format = text(Stage::Format);
    let restore = text(Stage::Restore);
    let top = format!("{RUN_DIR}/btrfs/b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf");
    for p in [
        "@system/.etc.1763990000",
        "etc.mstack.v/etc_202611270255.mstack",
        "@system/home/tester/.snapshots/1/snapshot",
    ] {
        assert!(!format.contains(&format!("{top}/{p}")), "{p}: {format}");
        assert!(restore.contains(p), "{p}: {restore}");
    }
    // The top level's device named otherwise than the btrfs's devices
    // (review of K3, finding 4): still the same device, sharing kept.
    let mut w = v.clone();
    kdelinux_set(
        &mut w,
        &["boot", "sysupdate", "kdelinux"],
        "top_device",
        Value::from("/dev/mapper/root"),
    );
    let b2 = kdelinux_plan(&w, &["--key-file", "root=/k", "--repo", "/r"]);
    assert!(b2.problems.is_empty(), "{:?}", b2.problems);
    let text2 = |st: Stage| b2.stage(st).iter().map(Cmd::shell).collect::<String>();
    assert_eq!(text2(Stage::Format), format);
    assert_eq!(text2(Stage::Restore), restore);
    assert_eq!(text2(Stage::Mount), mount);
}

/// A line the user added to KDE Linux's fstab (review of K3, finding 3):
/// the same btrfs's top level at /mnt/top.  The shared snapshots are still
/// planned by the backup's tree, and the mount stage mounts that tree, not
/// fstab's line (which would put the top level at @system's paths), saying
/// so in a note.
#[test]
fn kdelinux_fstab_line_ignored() {
    use crate::load::{Stage, commands::Cmd};
    let base = kdelinux_dump();
    let b0 = kdelinux_plan(&base, &["--repo", "/r"]);
    let mut v = base.clone();
    let line = crate::json::parse(
        r#"[{"spec": "UUID=b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf", "file": "/mnt/top", "type": "btrfs", "options": "subvol=/,noatime", "dump": 0, "pass": 0, "resolves_to": "nvme0n1p2"}]"#,
    )
    .unwrap();
    v.at_mut(&["storage"]).unwrap().put("fstab", line);
    let b = kdelinux_plan(&v, &["--repo", "/r"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |b: &crate::load::commands::Built, st: Stage| {
        b.stage(st).iter().map(Cmd::shell).collect::<String>()
    };
    for st in [Stage::Format, Stage::Mount, Stage::Restore] {
        assert_eq!(text(&b, st), text(&b0, st), "{st:?}");
    }
    assert!(!text(&b, Stage::Mount).contains("/mnt/top"));
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("KDE Linux: fstab's /mnt/top is not mounted for the restore")),
        "{:?}",
        b.notes
    );
}

/// A subvolume nested in one with a larger ID (moved into it on the
/// source) is made under a temporary name and moved into place once its
/// parent is made: the source's IDs kept, nothing a plain directory.
#[test]
fn nested_subvolume_older_than_its_parent() {
    use crate::load::{Stage, commands::Cmd};
    let mut v = kdelinux_dump();
    let subs = crate::json::parse(
        r#"[{"id": 256, "gen": 10, "path": "<FS_TREE>/@system", "uuid": "4b0e0000-0000-4000-8000-000000000256", "parent_uuid": null, "readonly": false},
            {"id": 257, "gen": 11, "path": "<FS_TREE>/@system/srv/a", "uuid": "4b0e0000-0000-4000-8000-000000000257", "parent_uuid": null, "readonly": false},
            {"id": 258, "gen": 12, "path": "<FS_TREE>/@system/srv", "uuid": "4b0e0000-0000-4000-8000-000000000258", "parent_uuid": null, "readonly": false},
            {"id": 259, "gen": 13, "path": "<FS_TREE>/@system/srv/a/b", "uuid": "4b0e0000-0000-4000-8000-000000000259", "parent_uuid": null, "readonly": false}]"#,
    )
    .unwrap();
    kdelinux_set(&mut v, &["storage", "btrfs", "0"], "subvolumes", subs);
    kdelinux_set(
        &mut v,
        &["storage", "btrfs", "0"],
        "qgroups",
        Value::Arr(vec![]),
    );
    let b = kdelinux_plan(&v, &[]);
    let f = b
        .stage(Stage::Format)
        .iter()
        .map(Cmd::shell)
        .collect::<String>();
    let top = format!("{RUN_DIR}/btrfs/b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf");
    let want = [
        format!("btrfs subvolume create {top}/@system\n"),
        format!("btrfs subvolume create {top}/.bko-holt-nested-257\n"),
        format!("btrfs subvolume create {top}/@system/srv\n"),
        format!("btrfs subvolume create {top}/.bko-holt-nested-257/b\n"),
        format!("mv -T {top}/.bko-holt-nested-257 {top}/@system/srv/a\n"),
    ];
    let at: Vec<usize> = want
        .iter()
        .map(|w| f.find(w.as_str()).unwrap_or_else(|| panic!("{w}: {f}")))
        .collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}: {f}");
    assert!(
        !f.contains(&format!("mkdir -p {top}/@system/srv/a\n")),
        "{f}"
    );
}

/// GF1 review: genkernel 3's leftovers are no kernel's image for the
/// generator either.  A Gentoo with a hand-built kernel and no initramfs,
/// no install.conf and initramfs-genkernel-* left in /boot: the generator
/// is none, not dracut (which would refuse it for want of an image).
#[test]
fn gentoo_genkernel_leftovers_make_no_generator() {
    let k = GENTOO_KV;
    let (v, b) = gentoo_plan(|t| {
        std::fs::remove_file(t.p("/usr/lib/kernel/install.conf")).unwrap();
        for f in [
            format!("/boot/initramfs-{k}.img"),
            format!("/boot/initramfs-{k}.img.old"),
        ] {
            std::fs::remove_file(t.p(&f)).unwrap();
        }
        std::fs::write(
            t.p("/var/db/pkg/sys-kernel/gentoo-kernel-bin-6.18.63/USE"),
            "abi_x86_64 amd64 elibc_glibc kernel_linux\n",
        )
        .unwrap();
        for f in ["kernel", "initramfs", "System.map"] {
            t.file(&format!("/boot/{f}-genkernel-x86_64-6.6.13-gentoo"), "g");
        }
    });
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "none");
    let ev = arr(&v, &["boot", "initramfs", "evidence"]);
    assert_eq!(ev[1].as_str(), Some("/boot has no initramfs-*"));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// GF1 review: a Gentoo dump without boot.initramfs.generator (one that
/// never recorded it) is refused for that, not with the "unknown"
/// message's claims about /boot, dracut and genkernel.
#[test]
fn gentoo_dump_without_generator_field() {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let (mut v, _) = gentoo_plan(|_| {});
    let Some(Value::Obj(kv)) = v.at_mut(&["boot", "initramfs"]) else {
        unreachable!()
    };
    kv.retain(|(key, _)| key != "generator");
    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "vda".into())],
            ..Mapping::default()
        },
    );
    assert_eq!(
        b.problems,
        vec![
            "Gentoo: the dump records no initramfs generator (no boot.initramfs.generator): bko-holt load can't tell whether the kernels have an initramfs or what made it, and remakes only dracut's (or none); dump the source again with this bko-holt"
        ]
    );
}

/// GF1 review: an unmounted vfat /boot in fstab is taken for an ESP only
/// on Gentoo (gentoo-systemd's layout); elsewhere (a BIOS machine's vfat
/// /boot, say) it isn't warned about.  /efi still is.
#[test]
fn unmounted_vfat_boot_warns_only_on_gentoo() {
    let t = gentoo_thinkpad();
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    std::fs::write(
        t.p("/proc/self/mountinfo"),
        mi.lines()
            .filter(|l| !l.contains(" /efi "))
            .map(|l| format!("{l}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", " /boot ")).unwrap();
    std::fs::remove_file(t.p("/etc/gentoo-release")).unwrap();
    let warned = |t: &Tree, at: &str| {
        arr(&run(t, true, FakeRunner::default()), &["warnings"])
            .iter()
            .filter_map(Value::as_str)
            .any(|w| w.starts_with(&format!("fstab mounts a vfat {at} ")))
    };
    assert!(!warned(&t, "/boot"));
    std::fs::write(t.p("/etc/fstab"), &fstab).unwrap();
    assert!(warned(&t, "/efi"));
}

/// A further disk for `zfs_root_tree`, NAME (sdX-like, devices 254:MINOR
/// and the next): one partition, type bf, holding the vdev label LABEL, or
/// nothing.
fn zfs_more_disk(t: &Tree, name: &str, minor: u32, label: Option<&str>) {
    let mut img = vec![0u8; 16 * MIB];
    mbr_entry(&mut img[..512], 0, 0, 0xbf, 2048, 16384);
    img[440..444].copy_from_slice(&minor.to_le_bytes());
    if let Some(l) = label {
        let cfg = crate::json::parse(l).unwrap();
        put(&mut img, 2048, &zfs::pack::vdev(16384 * 512, &cfg));
    }
    let part = format!("{name}1");
    t.disk(name, &format!("254:{minor}"), &img, 512).partition(
        name,
        &part,
        &format!("254:{}", minor + 1),
        1,
        2048,
        16384,
        &img,
    );
}

/// `zfs_root_tree`'s answer to CMD, with MORE after it.
fn zfs_answer_more(runner: &mut FakeRunner, cmd: &str, more: &str) {
    let key = runner
        .answers
        .keys()
        .find(|k| k.starts_with(cmd))
        .unwrap_or_else(|| panic!("no answer to {cmd}"))
        .clone();
    runner.answers.get_mut(&key).unwrap().push_str(more);
}

/// `zfs_root_tree`'s `zpool status -j`, its root's vdevs VDEVS and the
/// pool's other sections OTHER.
fn zfs_status(runner: FakeRunner, vdevs: &str, other: &str) -> FakeRunner {
    runner.with(
        "zpool status -j --json-int -P rpool",
        &format!(
            r#"{{"pools": {{"rpool": {{"name": "rpool", "state": "ONLINE",
               "vdevs": {{"rpool": {{"name": "rpool", "vdev_type": "root", "vdevs": {{{vdevs}}}}}}}{other}}}}}}}"#
        ),
    )
}

/// A leaf of `zpool status -j`'s tree.
fn zfs_leaf(dev: &str) -> String {
    format!(r#""/dev/{dev}": {{"name": "/dev/{dev}", "vdev_type": "disk", "path": "/dev/{dev}"}}"#)
}

/// The plan of the dump V with its disks mapped by PAIRS.
fn zfs_plan_onto(v: Value, pairs: &[(&str, &str)], extra: &[&str]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: pairs
                .iter()
                .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
                .collect(),
            ..Mapping::default()
        },
    )
}

/// Every command of every stage of B, as load would print it.
fn all_cmds(b: &crate::load::commands::Built) -> String {
    b.stages
        .iter()
        .flat_map(|(_, c)| c)
        .map(crate::load::commands::Cmd::shell)
        .collect()
}

/// A live rpool and, on a second disk, the exported rpool of an earlier
/// install, whose GUID (700) sorts before the live one's (777).  The
/// restored pool gets the live pool's GUID, and load still says that the
/// old one, which it doesn't make, wasn't imported (a WARNING note since
/// audit b3 zfs-3-stale: a refusal had no way through at load time).
#[test]
fn audit_zfs3_a_stale_pool_of_the_same_name() {
    let dump = |old: &str| {
        let (t, mut runner) = zfs_root_tree();
        zfs_more_disk(
            &t,
            "vdb",
            16,
            Some(&format!(
                r#"{{"version": 5000, "name": "{old}", "state": 1, "txg": 9, "pool_guid": 700, "top_guid": 2, "guid": 2,
                "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": 12}}}}"#
            )),
        );
        // `zpool get all` gives the imported pool's own GUID.
        zfs_answer_more(&mut runner, "zpool get ", "\nguid\t777\t-\n");
        run(&t, true, runner)
    };
    let pairs = [("vda", "sdq"), ("vdb", "sdr")];
    let said = |b: &crate::load::commands::Built, pool: &str| {
        b.problems.iter().chain(&b.notes).any(|p| {
            p.trim_start_matches("WARNING: ").starts_with(&format!(
                "ZFS pool {pool} has labels on disk but wasn't imported"
            ))
        })
    };
    // Control: under another name the old pool is refused.
    let b = zfs_plan_onto(dump("oldpool"), &pairs, &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("ZFS pool oldpool has labels on disk but wasn't imported")),
        "{:?}",
        b.problems
    );

    let v = dump("rpool");
    let labels: Vec<&str> = arr(&v, &["storage", "zfs", "pools_from_labels"])
        .iter()
        .map(|p| s(p, &["pool_guid"]))
        .collect();
    assert_eq!(labels, ["700", "777"]);
    assert_eq!(
        s(
            &v,
            &[
                "storage",
                "zfs",
                "tools",
                "imported_pools",
                "0",
                "properties",
                "guid"
            ]
        ),
        "777"
    );
    let b = zfs_plan_onto(v, &pairs, &[]);
    let cmds = all_cmds(&b);
    let reguid = cmds
        .lines()
        .find(|l| l.starts_with("zpool reguid "))
        .unwrap_or_else(|| panic!("no reguid in\n{cmds}"));
    let on_old_disk: Vec<&str> = cmds.lines().filter(|l| l.contains("/dev/sdr")).collect();
    assert_eq!(
        (reguid, said(&b, "rpool")),
        ("zpool reguid -g 777 rpool", true),
        "(the GUID set, the old pool said); problems {:?}; notes {:?}; on the old pool's disk {on_old_disk:#?}",
        b.problems,
        b.notes
    );
}

/// `zpool create tank mirror a b` then `zpool add -f tank c`: the single
/// disk isn't taken into the mirror by `zpool create`'s words, which give
/// every device after `mirror` to it.
#[test]
fn audit_zfs5_a_single_disk_beside_a_mirror() {
    let (t, runner) = zfs_root_tree();
    zfs_more_disk(&t, "vdb", 16, None);
    zfs_more_disk(&t, "vdc", 32, None);
    let mirror = format!(
        r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{}, {}}}}}, {}"#,
        zfs_leaf("vda3"),
        zfs_leaf("vdb1"),
        zfs_leaf("vdc1")
    );
    let v = run(&t, true, zfs_status(runner, &mirror, ""));
    let b = zfs_plan_onto(v, &[("vda", "sdq"), ("vdb", "sdr"), ("vdc", "sds")], &[]);
    let cmds = all_cmds(&b);
    let create = cmds
        .lines()
        .find(|l| l.starts_with("zpool create "))
        .unwrap_or_else(|| panic!("no zpool create in\n{cmds}"));
    // The vdev group each device of the command is in: the last mirror,
    // raidz or class word before it (none: a top-level disk).
    let mut group = None;
    let mut of = std::collections::BTreeMap::new();
    for w in create.split(' ') {
        if w == "mirror" || w.starts_with("raidz") || ["log", "cache", "spare"].contains(&w) {
            group = Some(w);
        } else if w.starts_with("/dev/") {
            of.insert(w, group);
        }
    }
    assert_eq!(of.get("/dev/sdq3"), Some(&Some("mirror")), "{create}");
    assert_eq!(of.get("/dev/sdr1"), Some(&Some("mirror")), "{create}");
    let added = cmds
        .lines()
        .any(|l| l.starts_with("zpool add ") && l.ends_with(" rpool /dev/sds1"));
    assert!(
        added || of.get("/dev/sds1") == Some(&None),
        "the single disk joins the mirror: {create}; problems {:?}",
        b.problems
    );
}

/// A pool with a hot spare and an L2ARC device.  Their labels hold a
/// version, a state, the device's GUID and its path, no pool name or GUID
/// (OpenZFS's `vdev_aux_label_generate`); they aren't a pool of their own,
/// and load makes them as the pool's spare and cache vdevs.
#[test]
fn audit_zfs6_a_hot_spare_and_an_l2arc() {
    let (t, runner) = zfs_root_tree();
    zfs_more_disk(
        &t,
        "vdb",
        16,
        Some(r#"{"version": 5000, "state": 3, "guid": 5001, "path": "/dev/vdb1"}"#),
    );
    zfs_more_disk(
        &t,
        "vdc",
        32,
        Some(r#"{"version": 5000, "state": 4, "guid": 5002, "ashift": 12, "path": "/dev/vdc1"}"#),
    );
    let other = format!(
        r#", "l2cache": {{{}}}, "spares": {{{}}}"#,
        zfs_leaf("vdc1"),
        zfs_leaf("vdb1")
    );
    let v = run(&t, true, zfs_status(runner, &zfs_leaf("vda3"), &other));
    let b = zfs_plan_onto(v, &[("vda", "sdq"), ("vdb", "sdr"), ("vdc", "sds")], &[]);
    let cmds = all_cmds(&b);
    let create = cmds
        .lines()
        .find(|l| l.starts_with("zpool create "))
        .unwrap_or_else(|| panic!("no zpool create in\n{cmds}"));
    assert!(
        create.ends_with(" rpool /dev/sdq3 cache /dev/sds1 spare /dev/sdr1"),
        "{create}"
    );
    let unimported: Vec<&String> = b
        .problems
        .iter()
        .filter(|p| p.contains("wasn't imported"))
        .collect();
    assert!(unimported.is_empty(), "{unimported:?}");
}

/// Datasets that aren't mounted when the dump is made have no backup
/// source, so they come back empty: an archive with canmount=noauto, and
/// one whose key (typed at a prompt) isn't loaded.  The dump or load says
/// so of each, as they do of such a boot environment.
#[test]
fn audit_zfs8_unmounted_datasets_are_said() {
    let (t, mut runner) = zfs_root_tree();
    zfs_answer_more(
        &mut runner,
        "zfs list ",
        "rpool/archive\tfilesystem\t5000000000\t2000\t5000000000\t/archive\tnoauto\tno\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\t-\n\
         rpool/private\tfilesystem\t5000000000\t2000\t5000000000\t/private\ton\tno\taes-256-gcm\trpool/private\tpassphrase\tprompt\tunavailable\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\t-\n",
    );
    zfs_answer_more(
        &mut runner,
        "zfs get ",
        "rpool/archive\tmountpoint\t/archive\tlocal\nrpool/archive\tcanmount\tnoauto\tlocal\n\
         rpool/private\tmountpoint\t/private\tlocal\nrpool/private\tkeylocation\tprompt\tlocal\n",
    );
    let v = run(&t, true, runner);
    let datasets = ["rpool/archive", "rpool/private"];
    // Neither is in the backup.
    for src in arr(&v, &["storage", "backup_sources"]) {
        assert!(
            !datasets.contains(&s(src, &["source"])),
            "{}",
            src.compact()
        );
    }
    let mut said: Vec<String> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let b = zfs_plan_onto(
        v,
        &[("vda", "vdb")],
        &["--key-file", "rpool/private=/root/private.key"],
    );
    let cmds = all_cmds(&b);
    said.extend(b.problems.iter().cloned());
    said.extend(b.notes.iter().cloned());
    for ds in datasets {
        // Load makes it.
        assert!(
            cmds.lines()
                .any(|l| l.starts_with("zfs create ") && l.ends_with(&format!(" {ds}"))),
            "{ds} isn't made:\n{cmds}"
        );
    }
    let unsaid: Vec<&str> = datasets
        .into_iter()
        .filter(|ds| !said.iter().any(|m| m.contains(ds)))
        .collect();
    assert!(
        unsaid.is_empty(),
        "made empty with no word from dump or load: {unsaid:?}; all they say: {said:#?}"
    );
}

/// zfs-3's other half: a stale same-named rpool whose GUID sorts after the
/// live one's is said too, with what to do, and the live pool's vdevs'
/// ashift (its property 0) comes from its own labels, not from the stale
/// pool's, whichever sorts first.  Audit b3 zfs-3-stale: it is a WARNING
/// note, not a refusal (origin/main restored such a machine and it booted;
/// a refusal had no way through at load time); nothing is made on the
/// stale pool's device, and status's close check doesn't want it made.
#[test]
fn zfs3_the_live_pools_labels_by_its_guid() {
    let dump = |old_guid: u64, old_ashift: u64| {
        let (t, mut runner) = zfs_root_tree();
        zfs_more_disk(
            &t,
            "vdb",
            16,
            Some(&format!(
                r#"{{"version": 5000, "name": "rpool", "state": 1, "txg": 9, "pool_guid": {old_guid}, "top_guid": 2, "guid": 2,
                "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": {old_ashift}}}}}"#
            )),
        );
        let key = runner
            .answers
            .keys()
            .find(|k| k.starts_with("zpool get "))
            .unwrap()
            .clone();
        let a = runner.answers.get_mut(&key).unwrap();
        assert!(a.contains("ashift\t12\tlocal"));
        *a = a.replace("ashift\t12\tlocal", "ashift\t0\tdefault") + "\nguid\t777\t-\n";
        run(&t, true, runner)
    };
    let pairs = [("vda", "sdq"), ("vdb", "sdr")];
    let refused = |b: &crate::load::commands::Built| {
        // (The fake tree has problems of its own: its /boot and initramfs.)
        assert!(
            !b.problems.iter().any(|p| p.contains("wasn't imported")),
            "{:?}",
            b.problems
        );
        assert_eq!(b.zfs_set_aside, ["vdb1"]);
        b.notes
            .iter()
            .find(|p| {
                p.starts_with("WARNING: ZFS pool rpool has labels on disk but wasn't imported")
            })
            .cloned()
    };
    // The stale pool's GUID after the live one's.
    let b = zfs_plan_onto(dump(900, 9), &pairs, &[]);
    let p = refused(&b).unwrap_or_else(|| panic!("{:?}", b.notes));
    assert!(
        p.contains("isn't the imported rpool (GUID 777) but another pool of that name (GUID 900, on vdb1)")
            && p.contains("nothing is made on vdb1")
            && p.contains("zpool labelclear")
            && p.contains("--exclude-disk"),
        "{p}"
    );
    let cmds = all_cmds(&b);
    assert!(cmds.lines().any(|l| l == "zpool reguid -g 777 rpool"), "{cmds}");
    assert!(
        !cmds.lines().any(|l| l.starts_with("zpool ") && l.contains("/dev/sdr1")),
        "{cmds}"
    );
    // ... and before it, with another ashift than the live pool's 12.
    let b = zfs_plan_onto(dump(700, 9), &pairs, &[]);
    assert!(refused(&b).is_some(), "{:?}", b.notes);
    let cmds = all_cmds(&b);
    assert!(cmds.contains("echo 12 > /sys/module/zfs/parameters/zfs_vdev_min_auto_ashift"), "{cmds}");
    assert!(cmds.lines().any(|l| l == "zpool reguid -g 777 rpool"), "{cmds}");
}

/// `zfs_root_tree` with, on vdb1, an exported pool named rpool (GUID 900,
/// not the imported rpool's 777), or (STALE false) vdb1 empty; dumped.
fn zfs_stale_dump(stale: bool) -> (Tree, Value) {
    let (t, mut runner) = zfs_root_tree();
    zfs_more_disk(
        &t,
        "vdb",
        16,
        stale.then_some(
            r#"{"version": 5000, "name": "rpool", "state": 1, "txg": 9, "pool_guid": 900, "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": 9}}"#,
        ),
    );
    zfs_answer_more(&mut runner, "zpool get ", "\nguid\t777\t-\n");
    let v = run(&t, true, runner);
    (t, v)
}

/// A rescue system whose vdc holds the source's vda as found and vdd
/// VDB (vdb's image as found, or another).
fn zfs_stale_rescue(src: &Tree, name: &str, vdb: &[u8]) -> Tree {
    let t = Tree::new(name);
    let vda = std::fs::read(src.p("/dev/vda")).unwrap();
    t.disk("vdc", "253:32", &vda, 512)
        .partition("vdc", "vdc1", "253:33", 1, 2048, 8192, &vda)
        .partition("vdc", "vdc2", "253:34", 2, 10240, 4096, &vda)
        .partition("vdc", "vdc3", "253:35", 3, 14336, 116_736, &vda)
        .disk("vdd", "253:48", vdb, 512)
        .partition("vdd", "vdd1", "253:49", 1, 2048, 16384, vdb)
        .file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    t
}

/// The plan of V on rescue system T (vda onto vdc, vdb onto vdd, both
/// named with --erase), with EXTRA: its problems and notes.
fn zfs_stale_plan(
    v: &Value,
    t: &Tree,
    extra: &[&str],
) -> (Vec<crate::load::codes::Problem>, Vec<String>) {
    use crate::load::{Parsed, layout::Layout};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a: Vec<String> = [
        "/run/x/l.json",
        "--map",
        "vda=vdc",
        "--map",
        "vdb=vdd",
        "--erase",
        "/dev/vdc",
        "--erase",
        "/dev/vdd",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let p = crate::load::plan::check(&l, &o, &sys);
    let notes = p.notes.0.iter().map(|n| n.text.clone()).collect();
    (p.problems.0, notes)
}

/// Audit list A entry 6 (A14 in place, FIXES Batch 3 concern 2): the
/// stale same-named pool's device restored in place with --erase, its
/// label on the target right now, is refused (`zfs_stale_pool`, exit 4,
/// nothing written): the partition stage would zero its labels, and no
/// backup has it.  Both GUIDs, the device and the ways on are named;
/// `--accept-empty vdb1` lets it be erased.  Not refused: a blank target
/// for it (the WARNING note alone, as before), a run that wipes nothing,
/// a dump with no stale pool.  The dump itself warns, naming it.
#[test]
fn a14_in_place_a_stale_same_named_pool_is_not_erased_unasked() {
    use crate::load::codes::ProblemCode;
    let (src, v) = zfs_stale_dump(true);
    let vdb = std::fs::read(src.p("/dev/vdb")).unwrap();
    let stale = |p: &[crate::load::codes::Problem]| -> Vec<crate::load::codes::Problem> {
        p.iter()
            .filter(|x| x.code == ProblemCode::ZfsStalePool)
            .cloned()
            .collect()
    };
    let warned = |n: &[String]| {
        n.iter().any(|x| {
            x.starts_with("WARNING: ZFS pool rpool has labels on disk but wasn't imported")
        })
    };

    // In place: refused.
    let t = zfs_stale_rescue(&src, "rescue-a14-inplace", &vdb);
    let (p, notes) = zfs_stale_plan(&v, &t, &[]);
    let s = stale(&p);
    assert_eq!(s.len(), 1, "{p:?}");
    let f = |k: &str| s[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("target"), f("pool"), f("guid"), f("live_guid")),
        (
            Some("vdb1".into()),
            Some("vdd".into()),
            Some("rpool".into()),
            Some("900".into()),
            Some("777".into())
        )
    );
    for w in [
        "vdb1: the exported ZFS pool rpool (GUID 900) is on /dev/vdd1 right now",
        "not the imported rpool (GUID 777)",
        "no backup has it",
        "erase it",
        "zpool import",
        "--accept-empty vdb1",
    ] {
        assert!(s[0].text.contains(w), "{w:?}: {}", s[0].text);
    }
    assert!(warned(&notes), "{notes:?}");
    // The way through: named, it is erased as before; nothing else refused.
    let (p, notes) = zfs_stale_plan(&v, &t, &["--accept-empty", "vdb1"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    assert!(
        !p.iter().any(|x| x.text.contains("--accept-empty vdb1")),
        "{p:?}"
    );
    assert!(warned(&notes), "{notes:?}");
    // A run that wipes nothing.
    let (p, _) = zfs_stale_plan(&v, &t, &["--only", "mount"]);
    assert!(stale(&p).is_empty(), "{p:?}");

    // Neighbours: a blank target for vdb (new disks): the WARNING note
    // alone, as before.
    let t = zfs_stale_rescue(&src, "rescue-a14-blank", &vec![0u8; 16 * MIB]);
    let (p, notes) = zfs_stale_plan(&v, &t, &[]);
    assert!(stale(&p).is_empty(), "{p:?}");
    assert!(warned(&notes), "{notes:?}");
    // ... and the in-place problems are the blank one's plus this one.
    let inplace = zfs_stale_rescue(&src, "rescue-a14-inplace2", &vdb);
    let (pi, _) = zfs_stale_plan(&v, &inplace, &[]);
    let others = |p: &[crate::load::codes::Problem]| -> Vec<String> {
        p.iter()
            .filter(|x| x.code != ProblemCode::ZfsStalePool)
            .map(|x| x.text.clone())
            .collect()
    };
    assert_eq!(others(&pi), others(&p));

    // No stale pool: nothing said, in place or not.
    let (src0, v0) = zfs_stale_dump(false);
    let vdb0 = std::fs::read(src0.p("/dev/vdb")).unwrap();
    let t = zfs_stale_rescue(&src0, "rescue-a14-none", &vdb0);
    let (p, notes) = zfs_stale_plan(&v0, &t, &[]);
    assert!(stale(&p).is_empty(), "{p:?}");
    assert!(!warned(&notes), "{notes:?}");
    assert!(
        !arr(&v0, &["warnings"])
            .iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("rpool")),
        "{:?}",
        v0.get("warnings")
    );
    // --accept-empty vdb1 then names nothing.
    let (p, _) = zfs_stale_plan(&v0, &t, &["--accept-empty", "vdb1"]);
    assert!(
        p.iter().any(|x| x.text.starts_with("--accept-empty vdb1: not")),
        "{p:?}"
    );

    // The dump warns at backup time, naming the stale pool, its GUID,
    // its device and the live pool's GUID.
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|w| w.contains("GUID 900"))
        .collect();
    assert_eq!(w.len(), 1, "{:?}", v.get("warnings"));
    for x in ["exported ZFS pool rpool", "on vdb1", "GUID 777", "isn't in the backup"] {
        assert!(w[0].contains(x), "{x:?}: {}", w[0]);
    }
}

/// What a probe of IMG finds first, as the dump writes a device's content.
fn probed(img: &[u8]) -> Value {
    crate::probe::probe_all(&crate::bytes::MemSource(img.to_vec()))
        .first()
        .unwrap_or_else(|| panic!("nothing probed"))
        .to_json()
}

/// `zfs_stale_dump(true)`'s V with the stale pool moved off vdb1 into a
/// stack on it (review-today P-5): vdb1's content BASE, and STACK, each a
/// (name, md array or not, its dm target, its slaves) from the bottom up,
/// the last one holding the stale pool's label (GUID 900).
fn stale_stacked(v: &Value, base: &Value, stack: &[(&str, bool, &str, &[&str])]) -> Value {
    let mut v = v.clone();
    let parts = v
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .find(|d| d.get_str("name") == Some("vdb"))
        .and_then(|d| d.get_mut("partitions"))
        .and_then(Value::as_array_mut)
        .unwrap();
    let p = parts
        .iter_mut()
        .find(|p| p.get_str("name") == Some("vdb1"))
        .unwrap();
    let pool = p.get("content").unwrap().clone();
    assert_eq!(pool.get_str("type"), Some("zfs_member"));
    p.put("content", base.clone());
    let top = stack.last().unwrap().0;
    for (i, (name, md, target, slaves)) in stack.iter().enumerate() {
        let slaves: Vec<Value> = slaves.iter().map(|s| Value::from(*s)).collect();
        let mut e = crate::json::parse(&format!(
            r#"{{"name": "{name}", "path": "/dev/{name}", "kind": "{}", "size_bytes": 7340032, "holders": [], "partition_table": null, "partitions": []}}"#,
            if *md { "md" } else { "dm" }
        ))
        .unwrap();
        e.put("slaves", slaves.clone());
        if *md {
            let members: Vec<Value> = slaves
                .iter()
                .enumerate()
                .map(|(n, s)| {
                    crate::json::Obj::new()
                        .set("device", s.clone())
                        .set("slot", n.to_string())
                        .set("state", "in_sync")
                        .build()
                })
                .collect();
            e.put(
                "md",
                crate::json::Obj::new()
                    .set("level", "raid1")
                    .set("raid_disks", 1)
                    .set("metadata_version", "1.2")
                    .set("members", members)
                    .build(),
            );
        } else {
            e.put(
                "dm",
                crate::json::Obj::new()
                    .set("dm_name", format!("old{i}"))
                    .set("target", *target)
                    .build(),
            );
        }
        if *name == top {
            e.put("content", pool.clone());
        } else {
            e.put("content", Value::Null);
        }
        let sect = if *md { "md_arrays" } else { "dm_devices" };
        if v.at(&["storage", sect]).and_then(Value::as_array).is_none() {
            v.get_mut("storage").unwrap().put(sect, Vec::<Value>::new());
        }
        v.at_mut(&["storage", sect])
            .and_then(Value::as_array_mut)
            .unwrap()
            .push(e);
    }
    for l in v
        .at_mut(&["storage", "zfs", "pools_from_labels"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .filter(|l| l.get_str("pool_guid") == Some("900"))
    {
        l.put("member_devices", vec![Value::from(top)]);
    }
    v
}

/// Review-today P-5 (LA6's `zfs_stale_pool` saw a stale pool only on a
/// disk or partition): the stale same-named pool is on LUKS or md on vdb1,
/// restored in place with --erase.  Refused (exit 4, nothing written) where
/// the target holds right now the container whose wipe erases the pool:
/// a LUKS container load formats anew (also under LVM), an md array whose
/// labels the partition stage zeroes on its members.  The problem names
/// the device, the container and where it is (`container`,
/// `container_at`); `--accept-empty DEV` goes on.  Not refused: another
/// LUKS UUID or another md creation time there (not that container), a
/// blank target, a run that wipes nothing, a LUKS2 header the dump kept, an
/// md array whose data begins past the stage's 4 MiB (its front labels
/// stay), an LV on a plain PV (vgcfgrestore puts it back where it was).
#[test]
fn p5_in_place_a_stale_pool_on_luks_or_md_is_not_erased_unasked() {
    use crate::load::codes::{Problem, ProblemCode};
    let (src, v) = zfs_stale_dump(true);
    let stale = |p: &[Problem]| -> Vec<Problem> {
        p.iter()
            .filter(|x| x.code == ProblemCode::ZfsStalePool)
            .cloned()
            .collect()
    };
    // vdd: the 16 MiB disk, vdd1 at sector 2048 holding IMG.
    let rescue = |name: &str, img: Option<&[u8]>| {
        let mut vdd = vec![0u8; 16 * MIB];
        let vdb = std::fs::read(src.p("/dev/vdb")).unwrap();
        vdd[..512].copy_from_slice(&vdb[..512]);
        if let Some(i) = img {
            put(&mut vdd, 2048, i);
        }
        zfs_stale_rescue(&src, name, &vdd)
    };
    const LUKS_U: &str = "5ca1ab1e-0000-4000-8000-0000000000aa";
    let luks_img = luks::sample::luks2(LUKS_U, "old");
    let luks_base = probed(&luks_img);
    assert_eq!(luks_base.get_str("type"), Some("crypto_LUKS"));
    let on_luks: &[(&str, bool, &str, &[&str])] = &[("dm-9", false, "crypt", &["vdb1"])];

    // LUKS in place: refused, naming the container.
    let vl = stale_stacked(&v, &luks_base, on_luks);
    let t = rescue("rescue-p5-luks", Some(&luks_img));
    let (p, _) = zfs_stale_plan(&vl, &t, &[]);
    let s = stale(&p);
    assert_eq!(s.len(), 1, "{p:?}");
    let f = |k: &str| s[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("target"), f("pool"), f("guid"), f("live_guid")),
        (
            Some("dm-9".into()),
            Some("vdd".into()),
            Some("rpool".into()),
            Some("900".into()),
            Some("777".into())
        )
    );
    assert_eq!(
        (f("container"), f("container_at")),
        (Some("crypto_LUKS".into()), Some("vdd1".into()))
    );
    for w in [
        "dm-9: the exported ZFS pool rpool (GUID 900) is on dm-9, over the LUKS container vdb1",
        &format!("(UUID {LUKS_U}), which is on /dev/vdd1 right now"),
        "not the imported rpool (GUID 777)",
        "no backup has it",
        "the partition stage wipes /dev/vdd, and with it that LUKS container",
        "zpool import 900 NEWNAME",
        "--accept-empty dm-9",
    ] {
        assert!(s[0].text.contains(w), "{w:?}: {}", s[0].text);
    }
    // The way through, and a run that wipes nothing.
    let (p, _) = zfs_stale_plan(&vl, &t, &["--accept-empty", "dm-9"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    assert!(
        !p.iter().any(|x| x.text.starts_with("--accept-empty dm-9")),
        "{p:?}"
    );
    let (p, _) = zfs_stale_plan(&vl, &t, &["--only", "mount"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    // Neighbours: another LUKS container there, a blank target.
    let other = luks::sample::luks2("5ca1ab1e-0000-4000-8000-0000000000bb", "old");
    let t2 = rescue("rescue-p5-luks-other", Some(&other));
    assert!(stale(&zfs_stale_plan(&vl, &t2, &[]).0).is_empty());
    let t3 = rescue("rescue-p5-luks-blank", None);
    let (pb, _) = zfs_stale_plan(&vl, &t3, &[]);
    assert!(stale(&pb).is_empty(), "{pb:?}");
    // ... and the in-place problems are the blank one's plus this one.
    let others = |p: &[Problem]| -> Vec<String> {
        p.iter()
            .filter(|x| x.code != ProblemCode::ZfsStalePool)
            .map(|x| x.text.clone())
            .collect()
    };
    assert_eq!(others(&zfs_stale_plan(&vl, &t, &[]).0), others(&pb));
    // A header the dump kept: luksHeaderRestore keeps the volume key.
    let mut kept = vl.clone();
    kept.get_mut("storage").unwrap().put(
        "luks_headers",
        vec![
            crate::json::Obj::new()
                .set("device", "vdb1")
                .set("file", "vdb1.luks")
                .build(),
        ],
    );
    assert!(stale(&zfs_stale_plan(&kept, &t, &[]).0).is_empty());

    // LVM on LUKS: the LUKS container under it.
    let lvm_on_luks: &[(&str, bool, &str, &[&str])] = &[
        ("dm-8", false, "crypt", &["vdb1"]),
        ("dm-9", false, "lvm", &["dm-8"]),
    ];
    let vll = stale_stacked(&v, &luks_base, lvm_on_luks);
    let s = stale(&zfs_stale_plan(&vll, &t, &[]).0);
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!(s[0].str_field("dev"), Some("dm-9"));
    assert_eq!(s[0].str_field("container"), Some("crypto_LUKS"));
    // An LV on a plain PV: put back where it was, not refused.
    let pv = crate::json::parse(
        r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-0000aa", "label": null, "version": "LVM2 001"}"#,
    )
    .unwrap();
    let on_pv: &[(&str, bool, &str, &[&str])] = &[("dm-9", false, "lvm", &["vdb1"])];
    assert!(stale(&zfs_stale_plan(&stale_stacked(&v, &pv, on_pv), &t, &[]).0).is_empty());

    // md in place, its data 1 MiB into the member: refused.
    let md_img = md::sample::v1(8 * MIB, 4096, "old:9", 1, 0, 0);
    let md_base = |off: u64, created: Option<u64>| {
        let mut c = probed(&md_img);
        assert_eq!(c.get_str("type"), Some("linux_raid_member"));
        c.put("data_offset_bytes", off);
        c.put("component_size_bytes", 8 * MIB as u64 - off - 65536);
        if let Some(n) = created {
            c.put("creation_time", n);
        }
        c
    };
    let on_md: &[(&str, bool, &str, &[&str])] = &[("md9", true, "", &["vdb1"])];
    let tm = rescue("rescue-p5-md", Some(&md_img));
    let vm = stale_stacked(&v, &md_base(1 << 20, None), on_md);
    let s = stale(&zfs_stale_plan(&vm, &tm, &[]).0);
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!(
        (
            s[0].str_field("dev"),
            s[0].str_field("container"),
            s[0].str_field("container_at")
        ),
        (Some("md9"), Some("linux_raid_member"), Some("vdd1"))
    );
    assert!(
        s[0].text.contains("over the md array member vdb1")
            && s[0].text.contains("--accept-empty md9"),
        "{}",
        s[0].text
    );
    let (p, _) = zfs_stale_plan(&vm, &tm, &["--accept-empty", "md9"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    // Neighbours: its data 5 MiB in (the front labels stay); another
    // array's member (made at another time) there.
    let vm5 = stale_stacked(&v, &md_base(5 << 20, None), on_md);
    assert!(stale(&zfs_stale_plan(&vm5, &tm, &[]).0).is_empty());
    let here = probed(&md_img).get("creation_time").and_then(Value::as_u64);
    let vmt = stale_stacked(&v, &md_base(1 << 20, Some(here.unwrap_or(0) + 1)), on_md);
    assert!(stale(&zfs_stale_plan(&vmt, &tm, &[]).0).is_empty());

    // The pool on a partition of the array (ZFS partitions an md device it
    // is given whole: md9p1; the VM check's case): load makes no partitions
    // inside an md array, and the array's table goes with its front.
    let on_part = |v: &Value| {
        let mut v = v.clone();
        let a = v
            .at_mut(&["storage", "md_arrays"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .iter_mut()
            .find(|a| a.get_str("name") == Some("md9"))
            .unwrap();
        let pool = a.get("content").unwrap().clone();
        a.put("content", Value::Null);
        let mut part = crate::json::parse(
            r#"{"name": "md9p1", "path": "/dev/md9p1", "number": 1, "start_lba": 2048, "size_bytes": 4194304}"#,
        )
        .unwrap();
        part.put("content", pool);
        a.put("partitions", vec![part]);
        for l in v
            .at_mut(&["storage", "zfs", "pools_from_labels"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .iter_mut()
            .filter(|l| l.get_str("pool_guid") == Some("900"))
        {
            l.put("member_devices", vec![Value::from("md9p1")]);
        }
        v
    };
    let vp = on_part(&vm);
    let s = stale(&zfs_stale_plan(&vp, &tm, &[]).0);
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!(
        (
            s[0].str_field("dev"),
            s[0].str_field("container"),
            s[0].str_field("container_at")
        ),
        (Some("md9p1"), Some("linux_raid_member"), Some("vdd1"))
    );
    assert!(s[0].text.contains("--accept-empty md9p1"), "{}", s[0].text);
    let (p, _) = zfs_stale_plan(&vp, &tm, &["--accept-empty", "md9p1"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    // Its data 5 MiB in: the array's table stays, and the partition.
    assert!(stale(&zfs_stale_plan(&on_part(&vm5), &tm, &[]).0).is_empty());
}

/// zfs-6's other half: a hot spare's label on a device no imported pool
/// has as its spare (`zpool remove` leaves it) isn't refused either; it is
/// said, and nothing is made there.
#[test]
fn zfs6_a_spare_label_of_no_pool_is_said() {
    let (t, runner) = zfs_root_tree();
    zfs_more_disk(
        &t,
        "vdb",
        16,
        Some(r#"{"version": 5000, "state": 3, "guid": 5001, "path": "/dev/vdb1"}"#),
    );
    let v = run(&t, true, runner);
    let b = zfs_plan_onto(v, &[("vda", "sdq"), ("vdb", "sdr")], &[]);
    assert!(
        !b.problems.iter().any(|p| p.contains("wasn't imported")),
        "{:?}",
        b.problems
    );
    assert!(
        b.notes.iter().any(|n| n
            == "vdb1: a ZFS hot spare's or cache device's label, of no pool the dump has imported: nothing is made there"),
        "{:?}",
        b.notes
    );
    let create = all_cmds(&b);
    let create = create.lines().find(|l| l.starts_with("zpool create ")).unwrap();
    assert!(create.ends_with(" rpool /dev/sdq3"), "{create}");
}

/// zfs-8's controls: an unmounted dataset of 1 MiB or less (an empty
/// container) isn't said, nor is one the dump lists a backup source for,
/// nor anything in a dump that lists no backup sources (an older one).
#[test]
fn zfs8_only_unbacked_unmounted_data_is_said() {
    let (t, mut runner) = zfs_root_tree();
    zfs_answer_more(
        &mut runner,
        "zfs list ",
        "rpool/empty\tfilesystem\t98304\t2000\t98304\t/empty\tnoauto\tno\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\t-\n\
         rpool/archive\tfilesystem\t5000000000\t2000\t5000000000\t/archive\tnoauto\tno\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\t-\n",
    );
    let v = run(&t, true, runner);
    let said = |v: &Value| {
        let b = zfs_plan_onto(v.clone(), &[("vda", "vdb")], &[]);
        b.notes
            .iter()
            .filter(|n| n.starts_with("ZFS datasets that weren't mounted"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let notes = said(&v);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("rpool/archive (4.7 GiB)") && !notes[0].contains("rpool/empty"), "{notes:?}");
    // A source for it (a BE's, say): unsaid.
    let mut with = v.clone();
    with.at_mut(&["storage", "backup_sources"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .push(crate::json::parse(r#"{"path": "/archive", "fstype": "zfs", "source": "rpool/archive"}"#).unwrap());
    assert!(said(&with).is_empty(), "{:?}", said(&with));
    // No backup sources in the dump: unsaid.
    let mut old = v;
    if let Some(Value::Obj(st)) = old.at_mut(&["storage"]) {
        st.retain(|(k, _)| k != "backup_sources");
    }
    assert!(said(&old).is_empty(), "{:?}", said(&old));
}

/// Audit 2026-12-14, r2fields-3: `zfs get all` leaves out userquota@,
/// groupquota@ and projectquota@ (zfsprops(7)), and a delegation (`zfs
/// allow`) is no property at all, so dump has to ask for each by itself.
#[test]
#[ignore = "r2fields-3: ZFS user/group quotas and delegations are not dumped"]
fn audit_r2fields3_zfs_space_quotas_and_delegations_are_asked_for() {
    let (t, runner) = zfs_root_tree();
    let calls = std::rc::Rc::clone(&runner.calls);
    let v = run(&t, true, runner);
    // Control: the zfs tools answered, and the datasets were read.
    let tools = v.at(&["storage", "zfs", "tools"]).unwrap();
    assert_eq!(s(tools, &["datasets", "0", "name"]), "rpool");
    let calls = calls.borrow();
    let ran = |p: &str| calls.iter().any(|c| c.starts_with(p));
    let got = |p: &str| {
        calls
            .iter()
            .any(|c| c.starts_with("zfs get ") && c.contains(p))
    };
    let mut never = Vec::new();
    if !(ran("zfs userspace ") || got("userquota@")) {
        never.push("per-user quotas");
    }
    let all_types = calls
        .iter()
        .any(|c| c.starts_with("zfs userspace ") && c.contains(" -t "));
    if !(ran("zfs groupspace ") || all_types || got("groupquota@")) {
        never.push("per-group quotas");
    }
    if !(ran("zfs projectspace ") || got("projectquota@")) {
        never.push("per-project quotas");
    }
    if !ran("zfs allow ") {
        never.push("delegations (zfs allow)");
    }
    let zfs: Vec<&String> = calls.iter().filter(|c| c.starts_with("zfs ")).collect();
    assert!(
        never.is_empty(),
        "dump never asks for {never:?}; it ran {zfs:#?}"
    );
}
