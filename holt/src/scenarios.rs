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

mod mageia;
mod pclinuxos;
mod rawvol;
mod steamos;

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
            "thin snapshot vos-root/root-b (of root-a) holds btrfs, which the dump didn't take as a raw volume (it was mounted, or the dump is older than raw volumes): bko-holt load gives a thin snapshot its content only from a raw image"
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
    let close: String = b
        .stage(Stage::Close)
        .iter()
        .map(commands::Cmd::shell)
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
/// mounts dump makes of the init LV and vos-b.
fn vanilla_runner() -> FakeRunner {
    let mut r = FakeRunner::default();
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
    }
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
    assert!(arr(&v, &["warnings"]).is_empty());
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
    for (cat, pf, use_) in [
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
    ] {
        let d = format!("/var/db/pkg/{cat}/{pf}");
        t.file(&format!("{d}/PF"), format!("{pf}\n"))
            .file(&format!("{d}/CATEGORY"), format!("{cat}\n"))
            .file(&format!("{d}/CHOST"), "x86_64-pc-linux-gnu\n")
            .file(&format!("{d}/USE"), format!("{use_}\n"));
    }
    // A merge under way isn't installed.
    t.file(
        "/var/db/pkg/sys-kernel/-MERGING-gentoo-kernel-bin-6.18.64/PF",
        "gentoo-kernel-bin-6.18.64\n",
    );
    t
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
    // With the restored image's modules and resume (DRACUT_ONE_IMAGE).
    let dracut = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {} sh {k} /boot/initramfs-{k}.img\n",
            crate::load::shell_quote(commands::DRACUT_ONE_IMAGE)
        ))
        .expect(&bt);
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
    assert!(with(&["boot", "initramfs", "generator"], "ugrd".into())[0].contains("ugrd's"));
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
    assert!(p.len() == 1 && p[0].contains("says layout=bls; bko-holt load supports only installkernel's grub and compat layouts"), "{p:?}");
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
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Gentoo: no initramfs generator")),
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
            crate::load::shell_quote(crate::load::commands::DRACUT_ONE_IMAGE)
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
    std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", " /mnt/stick ")).unwrap();
    assert!(arr(&run(&t, true, FakeRunner::default()), &["warnings"]).is_empty());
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
                .find("cryptsetup open /dev/vdb3 cryptdata\n")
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
    let add = bt.find(&format!("# cryptdata: the restored key file /crypto_keyfile.bin\ncryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin\ncryptsetup luksRemoveKey /dev/vdb3 {RUN_DIR}/keys/cryptdata\n")).expect(&bt);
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
                .contains("cryptsetup open --key-file=/root/disk-passphrase /dev/vdb3 cryptdata\n"),
        "{asm}"
    );
    let add = bt
        .find(
            "# cryptdata: the restored key file /crypto_keyfile.bin, a keyslot beside --key-file's, unless it opens /dev/vdb3 already\n\
             sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb3 2>/dev/null || cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin'\n",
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
    assert!(bt.contains(&format!("cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 /mnt/bko-target/etc/keys/root.key\n")), "{bt}");
    let (_, bt) = plan(
        "/etc/keys/root.key",
        "luks,keyfile-offset=512,keyfile-size=4096",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    assert!(
        bt.contains("sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/etc/keys/root.key --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 2>/dev/null || cryptsetup luksAddKey --key-file=/root/disk-passphrase --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 /mnt/bko-target/etc/keys/root.key'\n"),
        "{bt}"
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
    let add = bt.find(&format!("# cryptdata: the restored key file /crypto_keyfile.bin\ncryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin\ncryptsetup luksRemoveKey /dev/vdb3 {RUN_DIR}/keys/cryptdata\n")).expect(&bt);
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
             sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb3 2>/dev/null || cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin'\n",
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
    let add = bt.find(&format!("cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptdata --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 /mnt/bko-target/etc/keys/root.key\ncryptsetup luksRemoveKey /dev/vdb3 {RUN_DIR}/keys/cryptdata\n")).expect(&bt);
    ordered(&bt, add);
    let (_, bt) = plan(
        "/etc/keys/root.key",
        "luks,keyfile-offset=512,keyfile-size=4096",
        &["--key-file", "cryptdata=/root/disk-passphrase"],
    );
    let add = bt.find("sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/etc/keys/root.key --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 2>/dev/null || cryptsetup luksAddKey --key-file=/root/disk-passphrase --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb3 /mnt/bko-target/etc/keys/root.key'\n").expect(&bt);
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
        "cryptsetup luksAddKey --key-file={tmp} /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin\ncryptsetup luksRemoveKey /dev/vdb3 {tmp}\n"
    );
    // A container GRUB reads: the same, or, with the temporary key gone
    // (a reboot cleared RUN_DIR), the passphrase asked for instead.
    let fallback = |tmp: &str, dev: &str, file: &str| {
        format!(
            "if [ -e {tmp} ]; then cryptsetup luksAddKey --key-file={tmp} {dev} /mnt/bko-target{file} && cryptsetup luksRemoveKey {dev} {tmp}; else cryptsetup luksAddKey {dev} /mnt/bko-target{file}; fi"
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
        assert!(bt.contains("|| cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb3 /mnt/bko-target/crypto_keyfile.bin'\n"), "{bt}");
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

/// A Slackware plan of `t`, its disk `from` going to `to`, with load's `args`.
fn slackware_plan_from(
    t: &Tree,
    from: &str,
    to: &str,
    args: &[&str],
) -> (Value, crate::load::commands::Built) {
    let v = run(t, true, FakeRunner::default());
    (v.clone(), slackware_plan_of(v, from, to, args))
}

/// A Slackware plan of the dump `v`, as `slackware_plan_from`'s.
fn slackware_plan_of(
    v: Value,
    from: &str,
    to: &str,
    args: &[&str],
) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![(from.into(), to.into())],
            ..Mapping::default()
        },
    )
}

/// `v`'s storage.KEY array with FROM replaced by TO in its JSON (once).
fn storage_edit(v: &mut Value, key: &str, from: &str, to: &str) {
    let text = v.at(&["storage", key]).unwrap().compact();
    assert_eq!(text.matches(from).count(), 1, "{from} in {text}");
    set_at(
        v,
        &["storage", key],
        crate::json::parse(&text.replace(from, to)).unwrap(),
    );
}

/// The -current Thinkpad read back: os-release's codename, the kernel by
/// its version with its flavor from vmlinuz-generic, geninitrd's image and
/// links, ELILO's copies of /boot's kernel and image.  load remakes the
/// image as geninitrd's setup.01.mkinitrd would (no mkinitrd.conf: the
/// command generator's command, run), copies it over both ESP copies,
/// installs nothing, and makes the NVRAM entries again (the source's
/// Slackware entry among them, so not a second one).
#[test]
fn slackware_current_thinkpad() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = slackware_plan_from(&slackware_current(), "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["os", "id"]), "slackware");
    assert_eq!(s(&v, &["os", "version_id"]), "16.0");
    assert_eq!(s(&v, &["os", "version_codename"]), "current");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "elilo");
    let sl = v.at(&["boot", "slackware"]).unwrap();
    assert_eq!(s(sl, &["version"]), "Slackware 15.0+");
    assert_eq!(s(sl, &["init"]), "slackware-rc");
    assert_eq!(arr(sl, &["kernels"]).len(), 1, "{sl:?}");
    assert_eq!(
        (
            s(sl, &["kernels", "0", "file"]),
            s(sl, &["kernels", "0", "flavor"]),
            s(sl, &["kernels", "0", "version"])
        ),
        ("vmlinuz-7.3.5", "generic", "7.3.5")
    );
    assert_eq!(
        sl.at(&["kernels", "0", "modules_installed"]),
        Some(&Value::Bool(true))
    );
    let ini = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(ini, &["generator"]), "geninitrd");
    assert!(ini.at(&["mkinitrd"]).is_none());
    let ev: Vec<&str> = arr(ini, &["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for want in [
        "EFI/Slackware/elilo.conf has initrd=initrd.gz",
        "/usr/sbin/geninitrd exists",
        "/etc/default/geninitrd says GENERATOR=mkinitrd",
        "no /etc/mkinitrd.conf, so /var/lib/pkgtools/setup/setup.01.mkinitrd runs /usr/share/mkinitrd/mkinitrd_command_generator.sh's command",
        "/boot/initrd-7.3.5.img is geninitrd's image for kernel 7.3.5",
        "/boot/initrd.gz -> initrd-7.3.5.img",
    ] {
        assert!(ev.contains(&want), "{want}: {ev:?}");
    }
    let g = ini.at(&["geninitrd"]).unwrap();
    assert_eq!(s(g, &["default"]), "/etc/default/geninitrd");
    assert_eq!(s(g, &["kernel"]), "/boot/vmlinuz-generic");
    assert_eq!(s(g, &["generator"]), "mkinitrd");
    assert_eq!(s(g, &["runs"]), "mkinitrd_command_generator.sh");
    assert_eq!(s(g, &["dracut_opts"]), "--force --hostonly --verbose");
    assert!(
        g.at(&["conf"]).unwrap().is_null()
            && g.at(&["override_script"]).unwrap().is_null()
            && g.at(&["post_install_script"]).unwrap().is_null()
    );
    assert_eq!(
        (g.get("named_symlink"), g.get("initrd_gz_symlink")),
        (Some(&Value::Bool(true)), Some(&Value::Bool(true)))
    );
    assert_eq!(arr(g, &["images"]).len(), 1);
    assert_eq!(s(g, &["images", "0", "file"]), "/boot/initrd-7.3.5.img");
    assert_eq!(s(g, &["images", "0", "version"]), "7.3.5");
    assert_eq!(s(g, &["images", "0", "kernel"]), "/boot/vmlinuz-7.3.5");
    assert_eq!(s(g, &["links", "/boot/initrd.gz"]), "initrd-7.3.5.img");
    assert_eq!(
        s(g, &["links", "/boot/initrd-generic.img"]),
        "initrd-7.3.5.img"
    );
    let confs = arr(&v, &["boot", "elilo", "configs"]);
    assert_eq!(confs.len(), 2);
    for c in confs {
        assert_eq!(s(c, &["images", "0", "same_as"]), "/boot/vmlinuz-7.3.5");
        assert_eq!(
            s(c, &["images", "0", "initrd_same_as"]),
            "/boot/initrd-7.3.5.img"
        );
    }
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let mk = bt
        .find("chroot /mnt/bko-target /bin/bash -c 'set -o pipefail; /usr/share/mkinitrd/mkinitrd_command_generator.sh -k 7.3.5 -a \"-L -R -o /boot/initrd-7.3.5.img\" | bash'\n")
        .expect(&bt);
    // setup.01.mkinitrd's AUTO_REMOVE_INITRD_TREE=true: the tree mkinitrd
    // built goes, as on the source (whose /boot has none).
    let rm = bt
        .find("rm -rf /mnt/bko-target/boot/initrd-tree\n")
        .expect(&bt);
    let c1 = bt.find("cp /mnt/bko-target/boot/initrd-7.3.5.img /mnt/bko-target/boot/efi/EFI/BOOT/initrd.gz\ntouch -r /mnt/bko-target/boot/initrd-7.3.5.img /mnt/bko-target/boot/efi/EFI/BOOT/initrd.gz\n").expect(&bt);
    let c2 = bt.find("cp /mnt/bko-target/boot/initrd-7.3.5.img /mnt/bko-target/boot/efi/EFI/Slackware/initrd.gz\n").expect(&bt);
    let sl = bt.find("efibootmgr --quiet --create --disk /dev/nvme0n1 --part 1 --label Slackware --loader '\\EFI\\Slackware\\elilo.efi'\n").expect(&bt);
    assert!(mk < rm && rm < c1 && c1 < c2 && c2 < sl, "{bt}");
    assert_eq!(
        bt.matches("rm -rf /mnt/bko-target/boot/initrd-tree")
            .count(),
        1,
        "{bt}"
    );
    assert_eq!(
        (g.get("auto_remove_initrd_tree"), g.get("initrd_tree")),
        (Some(&Value::Bool(true)), Some(&Value::Bool(false)))
    );
    assert_eq!(bt.matches("--label Slackware").count(), 1, "{bt}");
    assert_eq!(
        bt.matches("chroot /mnt/bko-target /bin/bash -c").count(),
        1,
        "{bt}"
    );
    // geninitrd itself (its DKMS and lilo scripts, orphan removal,
    // update-grub) isn't run: only the command it would make the image with.
    let run_lines: String = bt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !run_lines.contains("geninitrd")
            && !run_lines.contains("setup.01")
            && !run_lines.contains("grub-")
            && !run_lines.contains(" lilo")
            && !run_lines.contains("dracut")
            && !run_lines.contains("update-grub")
            && !run_lines.contains("remove-orphaned"),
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
            .any(|n| n.contains("kernel names (/dev/nvme0n1p2, /dev/nvme0n1p1)")),
        "{:?}",
        b.notes
    );

    // Onto another NVMe controller's disk, the target's only one (it boots
    // as nvme0n1): no problem.  The command generator, run here, probes
    // fstab's / by its name here, so it is given the target's root as the
    // rescue names it (--rootdev), and its mkinitrd's -r is given back as
    // fstab's; a command with no such -r fails the step.
    let (_, b) = slackware_plan_from(&slackware_current(), "nvme0n1", "nvme1n1", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let gc = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.get(2).map(String::as_str) == Some("/bin/bash"))
        .expect("the generator's step")
        .clone();
    let line = gc.argv[4].clone();
    assert_eq!(
        line,
        "set -o pipefail; c=$(/usr/share/mkinitrd/mkinitrd_command_generator.sh -k 7.3.5 --rootdev /dev/nvme1n1p2 -a \"-L -R -o /boot/initrd-7.3.5.img\") || exit; grep -Eq -- ' -r /dev/nvme1n1p2( |$)' <<<\"$c\" || { echo '/usr/share/mkinitrd/mkinitrd_command_generator.sh printed no mkinitrd -r /dev/nvme1n1p2' >&2; exit 1; }; sed -E 's# -r /dev/nvme1n1p2( |$)# -r /dev/nvme0n1p2\\1#' <<<\"$c\" | bash"
    );
    let why = gc.shell();
    assert!(
        why.contains("given --rootdev /dev/nvme1n1p2, the target's / as the rescue names it"),
        "{why}"
    );
    // The line with a stand-in generator, and cat for bash.
    let dir = std::env::temp_dir().join(format!("bko-gen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("gen");
    let try_with = |printed: &str| {
        std::fs::write(&fake, format!("#!/bin/sh\ncat <<'X'\n{printed}X\n")).unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let l = line
            .replace(
                "/usr/share/mkinitrd/mkinitrd_command_generator.sh",
                &fake.to_string_lossy(),
            )
            .replace("| bash", "| cat");
        std::process::Command::new("bash")
            .args(["-c", &l])
            .output()
            .unwrap()
    };
    let o = try_with(
        "#\n# A suitable 'mkinitrd' command will be:\n\nmkinitrd -c -k 7.3.5 -f ext4 -r /dev/nvme1n1p2 -m nvme:ext4 -L -R -o /boot/initrd-7.3.5.img\n",
    );
    assert!(o.status.success(), "{o:?}");
    assert!(String::from_utf8_lossy(&o.stdout).contains("\nmkinitrd -c -k 7.3.5 -f ext4 -r /dev/nvme0n1p2 -m nvme:ext4 -L -R -o /boot/initrd-7.3.5.img\n"), "{o:?}");
    let o = try_with("mkinitrd -c -k 7.3.5 -f ext4 -r /dev/nvme1n1p22 -o /boot/initrd-7.3.5.img\n");
    assert!(!o.status.success() && o.stdout.is_empty(), "{o:?}");
    std::fs::remove_dir_all(&dir).unwrap();

    // With an /etc/mkinitrd.conf, setup.01.mkinitrd runs mkinitrd -F.
    let t = slackware_current();
    t.file(
        "/etc/mkinitrd.conf",
        "MODULE_LIST=\"ext4:nvme\"\nROOTDEV=\"/dev/nvme0n1p2\"\n",
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "runs"]),
        "mkinitrd"
    );
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "rootdev"]),
        "/dev/nvme0n1p2"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(bt.contains("chroot /mnt/bko-target /sbin/mkinitrd -F /etc/mkinitrd.conf -k 7.3.5 -o /boot/initrd-7.3.5.img\n") && bt.contains("EFI/Slackware/initrd.gz"), "{bt}");
    assert!(!bt.contains("mkinitrd_command_generator"), "{bt}");
    assert!(
        bt.find("/sbin/mkinitrd -F").unwrap()
            < bt.find("rm -rf /mnt/bko-target/boot/initrd-tree\n")
                .expect(&bt),
        "{bt}"
    );
    // ... onto a disk named otherwise, mkinitrd.conf's ROOTDEV and
    // RESUMEDEV are problems too (the remade initrd would have them).
    t.file(
        "/etc/mkinitrd.conf",
        "MODULE_LIST=\"ext4:nvme\"\nROOTDEV=\"/dev/nvme0n1p2\"\nRESUMEDEV=\"/dev/nvme0n1p1\"\n",
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "sda", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "resumedev"]),
        "/dev/nvme0n1p1"
    );
    for want in [
        "Slackware: /etc/mkinitrd.conf's ROOTDEV (the initrd's root) names /dev/nvme0n1p2, which is /dev/sda2 here, on a disk of the sd class, where the source's was of the nvme class, so the restored kernel will call it /dev/sda2, not /dev/nvme0n1p2; the restored initrd mounts / by the name it was made with (mkinitrd's -r, or the kernel's root=)",
        "Slackware: /etc/mkinitrd.conf's RESUMEDEV (the initrd's resume device) names /dev/nvme0n1p1, which is /dev/sda1 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.starts_with(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    // ... and with LUKSDEV in it, the restore is refused (out of scope).
    t.file(
        "/etc/mkinitrd.conf",
        "LUKSDEV=\"/dev/nvme0n1p2\"\nROOTDEV=\"/dev/mapper/cryptroot\"\n",
    );
    let (_, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: geninitrd's initrd unlocks LUKS (/etc/mkinitrd.conf has LUKSDEV=/dev/nvme0n1p2)")), "{:?}", b.problems);

    // README_CRYPT's LVM on LUKS with no mkinitrd.conf: fstab's
    // /dev/cryptvg/root is an LV on a dm-crypt PV, which the command
    // generator would find and give -C for: refused by the stack under /.
    let mut v = run(&slackware_current(), true, FakeRunner::default());
    storage_edit(
        &mut v,
        "fstab",
        r#""spec":"/dev/nvme0n1p2","file":"/""#,
        r#""spec":"/dev/cryptvg/root","file":"/""#,
    );
    storage_edit(
        &mut v,
        "fstab",
        r#""resolves_to":"nvme0n1p2""#,
        r#""resolves_to":"dm-1""#,
    );
    storage_edit(
        &mut v,
        "dm_devices",
        "[]",
        r#"[{"name":"dm-0","kind":"dm","slaves":["nvme0n1p2"],"dm":{"dm_name":"luksnvme0n1p2","target":"crypt"}},{"name":"dm-1","kind":"dm","slaves":["dm-0"],"dm":{"dm_name":"cryptvg-root","target":"linear"}}]"#,
    );
    let b = slackware_plan_of(v.clone(), "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: geninitrd's initrd unlocks LUKS (fstab's / (/dev/cryptvg/root) is on dm-crypt luksnvme0n1p2)")), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(!bt.contains("mkinitrd_command_generator"), "{bt}");
    // ... the same stack on 15.0's mkinitrd arm (no -C recorded) too.
    let mut w = v.clone();
    set_at(
        &mut w,
        &["boot", "initramfs", "generator"],
        Value::from("mkinitrd"),
    );
    let b = slackware_plan_of(w, "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: mkinitrd's initrd unlocks LUKS (fstab's / (/dev/cryptvg/root) is on dm-crypt luksnvme0n1p2)")), "{:?}", b.problems);
    // An LV with no dm-crypt under it isn't LUKS.
    storage_edit(
        &mut v,
        "dm_devices",
        r#""target":"crypt""#,
        r#""target":"linear""#,
    );
    let b = slackware_plan_of(v, "nvme0n1", "nvme0n1", &[]);
    assert!(
        !b.problems.iter().any(|p| p.contains("LUKS")),
        "{:?}",
        b.problems
    );
    // fstab's / on /dev/mapper with nothing resolving it (no device in
    // fstab's line or the mounts): refused by the name.
    let mut v = run(&slackware_current(), true, FakeRunner::default());
    storage_edit(
        &mut v,
        "fstab",
        r#""spec":"/dev/nvme0n1p2","file":"/""#,
        r#""spec":"/dev/mapper/cryptroot","file":"/""#,
    );
    storage_edit(
        &mut v,
        "fstab",
        r#""resolves_to":"nvme0n1p2""#,
        r#""resolves_to":null"#,
    );
    set_at(&mut v, &["storage", "mounts"], Value::Arr(Vec::new()));
    let b = slackware_plan_of(v, "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: geninitrd's initrd unlocks LUKS (fstab's / is /dev/mapper/cryptroot, on /dev/mapper)")), "{:?}", b.problems);

    // AUTO_REMOVE_INITRD_TREE=false, or a source that kept a tree: not
    // removed.
    let t = slackware_current();
    t.file(
        "/etc/default/geninitrd",
        GENINITRD_DEFAULT.replace(
            "AUTO_REMOVE_INITRD_TREE=true",
            "AUTO_REMOVE_INITRD_TREE=false",
        ),
    );
    let (_, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("mkinitrd_command_generator.sh -k 7.3.5")
            && !bt.contains("rm -rf /mnt/bko-target/boot/initrd-tree"),
        "{bt}"
    );
    let t = slackware_current();
    t.file(
        "/boot/initrd-tree/command_line",
        "mkinitrd -c -k 7.3.5 -o /boot/initrd-7.3.5.img\n",
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "geninitrd");
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("mkinitrd_command_generator.sh -k 7.3.5")
            && !bt.contains("rm -rf /mnt/bko-target/boot/initrd-tree"),
        "{bt}"
    );

    // GENERATOR=dracut: not run; the restored images stay, and so do the
    // ESP's copies.
    let t = slackware_current();
    t.file(
        "/etc/default/geninitrd",
        GENINITRD_DEFAULT.replace("GENERATOR=mkinitrd", "GENERATOR=dracut"),
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "geninitrd", "runs"]), "dracut");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("dracut")
            && !bt.contains("mkinitrd")
            && !bt.contains("EFI/Slackware/initrd.gz"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n.starts_with("Slackware: geninitrd's GENERATOR=dracut (/var/lib/pkgtools/setup/setup.01.mkinitrd runs dracut) isn't one bko-holt load runs")), "{:?}", b.notes);

    // An executable override script runs in setup.01.mkinitrd's place: not
    // run here either.
    let t = slackware_current();
    t.file(
        "/etc/default/geninitrd",
        format!("{GENINITRD_DEFAULT}GENINITRD_OVERRIDE_SCRIPT=/usr/local/sbin/geninitrd-custom\n"),
    )
    .file("/usr/local/sbin/geninitrd-custom", "#!/bin/sh\n");
    std::fs::set_permissions(
        t.p("/usr/local/sbin/geninitrd-custom"),
        <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755),
    )
    .unwrap();
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "runs"]),
        "override"
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("mkinitrd") && !bt.contains("EFI/BOOT/initrd.gz"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "Slackware: geninitrd runs GENINITRD_OVERRIDE_SCRIPT=/usr/local/sbin/geninitrd-custom"
        )),
        "{:?}",
        b.notes
    );

    // A kernel whose modules are gone: its image stays.
    let t = slackware_current();
    std::fs::remove_dir_all(t.p("/lib/modules/7.3.5")).unwrap();
    let (_, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("mkinitrd") && !bt.contains("EFI/BOOT/initrd.gz"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n == "Slackware: /boot/initrd-7.3.5.img is for kernel 7.3.5, which has no /lib/modules/7.3.5, so it stays as restored"), "{:?}", b.notes);

    // Without geninitrd's image (a 15.0-style /boot/initrd.gz only), the
    // mkinitrd arm reads it, as on 15.0.
    let t = slackware_current();
    std::fs::remove_file(t.p("/boot/initrd.gz")).unwrap();
    std::fs::rename(t.p("/boot/initrd-7.3.5.img"), t.p("/boot/initrd.gz")).unwrap();
    std::fs::remove_file(t.p("/boot/initrd-generic.img")).unwrap();
    let (v, _) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitrd");
    let ev: Vec<&str> = arr(&v, &["boot", "initramfs", "evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        ev.contains(&"/usr/sbin/geninitrd exists, but /boot has no initrd-VERSION.img it made"),
        "{ev:?}"
    );

    // Onto a disk named otherwise: elilo.conf's root= and fstab's names
    // are problems, as on 15.0 (Decision 5).
    let (_, b) = slackware_plan_from(&slackware_current(), "nvme0n1", "sda", &[]);
    for want in [
        "EFI/Slackware/elilo.conf's root= in append= names /dev/nvme0n1p2, which is /dev/sda2 here",
        "fstab's /boot/efi names /dev/nvme0n1p1, which is /dev/sda1 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.contains(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    // -current boots with geninitrd's initrd, which mounts / by the name
    // it was made with: the problem says so, not "no initrd".
    assert!(
        b.problems.iter().all(|p| !p.contains("it has no initrd"))
            && b.problems
                .iter()
                .any(|p| p.contains("the restored initrd mounts / by the name it was made with")),
        "{:?}",
        b.problems
    );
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

// ---- illumos: OpenIndiana -------------------------------------------------

/// `OpenIndiana` Hipster 2026.10 as its text installer leaves it (the oi2610
/// guest, docs/design/openindiana.md), a `pkg update` later: the whole disk
/// from `zpool create -B` (slice 0 the ESP, unmounted; slice 1 rpool; slice
/// 8 reserved), two boot environments (openindiana, the installer's, and
/// openindiana-1, the booted bootfs, each with a /var child at
/// canmount=noauto), the swap and dump zvols, rpool/export/home/tester;
/// no os-release, only /etc/release.  `uefi` says whether prtconf shows
/// efi-systab.  illumos' own report reads it (`crate::other::illumos`), not
/// Linux's: a `FakeRunner` answers diskinfo, prtconf, zpool, zfs, beadm and
/// bootadm.
fn openindiana(uefi: bool) -> (Tree, FakeRunner) {
    const SOLARIS_ZFS: &str = "6a898cc3-1dd2-11b2-99a6-080020736631";
    const SOLARIS_RESERVED: &str = "6a945a3b-1dd2-11b2-99a6-080020736631";
    const NONE: &str = "00000000-0000-0000-0000-000000000000";
    let t = Tree::new("scn-openindiana");
    let mut img = vec![0u8; 64 * MIB];
    let (esp, pool, resv) = (
        (256u64, 16639u64),
        (16640u64, 114_654_u64),
        (114_655_u64, 131_038_u64),
    );
    let mut parts = vec![
        (
            ESP,
            "01d1a000-0000-4000-8000-000000000002",
            esp.0,
            esp.1,
            0,
            "loader",
        ),
        (
            SOLARIS_ZFS,
            "01d1a000-0000-4000-8000-000000000003",
            pool.0,
            pool.1,
            0,
            "zfs",
        ),
    ];
    parts.extend((3..9).map(|_| (NONE, NONE, 0, 0, 0, "")));
    parts.push((
        SOLARIS_RESERVED,
        "01d1a000-0000-4000-8000-000000000004",
        resv.0,
        resv.1,
        0,
        "",
    ));
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "01d1a000-0000-4000-8000-000000000001",
            parts,
        },
    );
    put(
        &mut img,
        esp.0 as usize,
        &fat::sample::fat32((esp.1 - esp.0 + 1) as u32, 0, ""),
    );
    let cfg = crate::json::parse(
        r#"{"version": 5000, "name": "rpool", "state": 0, "txg": 4, "pool_guid": 4242, "hostname": "", "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/dsk/c3t0d0s1", "whole_disk": 1, "ashift": 12},
            "features_for_read": {"com.delphix:hole_birth": true, "com.delphix:embedded_data": true}}"#,
    )
    .unwrap();
    put(
        &mut img,
        pool.0 as usize,
        &zfs::pack::vdev(((pool.1 - pool.0 + 1) * 512) as usize, &cfg),
    );
    t.file("/dev/rdsk/c3t0d0p0", &img)
        .file("/etc/release", "             OpenIndiana Hipster 2026.10 (powered by illumos)\n        OpenIndiana Project, part of The Illumos Foundation (C) 2010-2026\n                        Use is subject to license terms.\n                           Assembled 30 October 2026\n")
        .file("/etc/vfstab", "#device\t\tdevice\t\tmount\t\tFS\tfsck\tmount\tmount\n/devices\t-\t\t/devices\tdevfs\t-\tno\t-\n/proc\t\t-\t\t/proc\t\tproc\t-\tno\t-\n/dev/zvol/dsk/rpool/swap\t-\t-\tswap\t-\tno\t-\n")
        .file(
            "/etc/mnttab",
            "rpool/ROOT/openindiana-1\t/\tzfs\tdev=4010002\t0\n/devices\t/devices\tdevfs\tdev=8900000\t0\n\
             rpool/ROOT/openindiana-1/var\t/var\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4010003\t0\n\
             swap\t/tmp\ttmpfs\txattr,dev=8b40002\t0\n\
             swap\t/var/run\ttmpfs\txattr,dev=8b40003\t0\n\
             rpool/export\t/export\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4010004\t0\n\
             rpool/export/home\t/export/home\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4010005\t0\n\
             rpool/export/home/tester\t/export/home/tester\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4010006\t0\n\
             rpool\t/rpool\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4010007\t0\n",
        );
    // zfs list's columns (report.rs): name, type, used, available,
    // referenced, mountpoint, canmount, mounted, the encryption five,
    // origin, compression, recordsize, volsize, volblocksize, and ten more.
    let row = |name: &str,
               ty: &str,
               mp: &str,
               canmount: &str,
               mounted: &str,
               origin: &str,
               volsize: &str,
               vbs: &str| {
        let rs = if ty == "volume" { "-" } else { "131072" };
        format!(
            "{name}\t{ty}\t1000\t2000\t96\t{mp}\t{canmount}\t{mounted}\toff\t-\tnone\tnone\t-\t{origin}\ton\t{rs}\t{volsize}\t{vbs}\t-\ton\t-\tnone\toff\tsensitive\ton\t-\t1\t-\n"
        )
    };
    let fs = |name: &str, mp: &str, canmount: &str, mounted: &str| {
        row(name, "filesystem", mp, canmount, mounted, "-", "-", "-")
    };
    let list = [
        fs("rpool", "/rpool", "on", "yes"),
        fs("rpool/ROOT", "legacy", "off", "no"),
        fs("rpool/ROOT/openindiana", "/", "noauto", "no"),
        fs("rpool/ROOT/openindiana/var", "/var", "noauto", "no"),
        row(
            "rpool/ROOT/openindiana-1",
            "filesystem",
            "/",
            "noauto",
            "yes",
            "rpool/ROOT/openindiana@2026-11-14-10:00:00",
            "-",
            "-",
        ),
        row(
            "rpool/ROOT/openindiana-1/var",
            "filesystem",
            "/var",
            "noauto",
            "yes",
            "rpool/ROOT/openindiana/var@2026-11-14-10:00:00",
            "-",
            "-",
        ),
        row(
            "rpool/dump",
            "volume",
            "-",
            "-",
            "-",
            "-",
            "1610612736",
            "131072",
        ),
        fs("rpool/export", "/export", "on", "yes"),
        fs("rpool/export/home", "/export/home", "on", "yes"),
        fs(
            "rpool/export/home/tester",
            "/export/home/tester",
            "on",
            "yes",
        ),
        row(
            "rpool/swap",
            "volume",
            "-",
            "-",
            "-",
            "-",
            "1073741824",
            "4096",
        ),
    ]
    .concat();
    let local = "rpool/ROOT\tmountpoint\tlegacy\tlocal\nrpool/ROOT\tcanmount\toff\tlocal\n\
                 rpool/ROOT/openindiana\tmountpoint\t/\tlocal\nrpool/ROOT/openindiana\tcanmount\tnoauto\tlocal\nrpool/ROOT/openindiana\torg.opensolaris.libbe:uuid\t01d1a000-0000-4000-8000-000000000005\tlocal\n\
                 rpool/ROOT/openindiana/var\tcanmount\tnoauto\tlocal\n\
                 rpool/ROOT/openindiana-1\tmountpoint\t/\tlocal\nrpool/ROOT/openindiana-1\tcanmount\tnoauto\tlocal\nrpool/ROOT/openindiana-1\torg.opensolaris.libbe:uuid\t01d1a000-0000-4000-8000-000000000006\tlocal\n\
                 rpool/ROOT/openindiana-1/var\tcanmount\tnoauto\tlocal\n\
                 rpool/dump\tvolsize\t1610612736\tlocal\nrpool/dump\tchecksum\toff\tlocal\nrpool/dump\tcompression\toff\tlocal\nrpool/dump\trefreservation\t1610612736\tlocal\n\
                 rpool/export\tmountpoint\t/export\tlocal\n\
                 rpool/swap\tvolsize\t1073741824\tlocal\nrpool/swap\trefreservation\t1107427328\tlocal\n";
    let prtconf = if uefi {
        "System Configuration:  illumos  i86pc\n    name='efi-systab' type=int64 items=1\n        value=000000007f9ee018\n"
    } else {
        "System Configuration:  illumos  i86pc\n    name='bios-boot-device' type=string items=1\n        value='80'\n"
    };
    let runner = FakeRunner::default()
        .with("hostname", "oi2610\n")
        .with("prtconf -v", prtconf)
        .with("uname -s", "SunOS\n")
        .with("uname -r", "5.11\n")
        .with("uname -v", "illumos-2b8e1b2a1c\n")
        .with("diskinfo -Hp", &format!("-\tc3t0d0\tVirtio\tBlock Device\t{}\tno\tno\n", 64 * MIB))
        .with("zpool list -H -o name", "rpool\n")
        .with(
            "zpool get -H -p -o property,value,source all rpool",
            "size\t47781511168\t-\nbootfs\trpool/ROOT/openindiana-1\tlocal\nbootsize\t8388608\tlocal\nashift\t12\tlocal\nfeature@async_destroy\tenabled\tlocal\nfeature@lz4_compress\tactive\tlocal\nfeature@multi_vdev_crash_dump\tactive\tlocal\n",
        )
        .with(
            "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot",
            &list,
        )
        .with("zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all", local)
        .with("zpool status -P rpool", "  pool: rpool\n state: ONLINE\n  scan: none requested\nconfig:\n\n\tNAME                 STATE     READ WRITE CKSUM\n\trpool                ONLINE       0     0     0\n\t  c3t0d0s1           ONLINE       0     0     0\n\nerrors: No known data errors\n")
        .with("beadm list -H", "openindiana;01d1a000-0000-4000-8000-000000000005;;;8910848;static;1793001600\nopenindiana-1;01d1a000-0000-4000-8000-000000000006;NR;/;2147483648;static;1794650400\n")
        .with("bootadm list-menu", "the location for the active menu is: /rpool/boot/menu.lst\nIndex\tDefault\tDataset\tMenu\n0\t-\trpool/ROOT/openindiana\topenindiana\n1\t*\trpool/ROOT/openindiana-1\topenindiana-1\n");
    (t, runner)
}

/// `OpenIndiana`'s dump (illumos' report on the fake tree), and its plan onto
/// c4t0d0.
fn openindiana_plan(uefi: bool) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let (t, runner) = openindiana(uefi);
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let os = crate::other::os_release(&sys);
    crate::osrel::check_supported(os.as_ref()).unwrap();
    let v = crate::other::illumos::report(
        &sys,
        crate::other::Family::Illumos,
        os.as_ref(),
        "2026-11-14T00:00:00Z",
    );
    assert_eq!(
        crate::json::parse(&v.pretty()).unwrap().compact(),
        v.compact()
    );
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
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
                pairs: vec![("c3t0d0".into(), "c4t0d0".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// `OpenIndiana` read back and planned (docs/design/openindiana.md, O2):
/// supported by its /etc/release; UEFI from prtconf's efi-systab; the
/// unmounted ESP kept byte for byte.  load makes the dump zvol as a volume
/// of its size and writes nothing into it, mounts the booted BE and its
/// /var (after /), then the inactive BE and its /var at their backup
/// sources' paths (docs/design/openindiana.md, FO3), and on UEFI
/// runs `bootadm update-archive` and no installboot (the firmware boots
/// EFI/BOOT/BOOTX64.EFI off the restored ESP, with no NVRAM entry).
#[test]
fn openindiana_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = openindiana_plan(true);
    assert_eq!(s(&v, &["os", "family"]), "illumos");
    assert_eq!(s(&v, &["os", "id"]), "openindiana");
    assert_eq!(s(&v, &["os", "version_id"]), "2026.10");
    assert_eq!(s(&v, &["os", "pretty_name"]), "OpenIndiana Hipster 2026.10");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["host", "hostname"]), "oi2610");
    let p0 = v.at(&["storage", "disks", "0", "partitions", "0"]).unwrap();
    assert_eq!(s(p0, &["name"]), "c3t0d0s0");
    assert_eq!(s(p0, &["content", "type"]), "vfat");
    assert!(!arr(p0, &["esp_image"]).is_empty());
    let p1 = v.at(&["storage", "disks", "0", "partitions", "1"]).unwrap();
    assert_eq!(
        (s(p1, &["name"]), s(p1, &["content", "type"])),
        ("c3t0d0s1", "zfs_member")
    );
    assert_eq!(
        s(
            v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap(),
            &["name"]
        ),
        "c3t0d0s8"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all = plan_text(&b);
    let st = |x: Stage| b.stage(x).iter().map(Cmd::shell).collect::<String>();
    // The ESP comes back with the table.
    assert!(
        b.notes.contains(
            &"c3t0d0s0: the ESP, written as the source's with the partition table".to_string()
        ),
        "{:?}",
        b.notes
    );
    // The dump zvol: a volume of its size, its properties, and nothing in it.
    let f = st(Stage::Format);
    assert!(f.contains("zfs create -V 1610612736 -o checksum=off -o compression=off -o refreservation=1610612736 -o volblocksize=131072 rpool/dump\n"), "{f}");
    assert!(
        b.notes.contains(
            &"ZFS volume rpool/dump: made empty; archivers back up files, not zvols".to_string()
        ),
        "{:?}",
        b.notes
    );
    assert_eq!(all.matches("rpool/dump").count(), 1, "{all}");
    assert!(
        !all.contains("dumpadm") && !all.contains("/dev/zvol"),
        "{all}"
    );
    // Both BEs are made; the booted one and its /var are mounted where they
    // belong, the other at /var/run/bko-be, by zfs-mount, after them.
    for ds in [
        "rpool/ROOT/openindiana",
        "rpool/ROOT/openindiana/var",
        "rpool/ROOT/openindiana-1",
        "rpool/ROOT/openindiana-1/var",
    ] {
        assert!(f.contains(&format!(" {ds}\n")), "{ds} in {f}");
    }
    let m = stage_text(&b, Stage::Mount);
    let root = m.find("zfs mount -O rpool/ROOT/openindiana-1\n").expect(&m);
    let var = m
        .find("zfs mount -O rpool/ROOT/openindiana-1/var\n")
        .expect(&m);
    let bes: Vec<usize> = ["", "/var"]
        .iter()
        .map(|c| {
            let at = format!("/mnt/bko-target/var/run/bko-be/openindiana{c}");
            m.find(&format!(
                "mkdir -p {at}\n{} zfs-mount rpool/ROOT/openindiana{c} {at}\n",
                this_program()
            ))
            .expect(&m)
        })
        .collect();
    assert!(root < var && var < bes[0] && bes[0] < bes[1], "{m}");
    assert!(
        !m.contains("rpool/ROOT/openindiana\n")
            && !m.contains("rpool/ROOT/openindiana/var\n")
            && !m.contains("mount -F"),
        "{m}"
    );
    for ds in [
        "rpool/export",
        "rpool/export/home",
        "rpool/export/home/tester",
        "rpool",
    ] {
        assert!(m.contains(&format!("zfs mount -O {ds}\n")), "{ds} in {m}");
    }
    // No empty BE; the booted one, a clone, is a full copy.
    assert_eq!(
        be_notes(&b),
        [
            "ZFS: openindiana-1's datasets its root, var were clones of openindiana's snapshots; they come back as full copies (no snapshot is remade)"
        ]
    );
    assert!(st(Stage::Format).contains("zpool set bootfs=rpool/ROOT/openindiana-1 rpool\n"));
    // Unmounted first in the boot stage, deepest first, each with the
    // warning if it's empty; the mount points gone, /var/run's times kept;
    // then the boot archive.
    let bt = st(Stage::Boot);
    let scripts = scripts_of(&b, Stage::Boot);
    let left = |p: &str| {
        format!(
            "'warning: /mnt/bko-target/var/run/bko-be{p} isn'\\''t empty, so it stays: files of a boot environment that wasn'\\''t mounted there are in the booted one'\\''s own /var/run'"
        )
    };
    // (What they say reaches the terminal.)
    assert!(
        b.stage(Stage::Boot)
            .iter()
            .filter(|c| c.argv.get(2).is_some_and(|s| s.contains("bko-be")))
            .all(|c| c.warns)
    );
    assert_eq!(
        scripts[..4],
        [
            "! [ \"$(zfs get -H -o value mounted rpool/ROOT/openindiana/var)\" = yes ] || { [ \"$(/usr/gnu/bin/stat -c %s /mnt/bko-target/var/run/bko-be/openindiana/var)\" -gt 2 ] || echo 'warning: boot environment openindiana'\\''s var came back empty: the backup holds nothing at /var/run/bko-be/openindiana/var' >&2; umount /mnt/bko-target/var/run/bko-be/openindiana/var; }".to_string(),
            "! [ \"$(zfs get -H -o value mounted rpool/ROOT/openindiana)\" = yes ] || { [ -e /mnt/bko-target/var/run/bko-be/openindiana/etc ] || echo 'warning: boot environment openindiana came back empty: the backup holds nothing at /var/run/bko-be/openindiana' >&2; umount /mnt/bko-target/var/run/bko-be/openindiana; }".to_string(),
            format!("[ ! -d /mnt/bko-target/var/run/bko-be/openindiana ] || rmdir /mnt/bko-target/var/run/bko-be/openindiana || echo {} >&2", left("/openindiana")),
            format!("[ ! -d /mnt/bko-target/var/run/bko-be ] || {{ touch -r /mnt/bko-target/var/run {RUN_DIR}/runref && {{ rmdir /mnt/bko-target/var/run/bko-be || echo {} >&2; }} && touch -r {RUN_DIR}/runref /mnt/bko-target/var/run && rm -f {RUN_DIR}/runref; }}", left("")),
        ],
        "{bt}"
    );
    assert!(
        bt.find("rmdir /mnt/bko-target/var/run/bko-be ||").unwrap()
            < bt.find("cp -p /mnt/bko-target/etc/versions/build").unwrap(),
        "{bt}"
    );
    // (Nothing was pending: the bootfs is format's.)
    assert!(!bt.contains("zpool set bootfs"), "{bt}");
    // UEFI: the boot archive, and no installboot.
    assert!(
        bt.contains("bootadm update-archive -R /mnt/bko-target\n"),
        "{bt}"
    );
    assert!(
        !all.contains("installboot") && !all.contains("efibootmgr"),
        "{all}"
    );
    // OmniOS' bootadm remakes etc/versions/build from its build.* fragments
    // and deletes it with none: a fragment for the run, gone after.
    // A build whose mtime has 0 ns (which assemble_files wouldn't put
    // back) gets 1 ns for the run, after the fragment took the exact one,
    // and the fragment's back before it goes.
    let frag = bt.find("cp -p /mnt/bko-target/etc/versions/build /mnt/bko-target/etc/versions/build.bko-holt && ").expect(&bt);
    let ns = bt.find("case $s in *.000000000) /usr/gnu/bin/touch -m -d @${s%.*}.000000001 /mnt/bko-target/etc/versions/build;; esac'\n").expect(&bt);
    let archive = bt
        .find("bootadm update-archive -R /mnt/bko-target\n")
        .expect(&bt);
    let back = bt.find("/usr/gnu/bin/touch -m -r /mnt/bko-target/etc/versions/build.bko-holt /mnt/bko-target/etc/versions/build && ").expect(&bt);
    let gone = bt
        .find("rm -f /mnt/bko-target/etc/versions/build.bko-holt")
        .expect(&bt);
    let log = bt
        .find(" log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n")
        .expect(&bt);
    assert!(
        frag < ns && ns < archive && archive < back && back < gone && gone < log,
        "{bt}"
    );
    assert!(bt.contains("for f in /mnt/bko-target/etc/versions/build.*; do if [ -e \"$f\" ] || [ -h \"$f\" ]; then exit 0; fi; done;"), "{bt}");
}

/// What load runs itself as (`bko-holt`; here the test).
fn this_program() -> String {
    crate::load::shell_quote(&std::env::current_exe().unwrap().to_string_lossy())
}

/// The plan's notes about boot environments, clones and activations.
fn be_notes(b: &crate::load::commands::Built) -> Vec<&str> {
    b.notes
        .iter()
        .map(String::as_str)
        .filter(|n| {
            n.contains("boot environment")
                || n.contains("clone of")
                || n.contains("clones of")
                || n.contains("bootfs")
        })
        .collect()
}

/// The sh -c scripts of a stage, in order.
fn scripts_of(b: &crate::load::commands::Built, st: crate::load::Stage) -> Vec<String> {
    b.stage(st)
        .iter()
        .filter(|c| c.argv.len() == 3 && c.argv[0] == "sh")
        .map(|c| c.argv[2].clone())
        .collect()
}

/// A stage's commands as text, without what they are for.
fn stage_text(b: &crate::load::commands::Built, st: crate::load::Stage) -> String {
    b.stage(st)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect::<String>()
        .split_inclusive('\n')
        .filter(|l| !l.starts_with("# "))
        .collect()
}

/// The plan of `openindiana`'s dump V, with ARGS.
fn openindiana_load(v: &Value, args: &[&str]) -> crate::load::commands::Built {
    illumos_load(v, args, &[])
}

/// The plan of an illumos dump V of one or more disks, each onto the disk
/// of its name, with ARGS and the pools named here as POOLS says.
fn illumos_load(v: &Value, args: &[&str], pools: &[(&str, &str)]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(|x| x.to_string()));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let pairs = l
        .disks
        .iter()
        .map(|d| (d.name.clone(), d.name.clone()))
        .collect();
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs,
            pool_names: pools
                .iter()
                .map(|(s, h)| (s.to_string(), h.to_string()))
                .collect(),
            ..Mapping::default()
        },
    )
}

/// V without its backup sources, as an older bko-holt dumped it.
fn older_dump(v: &Value) -> Value {
    let mut v = v.clone();
    let Value::Obj(st) = member(&mut v, "storage") else {
        unreachable!()
    };
    st.retain(|(k, _)| k != "backup_sources");
    v
}

/// V with the pool NAME's bootfs DS.
fn with_bootfs(v: &Value, name: &str, ds: &str) -> Value {
    let mut v = v.clone();
    let Some(Value::Arr(pools)) = v.at_mut(&["storage", "zfs", "tools", "imported_pools"]) else {
        unreachable!()
    };
    let p = pools
        .iter_mut()
        .find(|p| p.get_str("name") == Some(name))
        .unwrap();
    member(p, "properties").put("bootfs", ds);
    v
}

/// V with KEY of the dataset DS as X.
fn with_dataset(v: &Value, ds: &str, key: &str, x: impl Into<Value>) -> Value {
    let mut v = v.clone();
    let Some(Value::Arr(list)) = v.at_mut(&["storage", "zfs", "tools", "datasets"]) else {
        unreachable!()
    };
    list.iter_mut()
        .find(|d| d.get_str("name") == Some(ds))
        .unwrap()
        .put(key, x);
    v
}

/// V with OLD for NEW in every dataset's name, wherever it stands.
fn renamed(v: &Value, old: &str, new: &str) -> Value {
    crate::json::parse(&v.pretty().replace(old, new)).unwrap()
}

const OI_EMPTY: &str = "boot environment openindiana (rpool/ROOT/openindiana) isn't the booted one: it comes back as an empty plain dataset (only the booted BE is restored)";

/// Whether MOUNTS (a mount stage's text) mounts the dataset DS anywhere.
fn mounts_dataset(mounts: &str, ds: &str) -> bool {
    mounts
        .lines()
        .any(|l| l.split(' ').any(|w| w == ds) && !l.starts_with("mkdir"))
}

/// An older dump, with no backup sources: the inactive BE is made and comes
/// back empty, with its note, as before.
#[test]
fn openindiana_older_dump() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let b = openindiana_load(&older_dump(&v), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (f, m) = (stage_text(&b, Stage::Format), stage_text(&b, Stage::Mount));
    for ds in ["rpool/ROOT/openindiana", "rpool/ROOT/openindiana/var"] {
        assert!(f.contains(&format!(" {ds}\n")), "{f}");
        assert!(!mounts_dataset(&m, ds), "{m}");
    }
    assert!(m.contains("zfs mount -O rpool/ROOT/openindiana-1\n"), "{m}");
    assert_eq!(be_notes(&b), [OI_EMPTY]);
    assert!(
        !plan_text(&openindiana_load(&older_dump(&v), &["--repo", "/srv/r"]))
            .replace("'!/var/run/bko-be", "")
            .contains("bko-be")
    );
}

/// An inactive BE and its /var recorded as mounted, with no sources (an
/// older dump under `beadm mount`, or a busy BE in a dump of now): neither
/// is mounted, over the booted one's `/` and /var or anywhere.
#[test]
fn openindiana_inactive_be_never_at_the_booted_ones_mount_points() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let mut v = older_dump(&v);
    for ds in ["rpool/ROOT/openindiana", "rpool/ROOT/openindiana/var"] {
        v = with_dataset(&v, ds, "mounted", "yes");
    }
    // As beadm mount has it, too.
    let mut moved = with_dataset(&v, "rpool/ROOT/openindiana", "mountpoint", "/mnt/old");
    moved = with_dataset(
        &moved,
        "rpool/ROOT/openindiana/var",
        "mountpoint",
        "/mnt/old/var",
    );
    for v in [v, moved] {
        let b = openindiana_load(&v, &[]);
        let m = stage_text(&b, Stage::Mount);
        assert!(
            m.contains("zfs mount -O rpool/ROOT/openindiana-1\n")
                && m.contains("zfs mount -O rpool/ROOT/openindiana-1/var\n")
                && !mounts_dataset(&m, "rpool/ROOT/openindiana")
                && !mounts_dataset(&m, "rpool/ROOT/openindiana/var"),
            "{m}"
        );
        assert_eq!(be_notes(&b), [OI_EMPTY]);
    }
}

/// An activation awaiting its reboot, the bootfs's BE restored from its
/// sources: format makes the booted one the bootfs; the boot stage the
/// activated one, before its unmounts, if its files are there.
#[test]
fn openindiana_pending_activation() {
    use crate::load::Stage;
    for uefi in [true, false] {
        let (v, _) = openindiana_plan(uefi);
        let v = with_bootfs(&v, "rpool", "rpool/ROOT/openindiana");
        let b = openindiana_load(&v, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let f = stage_text(&b, Stage::Format);
        assert!(
            f.contains("zpool set bootfs=rpool/ROOT/openindiana-1 rpool\n")
                && f.matches("bootfs=").count() == 1,
            "{f}"
        );
        let m = stage_text(&b, Stage::Mount);
        assert!(
            m.contains("zfs mount -O rpool/ROOT/openindiana-1\n")
                && !m.contains("zfs mount -O rpool/ROOT/openindiana\n")
                && m.contains(" zfs-mount rpool/ROOT/openindiana "),
            "{m}"
        );
        let boot = scripts_of(&b, Stage::Boot);
        let be = "/mnt/bko-target/var/run/bko-be/openindiana";
        assert_eq!(
            boot[0],
            format!(
                "[ \"$(zfs get -H -o value mounted rpool/ROOT/openindiana)\" = yes ] || exit 0; [ \"$(zpool get -H -o value bootfs rpool)\" != rpool/ROOT/openindiana ] || exit 0; if [ -e {be}/etc ] && [ -e {be}/platform/i86pc ] && [ \"$(zfs get -H -o value mounted rpool/ROOT/openindiana/var)\" = yes ] && [ \"$(/usr/gnu/bin/stat -c %s {be}/var)\" -gt 2 ]; then zpool set bootfs=rpool/ROOT/openindiana rpool; else echo 'warning: boot environment openindiana (rpool/ROOT/openindiana), activated on the source, didn'\\''t come back whole: the bootfs of pool rpool stays rpool/ROOT/openindiana-1' >&2; fi"
            )
        );
        assert!(boot[1].contains("umount"), "{boot:?}");
        let bios = if uefi {
            ""
        } else {
            ", and installboot's boot blocks are the booted one's"
        };
        assert!(
            be_notes(&b).contains(
                &format!("ZFS pool rpool: its bootfs was rpool/ROOT/openindiana, activated on the source and not rebooted into (rpool/ROOT/openindiana-1 was booted): the boot stage makes it the bootfs again once its files are seen to be there, so the restored machine boots it next, as the source would have{bios}; else the bootfs stays rpool/ROOT/openindiana-1").as_str()
            ),
            "{:?}",
            be_notes(&b)
        );
        assert!(!be_notes(&b).contains(&OI_EMPTY));
    }
}

/// A pending activation whose BE isn't restored (an older dump, a key not
/// loaded, --no-inactive-bes): the bootfs is the booted one, and stays it.
#[test]
fn openindiana_pending_activation_without_its_be() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let v = with_bootfs(&v, "rpool", "rpool/ROOT/openindiana");
    let old = older_dump(&v);
    let mut locked = with_dataset(&old, "rpool/ROOT/openindiana", "keystatus", "unavailable");
    let (_, src, w) = crate::zfs_be::dump_sources_illumos(locked.get("storage").unwrap());
    assert!(src.is_empty(), "{src:?}");
    assert!(
        w[0].contains("is encrypted and its key isn't loaded")
            && w[1].contains("a backup has no source for rpool/ROOT/openindiana"),
        "{w:?}"
    );
    member(&mut locked, "storage").put("backup_sources", Vec::<Value>::new());
    for (v, args, why) in [
        (&old, &[][..], "isn't in the backup"),
        (&locked, &[][..], "isn't in the backup"),
        (
            &v,
            &["--no-inactive-bes"][..],
            "isn't restored (--no-inactive-bes)",
        ),
    ] {
        let b = openindiana_load(v, args);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let all: String = Stage::ALL.iter().map(|x| stage_text(&b, *x)).collect();
        assert!(
            all.contains("zpool set bootfs=rpool/ROOT/openindiana-1 rpool\n")
                && all.matches("bootfs=").count() == 1
                && !mounts_dataset(&stage_text(&b, Stage::Mount), "rpool/ROOT/openindiana")
                && !all.contains("bko-be"),
            "{all}"
        );
        assert_eq!(
            be_notes(&b),
            [
                format!("ZFS pool rpool: its bootfs rpool/ROOT/openindiana {why}: the bootfs is set to the booted rpool/ROOT/openindiana-1").as_str(),
                OI_EMPTY,
            ]
        );
    }
}

/// The boot stage's pending and unmount scripts, run by sh on stand-ins for
/// the pool: a whole BE becomes the bootfs, once; one that came back without
/// a file it boots by, or with an empty /var, doesn't, with a warning; a
/// second run (all unmounted) says and changes nothing.
#[test]
fn openindiana_pending_activation_scripts() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let v = with_bootfs(&v, "rpool", "rpool/ROOT/openindiana");
    let t = Tree::new("scn-oi-pending");
    // Each dataset is mounted while its file under mnt/ is there; `stat`
    // gives a directory's entries as ZFS does.
    let root = t.root().to_string_lossy().into_owned();
    let tool = |name: &str, body: &str| {
        use std::os::unix::fs::PermissionsExt;
        t.file(&format!("/bin/{name}"), format!("#!/bin/sh\n{body}\n"));
        std::fs::set_permissions(
            t.p(&format!("/bin/{name}")),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    };
    tool(
        "zfs",
        &format!("[ -e '{root}/mnt/'$(echo $6 | tr / _) ] && echo yes || echo no"),
    );
    tool(
        "zpool",
        &format!(
            "case $1 in get) cat '{root}/bootfs';; set) echo ${{2#bootfs=}} > '{root}/bootfs';; esac"
        ),
    );
    tool("stat", "echo $(($(ls -A \"$3\" | wc -l) + 2))");
    tool(
        "umount",
        &format!(
            "case $1 in */var) rm '{root}/mnt/rpool_ROOT_openindiana_var';; *) rm '{root}/mnt/rpool_ROOT_openindiana';; esac"
        ),
    );
    let target = format!("{root}/target");
    let b = openindiana_load(&v, &["--target", &target]);
    let scripts: Vec<String> = scripts_of(&b, Stage::Boot)[..3]
        .iter()
        .map(|s| s.replace("/usr/gnu/bin/stat", "stat"))
        .collect();
    // One run of the three: the bootfs after it, and what it said.
    let run = || -> (String, String) {
        let mut said = String::new();
        for s in &scripts {
            let o = std::process::Command::new("sh")
                .args(["-c", s])
                .env("PATH", format!("{root}/bin:/usr/bin:/bin"))
                .output()
                .unwrap();
            assert!(o.status.success(), "{s}: {o:?}");
            said.push_str(&String::from_utf8_lossy(&o.stderr));
        }
        let bootfs = std::fs::read_to_string(t.p("/bootfs")).unwrap();
        (bootfs.trim().to_string(), said)
    };
    let (booted, old) = ("rpool/ROOT/openindiana-1", "rpool/ROOT/openindiana");
    let be = "/target/var/run/bko-be/openindiana";
    for (files, bootfs, says) in [
        (
            &["etc/release", "platform/i86pc/kernel", "var/adm/x"][..],
            old,
            &[][..],
        ),
        (
            &["etc/release", "var/adm/x"],
            booted,
            &["didn't come back whole: the bootfs of pool rpool stays rpool/ROOT/openindiana-1"],
        ),
        (
            &["etc/release", "platform/i86pc/kernel"],
            booted,
            &[
                "didn't come back whole",
                "openindiana's var came back empty",
            ],
        ),
        (
            &[],
            booted,
            &[
                "didn't come back whole",
                "openindiana's var came back empty",
                "boot environment openindiana came back empty",
            ],
        ),
    ] {
        let _ = std::fs::remove_dir_all(t.p("/target"));
        t.dir(&format!("{be}/var"));
        for f in files {
            t.file(&format!("{be}/{f}"), "x");
        }
        t.file("/bootfs", booted)
            .file("/mnt/rpool_ROOT_openindiana", "")
            .file("/mnt/rpool_ROOT_openindiana_var", "");
        let (now, said) = run();
        assert_eq!(now, bootfs, "{files:?}: {said}");
        assert_eq!(said.lines().count(), says.len(), "{files:?}: {said}");
        for w in says {
            assert!(said.contains(w), "{files:?}: {said}");
        }
        assert!(!t.p("/mnt/rpool_ROOT_openindiana").exists());
        // Again, with nothing mounted: the same bootfs, and nothing said.
        assert_eq!(run(), (bootfs.to_string(), String::new()), "{files:?}");
    }
    // Stopped after its first unmount: the bootfs is set, /var is gone.
    for f in ["etc/release", "platform/i86pc/kernel"] {
        t.file(&format!("{be}/{f}"), "x");
    }
    t.file("/bootfs", old)
        .file("/mnt/rpool_ROOT_openindiana", "");
    assert_eq!(run(), (old.to_string(), String::new()));
}

/// A BE's dataset below another (BE/var/log, of BE/var): the mount point
/// the mount stage made for it isn't a file of BE/var's, so one that came
/// back with nothing else is empty, and no bootfs.
#[test]
fn openindiana_nested_be_datasets() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let mut v = with_bootfs(&v, "rpool", "rpool/ROOT/openindiana");
    let nested = |list: &Value, from: &str, names: &[&str]| -> Vec<Value> {
        let mut all = list.as_array().unwrap().to_vec();
        let of = |k: &str| {
            list.as_array()
                .unwrap()
                .iter()
                .find(|d| d.get_str(k) == Some(from))
                .unwrap()
                .clone()
        };
        for n in names {
            let k = if from.starts_with("/") {
                "path"
            } else {
                "name"
            };
            let mut d = of(k);
            let ds = format!("rpool/ROOT/openindiana/var{n}");
            if k == "path" {
                d.put("path", format!("{from}{n}"));
                d.put("source", ds.as_str());
                member(&mut d, "mount").put("device", ds);
            } else {
                d.put("name", ds);
                d.put("mountpoint", format!("/var{n}"));
            }
            all.push(d);
        }
        all
    };
    // (/var/share has no dataset of its own: one directory, made for two.)
    let more = ["/log", "/share/a", "/share/b"];
    let sets = nested(
        v.at(&["storage", "zfs", "tools", "datasets"]).unwrap(),
        "rpool/ROOT/openindiana/var",
        &more,
    );
    let srcs = nested(
        v.at(&["storage", "backup_sources"]).unwrap(),
        "/var/run/bko-be/openindiana/var",
        &more,
    );
    v.at_mut(&["storage", "zfs", "tools"])
        .unwrap()
        .put("datasets", sets);
    member(&mut v, "storage").put("backup_sources", srcs);
    let boot = scripts_of(&openindiana_load(&v, &[]), Stage::Boot);
    let be = "/mnt/bko-target/var/run/bko-be/openindiana/var";
    let test = |p: &str, n: usize| format!("[ \"$(/usr/gnu/bin/stat -c %s {be}{p})\" -gt {n} ]");
    assert!(
        boot[0].contains(&test("", 4)) && boot[0].contains(&test("/log", 2)),
        "{boot:?}"
    );
    let var = boot
        .iter()
        .find(|s| s.ends_with(&format!("umount {be}; }}")))
        .unwrap();
    assert!(var.contains(&test("", 4)), "{var}");
    let log = boot
        .iter()
        .find(|s| s.ends_with(&format!("umount {be}/log; }}")))
        .unwrap();
    assert!(log.contains(&test("/log", 2)), "{log}");
    // Run, with only the mount points there, and with a file more.
    let t = Tree::new("scn-oi-nested");
    let root = t.root().to_string_lossy().into_owned();
    t.dir("/d/log").dir("/d/share");
    let run = || {
        let s = test("", 4).replace(be, &format!("{root}/d")).replace(
            "/usr/gnu/bin/stat -c %s",
            "n() { echo $(($(ls -A \"$1\" | wc -l) + 2)); }; n",
        );
        std::process::Command::new("sh")
            .args(["-c", &s])
            .status()
            .unwrap()
            .success()
    };
    assert!(!run());
    t.dir("/d/adm");
    assert!(run());
}

/// `OmniOS`' inactive BEs: omnios58's, legacy, by the system's mount; its
/// own names kept where they have colons, and one whose clone direction is
/// the other way (omnios60's, after a promote).
#[test]
fn omnios_inactive_bes() {
    use crate::load::Stage;
    let with_sources = |v: &Value| {
        let mut v = v.clone();
        let (_, src, _) = crate::zfs_be::dump_sources_illumos(v.get("storage").unwrap());
        assert!(!src.is_empty());
        let list: Vec<Value> = src
            .iter()
            .map(crate::report::BackupSource::to_json)
            .collect();
        member(&mut v, "storage").put("backup_sources", list);
        v
    };
    // The inactive BE's a clone of the booted one's snapshot, and legacy.
    let v = with_sources(&corpus_dump("omnios58"));
    let b = illumos_load(&v, &[], &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = stage_text(&b, Stage::Mount);
    let at = "/mnt/bko-target/var/run/bko-be/omnios-r151058";
    assert!(
        m.ends_with(&format!(
            "mkdir -p {at}\nmount -F zfs rpool/ROOT/omnios-r151058 {at}\n"
        )),
        "{m}"
    );
    assert!(
        m.contains("zfs mount -O rpool/ROOT/omnios-r151058y\n")
            && m.matches("rpool/ROOT/").count() == 2,
        "{m}"
    );
    assert_eq!(
        be_notes(&b),
        [
            "ZFS: omnios-r151058 (rpool/ROOT/omnios-r151058) was a clone of omnios-r151058y's snapshots; it comes back as a full copy (no snapshot is remade)",
            "ZFS pool rpool: the inactive boot environments come back as full copies: about 398 MiB more than on the source",
        ]
    );
    // The same, its name with colons and the pool under another name here.
    let v = renamed(
        &corpus_dump("omnios58"),
        "omnios-r151058\"",
        "omnios-2026:11:03\"",
    );
    let b = illumos_load(&with_sources(&v), &[], &[("rpool", "rpool-bko")]);
    let m = stage_text(&b, Stage::Mount);
    let at = "/mnt/bko-target/var/run/bko-be/omnios-2026:11:03";
    assert!(
        m.contains(&format!(
            "mount -F zfs rpool-bko/ROOT/omnios-2026:11:03 {at}\n"
        )) && m.contains("zfs mount -O rpool-bko/ROOT/omnios-r151058y\n"),
        "{m}"
    );
    let boot = scripts_of(&b, Stage::Boot);
    assert!(
        boot[0].starts_with(
            "! [ \"$(zfs get -H -o value mounted rpool-bko/ROOT/omnios-2026:11:03)\" = yes ] || "
        ) && boot[0].ends_with(&format!("umount {at}; }}")),
        "{boot:?}"
    );
    // Booted the legacy one, the bootfs the one at `/`: `/` is the booted one's.
    let v = with_bootfs(&v, "rpool", "rpool/ROOT/omnios-2026:11:03");
    let v = with_sources(&v);
    let b = illumos_load(&v, &[], &[("rpool", "rpool-bko")]);
    let f = stage_text(&b, Stage::Format);
    assert!(
        f.contains("zpool set bootfs=rpool-bko/ROOT/omnios-r151058y rpool-bko\n"),
        "{f}"
    );
    assert!(
        scripts_of(&b, Stage::Boot)[0]
            .contains("then zpool set bootfs=rpool-bko/ROOT/omnios-2026:11:03 rpool-bko; else"),
    );
    // omnios60: the inactive one mounts by zfs-mount, the booted, legacy
    // one at the target.
    let v = corpus_dump("omnios60");
    let b = illumos_load(&v, &[], &[]);
    let m = stage_text(&b, Stage::Mount);
    let at = "/mnt/bko-target/var/run/bko-be/omnios-r151060-backup-1";
    assert!(
        m.contains("mount -F zfs rpool/ROOT/omnios-r151060 /mnt/bko-target\n")
            && m.ends_with(&format!(
                "mkdir -p {at}\n{} zfs-mount rpool/ROOT/omnios-r151060-backup-1 {at}\n",
                this_program()
            )),
        "{m}"
    );
    // Its activation pending: still the booted legacy one at `/`.
    let v = with_bootfs(&v, "rpool", "rpool/ROOT/omnios-r151060-backup-1");
    for v in [older_dump(&v), v] {
        let m = stage_text(&illumos_load(&v, &[], &[]), Stage::Mount);
        assert!(
            m.contains("mount -F zfs rpool/ROOT/omnios-r151060 /mnt/bko-target\n")
                && !m.contains("zfs mount -O rpool/ROOT/"),
            "{m}"
        );
    }
    // And a legacy bootfs of a machine booted from another legacy one.
    let mut v = with_dataset(
        &corpus_dump("omnios60"),
        "rpool/ROOT/omnios-r151060-backup-1",
        "mountpoint",
        "legacy",
    );
    v = with_bootfs(&v, "rpool", "rpool/ROOT/omnios-r151060-backup-1");
    // (with its sources, the other one's mounted too, the system's way)
    let other = format!("mount -F zfs rpool/ROOT/omnios-r151060-backup-1 {at}\n");
    for (v, bes) in [(older_dump(&v), 1), (with_sources(&v), 2)] {
        let m = stage_text(&illumos_load(&v, &[], &[]), Stage::Mount);
        assert!(
            m.contains("mount -F zfs rpool/ROOT/omnios-r151060 /mnt/bko-target\n")
                && m.matches("rpool/ROOT/").count() == bes
                && m.ends_with(&other) == (bes == 2),
            "{m}"
        );
    }
}

/// A second pool: its own bootfs is set as recorded, whatever is booted
/// (its datasets are the only ones `zpool set bootfs` takes), and the
/// restored boot environments' zpool.cache is said of it.
#[test]
fn openindiana_two_pools() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let mut v = with_bootfs(&v, "rpool", "rpool/ROOT/openindiana");
    let Some(Value::Arr(pools)) = v.at_mut(&["storage", "zfs", "tools", "imported_pools"]) else {
        unreachable!()
    };
    let mut other = pools[0].clone();
    other.put("name", "oldpool");
    member(&mut other, "properties").put("bootfs", "oldpool/ROOT/was");
    pools.push(other);
    let says = "the restored boot environments keep the source's zpool.cache: after booting one, data pools (oldpool) may need `zpool import`";
    for (v, noted) in [(older_dump(&v), false), (v.clone(), true)] {
        let b = openindiana_load(&v, &[]);
        let f = stage_text(&b, Stage::Format);
        assert!(
            f.contains("zpool set bootfs=rpool/ROOT/openindiana-1 rpool\n")
                && f.contains("zpool set bootfs=oldpool/ROOT/was oldpool\n"),
            "{f}"
        );
        assert_eq!(b.notes.iter().any(|n| n == says), noted);
    }
    // --pools rpool: nothing of oldpool's BE, its directory neither, is
    // restored; rpool's is, into its mount.
    let hinted = crate::json::parse(
        r#"{"path":"/var/run/bko-be/was","from":null,"device":null,"fstype":"zfs","source":"oldpool/ROOT/was","subvol":null,"mount":{"device":"oldpool/ROOT/was","fstype":"zfs","options":"ro"}}"#,
    )
    .unwrap();
    for alone in [false, true] {
        let mut v = v.clone();
        let mut list = arr(&v, &["storage", "backup_sources"]).to_vec();
        list.retain(|b| !(alone && b.get("mount").is_some()));
        list.push(hinted.clone());
        member(&mut v, "storage").put("backup_sources", list);
        let l = crate::load::layout::Layout::from_json(v).unwrap();
        let v = l.only_pools(&["rpool".to_string()]).layout.v;
        let b = openindiana_load(&v, &["--pools", "rpool", "--repo", "/srv/r"]);
        assert!(!stage_text(&b, Stage::Mount).contains("oldpool"));
        let globs = restore_globs(&b);
        assert!(globs.contains(&"!/var/run/bko-be/was/**".to_string()));
        if alone {
            assert_eq!(globs[..2], ["!/var/run/bko-be/**", "!/var/run/bko-be"]);
        } else {
            assert_eq!(globs[..4], OI_BE_GLOBS);
        }
        assert!(
            !globs[1..]
                .iter()
                .any(|g| !g.starts_with('!') && !g.starts_with("/var/run/bko-be/openindiana")),
            "{globs:?}"
        );
    }
}

/// The restore's globs for `openindiana`'s inactive BE, mounted.
const OI_BE_GLOBS: [&str; 4] = [
    "**",
    "!/var/run/bko-be/**",
    "/var/run/bko-be/openindiana",
    "/var/run/bko-be/openindiana/**",
];

/// The globs the restore runs with, in order: its `--glob`s or its glob
/// file's lines.
fn restore_globs(b: &crate::load::commands::Built) -> Vec<String> {
    let st = b.stage(crate::load::Stage::Restore);
    if let Some(c) = st
        .iter()
        .find(|c| c.write.as_deref().is_some_and(|w| w.ends_with(".globs")))
    {
        return c
            .stdin
            .as_deref()
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect();
    }
    st.iter()
        .flat_map(|c| c.argv.windows(2))
        .filter(|w| w[0] == "--glob")
        .map(|w| w[1].clone())
        .collect()
}

/// The restore on illumos: the BEs mounted first (again, if the boot stage
/// has unmounted them since), by zfs-mount, which takes a mounted one as it
/// is; then the archiver, kept to the BEs mounted, whatever the snapshot has.
#[test]
fn openindiana_restore_keeps_to_the_mounted_bes() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let lines = |b: &crate::load::commands::Built| {
        stage_text(b, Stage::Restore)
            .lines()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let b = openindiana_load(&v, &["--repo", "/srv/r"]);
    let got = lines(&b);
    let at = "/mnt/bko-target/var/run/bko-be/openindiana";
    let me = this_program();
    assert_eq!(
        got[..4],
        [
            format!("mkdir -p {at}"),
            format!("{me} zfs-mount rpool/ROOT/openindiana {at}"),
            format!("mkdir -p {at}/var"),
            format!("{me} zfs-mount rpool/ROOT/openindiana/var {at}/var"),
        ]
    );
    assert!(got.len() == 5 && got[4].contains("rustic-bko"), "{got:?}");
    assert_eq!(restore_globs(&b)[..4], OI_BE_GLOBS);
    // A legacy one too, by the pool's name here: `mount -F zfs` refuses a
    // dataset that's mounted already.
    let mut l = corpus_dump("omnios58");
    let (_, src, _) = crate::zfs_be::dump_sources_illumos(l.get("storage").unwrap());
    let list: Vec<Value> = src
        .iter()
        .map(crate::report::BackupSource::to_json)
        .collect();
    member(&mut l, "storage").put("backup_sources", list);
    let b = illumos_load(&l, &["--repo", "/srv/r"], &[("rpool", "rpool-bko")]);
    let at = "/mnt/bko-target/var/run/bko-be/omnios-r151058";
    assert_eq!(
        lines(&b)[..2],
        [
            format!("mkdir -p {at}"),
            format!("{me} zfs-mount rpool-bko/ROOT/omnios-r151058 {at}"),
        ]
    );
    // An older layout, and a newer backup's BEs: none of their files.
    let b = openindiana_load(&older_dump(&v), &["--repo", "/srv/r"]);
    assert_eq!(lines(&b).len(), 1);
    assert_eq!(
        restore_globs(&b)[..2],
        ["!/var/run/bko-be/**", "!/var/run/bko-be"]
    );
    // Elsewhere nothing of this.
    let b = illumos_load(&corpus_dump("freebsd14"), &["--repo", "/srv/r"], &[]);
    let globs = restore_globs(&b);
    assert!(
        !globs.is_empty() && !globs.iter().any(|g| g.contains("bko-be") || g == "**"),
        "{globs:?}"
    );
    // By hand it's said.
    let by_hand = |v: &Value, args: &[&str]| -> Vec<String> {
        openindiana_load(v, args)
            .stage(Stage::Restore)
            .iter()
            .filter_map(|c| c.why.clone())
            .filter(|w| w.contains("bko-be"))
            .collect()
    };
    let none = "no --repo: leave out /var/run/bko-be too (boot environments that aren't booted: none is mounted for the restore)";
    assert_eq!(by_hand(&v, &["--no-inactive-bes"]), [none]);
    assert_eq!(by_hand(&older_dump(&v), &[]), [none]);
    assert_eq!(
        by_hand(&v, &[]),
        [
            "no --repo: of /var/run/bko-be, restore only /var/run/bko-be/openindiana (mounted by the mount stage, unmounted by the boot stage), and only while mounted"
        ]
    );
}

/// Files the boot stage finds in a mount point it has unmounted (a restore
/// by hand, not mounted) are a warning each, and it goes on; /var/run keeps
/// its time.
#[test]
fn openindiana_leftover_be_files_are_a_warning() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let t = Tree::new("scn-oi-left");
    let root = t.root().to_string_lossy().into_owned();
    let target = format!("{root}/target");
    let b = openindiana_load(&v, &["--target", &target]);
    let scripts: Vec<String> = scripts_of(&b, Stage::Boot)[2..4]
        .iter()
        .map(|s| s.replace(RUN_DIR, &root))
        .collect();
    for left in [true, false] {
        t.dir("/target/var/run/bko-be/openindiana");
        if left {
            t.file("/target/var/run/bko-be/openindiana/etc", "x");
        } else {
            std::fs::remove_file(t.p("/target/var/run/bko-be/openindiana/etc")).unwrap();
        }
        let was = std::fs::metadata(t.p("/target/var/run"))
            .unwrap()
            .modified()
            .unwrap();
        for (s, at) in scripts.iter().zip(["bko-be/openindiana", "bko-be"]) {
            let o = std::process::Command::new("sh")
                .args(["-c", s])
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&o.stderr).into_owned();
            assert!(o.status.success(), "{s}: {said}");
            let warned = said.contains(&format!(
                "warning: {target}/var/run/{at} isn't empty, so it stays"
            ));
            assert_eq!(warned, left, "{said}");
        }
        assert_eq!(t.p("/target/var/run/bko-be").exists(), left);
        assert!(!t.p("/runref").exists());
        assert_eq!(
            std::fs::metadata(t.p("/target/var/run"))
                .unwrap()
                .modified()
                .unwrap(),
            was
        );
    }
}

/// A boot stage that stopped after its unmounts (bootadm failed): the tree
/// is still mounted and restored, so `--through boot` runs boot again and
/// no mount stage, whose `zfs mount` would refuse what's mounted.
#[test]
fn openindiana_boot_stage_stopped_after_its_unmounts() {
    use crate::load::{Parsed, Stage, layout::Layout, status};
    let (v, _) = openindiana_plan(true);
    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) =
        crate::load::parse_args(&["l.json", "--map", "c3t0d0=c3t0d0"].map(String::from))
    else {
        unreachable!()
    };
    let (t, runner) = openindiana(true);
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let state = |sys: &Sys, st: Stage| {
        let (rows, _) = status::rows(&l, &o, sys);
        let r = rows.into_iter().find(|r| r.0 == st).unwrap();
        (r.1, r.2)
    };
    // (What status reads mounts from is the system's it was built for; only
    // the mount points matter here.)
    let mount_list = |points: &[&str]| {
        let mut mnttab = String::from("x\t/\tufs\trw\t0\n");
        let mut mountinfo = String::new();
        for (i, at) in points.iter().enumerate() {
            let n = 40 + i;
            mnttab.push_str(&format!("ds{i}\t{at}\tzfs\trw\t0\n"));
            mountinfo.push_str(&format!("{n} 1 0:{n} / {at} rw - zfs ds{i} rw\n"));
        }
        t.file("/etc/mnttab", mnttab)
            .file("/proc/self/mountinfo", mountinfo)
            .file("/proc/swaps", "");
    };
    // Nothing mounted yet: not partly.
    mount_list(&[]);
    let (st, why) = state(&sys, Stage::Mount);
    assert_eq!(st, status::State::NotDone, "{why}");
    let live: Vec<String> = OI_LIVE
        .iter()
        .map(|(at, _)| format!("/mnt/bko-target{}", at.trim_end_matches('/')))
        .collect();
    mount_list(&live.iter().map(String::as_str).collect::<Vec<_>>());
    t.file("/mnt/bko-target/etc/vfstab", "#device\n");
    assert!(!sys.exists(&status::boot_marker()));
    for (st, want) in [
        (Stage::Mount, status::State::Done),
        (Stage::Restore, status::State::Done),
        (Stage::Boot, status::State::NotDone),
        (Stage::Close, status::State::NotDone),
    ] {
        let (got, why) = state(&sys, st);
        assert_eq!(got, want, "{st:?}: {why}");
    }
    // A BE mounted alone is no part of the tree.
    mount_list(&["/mnt/bko-target/var/run/bko-be/openindiana"]);
    let (got, why) = state(&sys, Stage::Mount);
    assert_eq!(got, status::State::NotDone, "{why}");
}

/// --no-inactive-bes: the BE is made and comes back empty, its backup's
/// files aren't restored, and nothing of it is mounted; only illumos has it.
#[test]
fn openindiana_no_inactive_bes() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let b = openindiana_load(&v, &["--repo", "/srv/r", "--no-inactive-bes"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(be_notes(&b), [OI_EMPTY]);
    assert!(
        !stage_text(&b, Stage::Mount).contains("bko-be")
            && !stage_text(&b, Stage::Boot).contains("bko-be")
    );
    assert_eq!(
        restore_globs(&b)[..2],
        ["!/var/run/bko-be/**", "!/var/run/bko-be"]
    );
    assert!(!stage_text(&b, Stage::Restore).contains("zfs-mount"));
    // Elsewhere it's refused.
    let b = illumos_load(&corpus_dump("freebsd14"), &["--no-inactive-bes"], &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p == "--no-inactive-bes is for an illumos layout's boot environments; this layout isn't illumos'"),
        "{:?}",
        b.problems
    );
}

/// The full copies' room: none said when they take little more, a note above
/// 64 MiB, a problem where they don't fit, which --no-inactive-bes lifts.
#[test]
fn openindiana_full_copies_room() {
    const GIB: u64 = 1 << 30;
    let (v, _) = openindiana_plan(true);
    // rpool: 4 GiB used (2 of them ROOT's), FREE left.  Each BE's root is
    // 1.5 GiB, and the booted one is a clone: it shares all but a little.
    let plan = |referenced: u64, free: u64, args: &[&str]| {
        let mut v = v.clone();
        for (ds, k, x) in [
            ("rpool", "used", 4 * GIB),
            ("rpool", "available", free),
            ("rpool/ROOT", "used", 2 * GIB),
            ("rpool/ROOT/openindiana", "referenced", referenced),
            ("rpool/ROOT/openindiana-1", "referenced", referenced),
        ] {
            v = with_dataset(&v, ds, k, x);
        }
        let b = openindiana_load(&v, args);
        let notes: Vec<String> = be_notes(&b)
            .into_iter()
            .filter(|n| n.contains("full copies: about"))
            .map(str::to_string)
            .collect();
        (notes, b.problems.clone())
    };
    assert_eq!(plan(GIB, GIB, &[]), (vec![], vec![]));
    assert_eq!(plan(GIB + (20 << 20), GIB, &[]), (vec![], vec![]));
    assert_eq!(
        plan(GIB + GIB / 2, 10 * GIB, &[]),
        (
            vec!["ZFS pool rpool: the inactive boot environments come back as full copies: about 1 GiB more than on the source".to_string()],
            vec![]
        )
    );
    // (The swap zvol keeps its own 1.0 GiB; the dump zvol's 1000 bytes.)
    let (notes, problems) = plan(4 * GIB, GIB, &[]);
    assert_eq!(notes, Vec::<String>::new());
    assert_eq!(
        problems,
        [
            "ZFS pool rpool: the boot environments that aren't booted come back as full copies, and with them the pool needs about 8 GiB, of the 5 GiB it has; give --no-inactive-bes to restore without them (they come back empty), or destroy those not needed (beadm destroy), dump and back up again"
        ]
    );
    assert_eq!(plan(4 * GIB, GIB, &["--no-inactive-bes"]), (vec![], vec![]));
}

/// A zone's boot environment, which no source reaches: noted.
#[test]
fn openindiana_zone_bes_noted() {
    let (v, _) = openindiana_plan(true);
    let mut v = v.clone();
    let Some(Value::Arr(list)) = v.at_mut(&["storage", "zfs", "tools", "datasets"]) else {
        unreachable!()
    };
    let mut z = list
        .iter()
        .find(|d| d.get_str("name") == Some("rpool/ROOT/openindiana"))
        .unwrap()
        .clone();
    z.put("name", "rpool/zones/web/ROOT/zbe-1");
    z.put("mountpoint", "legacy");
    member(&mut z, "properties").put(
        "org.opensolaris.libbe:parentbe",
        crate::json::Obj::new()
            .set("value", "01d1a000-0000-4000-8000-000000000005")
            .set("source", "local"),
    );
    list.push(z);
    assert!(
        be_notes(&openindiana_load(&v, &[])).contains(
            &"zone boot environment rpool/zones/web/ROOT/zbe-1 of boot environment openindiana isn't in the backup: it comes back empty"
        )
    );
}

/// `storage.backup_sources` of V: each path, its `from`, dataset and the
/// mount's command.
fn illumos_sources(v: &Value) -> Vec<(String, Option<String>, String, Option<String>)> {
    arr(v, &["storage", "backup_sources"])
        .iter()
        .map(|b| {
            let str_of = |k: &str| b.get(k).and_then(Value::as_str).map(str::to_string);
            let cmd = b
                .at(&["mount", "command"])
                .and_then(Value::as_array)
                .map(|c| {
                    c.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                });
            (
                str_of("path").unwrap(),
                str_of("from"),
                str_of("source").unwrap(),
                cmd,
            )
        })
        .collect()
}

/// The live mounts of `openindiana`'s machine as backup sources.
const OI_LIVE: [(&str, &str); 6] = [
    ("/", "rpool/ROOT/openindiana-1"),
    ("/export", "rpool/export"),
    ("/export/home", "rpool/export/home"),
    ("/export/home/tester", "rpool/export/home/tester"),
    ("/rpool", "rpool"),
    ("/var", "rpool/ROOT/openindiana-1/var"),
];

fn oi_live_sources() -> Vec<(String, Option<String>, String, Option<String>)> {
    OI_LIVE
        .iter()
        .map(|(p, ds)| (p.to_string(), Some(p.to_string()), ds.to_string(), None))
        .collect()
}

/// The inactive BE's two datasets as backup sources.
fn oi_be_sources() -> Vec<(String, Option<String>, String, Option<String>)> {
    ["", "/var"]
        .iter()
        .map(|c| {
            let (at, ds) = (
                format!("/var/run/bko-be/openindiana{c}"),
                format!("rpool/ROOT/openindiana{c}"),
            );
            let cmd = format!("bko-holt zfs-mount -r {ds} {at}");
            (at, None, ds, Some(cmd))
        })
        .collect()
}

/// `openindiana` with ROWS more in mnttab (source, mount point), their
/// datasets mounted=yes.
fn openindiana_mounting(rows: &[(&str, &str)]) -> (Tree, FakeRunner) {
    let (t, mut runner) = openindiana(true);
    let mut mnttab = std::fs::read_to_string(t.p("/etc/mnttab")).unwrap();
    let key = runner
        .answers
        .keys()
        .find(|k| k.starts_with("zfs list -H -p"))
        .unwrap()
        .clone();
    let mut list = runner.answers[&key].clone();
    for (ds, at) in rows {
        mnttab.push_str(&format!(
            "{ds}\t{at}\tzfs\tro,nodevices,nosetuid,nonbmand,noexec,xattr,atime,dev=4010009\t0\n"
        ));
        list = list
            .lines()
            .map(|l| {
                if l.starts_with(&format!("{ds}\t")) {
                    l.replacen("\tnoauto\tno\t", "\tnoauto\tyes\t", 1) + "\n"
                } else {
                    format!("{l}\n")
                }
            })
            .collect();
    }
    t.file("/etc/mnttab", &mnttab);
    runner.answers.insert(key, list);
    (t, runner)
}

/// What the dump says of each of rpool/ROOT's datasets' `mounted`.
fn oi_be_mounted(v: &Value) -> Vec<(&str, &str)> {
    arr(v, &["storage", "zfs", "tools", "datasets"])
        .iter()
        .filter(|d| s(d, &["name"]).starts_with("rpool/ROOT/"))
        .map(|d| (s(d, &["name"]), s(d, &["mounted"])))
        .collect()
}

/// The dump's backup sources on illumos: the live ZFS mounts, and the
/// inactive BE's root and /var at /var/run/bko-be, with the command that
/// mounts them.
#[test]
fn openindiana_backup_sources() {
    let (v, _) = openindiana_plan(true);
    let want = [oi_live_sources(), oi_be_sources()].concat();
    assert_eq!(illumos_sources(&v), want);
    let be = &arr(&v, &["storage", "backup_sources"])[6];
    assert_eq!(
        be.compact(),
        r#"{"path":"/var/run/bko-be/openindiana","from":null,"device":null,"fstype":"zfs","source":"rpool/ROOT/openindiana","subvol":null,"mount":{"device":"rpool/ROOT/openindiana","fstype":"zfs","options":"ro,nodevices,nosetuid,noexec","command":["bko-holt","zfs-mount","-r","rpool/ROOT/openindiana","/var/run/bko-be/openindiana"]},"note":"ZFS boot environment openindiana (not booted): a backup mounts it read-only here"}"#
    );
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// Dumped while a backup's mounts are up: the same sources, and the BE's
/// datasets recorded as not mounted, so that no load mounts them over the
/// booted BE's at `/` and /var.
#[test]
fn openindiana_dumped_with_the_be_mounted() {
    use crate::load::{Stage, commands::Cmd};
    let (t, runner) = openindiana_mounting(&[
        ("rpool/ROOT/openindiana", "/var/run/bko-be/openindiana"),
        (
            "rpool/ROOT/openindiana/var",
            "/var/run/bko-be/openindiana/var",
        ),
    ]);
    let (v, b) = openindiana_with(&t, runner);
    assert_eq!(
        illumos_sources(&v),
        [oi_live_sources(), oi_be_sources()].concat()
    );
    assert_eq!(
        oi_be_mounted(&v),
        [
            ("rpool/ROOT/openindiana", "no"),
            ("rpool/ROOT/openindiana/var", "no"),
            ("rpool/ROOT/openindiana-1", "yes"),
            ("rpool/ROOT/openindiana-1/var", "yes"),
        ]
    );
    // storage.mounts has them as they were.
    assert!(
        arr(&v, &["storage", "mounts"])
            .iter()
            .any(|m| s(m, &["target"]) == "/var/run/bko-be/openindiana/var")
    );
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        m.contains("zfs mount -O rpool/ROOT/openindiana-1\n")
            && !m.contains("zfs mount -O rpool/ROOT/openindiana\n")
            && !m.contains("zfs mount -O rpool/ROOT/openindiana/var\n"),
        "{m}"
    );
}

/// The inactive BE mounted by someone else: busy, no source and a warning;
/// its mount is no live source either.
#[test]
fn openindiana_dumped_with_the_be_busy() {
    let (t, runner) = openindiana_mounting(&[("rpool/ROOT/openindiana/var", "/mnt/x")]);
    let (v, _) = openindiana_with(&t, runner);
    assert_eq!(illumos_sources(&v), oi_live_sources());
    assert!(oi_be_mounted(&v)[..2].iter().all(|(_, m)| *m == "no"));
    let w = arr(&v, &["warnings"]);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].as_str().unwrap().starts_with(
            "ZFS boot environment openindiana is mounted (rpool/ROOT/openindiana/var at /mnt/x), so a backup can't mount it under /var/run/bko-be"
        ),
        "{w:?}"
    );
}

/// The other BE activated and not rebooted into: still an inactive one with
/// its sources, the booted one's being live, and a warning.
#[test]
fn openindiana_dumped_with_an_activation_pending() {
    let (t, mut runner) = openindiana(true);
    let key = "zpool get -H -p -o property,value,source all rpool";
    let pool = runner.answers[key].replace("openindiana-1\t", "openindiana\t");
    runner.answers.insert(key.to_string(), pool);
    let (v, _) = openindiana_with(&t, runner);
    assert_eq!(
        illumos_sources(&v),
        [oi_live_sources(), oi_be_sources()].concat()
    );
    let w = arr(&v, &["warnings"]);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].as_str().unwrap().starts_with(
            "ZFS pool rpool: its bootfs is rpool/ROOT/openindiana, but the booted boot environment is rpool/ROOT/openindiana-1 (activated, not rebooted yet): a backup reads rpool/ROOT/openindiana from its own source"
        ),
        "{w:?}"
    );
}

/// The corpus' illumos dumps: one BE booted in each, and the inactive ones,
/// as each clone direction and mountpoint (legacy, `/`) has them.  Those
/// dumps have none of their BEs busy, and no zones.  The ones dumped since
/// `dump` lists BEs (`omnios60`, its mirror and `oi2610`, whose BEs have a
/// /var each and colons in two of their names) carry just these sources.
#[test]
fn illumos_corpus_boot_environments() {
    use crate::zfs_be;
    let mount = "ro,nodevices,nosetuid,noexec";
    let (oi, oi_nov) = ("openindiana", "openindiana-2026:11:16");
    let (oi_var, oi_nov_var) = (format!("{oi}/var"), format!("{oi_nov}/var"));
    // (guest, the booted one, the others' datasets under rpool/ROOT by path
    // with whether bko-holt's helper mounts them, dumped with its sources)
    for (guest, booted, inactive, listed) in [
        (
            "omnios58",
            "rpool/ROOT/omnios-r151058y",
            vec![("omnios-r151058", false)],
            false,
        ),
        (
            "omnios58-mirror",
            "rpool/ROOT/omnios-r151058",
            vec![],
            false,
        ),
        (
            "omnios60",
            "rpool/ROOT/omnios-r151060",
            vec![("omnios-r151060-backup-1", true)],
            true,
        ),
        (
            "omnios60-mirror",
            "rpool/ROOT/omnios-r151060",
            vec![("omnios-r151060-backup-1", true)],
            true,
        ),
        (
            "oi2610",
            "rpool/ROOT/openindiana-2026:12:02",
            vec![
                (oi, true),
                (oi_nov, true),
                (&oi_nov_var, true),
                (&oi_var, true),
            ],
            true,
        ),
        ("oi2610-bios", "rpool/ROOT/b5afac2a", vec![], false),
    ] {
        let v = corpus_dump(guest);
        let st = v.get("storage").unwrap();
        let (bes, src, warnings) = zfs_be::dump_sources_illumos(st);
        assert!(warnings.is_empty(), "{guest}: {warnings:?}");
        assert_eq!(
            bes.iter()
                .filter(|b| !b.inactive())
                .map(|b| b.dataset.as_str())
                .collect::<Vec<_>>(),
            [booted],
            "{guest}"
        );
        let mut src = src;
        src.sort_by(|a, b| a.path.cmp(&b.path));
        let got: Vec<_> = src
            .iter()
            .map(|b| {
                let m = b.mount.as_ref().unwrap();
                assert_eq!(m.options, mount, "{guest}");
                (b.path.clone(), b.source.clone(), m.command.is_some())
            })
            .collect();
        let want: Vec<_> = inactive
            .iter()
            .map(|(n, helper)| {
                (
                    format!("/var/run/bko-be/{n}"),
                    format!("rpool/ROOT/{n}"),
                    *helper,
                )
            })
            .collect();
        assert_eq!(got, want, "{guest}");
        // What the dump has of them is what the rule says now; before the
        // rule, a dump had no sources.
        let dumped: Vec<_> = st
            .get("backup_sources")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|b| b.get("mount").is_some())
            .cloned()
            .collect();
        assert_eq!(
            dumped,
            src.iter()
                .filter(|_| listed)
                .map(crate::report::BackupSource::to_json)
                .collect::<Vec<_>>(),
            "{guest}"
        );
        assert_eq!(st.get("backup_sources").is_some(), listed, "{guest}");
    }
}

/// No tmpfs at /var/run: no BE sources, one warning; the live ones stay.
/// A snapshot's mount (.zfs) is no source.
#[test]
fn openindiana_var_run_not_a_tmpfs() {
    let (t, runner) = openindiana_mounting(&[(
        "rpool/export/home@daily",
        "/export/home/.zfs/snapshot/daily",
    )]);
    let mnttab = std::fs::read_to_string(t.p("/etc/mnttab")).unwrap();
    t.file(
        "/etc/mnttab",
        mnttab.replace("swap\t/var/run\ttmpfs\txattr,dev=8b40003\t0\n", ""),
    );
    let (v, _) = openindiana_with(&t, runner);
    assert_eq!(illumos_sources(&v), oi_live_sources());
    let w = arr(&v, &["warnings"]);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].as_str()
            .unwrap()
            .starts_with("/var/run isn't a tmpfs, so a backup has no place to mount the boot environments that aren't booted (openindiana): "),
        "{w:?}"
    );
}

/// The same machine booted by BIOS (as oi2610-bios is): installboot puts
/// the restored system's gptzfsboot in rpool's slice, after the archive.
#[test]
fn openindiana_bios() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = openindiana_plan(false);
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let frag = bt.find("/etc/versions/build.bko-holt && ").expect(&bt);
    let archive = bt
        .find("bootadm update-archive -R /mnt/bko-target\n")
        .expect(&bt);
    let gone = bt
        .find("rm -f /mnt/bko-target/etc/versions/build.bko-holt")
        .expect(&bt);
    let ib = bt
        .find("installboot -f -b /mnt/bko-target/boot /dev/rdsk/c4t0d0s1\n")
        .expect(&bt);
    assert!(frag < archive && archive < gone && archive < ib, "{bt}");
    assert_eq!(bt.matches("installboot").count(), 1, "{bt}");
}

/// `OpenIndiana`'s report with RUNNER's answers, and its plan onto c4t0d0.
fn openindiana_with(t: &Tree, runner: FakeRunner) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let os = crate::other::os_release(&sys);
    let v = crate::other::illumos::report(
        &sys,
        crate::other::Family::Illumos,
        os.as_ref(),
        "2026-11-14T00:00:00Z",
    );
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
                pairs: vec![("c3t0d0".into(), "c4t0d0".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// No prtconf to tell UEFI from BIOS: the firmware is unknown, not bios,
/// with a warning saying why, and load refuses the dump rather than put
/// BIOS boot blocks on a UEFI machine.  The same for a prtconf that fails.
#[test]
fn openindiana_without_prtconf_is_refused() {
    let (t, runner) = openindiana(true);
    let (v, b) = openindiana_with(&t, runner.without("prtconf"));
    assert_eq!(s(&v, &["firmware", "mode"]), "unknown");
    assert_eq!(s(&v, &["boot", "loader", "firmware"]), "unknown");
    let w = arr(&v, &["warnings"]);
    assert!(w.contains(&Value::from("the firmware mode (UEFI or BIOS) can't be told: prtconf isn't installed; the dump says unknown, and bko-holt load refuses it")), "{w:?}");
    let refused = "the dump couldn't tell UEFI from BIOS (its firmware mode is unknown; its warnings say why), so load can't choose the boot code to install: dump again once that tool works";
    assert!(b.problems.iter().any(|p| p == refused), "{:?}", b.problems);

    let (t, mut runner) = openindiana(true);
    runner.answers.remove("prtconf -v");
    let (v, b) = openindiana_with(&t, runner);
    assert_eq!(s(&v, &["firmware", "mode"]), "unknown");
    assert!(arr(&v, &["warnings"]).contains(&Value::from("the firmware mode (UEFI or BIOS) can't be told: `prtconf -v` failed; the dump says unknown, and bko-holt load refuses it")));
    assert!(b.problems.iter().any(|p| p == refused), "{:?}", b.problems);
}

/// illumos with its root pool mounted (mnttab) and no zpool: the dump
/// says so and has no backup sources, and load refuses it.
#[test]
fn openindiana_without_zpool_is_refused() {
    let (t, runner) = openindiana(true);
    let (v, b) = openindiana_with(&t, runner.without("zpool"));
    assert_eq!(v.at(&["storage", "backup_sources"]), None);
    let e = s(&v, &["storage", "zfs", "tools", "error"]);
    assert!(
        e.starts_with("ZFS file systems are mounted, but zpool isn't installed, "),
        "{e}"
    );
    assert!(
        b.problems.contains(&format!("ZFS: {e}")),
        "{:?}",
        b.problems
    );
}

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

/// `TrueNAS`'s dump and plan: the source disks going to sda (sdb, sdc);
/// `extra`, more of load's arguments; `pool_names`, the mapping's renames.
fn truenas_plan(
    mirror: bool,
    extra: &[&str],
    pool_names: &[(&str, &str)],
) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let (t, runner) = truenas(mirror);
    let v = run(&t, true, runner);
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let only = (!o.pools.is_empty()).then(|| l.only_pools(&o.pools));
    let l = only.map_or(l, |x| x.layout);
    let mut pairs: Vec<(String, String)> = vec![("vda".into(), "sda".into())];
    if mirror {
        pairs.push(("vdb".into(), "sdb".into()));
        if l.disk("vdc").is_some() {
            pairs.push(("vdc".into(), "sdc".into()));
        }
    }
    let m = Mapping {
        pairs,
        pool_names: pool_names
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        ..Mapping::default()
    };
    (v, commands::build(&l, &o, &m))
}

/// `TrueNAS` 25.10, one UEFI disk, three BEs: the inactive BEs in
/// `backup_sources` with their read-only mounts, boot.truenas, the ESP read
/// though nothing mounts it, os.product; the plan makes every BE's
/// datasets writable, mounts each inactive BE under run/bko-be and takes
/// it away again, holds readonly=on until the boot stage's end, and
/// reinstalls GRUB both ways with one update-grub and no initramfs.
#[test]
fn truenas_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = truenas_plan(false, &[], &[]);
    assert_eq!(s(&v, &["os", "id"]), "debian");
    assert_eq!(s(&v, &["os", "version_id"]), "12");
    assert_eq!(s(&v, &["os", "product"]), "TrueNAS 25.10.8");
    for (p, ver) in [
        ("grub-pc", "2.06-13+deb12u1"),
        ("grub-efi-amd64-bin", "2.06-13+deb12u1"),
        ("middlewared", "25.10.8"),
        ("truenas", "25.10.8"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    // The inactive BEs' sources: no `from`, their read-only mount.
    let src = arr(&v, &["storage", "backup_sources"]);
    let hinted: Vec<(&str, &str, &str)> = src
        .iter()
        .filter(|b| b.get("from").unwrap().is_null())
        .map(|b| {
            (
                s(b, &["path"]),
                s(b, &["mount", "device"]),
                s(b, &["mount", "options"]),
            )
        })
        .collect();
    assert_eq!(hinted.len(), 2 * 16, "{hinted:?}");
    assert!(
        hinted.contains(&(
            "/run/bko-be/25.10.6",
            "boot-pool/ROOT/25.10.6",
            "ro,nodev,nosuid,noexec"
        )),
        "{hinted:?}"
    );
    assert!(
        hinted.contains(&(
            "/run/bko-be/25.10.6/usr",
            "boot-pool/ROOT/25.10.6/usr",
            "ro,zfsutil,nodev,nosuid,noexec"
        )),
        "{hinted:?}"
    );
    assert!(
        hinted.contains(&(
            "/run/bko-be/25.10.7/var/local/ca-certificates",
            "boot-pool/ROOT/25.10.7/var/ca-certificates",
            "ro,zfsutil,nodev,nosuid,noexec"
        )),
        "{hinted:?}"
    );
    assert!(
        !hinted.iter().any(|h| h.0.contains("25.10.8")),
        "{hinted:?}"
    );
    let first = src
        .iter()
        .find(|b| s(b, &["path"]) == "/run/bko-be/25.10.6")
        .unwrap();
    assert_eq!(
        s(first, &["note"]),
        "ZFS boot environment 25.10.6 (not booted): a backup mounts it read-only here"
    );
    assert_eq!(s(first, &["fstype"]), "zfs");
    // The legacy datasets mounted on the source: sources at their paths.
    let netdata = format!("boot-pool/.system/netdata-{TN_UUID}");
    for (p, ds) in [
        ("/boot/grub", "boot-pool/grub"),
        ("/var/db/system", "boot-pool/.system"),
        ("/var/db/system/cores", "boot-pool/.system/cores"),
        ("/var/db/system/netdata", netdata.as_str()),
        ("/", "boot-pool/ROOT/25.10.8"),
        ("/usr", "boot-pool/ROOT/25.10.8/usr"),
    ] {
        assert!(
            src.iter()
                .any(|b| s(b, &["path"]) == p && s(b, &["source"]) == ds && s(b, &["from"]) == p),
            "{p}"
        );
    }
    // .system/cores, mounted twice: backed up once, at its first path.
    assert_eq!(
        src.iter()
            .filter(|b| s(b, &["source"]) == "boot-pool/.system/cores")
            .count(),
        1
    );
    assert!(
        !src.iter()
            .any(|b| s(b, &["path"]) == "/var/lib/systemd/coredump")
    );
    let cores = src
        .iter()
        .find(|b| s(b, &["path"]) == "/var/db/system/cores")
        .unwrap();
    assert_eq!(
        s(cores, &["note"]),
        "ZFS dataset boot-pool/.system/cores is also mounted at /var/lib/systemd/coredump: backed up here only, once"
    );
    // boot.truenas: every BE, its version (read from its own etc), kernel,
    // keep and clones.
    let tn = v.at(&["boot", "truenas"]).unwrap();
    let bes = arr(tn, &["bes"]);
    let got: Vec<(&str, &str, &str, bool)> = bes
        .iter()
        .map(|b| {
            (
                s(b, &["name"]),
                s(b, &["version"]),
                s(b, &["keep"]),
                b.get("active").unwrap().as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            ("25.10.6", "25.10.6", "True", false),
            ("25.10.7", "25.10.7", "False", false),
            ("25.10.8", "25.10.8", "False", true)
        ]
    );
    assert!(bes.iter().all(|b| s(b, &["kernel"]) == TN_KV));
    assert_eq!(arr(&bes[2], &["clones"]).len(), 5);
    assert_eq!(
        s(&bes[2], &["clones", "1", "origin"]),
        "boot-pool/ROOT/25.10.7/data@install-2026-09-02"
    );
    assert_eq!(s(tn, &["esps", "0", "device"]), "vda2");
    assert_eq!(s(tn, &["esps", "0", "label"]), "EFI");
    // The ESP in boot.esps, mounted nowhere, with its files.
    let esps = arr(&v, &["boot", "esps"]);
    assert_eq!(esps.len(), 1);
    assert_eq!(s(&esps[0], &["device"]), "vda2");
    assert!(esps[0].get("mounted_at").unwrap().is_null());
    let files: Vec<&str> = arr(&esps[0], &["contents", "files"])
        .iter()
        .map(|f| s(f, &["path"]))
        .collect();
    assert!(
        files.contains(&"EFI/debian/grubx64.efi") && files.contains(&"EFI/boot/bootx64.efi"),
        "{files:?}"
    );
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(w.is_empty(), "{w:?}");

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| -> String { b.stage(st).iter().map(Cmd::shell).collect() };
    // readonly=on nowhere before the boot stage; there, once for each of
    // the 4 read-only datasets of each BE, after everything else.
    for st in [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
        Stage::Restore,
    ] {
        assert!(!text(st).contains("readonly=on"), "{st:?}: {}", text(st));
    }
    let fmt = text(Stage::Format);
    assert!(
        !fmt.contains(" -t ") || !fmt.contains("zpool create -f -d -o cachefile=none -t"),
        "{fmt}"
    );
    let asm = text(Stage::Assemble);
    assert!(
        asm.lines().any(|l| l.starts_with("zpool create ")
            && l.contains("-o compatibility=grub2")
            && l.contains(" boot-pool /dev/sda3")
            && !l.contains(" -t ")),
        "{asm}"
    );
    for be in ["25.10.6", "25.10.7", "25.10.8"] {
        assert!(
            fmt.lines().any(|l| l.starts_with("zfs create -u ")
                && l.ends_with(&format!(" boot-pool/ROOT/{be}"))
                && l.contains("truenas:kernel_version=")
                && l.contains("zectl:keep=")),
            "{be}: {fmt}"
        );
        for (c, _) in TN_CHILDREN {
            assert!(
                fmt.lines().any(|l| l.starts_with("zfs create -u ")
                    && l.ends_with(&format!(" boot-pool/ROOT/{be}/{c}"))),
                "{be}/{c}: {fmt}"
            );
        }
    }
    assert!(
        fmt.contains("zpool set bootfs=boot-pool/ROOT/25.10.8 boot-pool\n"),
        "{fmt}"
    );
    assert!(
        fmt.lines().any(|l| l.starts_with("mkfs.fat ")
            && l.contains("-i 7E570001")
            && l.contains("-n EFI")
            && l.ends_with("/dev/sda2")),
        "{fmt}"
    );
    let bt = text(Stage::Boot);
    let ro: Vec<&str> = bt
        .lines()
        .filter(|l| l.starts_with("zfs set readonly=on "))
        .collect();
    assert_eq!(ro.len(), 3 * 4, "{bt}");
    assert!(
        ro.contains(&"zfs set readonly=on boot-pool/ROOT/25.10.6")
            && ro.contains(&"zfs set readonly=on boot-pool/ROOT/25.10.8/usr"),
        "{ro:?}"
    );
    let last_ro = bt.rfind("zfs set readonly=on").unwrap();
    assert!(
        bt[last_ro..].lines().count() == 1,
        "readonly=on comes last: {bt}"
    );
    assert!(
        bt.find("zfs set readonly=on").unwrap() > bt.find("update-grub").unwrap()
            && bt.find("zfs set readonly=on").unwrap() > bt.find("efibootmgr").unwrap(),
        "{bt}"
    );
    // Mounts: the booted BE at /, its children by zfs mount, the legacy
    // datasets by mount, each inactive BE at run/bko-be.
    let mt = text(Stage::Mount);
    assert!(
        mt.contains("mount -t zfs boot-pool/ROOT/25.10.8 /mnt/bko-target\n"),
        "{mt}"
    );
    assert!(
        mt.contains("zfs mount boot-pool/ROOT/25.10.8/usr\n"),
        "{mt}"
    );
    assert!(
        mt.contains("mount -t zfs boot-pool/grub /mnt/bko-target/boot/grub\n")
            && mt.contains("mount -t zfs boot-pool/.system /mnt/bko-target/var/db/system\n")
            && mt.contains(
                "mount -t zfs boot-pool/.system/cores /mnt/bko-target/var/db/system/cores\n"
            ),
        "{mt}"
    );
    assert!(
        mt.contains(&format!(
            "mount -t zfs {netdata} /mnt/bko-target/var/db/system/netdata\n"
        )),
        "{mt}"
    );
    assert_eq!(mt.matches("boot-pool/grub /mnt").count(), 1, "{mt}");
    assert_eq!(
        mt.matches("mount -t zfs boot-pool/.system/cores ").count(),
        1,
        "{mt}"
    );
    assert!(!mt.contains("coredump"), "{mt}");
    assert!(b.notes.iter().any(|n| n == "ZFS dataset boot-pool/.system/cores was also mounted at /var/lib/systemd/coredump on the source: mounted at /var/db/system/cores only here (its files are restored once; the restored system mounts it again)"), "{:?}", b.notes);
    assert!(
        !b.notes.iter().any(|n| n.contains("/boot/grub")),
        "{:?}",
        b.notes
    );
    for be in ["25.10.6", "25.10.7"] {
        let root = mt
            .find(&format!(
                "mount -t zfs boot-pool/ROOT/{be} /mnt/bko-target/run/bko-be/{be}\n"
            ))
            .expect(&mt);
        let usr = mt.find(&format!("mount -t zfs -o zfsutil boot-pool/ROOT/{be}/usr /mnt/bko-target/run/bko-be/{be}/usr\n")).expect(&mt);
        let ca = mt.find(&format!("mount -t zfs -o zfsutil boot-pool/ROOT/{be}/var/ca-certificates /mnt/bko-target/run/bko-be/{be}/var/local/ca-certificates\n")).expect(&mt);
        assert!(
            mt.find(&format!("mkdir -p /mnt/bko-target/run/bko-be/{be}\n"))
                .unwrap()
                < root
                && root < usr
                && usr < ca,
            "{mt}"
        );
        assert!(
            !mt.contains(&format!("zfs mount boot-pool/ROOT/{be}")),
            "{mt}"
        );
        // Unmounted at the boot stage's start, deepest first, then rmdir.
        let u_ca = bt
            .find(&format!(
                "umount /mnt/bko-target/run/bko-be/{be}/var/local/ca-certificates'\n"
            ))
            .expect(&bt);
        let u_root = bt
            .find(&format!("umount /mnt/bko-target/run/bko-be/{be}'\n"))
            .expect(&bt);
        let rm = bt
            .find(&format!("rmdir /mnt/bko-target/run/bko-be/{be}'\n"))
            .expect(&bt);
        assert!(u_ca < u_root && u_root < rm, "{bt}");
    }
    let rm_all = bt
        .find("sh -c '[ ! -d /mnt/bko-target/run/bko-be ] || rmdir /mnt/bko-target/run/bko-be'\n")
        .expect(&bt);
    assert!(
        rm_all
            < bt.find("mount --rbind --make-rslave /run /mnt/bko-target/run")
                .unwrap(),
        "{bt}"
    );
    assert!(!bt.contains("rm -rf /mnt/bko-target/run"), "{bt}");
    // The truenas arm: no initramfs, i386-pc on the disk, x86_64-efi on
    // its ESP with the fallback copy, one update-grub, the NVRAM entry.
    assert!(
        !bt.contains("update-initramfs") && !bt.contains("truenas-initrd"),
        "{bt}"
    );
    assert_eq!(
        bt.matches("grub-install --target=i386-pc /dev/sda\n")
            .count(),
        1,
        "{bt}"
    );
    assert_eq!(bt.matches("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --recheck --no-floppy --no-nvram\n").count(), 1, "{bt}");
    let m = bt
        .find("mount -t vfat /dev/sda2 /mnt/bko-target/boot/efi\n")
        .expect(&bt);
    let cp = bt.find("cp /mnt/bko-target/boot/efi/EFI/debian/grubx64.efi /mnt/bko-target/boot/efi/EFI/boot/bootx64.efi\n").expect(&bt);
    let um = bt.find("umount /mnt/bko-target/boot/efi\n").expect(&bt);
    assert!(
        m < cp && cp < um && um < bt.find("update-grub").unwrap(),
        "{bt}"
    );
    assert_eq!(bt.matches("update-grub").count(), 1, "{bt}");
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/sda --part 2 --label TrueNAS-0 --loader '\\EFI\\debian\\grubx64.efi'\n"), "{bt}");
    assert!(b.notes.iter().any(|n| n == "TrueNAS: 3 boot environments restored (active 25.10.8); GRUB reinstalled on 1 disk and 1 ESP, its menu rebuilt"), "{:?}", b.notes);
    assert!(b.notes.iter().any(|n| n == "ZFS: 25.10.8's datasets audit, data, home, root, var/log were clones of 25.10.7's snapshots; they come back as full copies (no snapshot is remade)"), "{:?}", b.notes);
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("ZFS: 25.10.7's datasets audit, data")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|n| n.starts_with("ZFS: 25.10.6's")),
        "{:?}",
        b.notes
    );
    assert!(
        !text(Stage::Format).contains("@"),
        "no snapshot or clone is made"
    );
    assert!(text(Stage::Close).contains("zpool export boot-pool"));
    // --no-nvram: no entry.
    let (_, b) = truenas_plan(false, &["--no-nvram"], &[]);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("efibootmgr") && bt.contains("--target=x86_64-efi"),
        "{bt}"
    );
}

/// What load refuses on `TrueNAS`: a release other than 25.10, and
/// boot-pool under another name here.
#[test]
fn truenas_refusals() {
    let (_, b) = truenas_plan(false, &[], &[("boot-pool", "boot-pool_bko")]);
    assert!(
        b.problems.iter().any(
            |p| p.starts_with("TrueNAS: boot-pool can't be renamed (its GRUB script names it)")
        ),
        "{:?}",
        b.problems
    );
    let (t, runner) = truenas(false);
    t.file("/etc/version", "24.10.2\n");
    let v = run(&t, true, runner);
    assert_eq!(s(&v, &["os", "product"]), "TrueNAS 24.10.2");
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "sda".into())],
            ..Default::default()
        },
    );
    assert_eq!(
        b.problems,
        vec![
            "TrueNAS: the source is TrueNAS 24.10.2; bko-holt load supports TrueNAS 25.10 only"
                .to_string()
        ]
    );
    // Without the middleware's marks it's plain Debian 12: no boot.truenas,
    // no product; its inactive BEs are still sources (crate::zfs_be).
    let (t, runner) = truenas(false);
    std::fs::remove_file(t.p("/data/freenas-v1.db")).unwrap();
    let v = run(&t, true, runner);
    assert!(v.at(&["boot", "truenas"]).is_none() && v.at(&["os", "product"]).is_none());
    assert!(
        arr(&v, &["storage", "backup_sources"])
            .iter()
            .any(|b| s(b, &["path"]) == "/run/bko-be/25.10.6")
    );
    // boot-pool/grub in fstab: mounted once, as the source had it, and
    // no note that it isn't on the layout's disks.
    let (t, runner) = truenas(false);
    t.file(
        "/etc/fstab",
        "boot-pool/grub	/boot/grub	zfs	relatime,defaults	0	0
",
    );
    let l = crate::load::layout::Layout::from_json(run(&t, true, runner)).unwrap();
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "sda".into())],
            ..Default::default()
        },
    );
    let mt: String = b
        .stage(crate::load::Stage::Mount)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect();
    assert_eq!(
        mt.matches("mount -t zfs boot-pool/grub /mnt/bko-target/boot/grub\n")
            .count(),
        1,
        "{mt}"
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("/boot/grub")),
        "{:?}",
        b.notes
    );
}

/// `TrueNAS` on a BIOS boot mirror with the data pool tank on vdc: GRUB on
/// both disks both ways, no NVRAM; tank restored as any pool by default,
/// left alone with --pools boot-pool, and a --map of its disk refused.
#[test]
fn truenas_mirror_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = truenas_plan(true, &[], &[]);
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    let bes = arr(&v, &["boot", "truenas", "bes"]);
    assert_eq!(bes.len(), 2);
    assert_eq!(arr(&v, &["boot", "esps"]).len(), 2);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |b: &crate::load::commands::Built, st: Stage| -> String {
        b.stage(st).iter().map(Cmd::shell).collect()
    };
    let asm = text(&b, Stage::Assemble);
    assert!(
        asm.lines().any(|l| l.starts_with("zpool create ")
            && l.contains("boot-pool mirror /dev/sda3 /dev/sdb3")),
        "{asm}"
    );
    assert!(
        asm.lines()
            .any(|l| l.starts_with("zpool create ") && l.contains(" tank /dev/sdc1")),
        "{asm}"
    );
    let bt = text(&b, Stage::Boot);
    for d in ["sda", "sdb"] {
        assert_eq!(
            bt.matches(&format!("grub-install --target=i386-pc /dev/{d}\n"))
                .count(),
            1,
            "{bt}"
        );
        assert!(
            bt.contains(&format!(
                "mount -t vfat /dev/{d}2 /mnt/bko-target/boot/efi\n"
            )),
            "{bt}"
        );
    }
    assert_eq!(bt.matches("--target=x86_64-efi").count(), 2, "{bt}");
    assert_eq!(bt.matches("update-grub").count(), 1, "{bt}");
    assert!(
        !bt.contains("efibootmgr") && !bt.contains("update-initramfs"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n == "TrueNAS: 2 boot environments restored (active 25.10.8); GRUB reinstalled on 2 disks and 2 ESPs, its menu rebuilt"), "{:?}", b.notes);
    assert!(
        text(&b, Stage::Mount)
            .contains("mount -t zfs tank/.system /mnt/bko-target/var/db/system\n")
    );
    // --pools boot-pool: nothing touches vdc's target, tank isn't made,
    // its files aren't restored.
    let (_, b) = truenas_plan(true, &["--pools", "boot-pool", "--repo", "/r"], &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all: String = b
        .stages
        .iter()
        .flat_map(|(_, c)| c.iter().map(Cmd::shell))
        .collect();
    assert!(!all.contains("sdc") && !all.contains("zpool create -f -d -o cachefile=none -o ashift=12 -o feature@async_destroy=enabled -R /mnt/bko-target tank"), "{all}");
    assert!(
        !all.lines()
            .any(|l| l.starts_with("zfs create") && l.contains(" tank")),
        "{all}"
    );
    assert!(!all.contains("mount -t zfs tank/.system"), "{all}");
    let rs = text(&b, Stage::Restore);
    assert!(
        rs.contains("!/mnt/tank/**\n")
            && rs.contains("!/var/db/system/**\n")
            && rs.contains(&format!("--glob-file {RUN_DIR}/restore.globs")),
        "{rs}"
    );
    let (tr, runner) = truenas(true);
    let l = crate::load::layout::Layout::from_json(run(&tr, true, runner)).unwrap();
    let only = l.only_pools(&["boot-pool".to_string()]);
    assert_eq!(only.disks, vec!["vdc".to_string()]);
    assert!(only.layout.disk("vdc").is_none() && only.problems.is_empty());
    assert_eq!(only.notes, vec!["--pools: pool tank on vdc left untouched (not partitioned, made or restored); its files under /mnt/tank, /mnt/tank/share, /var/db/system, /var/db/system/cores, /var/db/system/netdata aren't restored".to_string()]);
    assert_eq!(only.guids, vec![("tank".to_string(), "888".to_string())]);
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(
        &["l.json", "--pools", "boot-pool", "--map", "vdc=/dev/sdc"].map(String::from),
    ) else {
        unreachable!()
    };
    let sys = crate::load::target::System {
        disks: vec![],
        mounts: vec![],
        pools: vec![],
        pvs: vec![],
        devs: vec![],
        swaps: vec![],
    };
    let p = crate::load::target::left_out_pool_problems(
        &o,
        &only,
        &crate::load::target::Mapping::default(),
        &sys,
    );
    assert_eq!(
        p,
        vec![
            "--map vdc=/dev/sdc: vdc holds a pool --pools leaves untouched, so it has no target"
                .to_string()
        ]
    );
    // pool_left_out, about vdc; which pool isn't known here: null.
    assert_eq!(
        (
            p[0].code,
            p[0].str_field("disk"),
            p[0].field("pool").map(Value::is_null)
        ),
        (
            crate::load::codes::ProblemCode::PoolLeftOut,
            Some("vdc"),
            Some(true)
        )
    );
    // A name the layout hasn't.
    assert_eq!(
        l.only_pools(&["boot".to_string()]).problems[0],
        "--pools boot: the layout has no ZFS pool boot (it has boot-pool, tank)"
    );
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

/// `ZFSBootMenu`'s dump (`v`, changed by `change` first) planned onto sda
/// with load's arguments `extra`.
fn zbm_plan(
    enc: bool,
    extra: &[&str],
    change: impl Fn(&mut Value),
) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let (t, runner) = zfsbootmenu(enc);
    let mut v = run(&t, true, runner);
    change(&mut v);
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "sda".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// void-zbm read back and planned: the loader named zfsbootmenu from
/// `BootCurrent`'s image; boot.zfsbootmenu with both images (version, kernel,
/// SHA-256, embedded command line), the pool and both BEs with their /boot;
/// one hinted source for the inactive BE.  The plan makes every dataset
/// with its user properties intact, mounts void-6.12 under run/bko-be and
/// takes it away at the boot stage's start, remakes only the booted BE's
/// initramfs, installs no loader, and remakes both NVRAM entries in the
/// source's order.
#[test]
fn zfsbootmenu_guest() {
    use crate::load::{Stage, commands::Cmd};
    use crate::zfsbootmenu::sample;
    let (v, b) = zbm_plan(false, &[], |_| {});
    assert_eq!(s(&v, &["os", "id"]), "void");
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(w.is_empty(), "{w:?}");
    // The loader, from BootCurrent's file.
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "zfsbootmenu");
    assert!(l.get("package").unwrap().is_null());
    let why: Vec<&str> = arr(l, &["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        why,
        [
            "firmware booted \\EFI\\ZBM\\VMLINUZ.EFI",
            "that is a ZFSBootMenu image (EFI/ZBM/VMLINUZ.EFI)"
        ]
    );
    for (p, ver) in [
        ("linux-mainline", "6.18_1"),
        ("zfs", "2.4.0_1"),
        ("dracut", "106_1"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    // boot.zfsbootmenu.
    let z = v.at(&["boot", "zfsbootmenu"]).unwrap();
    let images = arr(z, &["images"]);
    let paths: Vec<(&str, &str)> = images
        .iter()
        .map(|i| (s(i, &["path"]), s(i, &["why"])))
        .collect();
    assert_eq!(
        paths,
        [
            ("EFI/ZBM/VMLINUZ-BACKUP.EFI", "it is in a zbm directory"),
            ("EFI/ZBM/VMLINUZ.EFI", "it is in a zbm directory")
        ]
    );
    let i = &images[1];
    let zbm = sample::uki(
        sample::RELEASE_OSREL,
        sample::RELEASE_CMDLINE,
        sample::RELEASE_KERNEL,
        true,
    );
    assert_eq!(s(i, &["sha256"]), crate::bytes::sha256_hex(&zbm));
    assert_eq!(u(i, &["size"]), zbm.len() as u64);
    assert_eq!(
        (s(i, &["esp_device"]), s(i, &["esp_mount"])),
        ("vda1", "/boot/efi")
    );
    assert!(i.get("version").unwrap().is_null());
    assert_eq!(s(i, &["osrel"]), "Void Linux");
    assert_eq!(s(i, &["kernel"]), sample::RELEASE_KERNEL);
    assert_eq!(s(i, &["stub"]), "systemd-stub 256.6");
    assert_eq!(s(i, &["cmdline"]), sample::RELEASE_CMDLINE);
    assert_eq!(s(z, &["pools", "0", "name"]), "zroot");
    assert_eq!(s(z, &["pools", "0", "bootfs"]), "zroot/ROOT/void");
    let bes = arr(z, &["bes"]);
    let got: Vec<(&str, bool, bool, bool)> = bes
        .iter()
        .map(|b| {
            (
                s(b, &["dataset"]),
                b.get("bootfs").unwrap().as_bool().unwrap(),
                b.get("mounted").unwrap().as_bool().unwrap(),
                b.get("read").unwrap().as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("zroot/ROOT/void", true, true, true),
            ("zroot/ROOT/void-6.12", false, false, true)
        ]
    );
    let names = |b: &Value, k: &str| -> Vec<String> {
        arr(b, &[k])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    assert_eq!(
        names(&bes[0], "kernels"),
        [
            format!("vmlinuz-{ZBM_LTS}"),
            format!("vmlinuz-{ZBM_MAINLINE}")
        ]
    );
    assert_eq!(
        names(&bes[0], "initramfs"),
        [
            format!("initramfs-{ZBM_LTS}.img"),
            format!("initramfs-{ZBM_MAINLINE}.img")
        ]
    );
    assert_eq!(names(&bes[1], "kernels"), [format!("vmlinuz-{ZBM_LTS}")]);
    assert_eq!(
        names(&bes[1], "initramfs"),
        [format!("initramfs-{ZBM_LTS}.img")]
    );
    assert!(bes[0].get("origin").unwrap().is_null());
    assert_eq!(s(&bes[1], &["origin"]), "zroot/ROOT/void@pre-mainline");
    assert_eq!(
        s(&bes[0], &["commandline"]),
        "loglevel=4 console=tty0 console=ttyS0,115200n8"
    );
    assert_eq!(s(&bes[0], &["commandline_from"]), "zroot/ROOT");
    assert_eq!(s(&bes[1], &["commandline"]), "%{parent} bko.be=void-6.12");
    assert_eq!(s(&bes[1], &["commandline_from"]), "zroot/ROOT/void-6.12");
    // One hinted source: the inactive BE, read-only.
    let src = arr(&v, &["storage", "backup_sources"]);
    let hinted: Vec<(&str, &str, &str)> = src
        .iter()
        .filter(|b| b.get("from").unwrap().is_null())
        .map(|b| {
            (
                s(b, &["path"]),
                s(b, &["mount", "device"]),
                s(b, &["mount", "options"]),
            )
        })
        .collect();
    assert_eq!(
        hinted,
        [(
            "/run/bko-be/void-6.12",
            "zroot/ROOT/void-6.12",
            "ro,zfsutil,nodev,nosuid,noexec"
        )]
    );

    // The plan.
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| -> String { b.stage(st).iter().map(Cmd::shell).collect() };
    let asm = text(Stage::Assemble);
    let create = asm
        .lines()
        .find(|l| l.starts_with("zpool create "))
        .expect(&asm);
    for w in [
        "-o compatibility=openzfs-2.3-linux",
        "-o autotrim=on",
        "-O mountpoint=none",
        "-R /mnt/bko-target zroot /dev/sda2",
    ] {
        assert!(create.contains(w), "{w}: {create}");
    }
    assert!(!create.contains("bootfs"), "{create}");
    assert!(asm.contains("zpool reguid -g 999 zroot\n"), "{asm}");
    // The user properties, ':' in the name, spaces and %{parent} in the
    // value, quoted for the shell but otherwise as the source had them.
    let fmt = text(Stage::Format);
    assert!(fmt.contains("zfs create -u -o mountpoint=none -o 'org.zfsbootmenu:commandline=loglevel=4 console=tty0 console=ttyS0,115200n8' zroot/ROOT\n"), "{fmt}");
    assert!(fmt.contains("zfs create -u -o mountpoint=/ -o canmount=noauto -o 'org.zfsbootmenu:commandline=%{parent} bko.be=void-6.12' zroot/ROOT/void-6.12\n"), "{fmt}");
    let mk = b
        .stage(Stage::Format)
        .iter()
        .find(|c| c.argv.last().map(String::as_str) == Some("zroot/ROOT/void-6.12"))
        .unwrap();
    assert!(
        mk.argv
            .contains(&"org.zfsbootmenu:commandline=%{parent} bko.be=void-6.12".to_string()),
        "{:?}",
        mk.argv
    );
    assert!(
        fmt.contains("zpool set bootfs=zroot/ROOT/void zroot\n"),
        "{fmt}"
    );
    assert!(!fmt.contains('@'), "no snapshot or clone is made: {fmt}");
    assert!(b.notes.iter().any(|n| n == "ZFS: void-6.12 (zroot/ROOT/void-6.12) was a clone of void's snapshots; it comes back as a full copy (no snapshot is remade)"), "{:?}", b.notes);
    // Mounts: the booted BE at /, then the inactive one at run/bko-be.
    let mt = text(Stage::Mount);
    let root = mt.find("zfs mount zroot/ROOT/void\n").expect(&mt);
    let be = mt
        .find("mount -t zfs -o zfsutil zroot/ROOT/void-6.12 /mnt/bko-target/run/bko-be/void-6.12\n")
        .expect(&mt);
    let esp = mt
        .find("mount -t vfat -o defaults /dev/sda1 /mnt/bko-target/boot/efi\n")
        .expect(&mt);
    assert!(root < be && root < esp, "{mt}");
    assert!(!mt.contains("zfs mount zroot/ROOT/void-6.12"), "{mt}");
    // The boot stage: the BE taken away first, the booted BE's initramfs,
    // no loader install, both entries in the source's order.
    let bt = text(Stage::Boot);
    let um = bt
        .find("umount /mnt/bko-target/run/bko-be/void-6.12'\n")
        .expect(&bt);
    let rm = bt.find("rmdir /mnt/bko-target/run/bko-be'\n").expect(&bt);
    let dracut = bt.find("dracut --force --kver").expect(&bt);
    assert!(um < rm && rm < dracut, "{bt}");
    assert_eq!(bt.matches("dracut --force").count(), 1, "{bt}");
    for no in ["grub", "bootctl", "refind", "xbps-reconfigure", "BOOTX64"] {
        assert!(!bt.contains(no), "{no}: {bt}");
    }
    let backup = bt.find("efibootmgr --quiet --create --disk /dev/sda --part 1 --label 'ZFSBootMenu (Backup)' --loader '\\EFI\\ZBM\\VMLINUZ-BACKUP.EFI'\n").expect(&bt);
    let main = bt.find("efibootmgr --quiet --create --disk /dev/sda --part 1 --label ZFSBootMenu --loader '\\EFI\\ZBM\\VMLINUZ.EFI'\n").expect(&bt);
    assert!(dracut < backup && backup < main, "{bt}");
    assert_eq!(bt.matches("efibootmgr").count(), 2, "{bt}");
    let sha = crate::bytes::sha256_hex(&zbm);
    assert!(
        b.notes.iter().any(|n| *n == format!("ZFSBootMenu: its image EFI/ZBM/VMLINUZ.EFI on the ESP at /boot/efi (version not recorded (its .osrel is its build system's, Void Linux), kernel {}, SHA-256 {sha}) comes back with the ESP; nothing is installed", sample::RELEASE_KERNEL)),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("ZFSBootMenu: its image EFI/ZBM/VMLINUZ-BACKUP.EFI ")),
        "{:?}",
        b.notes
    );
    assert!(b.notes.iter().any(|n| n.starts_with("ZFSBootMenu: only the booted boot environment's initramfs is remade; void-6.12's /boot stay as restored")), "{:?}", b.notes);
    assert!(
        !b.notes.iter().any(|n| n.contains("BOOTX64.EFI")),
        "{:?}",
        b.notes
    );
    assert!(!bt.contains("cmp -s"), "no key file: {bt}");
    // --no-nvram: no entry, and a note that the copy can't boot alone.
    let (_, b) = zbm_plan(false, &["--no-nvram"], |_| {});
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(!bt.contains("efibootmgr"), "{bt}");
    assert!(b.notes.iter().any(|n| n.starts_with("ZFSBootMenu: --no-nvram: no NVRAM entry is made, and the ESP has no ZFSBootMenu image at EFI/BOOT/BOOTX64.EFI")), "{:?}", b.notes);
    // An entry with optional data (a source made with efibootmgr -u):
    // passed again as UCS-2 text; binary data from a file.
    let with_data = |extra: &[u8]| {
        let extra = extra.to_vec();
        move |v: &mut Value| {
            let Some(Value::Arr(es)) = v.at(&["boot", "efi", "entries"]).cloned() else {
                panic!()
            };
            let mut es = es;
            let Value::Obj(o) = &mut es[0] else { panic!() };
            for (k, x) in o.iter_mut() {
                match k.as_str() {
                    "load_option_hex" => {
                        *x = Value::from(format!(
                            "{}{}",
                            x.as_str().unwrap(),
                            extra.iter().map(|b| format!("{b:02x}")).collect::<String>()
                        ));
                    }
                    "optional_data_bytes" => *x = Value::from(extra.len() as u64),
                    _ => {}
                }
            }
            set_at(v, &["boot", "efi", "entries"], Value::Arr(es));
        }
    };
    let text_arg: Vec<u8> = "zbm.prefer=zroot/ROOT/void-6.12!"
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let (_, b) = zbm_plan(false, &[], with_data(&text_arg));
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(bt.contains("--label 'ZFSBootMenu (Backup)' --loader '\\EFI\\ZBM\\VMLINUZ-BACKUP.EFI' --unicode 'zbm.prefer=zroot/ROOT/void-6.12!'\n"), "{bt}");
    assert!(
        bt.contains("--label ZFSBootMenu --loader '\\EFI\\ZBM\\VMLINUZ.EFI'\n"),
        "{bt}"
    );
    let (_, b) = zbm_plan(false, &[], with_data(&[1, 2, 0xff]));
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let f = format!("{RUN_DIR}/efi-optional-data-0000");
    assert!(
        bt.contains(&format!("sh -c 'printf '\\''\\001\\002\\377'\\'' > {f}'\n")),
        "{bt}"
    );
    assert!(
        bt.contains(&format!(
            "--loader '\\EFI\\ZBM\\VMLINUZ-BACKUP.EFI' --append-binary-args {f}\n"
        )),
        "{bt}"
    );
}

/// What load refuses for `ZFSBootMenu`: the BEs' pool not in the layout, a
/// bootfs not among the datasets, no image on an ESP fstab mounts.
#[test]
fn zfsbootmenu_refusals() {
    let (_, b) = zbm_plan(false, &[], |v| {
        set_at(
            v,
            &["boot", "zfsbootmenu", "pools"],
            crate::json::parse(r#"[{"name": "tank", "bootfs": null}]"#).unwrap(),
        );
    });
    assert!(b.problems.iter().any(|p| p == "ZFSBootMenu: its boot environments' pool tank isn't in the layout, so nothing it boots would be restored"), "{:?}", b.problems);
    let (_, b) = zbm_plan(false, &[], |v| {
        set_at(
            v,
            &["boot", "zfsbootmenu", "pools"],
            crate::json::parse(r#"[{"name": "zroot", "bootfs": "zroot/ROOT/gone"}]"#).unwrap(),
        );
    });
    assert!(b.problems.iter().any(|p| p == "ZFSBootMenu: pool zroot's bootfs zroot/ROOT/gone isn't among the layout's datasets, so ZFSBootMenu would have no default boot environment"), "{:?}", b.problems);
    let (_, b) = zbm_plan(false, &[], |v| {
        set_at(v, &["storage", "fstab"], Value::Arr(vec![]));
    });
    assert!(
        b.problems.iter().any(|p| p == "ZFSBootMenu: no image of it is on an ESP that fstab mounts and this layout makes (EFI/ZBM/VMLINUZ-BACKUP.EFI on /boot/efi, EFI/ZBM/VMLINUZ.EFI on /boot/efi), so the restore wouldn't bring it back"),
        "{:?}",
        b.problems
    );
}

/// void-zbm-enc: the passphrase lives in /etc/zfs/zroot.key inside the
/// encrypted BE.  Without --key-file the plan says which file holds it;
/// with it, the pool is made with the given file, the restored key file is
/// checked against it, and keylocation and keysource come back as the
/// source's.
#[test]
fn zfsbootmenu_encrypted() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = zbm_plan(true, &[], |_| {});
    assert_eq!(s(&v, &["boot", "loader", "name"]), "zfsbootmenu");
    assert_eq!(
        s(
            &v,
            &["storage", "zfs", "tools", "datasets", "0", "keylocation"]
        ),
        "file:///etc/zfs/zroot.key"
    );
    assert!(
        b.problems.iter().any(|p| p == "ZFS encryption root zroot: give its new key with --key-file zroot=FILE (the source keeps its passphrase in /etc/zfs/zroot.key, inside the encrypted datasets: give that passphrase)"),
        "{:?}",
        b.problems
    );
    let (_, b) = zbm_plan(
        true,
        &["--key-file", "zroot=/root/zroot-passphrase"],
        |_| {},
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| -> String { b.stage(st).iter().map(Cmd::shell).collect() };
    let asm = text(Stage::Assemble);
    let create = asm
        .lines()
        .find(|l| l.starts_with("zpool create "))
        .expect(&asm);
    for w in [
        "-O encryption=aes-256-gcm",
        "-O keyformat=passphrase",
        "-O keylocation=file:///root/zroot-passphrase",
        "-O org.zfsbootmenu:keysource=zroot/ROOT/void",
    ] {
        assert!(create.contains(w), "{w}: {create}");
    }
    let bt = text(Stage::Boot);
    // The same key, or one newline more or less at the end (libzfs drops
    // one from a passphrase: the ZFSBootMenu guide's `echo ... >` key file).
    let check = bt.find("sh -c 'cmp -s /root/zroot-passphrase /mnt/bko-target/etc/zfs/zroot.key || echo | cat /mnt/bko-target/etc/zfs/zroot.key - | cmp -s /root/zroot-passphrase - || echo | cat /root/zroot-passphrase - | cmp -s - /mnt/bko-target/etc/zfs/zroot.key || { echo '\\''ZFS encryption root zroot: the restored /etc/zfs/zroot.key is not the key --key-file zroot=/root/zroot-passphrase gave").expect(&bt);
    let loc = bt
        .find("zfs set keylocation=file:///etc/zfs/zroot.key zroot\n")
        .expect(&bt);
    let dracut = bt.find("dracut --force --kver").expect(&bt);
    assert!(
        bt.find("umount /mnt/bko-target/run/bko-be/void-6.12'\n")
            .unwrap()
            < check
            && check < loc
            && loc < dracut,
        "{bt}"
    );
    assert_eq!(bt.matches("cmp -s").count(), 3, "{bt}");
    assert!(
        !bt.contains("> /mnt/bko-target/etc/zfs/zroot.key")
            && !bt.contains("install -m 400 /root/zroot-passphrase"),
        "the restored key file is never rewritten: {bt}"
    );
    // A raw or hex key without a separate keystore still requires --key-file,
    // rather than encrypting the pool with an unpersisted ephemeral RAM key.
    for fmt in ["raw", "hex"] {
        let (_, b) = zbm_plan(true, &[], |v| {
            let Some(Value::Arr(mut ds)) = v.at(&["storage", "zfs", "tools", "datasets"]).cloned()
            else {
                panic!()
            };
            set_at(&mut ds[0], &["keyformat"], Value::from(fmt));
            set_at(v, &["storage", "zfs", "tools", "datasets"], Value::Arr(ds));
        });
        assert!(
            b.problems.iter().any(|p| p == &format!("ZFS encryption root zroot: give its new key with --key-file zroot=FILE (the source keeps its {fmt} key in /etc/zfs/zroot.key, inside the encrypted datasets: give that key)")),
            "{fmt}: {:?}",
            b.problems
        );
    }
    // A raw key is read whole: byte for byte only.
    let (_, b) = zbm_plan(true, &["--key-file", "zroot=/root/zroot-key"], |v| {
        let Some(Value::Arr(mut ds)) = v.at(&["storage", "zfs", "tools", "datasets"]).cloned()
        else {
            panic!()
        };
        set_at(&mut ds[0], &["keyformat"], Value::from("raw"));
        set_at(v, &["storage", "zfs", "tools", "datasets"], Value::Arr(ds));
    });
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("sh -c 'cmp -s /root/zroot-key /mnt/bko-target/etc/zfs/zroot.key || { echo "),
        "{bt}"
    );
    assert_eq!(bt.matches("cmp -s").count(), 1, "{bt}");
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
            "!/data/**\n!/.bko-holt/luks-headers/**\n!/.bko-holt/luks-headers\n!/.bko-holt/system.json\n!/.bko-holt\n"
        )
    );
    let r = rs
        .iter()
        .position(|c| c.argv.iter().any(|a| a.ends_with("restore.globs")) && c.write.is_none())
        .expect("the restore names it");
    assert!(w < r, "{}", rs.iter().map(Cmd::shell).collect::<String>());
}

/// --pools with more on a left-out disk than the pool (an ext4 /srv), a
/// left-out pool on no disk of the layout, one with no GUID.
#[test]
fn truenas_pools_refusals() {
    use crate::load::{Stage, commands::Cmd};
    let (t, runner) = truenas(true);
    let v = run(&t, true, runner);
    let keep = ["boot-pool".to_string()];
    // vdc2, ext4 at /srv, beside tank's vdc1.
    let mut w = v.clone();
    {
        let st = member(&mut w, "storage");
        let Value::Arr(disks) = member(st, "disks") else {
            unreachable!()
        };
        let vdc = disks
            .iter_mut()
            .find(|d| d.get("name").and_then(Value::as_str) == Some("vdc"))
            .unwrap();
        let Value::Arr(parts) = member(vdc, "partitions") else {
            unreachable!()
        };
        parts.push(crate::json::parse(&format!(r#"{{"name": "vdc2", "number": 2, "start_lba": 194560, "sectors": 1024, "type": "{LINUX}", "content": {{"type": "ext4", "uuid": "5e5e0000-0000-4000-8000-000000000099"}}}}"#)).unwrap());
        let Value::Arr(src) = member(st, "backup_sources") else {
            unreachable!()
        };
        src.push(crate::json::parse(r#"{"path": "/srv", "from": "/srv", "device": "vdc2", "fstype": "ext4", "source": "/dev/vdc2", "subvol": null}"#).unwrap());
    }
    let l = crate::load::layout::Layout::from_json(w).unwrap();
    let only = l.only_pools(&keep);
    assert!(only.problems.is_empty(), "{:?}", only.problems);
    assert!(only.notes.iter().any(|n| n == "--pools: the left-out disks also hold /srv (vdc2), which aren't made or restored either"), "{:?}", only.notes);
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(
        &["l.json", "--pools", "boot-pool", "--repo", "/r"].map(String::from),
    ) else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &only.layout,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "sda".into()), ("vdb".into(), "sdb".into())],
            ..Default::default()
        },
    );
    let rs: String = b.stage(Stage::Restore).iter().map(Cmd::shell).collect();
    assert!(
        rs.contains("!/srv/**\n") && rs.contains("!/mnt/tank/**\n"),
        "{rs}"
    );
    assert!(
        !b.stage(Stage::Format)
            .iter()
            .map(Cmd::shell)
            .collect::<String>()
            .contains("5e5e0000")
    );
    // tank on no disk of the layout (its label unread).
    let mut w = v.clone();
    {
        let Value::Arr(disks) = member(member(&mut w, "storage"), "disks") else {
            unreachable!()
        };
        disks.retain(|d| d.get("name").and_then(Value::as_str) != Some("vdc"));
    }
    let only = crate::load::layout::Layout::from_json(w)
        .unwrap()
        .only_pools(&keep);
    assert!(only.problems.iter().any(|p| p.starts_with("--pools: pool tank is to be left untouched, but no disk of the layout holds a vdev of it")), "{:?}", only.problems);
    // tank with no GUID in the dump.
    let mut w = v.clone();
    {
        let Value::Arr(labels) = member(
            member(member(&mut w, "storage"), "zfs"),
            "pools_from_labels",
        ) else {
            unreachable!()
        };
        labels.retain(|p| p.get("name").and_then(Value::as_str) != Some("tank"));
    }
    let only = crate::load::layout::Layout::from_json(w)
        .unwrap()
        .only_pools(&keep);
    assert!(
        only.problems
            .iter()
            .any(|p| p.starts_with("--pools: pool tank has no GUID in the dump")),
        "{:?}",
        only.problems
    );
    assert!(only.guids.is_empty());
}

/// A `TrueNAS` bootfs that isn't the booted BE: dump warns, load refuses,
/// naming both; a boot-pool disk with no target is refused too.
#[test]
fn truenas_bootfs_and_targets() {
    let (t, runner) = truenas(false);
    let runner = runner.with(
        "zpool get -H -p -o property,value,source all boot-pool",
        "size\t31138512896\t-\nashift\t12\tlocal\ncachefile\tnone\tlocal\ncompatibility\tgrub2\tlocal\nbootfs\tboot-pool/ROOT/25.10.7\tlocal\nfeature@async_destroy\tenabled\tlocal\n",
    );
    let v = run(&t, true, runner);
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(w.iter().any(|x| x.starts_with("ZFS pool boot-pool: its bootfs is boot-pool/ROOT/25.10.7, but the booted boot environment is boot-pool/ROOT/25.10.8")), "{w:?}");
    assert!(
        !arr(&v, &["storage", "backup_sources"])
            .iter()
            .any(|b| s(b, &["path"]).starts_with("/run/bko-be/25.10.7"))
    );
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "sda".into())],
            ..Default::default()
        },
    );
    assert!(b.problems.iter().any(|p| p.starts_with("ZFS: the pool's bootfs is boot-pool/ROOT/25.10.7, but the dump was made on boot environment boot-pool/ROOT/25.10.8")), "{:?}", b.problems);
    // The mirror with vdb unmapped.
    let (t, runner) = truenas(true);
    let l = crate::load::layout::Layout::from_json(run(&t, true, runner)).unwrap();
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "sda".into()), ("vdc".into(), "sdc".into())],
            ..Default::default()
        },
    );
    assert!(b.problems.iter().any(|p| p == "TrueNAS: vdb holds a boot-pool vdev but has no target, so GRUB can't be installed on it"), "{:?}", b.problems);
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

// ---- Ubuntu Core 24 -------------------------------------------------------

const UC_DATA_UUID: &str = "0aa850ad-0ffb-41a5-ba7a-9479f0fb1d79";
const UC_SAVE_UUID: &str = "3472dc89-900a-4d67-8ac4-21ba0e88f040";
const UC_BOOT_UUID: &str = "179e8e2f-37a3-46c8-aa2d-352e2d4b6f72";
const UC_LUKS_DATA: &str = "b93c93b3-cf55-40e1-9972-c5b49656a810";
const UC_LUKS_SAVE: &str = "e1ba50bc-76db-4c8b-8e4d-df5b02ec295d";
const UC_SEED_PARTUUID: &str = "954a6c14-611b-4b9f-a025-0c0dcd9ac146";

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

/// Ubuntu Core 24 in run mode as the stock image installs it and
/// make-ubuntu-core.sh refreshes it (the uc24 and uc24-fde guests,
/// docs/design/ubuntu-core.md, "What U1 found"), shrunk: the pc gadget's
/// GPT (BIOS Boot with core.img, the MBR's boot.img, ubuntu-seed vfat
/// ABA0-ACE2, ubuntu-boot, ubuntu-save, ubuntu-data), `/` the core24 snap
/// on a loop device, the four partitions at snap-bootstrap's mount points
/// with snapd's bind mounts beside them, two recovery systems (the image's
/// 20240603 on pc-kernel 1803, and bko-20261114 on 3908), one kernel,
/// hello at two revisions.  FDE: ubuntu-save and ubuntu-data are LUKS2
/// (ubuntu-save-enc, ubuntu-data-enc) opened as dm-1 and dm-0.
fn snapcore_tree(fde: bool) -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new(if fde { "scn-uc24-fde" } else { "scn-uc24" });
    let mut img = vec![0u8; 96 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "9c1b5d6e-0000-4000-8000-0000000000c0",
            parts: vec![
                (
                    BIOS_BOOT,
                    "2f78214f-e265-4e5f-aeb8-8c9d13caa2ce",
                    2048,
                    4095,
                    0,
                    "BIOS Boot",
                ),
                (ESP, UC_SEED_PARTUUID, 4096, 77823, 0, "ubuntu-seed"),
                (
                    LINUX,
                    "5ec61a69-7e69-4f28-b0e6-4ad2ba4d689c",
                    77824,
                    86015,
                    0,
                    "ubuntu-boot",
                ),
                (
                    LINUX,
                    "fb2212f5-3d65-4656-89ae-18b3bb660bfb",
                    86016,
                    126_975,
                    0,
                    "ubuntu-save",
                ),
                (
                    LINUX,
                    "ca4a89d0-44fa-4fa8-a211-f1ca46ad4f55",
                    126_976,
                    188_415,
                    0,
                    "ubuntu-data",
                ),
            ],
        },
    );
    // pc-boot.img in the MBR's code (the GPT's protective entry after it),
    // pc-core.img in BIOS Boot.
    img[..440].copy_from_slice(&grub::grub2_boot_img(2048)[..440]);
    let mut core = grub::grub2_diskboot_img();
    core.extend(vec![0x5au8; 3 * 512]);
    put(&mut img, 2048, &core);
    put(
        &mut img,
        4096,
        &fat::sample::fat32(73728, 0xaba0_ace2, "ubuntu-seed"),
    );
    put(&mut img, 77824, &ext4_with("ubuntu-boot", UC_BOOT_UUID));
    let (save, data) = if fde {
        (
            luks::sample::luks2(UC_LUKS_SAVE, "ubuntu-save-enc"),
            luks::sample::luks2(UC_LUKS_DATA, "ubuntu-data-enc"),
        )
    } else {
        (
            ext4_with("ubuntu-save", UC_SAVE_UUID),
            ext4_with("ubuntu-data", UC_DATA_UUID),
        )
    };
    put(&mut img, 86016, &save);
    put(&mut img, 126_976, &data);
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 2048, &img)
        .partition("vda", "vda2", "254:2", 2, 4096, 73728, &img)
        .partition("vda", "vda3", "254:3", 3, 77824, 8192, &img)
        .partition("vda", "vda4", "254:4", 4, 86016, 40960, &img)
        .partition("vda", "vda5", "254:5", 5, 126_976, 61440, &img)
        .file("/sys/block/vda/device/model", "")
        .disk("loop0", "7:0", &[0u8; 4096], 512)
        .file(
            "/sys/block/loop0/loop/backing_file",
            "/var/lib/snapd/snaps/pc_196.snap\n",
        )
        .disk("loop1", "7:1", &[0u8; 4096], 512)
        .file(
            "/sys/block/loop1/loop/backing_file",
            "/var/lib/snapd/snaps/core24_2307.snap\n",
        );
    let (dsrc, ssrc, ddev, sdev) = if fde {
        let dm =
            |dev: &str, devno: &str, name: &str, luks_uuid: &str, part: &str, image: Vec<u8>| {
                t.disk(dev, devno, &image, 512)
                    .file(&format!("/sys/block/{dev}/dm/name"), format!("{name}\n"))
                    .file(
                        &format!("/sys/block/{dev}/dm/uuid"),
                        format!("CRYPT-LUKS2-{}-{name}\n", luks_uuid.replace('-', "")),
                    )
                    .file(&format!("/sys/block/{dev}/slaves/{part}"), "")
                    .file(&format!("/sys/block/vda/{part}/holders/{dev}"), "")
                    .symlink(&format!("/dev/mapper/{name}"), &format!("../{dev}"));
            };
        // snap-bootstrap's names: a new UUID each boot.
        dm(
            "dm-0",
            "253:0",
            "ubuntu-data-c9cf40c5-5578-4f1e-a5ab-f65db95b8388",
            UC_LUKS_DATA,
            "vda5",
            ext4_with("ubuntu-data", UC_DATA_UUID),
        );
        dm(
            "dm-1",
            "253:1",
            "ubuntu-save-49a0d13a-7664-46aa-8520-97d6f9bc9b51",
            UC_LUKS_SAVE,
            "vda4",
            ext4_with("ubuntu-save", UC_SAVE_UUID),
        );
        (
            "/dev/mapper/ubuntu-data-c9cf40c5-5578-4f1e-a5ab-f65db95b8388",
            "/dev/mapper/ubuntu-save-49a0d13a-7664-46aa-8520-97d6f9bc9b51",
            "253:0",
            "253:1",
        )
    } else {
        ("/dev/vda5", "/dev/vda4", "254:5", "254:4")
    };
    t.file(
        "/proc/self/mountinfo",
        format!(
            "26 1 7:1 / / ro,relatime shared:1 - squashfs /dev/loop1 ro\n\
             27 26 254:3 / /run/mnt/ubuntu-boot rw,relatime shared:2 - ext4 /dev/vda3 rw\n\
             28 26 254:2 / /run/mnt/ubuntu-seed rw,relatime shared:3 - vfat /dev/vda2 rw,fmask=0022,dmask=0022\n\
             29 26 {ddev} / /run/mnt/data rw,relatime shared:4 - ext4 {dsrc} rw\n\
             30 26 {sdev} / /run/mnt/ubuntu-save rw,relatime shared:5 - ext4 {ssrc} rw\n\
             31 26 {ddev} / /writable rw,relatime shared:4 - ext4 {dsrc} rw\n\
             32 26 {ddev} /system-data/var/lib/snapd /var/lib/snapd rw,relatime shared:6 - ext4 {dsrc} rw\n\
             33 32 254:2 / /var/lib/snapd/seed rw,relatime shared:3 - vfat /dev/vda2 rw,fmask=0022,dmask=0022\n\
             34 32 {sdev} / /var/lib/snapd/save rw,relatime shared:5 - ext4 {ssrc} rw\n\
             35 26 7:0 / /run/mnt/gadget ro,relatime shared:7 - squashfs /dev/loop0 ro\n"
        ),
    );
    let d = "/run/mnt/data/system-data/var/lib/snapd";
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.file("/etc/os-release", crate::osrel::tests::UBUNTU_CORE)
        .file("/usr/lib/os-release", crate::osrel::tests::UBUNTU_CORE)
        // What the running system's /etc/fstab holds (the real dumps: the
        // base snap's binds and tmpfs, none on the four partitions).
        .file("/etc/fstab", "rootfs / rootfs defaults 0 0\nnone /home none bind 0 0\ntmpfs /tmp tmpfs defaults 0 0\nnone /var/lib/snapd none bind 0 0\n")
        .file("/proc/sys/kernel/osrelease", "6.8.0-149-generic\n")
        .file("/proc/cmdline", "snapd_recovery_mode=run console=ttyS0,115200n8 console=tty1 panic=-1\n")
        .file(&format!("{d}/modeenv"), crate::snapcore::tests::MODEENV_TEXT)
        .file(&format!("{d}/state.json"), r#"{"data": {"snaps": {"core24": {"type": "base", "sequence": {"revisions": [{"snap": {"name": "core24", "revision": 423}}, {"snap": {"name": "core24", "revision": 2307}}]}, "current": 2307}, "hello": {"type": "app", "sequence": {"revisions": [{"snap": {"name": "hello", "revision": 42}}, {"snap": {"name": "hello", "revision": 29}}]}, "current": 29}, "pc": {"sequence": {"revisions": [{"snap": {"name": "pc", "revision": 178}}, {"snap": {"name": "pc", "revision": 196}}]}, "current": 196}, "pc-kernel": {"sequence": {"revisions": [{"snap": {"name": "pc-kernel", "revision": 1803}}, {"snap": {"name": "pc-kernel", "revision": 3908}}]}, "current": 3908}}}}"#);
    for f in [
        "core24_423",
        "core24_2307",
        "hello_42",
        "hello_29",
        "pc_178",
        "pc_196",
        "pc-kernel_1803",
        "pc-kernel_3908",
    ] {
        t.file(&format!("{d}/snaps/{f}.snap"), "hsqs");
    }
    t.file("/run/mnt/data/bko-mark", "data\n")
        .file("/run/mnt/ubuntu-save/bko-mark", "save\n")
        .file(
            "/run/mnt/ubuntu-save/device/fde/marker",
            if fde { "m" } else { "" },
        )
        .file(
            "/run/mnt/ubuntu-boot/device/model",
            crate::snapcore::tests::MODEL_TEXT,
        )
        .file("/run/mnt/ubuntu-boot/EFI/boot/grubx64.efi", vec![2u8; 400])
        .file(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/grub.cfg",
            "# Snapd-Boot-Config-Edition: 3\n",
        )
        .file(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/grubenv",
            crate::snapcore::tests::grubenv(&[
                "kernel_status=",
                "snapd_extra_cmdline_args=",
                "snapd_full_cmdline_args=console=ttyS0,115200n8 console=tty1 panic=-1",
            ]),
        )
        .file(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/pc-kernel_3908.snap/kernel.efi",
            vec![9u8; 500],
        )
        .file(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/pc-kernel_1803.snap/kernel.efi",
            vec![8u8; 500],
        )
        .symlink(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/kernel.efi",
            "pc-kernel_3908.snap/kernel.efi",
        )
        .file("/run/mnt/ubuntu-seed/EFI/boot/bootx64.efi", vec![1u8; 300])
        .file("/run/mnt/ubuntu-seed/EFI/boot/fbx64.efi", vec![3u8; 300])
        .file(
            "/run/mnt/ubuntu-seed/EFI/ubuntu/shimx64.efi",
            vec![1u8; 300],
        )
        .file(
            "/run/mnt/ubuntu-seed/EFI/ubuntu/grubx64.efi",
            vec![2u8; 400],
        )
        .file(
            "/run/mnt/ubuntu-seed/EFI/ubuntu/bootx64.csv",
            "shimx64.efi,ubuntu\n",
        )
        .file(
            "/run/mnt/ubuntu-seed/EFI/ubuntu/grub.cfg",
            "# Snapd-Boot-Config-Edition: 2\n",
        )
        .file(
            "/run/mnt/ubuntu-seed/EFI/ubuntu/grubenv",
            crate::snapcore::tests::grubenv(&[
                "snapd_recovery_mode=run",
                "snapd_recovery_system=",
                "snapd_good_recovery_systems=20240603,bko-20261114",
                "recovery_system_status=",
                "try_recovery_system=",
            ]),
        );
    for (label, kernel) in [
        ("20240603", "pc-kernel_1803"),
        ("bko-20261114", "pc-kernel_3908"),
    ] {
        t.file(
            &format!("/run/mnt/ubuntu-seed/systems/{label}/model"),
            crate::snapcore::tests::MODEL_TEXT,
        )
        .file(
            &format!("/run/mnt/ubuntu-seed/systems/{label}/grubenv"),
            crate::snapcore::tests::grubenv(&[
                &format!("snapd_recovery_kernel=/snaps/{kernel}.snap"),
                "snapd_extra_cmdline_args=",
                "snapd_full_cmdline_args=console=ttyS0 console=tty1 panic=-1",
            ]),
        )
        .dir(&format!("/run/mnt/ubuntu-seed/systems/{label}/assertions"));
    }
    for f in [
        "core24_423",
        "core24_2307",
        "pc_178",
        "pc_196",
        "pc-kernel_1803",
        "pc-kernel_3908",
        "snapd_21759",
        "snapd_28332",
    ] {
        t.file(&format!("/run/mnt/ubuntu-seed/snaps/{f}.snap"), "hsqs");
    }
    if fde {
        t.file(
            "/run/mnt/ubuntu-boot/device/fde/ubuntu-data.sealed-key",
            vec![0u8; 64],
        )
        .file(
            "/run/mnt/ubuntu-seed/device/fde/ubuntu-data.recovery.sealed-key",
            vec![0u8; 64],
        )
        .file(
            "/run/mnt/ubuntu-seed/device/fde/ubuntu-save.recovery.sealed-key",
            vec![0u8; 64],
        );
    }
    // shim's fallback's entry, from the restored seed (U1).
    t.symlink(
        &format!("/dev/disk/by-partuuid/{UC_SEED_PARTUUID}"),
        "../../vda2",
    )
    .file("/sys/firmware/efi/fw_platform_size", "64\n")
    .file(
        &v_("Boot0007"),
        efi_load_option(
            "ubuntu",
            2,
            4096,
            73728,
            UC_SEED_PARTUUID,
            "\\EFI\\ubuntu\\shimx64.efi",
        ),
    )
    .file(&v_("BootOrder"), [7u8, 0, 0, 0, 7, 0])
    .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 7, 0])
    .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 1]);
    t
}

/// The commands a dump of Ubuntu Core runs: the base snap's os-release,
/// `snap changes`, and `cryptsetup luksHeaderBackup` (which writes the
/// first bytes of the device, as far as the sample's header reaches).
struct SnapcoreRunner {
    inner: FakeRunner,
    root: std::path::PathBuf,
}

impl crate::sys::Runner for SnapcoreRunner {
    fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
        if prog == "cryptsetup" && args.first() == Some(&"luksHeaderBackup") {
            let dev = std::fs::read(self.root.join(args[1].trim_start_matches('/'))).ok()?;
            std::fs::write(
                self.root.join(args[3].trim_start_matches('/')),
                &dev[..dev.len().min(2 * 16384 + 16_744_448)],
            )
            .ok()?;
            return Some(String::new());
        }
        self.inner.run(prog, args)
    }
    fn installed(&self, prog: &str) -> bool {
        self.inner.installed(prog)
    }
}

fn snapcore_sys(t: &Tree, changes: &str) -> Sys {
    let base = "/run/mnt/data/system-data/var/lib/snapd/snaps/core24_2307.snap";
    let inner = FakeRunner::default()
        .with(&format!("unsquashfs -cat {base} usr/lib/os-release"), crate::osrel::tests::UBUNTU_CORE)
        .with("snap changes", &format!("ID   Status  Spawn               Ready               Summary\n1    Done    today at 12:30 UTC  today at 12:31 UTC  Initialize system state\n{changes}"));
    Sys::new(
        t.root(),
        Box::new(SnapcoreRunner {
            inner,
            root: t.root().to_path_buf(),
        }),
        true,
    )
}

/// `run`, through SYS (its runner a `SnapcoreRunner`).
fn snapcore_run(sys: &Sys) -> Value {
    let os = crate::osrel::read(sys);
    crate::osrel::check_supported(os.as_ref()).unwrap();
    let v = crate::report::build(sys, os.as_ref(), "2026-11-14T00:00:00Z");
    assert_eq!(
        crate::json::parse(&v.compact()).unwrap().compact(),
        v.compact()
    );
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
    v
}

fn snapcore_plan(v: &Value, extra: &[&str]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["/run/x/l.json".to_string()];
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

/// The plain uc24: boot.snapcore (docs/design/ubuntu-core.md, U2) from
/// modeenv, the model, the seed and ubuntu-boot; os-release from the base
/// snap; every snap revision; the gadget's boot areas; `backup_sources` the
/// four roots in place of the base snap and its binds.  Planned (U3): the
/// gadget's partitions exactly, every filesystem with its label and UUID
/// (the seed's volume ID ABA0-ACE2), the four at snap-bootstrap's mount
/// points, and a boot stage that regenerates nothing: the check, the
/// boot areas, the log; no grub-install, no efibootmgr.
#[test]
fn snapcore_guest() {
    use crate::load::{Stage, commands::Cmd};
    let t = snapcore_tree(false);
    let v = snapcore_run(&snapcore_sys(&t, ""));
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(s(&v, &["os", "id"]), "ubuntu-core");
    assert_eq!(crate::snapcore::refusal(&v), None);
    let sc = v.at(&["boot", "snapcore"]).expect("boot.snapcore");
    assert_eq!(sc.get("encrypted"), Some(&Value::Bool(false)));
    let roles: Vec<(&str, &str, &str, &str)> = arr(sc, &["partitions"])
        .iter()
        .map(|p| {
            (
                s(p, &["role"]),
                s(p, &["device"]),
                s(p, &["fs_label"]),
                s(p, &["at"]),
            )
        })
        .collect();
    assert_eq!(
        roles,
        vec![
            ("seed", "vda2", "ubuntu-seed", "/run/mnt/ubuntu-seed"),
            ("boot", "vda3", "ubuntu-boot", "/run/mnt/ubuntu-boot"),
            ("save", "vda4", "ubuntu-save", "/run/mnt/ubuntu-save"),
            ("data", "vda5", "ubuntu-data", "/run/mnt/data")
        ]
    );
    assert_eq!(s(sc, &["partitions", "0", "fs_uuid"]), "ABA0-ACE2");
    assert_eq!(s(sc, &["partitions", "0", "partuuid"]), UC_SEED_PARTUUID);
    assert_eq!(s(sc, &["modeenv", "mode"]), "run");
    assert_eq!(arr(sc, &["modeenv", "current_recovery_systems"]).len(), 2);
    assert_eq!(
        s(sc, &["modeenv", "current_kernels", "0"]),
        "pc-kernel_3908.snap"
    );
    assert_eq!(
        (
            s(sc, &["model", "gadget"]),
            s(sc, &["model", "grade"]),
            s(sc, &["model", "base"])
        ),
        ("pc", "signed", "core24")
    );
    assert!(
        sc.at(&["model", "storage_safety"])
            .is_some_and(Value::is_null)
    );
    assert_eq!(
        (
            s(sc, &["os_release", "id"]),
            s(sc, &["os_release", "version_id"])
        ),
        ("ubuntu-core", "24")
    );
    assert!(s(sc, &["os_release", "source"]).starts_with("base snap "));
    assert_eq!(
        s(sc, &["boot", "run_kernel"]),
        "pc-kernel_3908.snap/kernel.efi"
    );
    assert_eq!(arr(sc, &["boot", "kernels"]).len(), 2);
    assert_eq!(s(sc, &["seed", "snapd_recovery_mode"]), "run");
    assert_eq!(
        (
            s(sc, &["seed", "systems", "0", "label"]),
            s(sc, &["seed", "systems", "0", "kernel"])
        ),
        ("20240603", "/snaps/pc-kernel_1803.snap")
    );
    assert_eq!(
        s(sc, &["seed", "systems", "1", "kernel"]),
        "/snaps/pc-kernel_3908.snap"
    );
    let hello = arr(sc, &["snaps"])
        .iter()
        .find(|x| x.get("name").and_then(Value::as_str) == Some("hello"))
        .unwrap();
    assert_eq!(
        (
            s(hello, &["current"]),
            arr(hello, &["revisions"]).len(),
            arr(hello, &["files"]).len()
        ),
        ("29", 2, 2)
    );
    assert_eq!(u(sc, &["changes_in_progress"]), 0);
    assert_eq!(
        (
            s(sc, &["boot_areas", "disk"]),
            s(sc, &["boot_areas", "mbr_code_kind"])
        ),
        ("vda", "grub2")
    );
    assert_eq!(u(sc, &["boot_areas", "bios_boot", "image_bytes"]), 2048);
    assert!(v.at(&["storage", "luks_headers"]).is_none());
    // backup_sources: the four roots, live, with the mounts an offline
    // backup makes; not / (the base snap) nor the binds.
    let bs = arr(&v, &["storage", "backup_sources"]);
    let paths: Vec<(&str, &str, &str)> = bs
        .iter()
        .map(|b| (s(b, &["path"]), s(b, &["from"]), s(b, &["mount", "device"])))
        .collect();
    assert_eq!(
        paths,
        vec![
            (
                "/run/mnt/ubuntu-seed",
                "/run/mnt/ubuntu-seed",
                "/dev/disk/by-uuid/ABA0-ACE2"
            ),
            (
                "/run/mnt/ubuntu-boot",
                "/run/mnt/ubuntu-boot",
                "/dev/disk/by-uuid/179e8e2f-37a3-46c8-aa2d-352e2d4b6f72"
            ),
            (
                "/run/mnt/ubuntu-save",
                "/run/mnt/ubuntu-save",
                "/dev/disk/by-uuid/3472dc89-900a-4d67-8ac4-21ba0e88f040"
            ),
            (
                "/run/mnt/data",
                "/run/mnt/data",
                "/dev/disk/by-uuid/0aa850ad-0ffb-41a5-ba7a-9479f0fb1d79"
            )
        ]
    );
    assert_eq!(
        s(&bs[3], &["mount", "options"]),
        "ro,noload,nodev,nosuid,noexec"
    );
    assert!(
        v.at(&["storage", "physical_root"])
            .is_some_and(Value::is_null)
    );

    let b = snapcore_plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(
        crate::other::restored_marker(&v),
        "run/mnt/data/system-data/var/lib/snapd/modeenv"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Ubuntu Core (unencrypted)")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|n| n.starts_with("fstab's")),
        "{:?}",
        b.notes
    );
    let text = |st: Stage| b.stage(st).iter().map(Cmd::shell).collect::<String>();
    let part = text(Stage::Partition);
    for l in [
        "/dev/vdb1 : start=2048, size=2048, type=21686148-6449-6E6F-744E-656564454649, uuid=2F78214F-E265-4E5F-AEB8-8C9D13CAA2CE, name=\"BIOS Boot\"\n",
        "/dev/vdb2 : start=4096, size=73728, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=954A6C14-611B-4B9F-A025-0C0DCD9AC146, name=\"ubuntu-seed\"\n",
        "/dev/vdb3 : start=77824, size=8192, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, uuid=5EC61A69-7E69-4F28-B0E6-4AD2BA4D689C, name=\"ubuntu-boot\"\n",
        "/dev/vdb4 : start=86016, size=40960, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, uuid=FB2212F5-3D65-4656-89AE-18B3BB660BFB, name=\"ubuntu-save\"\n",
        "/dev/vdb5 : start=126976, size=61440, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, uuid=CA4A89D0-44FA-4FA8-A211-F1CA46AD4F55, name=\"ubuntu-data\"\n",
    ] {
        assert!(part.contains(l), "{l}: {part}");
    }
    let fmt = text(Stage::Format);
    let line = |end: &str| {
        fmt.lines()
            .find(|l| l.starts_with("mk") && l.split_whitespace().any(|w| w == end))
            .unwrap_or_else(|| panic!("{end}: {fmt}"))
            .to_string()
    };
    let seed = line("/dev/vdb2");
    assert!(
        seed.starts_with("mkfs.fat")
            && seed.contains("-i ABA0ACE2")
            && seed.contains("-n ubuntu-seed"),
        "{seed}"
    );
    for (end, label, uuid) in [
        ("/dev/vdb3", "ubuntu-boot", UC_BOOT_UUID),
        ("/dev/vdb4", "ubuntu-save", UC_SAVE_UUID),
        ("/dev/vdb5", "ubuntu-data", UC_DATA_UUID),
    ] {
        let l = line(end);
        assert!(
            l.contains(&format!("-L {label}")) && l.contains(&format!("-U {uuid}")),
            "{l}"
        );
    }
    let m = text(Stage::Mount);
    for l in [
        "mount -t vfat -o defaults /dev/vdb2 /mnt/bko-target/run/mnt/ubuntu-seed\n",
        "mount -t ext4 -o defaults /dev/vdb3 /mnt/bko-target/run/mnt/ubuntu-boot\n",
        "mount -t ext4 -o defaults /dev/vdb4 /mnt/bko-target/run/mnt/ubuntu-save\n",
        "mount -t ext4 -o defaults /dev/vdb5 /mnt/bko-target/run/mnt/data\n",
    ] {
        assert!(m.contains(l), "{l}: {m}");
    }
    assert!(!m.contains("/mnt/bko-target\n"), "{m}");
    let bt = text(Stage::Boot);
    // The atimes of the tree under run/mnt are listed, and put back.
    for st in [Stage::Restore, Stage::Boot] {
        let x = text(st);
        assert!(x.contains("-path '\\''/mnt/bko-target/run/*'\\'' ! -path /mnt/bko-target/run/mnt ! -path '\\''/mnt/bko-target/run/mnt/*'\\''") || x.contains("no --repo"), "{x}");
    }
    assert_eq!(
        bt.matches("! -path /mnt/bko-target/run/mnt ").count(),
        2,
        "{bt}"
    );
    let run: String = bt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for no in [
        "chroot",
        "grub-install",
        "update-grub",
        "grub-mkconfig",
        "efibootmgr",
        "update-initramfs",
        "dracut",
        "--rbind",
        "grub-editenv",
    ] {
        assert!(!run.contains(no), "{no}: {bt}");
    }
    let pos = |x: &str| bt.find(x).unwrap_or_else(|| panic!("{x}: {bt}"));
    let check = pos("wk=pc-kernel_3908.snap; ws=");
    let areas = pos(" snapcore-boot-areas /run/x/l.json vda /dev/vdb");
    let log = pos(
        " log-copy /mnt/bko-target/run/mnt/data/system-data /mnt/bko-target/run/mnt/data/system-data/var/log/bko-holt\n",
    );
    let back = pos("atimes.after");
    assert!(check < areas && areas < log && log < back, "{bt}");
    // --new-machine is for FDE; --new-uuids isn't restored.
    assert!(
        snapcore_plan(&v, &["--new-machine"])
            .problems
            .iter()
            .any(|p| p.starts_with("--new-machine is for an encrypted Ubuntu Core"))
    );
    assert!(
        snapcore_plan(&v, &["--new-uuids"])
            .problems
            .iter()
            .any(|p| p.starts_with("Ubuntu Core with --new-uuids isn't restored"))
    );
    // Not Ubuntu Core: --new-machine is refused.
    let lv = self::run(&luks_lvm_tree(), true, FakeRunner::default());
    assert!(
        snapcore_plan(&lv, &["--new-machine"])
            .problems
            .iter()
            .any(|p| p == "--new-machine is for an encrypted Ubuntu Core; this layout isn't one")
    );
}

/// uc24-fde: both LUKS2 headers kept (dump writes them beside the layout,
/// their SHA-256 in `storage.luks_headers`), written back by
/// luksHeaderRestore and opened with the recovery key's key file: no
/// luksFormat, no luksAddKey.  The same-machine promise in the notes;
/// --new-machine points the restored seed at recover mode of the image's
/// recovery system.
#[test]
fn snapcore_fde_guest() {
    use crate::load::{Stage, commands::Cmd};
    let t = snapcore_tree(true);
    let v = snapcore_run(&snapcore_sys(&t, ""));
    let w = arr(&v, &["warnings"]);
    assert!(w.len() == 1 && w[0].as_str().unwrap().starts_with("Ubuntu Core: the LUKS2 headers are files in /run/bko-holt/luks-headers (RAM, gone at the next boot): keep them with this dump"), "{w:?}");
    let sc = v.at(&["boot", "snapcore"]).unwrap();
    assert_eq!(sc.get("encrypted"), Some(&Value::Bool(true)));
    let data = arr(sc, &["partitions"])[3].clone();
    assert_eq!(
        (
            s(&data, &["luks", "label"]),
            s(&data, &["luks", "dm_device"]),
            s(&data, &["fs_label"])
        ),
        ("ubuntu-data-enc", "dm-0", "ubuntu-data")
    );
    assert_eq!(arr(sc, &["save", "fde_files"]).len(), 1);
    assert_eq!(arr(sc, &["seed", "fde_files"]).len(), 2);
    let hs = arr(&v, &["storage", "luks_headers"]);
    let dev: Vec<(&str, &str)> = hs
        .iter()
        .map(|h| (s(h, &["device"]), s(h, &["file"])))
        .collect();
    assert_eq!(
        dev,
        vec![
            (
                "vda4",
                "luks2-header-e1ba50bc-76db-4c8b-8e4d-df5b02ec295d.img"
            ),
            (
                "vda5",
                "luks2-header-b93c93b3-cf55-40e1-9972-c5b49656a810.img"
            )
        ]
    );
    let hdir = t
        .p("/run/bko-holt/luks-headers")
        .to_string_lossy()
        .into_owned();
    for h in hs {
        assert_eq!(
            crate::luksheader::check_file(&format!("{hdir}/{}", s(h, &["file"])), h),
            None
        );
    }
    // backup_sources: the opened volumes, the hints by the inner UUIDs.
    let bs = arr(&v, &["storage", "backup_sources"]);
    assert_eq!(
        s(&bs[3], &["source"]),
        "/dev/mapper/ubuntu-data-c9cf40c5-5578-4f1e-a5ab-f65db95b8388"
    );
    assert_eq!(s(&bs[3], &["device"]), "dm-0");
    assert!(s(&bs[3], &["note"]).contains("bko-holt recovery-key-file"));

    let key = "/run/key";
    let kf = [
        "--luks-header-dir",
        &hdir,
        "--key-file",
        &format!("ubuntu-data-enc={key}"),
        "--key-file",
        &format!("ubuntu-save-enc={key}"),
    ];
    let b = snapcore_plan(&v, &kf);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.notes.iter().any(|n| n.contains("On the same machine (the same TPM and Secure Boot variables, dbx included) it boots unattended only if nothing was resealed since the backup")), "{:?}", b.notes);
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("must be kept with the dump")),
        "{:?}",
        b.notes
    );
    // A data segment of a fixed size must fit whole (a dynamic one, only
    // its offset).
    let fixed = crate::json::parse(
        &v.compact()
            .replace("\"size\":\"dynamic\"", "\"size\":\"999999999999\""),
    )
    .unwrap();
    let p = snapcore_plan(&fixed, &kf).problems;
    assert!(
        p.iter().any(|x| x
            .starts_with("vda5: its kept LUKS2 header's data segment needs 1000016777215 bytes")),
        "{p:?}"
    );
    // ext-audit 011: an offset and size past 2^64 bytes is the most
    // there is, still too big, not wrapped round to a small need.
    let huge = crate::json::parse(&v.compact().replace(
        "\"size\":\"dynamic\"",
        &format!("\"size\":\"{}\"", u64::MAX),
    ))
    .unwrap();
    let p = snapcore_plan(&huge, &kf).problems;
    assert!(
        p.iter().any(|x| x.starts_with(&format!(
            "vda5: its kept LUKS2 header's data segment needs {} bytes",
            u64::MAX
        ))),
        "{p:?}"
    );
    let text = |b: &crate::load::commands::Built, st: Stage| {
        b.stage(st).iter().map(Cmd::shell).collect::<String>()
    };
    let asm = text(&b, Stage::Assemble);
    for l in [
        format!(
            "cryptsetup luksHeaderRestore --batch-mode /dev/vdb4 --header-backup-file {hdir}/luks2-header-e1ba50bc-76db-4c8b-8e4d-df5b02ec295d.img\n"
        ),
        format!(
            "cryptsetup open --key-file={key} /dev/vdb4 ubuntu-save-49a0d13a-7664-46aa-8520-97d6f9bc9b51\n"
        ),
        format!(
            "cryptsetup luksHeaderRestore --batch-mode /dev/vdb5 --header-backup-file {hdir}/luks2-header-b93c93b3-cf55-40e1-9972-c5b49656a810.img\n"
        ),
        format!(
            "cryptsetup open --key-file={key} /dev/vdb5 ubuntu-data-c9cf40c5-5578-4f1e-a5ab-f65db95b8388\n"
        ),
    ] {
        assert!(asm.contains(&l), "{l}: {asm}");
    }
    let cmds: String = asm
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for no in ["luksFormat", "luksAddKey", "token"] {
        assert!(!cmds.contains(no), "{no}: {asm}");
    }
    let fmt = text(&b, Stage::Format);
    assert!(
        fmt.lines().any(|l| l.starts_with("mke2fs")
            && l.contains("-L ubuntu-data")
            && l.contains(UC_DATA_UUID)
            && l.contains(" /dev/mapper/ubuntu-data-c9cf40c5-5578-4f1e-a5ab-f65db95b8388 ")),
        "{fmt}"
    );
    let m = text(&b, Stage::Mount);
    assert!(m.contains("mount -t ext4 -o defaults /dev/mapper/ubuntu-data-c9cf40c5-5578-4f1e-a5ab-f65db95b8388 /mnt/bko-target/run/mnt/data\n"), "{m}");
    assert!(
        text(&b, Stage::Close)
            .contains("cryptsetup close ubuntu-data-c9cf40c5-5578-4f1e-a5ab-f65db95b8388")
    );
    let bt = text(&b, Stage::Boot);
    assert!(
        !bt.contains("efibootmgr") && !bt.contains("grub-editenv"),
        "{bt}"
    );

    // --new-machine: recover mode of the image's system, by grub-editenv on
    // the restored seed, after the check.
    let b = snapcore_plan(&v, &[&kf[..], &["--new-machine"]].concat());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(&b, Stage::Boot);
    let ed = bt.find("grub-editenv /mnt/bko-target/run/mnt/ubuntu-seed/EFI/ubuntu/grubenv set snapd_recovery_mode=recover snapd_recovery_system=20240603\n").unwrap_or_else(|| panic!("{bt}"));
    assert!(bt.find("wk=pc-kernel_3908.snap").unwrap() < ed);
    assert!(
        b.notes.iter().any(|n| n
            .contains("--new-machine: the restored seed's grubenv boots recover mode of 20240603")),
        "{:?}",
        b.notes
    );

    // Without the key, or the header file: refused, naming what to do.
    let p = snapcore_plan(&v, &["--luks-header-dir", &hdir]).problems;
    assert!(p.iter().any(|x| x.contains("vda5: its LUKS2 header is kept, so it opens only with a key it already has: give --key-file ubuntu-data-enc=FILE") && x.contains("bko-holt recovery-key-file FILE")), "{p:?}");
    let pc = snapcore_plan(&v, &["--luks-header-dir", &hdir]).coded_problems();
    assert!(
        pc.iter().any(
            |x| x.code == crate::load::codes::ProblemCode::KeptHeaderKeyNeeded
                && x.str_field("name") == Some("ubuntu-data-enc")
        ),
        "{pc:?}"
    );
    let p = snapcore_plan(&v, &kf[2..]).problems;
    assert!(p.iter().any(|x| x.starts_with("vda5: the LUKS2 header the dump kept: /run/x/luks2-header-b93c93b3-cf55-40e1-9972-c5b49656a810.img") && x.contains("`bko-holt luks-headers` fetches it from the backup")), "{p:?}");
    std::fs::write(
        format!("{hdir}/luks2-header-b93c93b3-cf55-40e1-9972-c5b49656a810.img"),
        b"LUKS",
    )
    .unwrap();
    let p = snapcore_plan(&v, &kf).problems;
    assert!(
        p.iter()
            .any(|x| x.contains("isn't the header the dump kept (its SHA-256 differs)")),
        "{p:?}"
    );
    let p = snapcore_plan(&v, &[&kf[..], &["--new-uuids"]].concat()).problems;
    assert!(
        p.iter()
            .any(|x| x.contains("--new-uuids, and the dump kept its LUKS2 header")),
        "{p:?}"
    );
    // A dump that kept no header (not root, no cryptsetup): refused.
    let mut w = v.clone();
    if let Value::Obj(o) = &mut w {
        for (k, x) in o.iter_mut() {
            if k == "storage" {
                if let Value::Obj(so) = x {
                    so.retain(|(k, _)| k != "luks_headers");
                }
            }
        }
    }
    let p = snapcore_plan(&w, &kf).problems;
    assert!(
        p.iter()
            .any(|x| x
                .starts_with("Ubuntu Core: the dump kept no LUKS2 header of ubuntu-data (vda5)")),
        "{p:?}"
    );
    assert!(
        snapcore_plan(&w, &kf)
            .stage(Stage::Assemble)
            .iter()
            .any(|c| c.argv.get(1).is_some_and(|a| a == "luksFormat")),
        "the generic path, refused by the problem above"
    );
}

/// What the dump refuses (docs/design/ubuntu-core.md, "dump", v1): not run
/// mode, a kernel being tried, changes in progress, another gadget, a
/// locked ubuntu-data; and load's own refusal of a resized seed.
#[test]
fn snapcore_refusals() {
    let t = snapcore_tree(false);
    let refused = |t: &Tree, changes: &str| -> String {
        let sys = snapcore_sys(t, changes);
        let v = crate::report::build(
            &sys,
            crate::osrel::read(&sys).as_ref(),
            "2026-11-14T00:00:00Z",
        );
        crate::snapcore::refusal(&v).unwrap_or_default()
    };
    let r = refused(
        &t,
        "7    Doing   today at 13:01 UTC  -                   Auto-refresh snap \"pc-kernel\"\n",
    );
    assert!(
        r.contains("`snap changes` shows 1 change(s) in progress (7 Doing)"),
        "{r}"
    );
    let d = "/run/mnt/data/system-data/var/lib/snapd/modeenv";
    t.file(
        d,
        crate::snapcore::tests::MODEENV_TEXT.replace("mode=run", "mode=recover"),
    );
    assert!(refused(&t, "").contains("modeenv says mode=recover: dump runs in run mode"));
    t.file(d, crate::snapcore::tests::MODEENV_TEXT);
    t.file(
        "/run/mnt/ubuntu-boot/EFI/ubuntu/grubenv",
        crate::snapcore::tests::grubenv(&["kernel_status=try"]),
    );
    assert!(
        refused(&t, "")
            .contains("a kernel refresh is being tried (the run grubenv's kernel_status=try)")
    );
    t.file(
        "/run/mnt/ubuntu-boot/EFI/ubuntu/grubenv",
        crate::snapcore::tests::grubenv(&["kernel_status="]),
    );
    t.file(
        "/run/mnt/ubuntu-boot/device/model",
        crate::snapcore::tests::MODEL_TEXT.replace("name: pc\n", "name: pi\n"),
    );
    assert!(refused(&t, "").contains("the model's gadget is pi, not pc"));
    t.file(
        "/run/mnt/ubuntu-boot/device/model",
        crate::snapcore::tests::MODEL_TEXT,
    );
    assert_eq!(refused(&t, ""), "");
    // A locked ubuntu-data (recover mode of a system that didn't unlock it).
    let t = snapcore_tree(true);
    std::fs::remove_file(t.p("/sys/block/vda/vda5/holders/dm-0")).unwrap();
    let r = refused(&t, "");
    assert!(
        r.contains("ubuntu-data (vda5, ubuntu-data-enc) is encrypted and not open")
            && r.contains("bko-holt recovery-key-file KEY"),
        "{r}"
    );
    // A header that couldn't be kept (no cryptsetup): refused.
    let t = snapcore_tree(true);
    let sys = Sys::new(
        t.root(),
        Box::new(FakeRunner::default().without("cryptsetup")),
        true,
    );
    let v = crate::report::build(
        &sys,
        crate::osrel::read(&sys).as_ref(),
        "2026-11-14T00:00:00Z",
    );
    let r = crate::snapcore::refusal(&v).unwrap_or_default();
    assert!(
        r.contains("the LUKS2 header of vda4 wasn't kept")
            && r.contains("the LUKS2 header of vda5 wasn't kept"),
        "{r}"
    );
    assert!(crate::dump(&sys).is_err());
    // A seed of another size (a fit that took the wrong partition).
    let t = snapcore_tree(false);
    let v = snapcore_run(&snapcore_sys(&t, ""));
    let c = v.compact();
    let at = c.find("\"partlabel\":\"ubuntu-seed\"").unwrap();
    let from = c[..at].rfind("\"size_bytes\":37748736").unwrap();
    let v = crate::json::parse(&format!(
        "{}\"size_bytes\":{}{}",
        &c[..from],
        40u64 << 20,
        &c[from + "\"size_bytes\":37748736".len()..]
    ))
    .unwrap();
    let p = snapcore_plan(&v, &[]).problems;
    assert!(p.iter().any(|x| x.starts_with("Ubuntu Core: ubuntu-seed (vda2) would be 41943040 bytes (40 MiB, 4 MiB bigger) instead of the gadget's 37748736 bytes: only ubuntu-data")), "{p:?}");
    // A few sectors less (BackShot2's uc24 cases of 2026-11-25 read "750 MiB
    // instead of the gadget's 750 MiB"): the exact bytes.
    let v = crate::json::parse(&format!(
        "{}\"size_bytes\":{}{}",
        &c[..from],
        (36u64 << 20) - 17 * 512,
        &c[from + "\"size_bytes\":37748736".len()..]
    ))
    .unwrap();
    let p = snapcore_plan(&v, &[]).problems;
    assert!(p.iter().any(|x| x.starts_with("Ubuntu Core: ubuntu-seed (vda2) would be 37740032 bytes (36 MiB, 8.5 KiB smaller) instead of the gadget's 37748736 bytes")), "{p:?}");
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

/// R with lvs listing the LVs of these names (thin ones, but for swap) as
/// inactive, and lvchange taking each of them.
fn qubes_inactive_runner(mut r: FakeRunner, names: &[&str]) -> FakeRunner {
    let rows: Vec<(&str, &str, &str)> = names
        .iter()
        .map(|n| match *n {
            "swap" => (*n, "-wi-------", "linear"),
            n => (n, "Vwi---tz--", "thin,sparse"),
        })
        .collect();
    r = r.with(crate::qubes::sample::LVS, &qubes_lvs_out(&rows));
    for n in names {
        let full = format!("qubes_dom0/{n}");
        r = r.with(&format!("lvchange --activate n {full}"), "");
        r = if *n == "swap" {
            r.with(&format!("lvchange --activate y --config activation {{ read_only_volume_list = [ \"{full}\" ] }} {full}"), "")
        } else {
            let node = format!("/dev/mapper/qubes_dom0-{}", n.replace('-', "--"));
            r.with(&format!("lvchange --activate y {full}"), "")
                .with(&format!("blockdev --setro {node}"), "")
        };
    }
    r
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

/// The pools' use from one bare `dmsetup status` (ext-audit 014): the same
/// numbers as `dmsetup status NAME` for each gives `qubes_guest`, with
/// another device (a LUKS one) among them and no name asked on its own.
#[test]
fn qubes_thin_usage_from_one_dmsetup() {
    let (t, mut r) = qubes_tree();
    let mut all = String::from("luks-bc000000-0000-4000-8000-000000000003: 0 8388608 crypt\n");
    for n in [
        "qubes_dom0-root--pool-tpool",
        "qubes_dom0-vm--pool-tpool",
        "qubes_dom0-vm--work--private",
    ] {
        let one = r.answers.remove(&format!("dmsetup status {n}")).unwrap();
        all.extend([n, ": ", one.as_str()]);
    }
    let r = r.with("dmsetup status", &all);
    let calls = r.calls.clone();
    let v = run(&t, true, r);
    let lvs = arr(
        &v,
        &["storage", "lvm", "volume_groups", "0", "logical_volumes"],
    );
    let lv = |n: &str| {
        lvs.iter()
            .find(|l| l.get("name").and_then(Value::as_str) == Some(n))
            .unwrap()
    };
    assert_eq!(u(lv("root-pool"), &["data_used_bytes"]), 89_000 * 65536);
    assert_eq!(u(lv("vm-pool"), &["data_used_bytes"]), 190_000 * 65536);
    assert_eq!(u(lv("vm-pool"), &["metadata_used_bytes"]), 4100 * 4096);
    assert_eq!(u(lv("vm-work-private"), &["mapped_bytes"]), 524_288 * 512);
    let dmsetup: Vec<String> = calls
        .borrow()
        .iter()
        .filter(|c| c.starts_with("dmsetup "))
        .cloned()
        .collect();
    assert_eq!(dmsetup, vec!["dmsetup status"]);
}

/// Qubes OS 4.3 (docs/design/qubes.md, Q2-Q4): dump records qubes.xml, Xen,
/// the pools' use and the raw volumes; load makes both pools and their
/// thin LVs without an origin in assemble, leaves the raw volumes
/// unformatted, and in the restore stage writes each base image, then
/// makes each snapshot from its origin (with its own size, activation skip
/// as the source had it) and writes its changed chunks; the boot stage
/// remakes Xen's GRUB menu and checks it.
#[test]
fn qubes_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (t, r) = qubes_tree();
    let v = run(&t, true, r);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(s(&v, &["os", "product"]), "Qubes OS 4.3");
    let x = v.at(&["boot", "xen"]).unwrap();
    assert_eq!(s(x, &["version"]), "4.19.5");
    assert!(s(x, &["cmdline_xen_default"]).starts_with("console=com1 "));
    assert_eq!(arr(x, &["entries"]).len(), 1);
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(
        v.at(&["boot", "loader", "via_shim"]),
        Some(&Value::Bool(false))
    );
    // qubes.xml: 10 qubes, 3 volumes each in vm-pool (kernel in its own).
    let vols = arr(&v, &["storage", "qubes", "volumes"]);
    assert_eq!(
        vols.iter()
            .filter(|x| x.get("pool").and_then(Value::as_str) == Some("vm-pool"))
            .count(),
        30
    );
    // Thin usage from dmsetup status: 64 KiB chunks, 4 KiB metadata blocks.
    let lvs = arr(
        &v,
        &["storage", "lvm", "volume_groups", "0", "logical_volumes"],
    );
    let lv = |n: &str| {
        lvs.iter()
            .find(|l| l.get("name").and_then(Value::as_str) == Some(n))
            .unwrap()
    };
    assert_eq!(u(lv("vm-pool"), &["data_used_bytes"]), 190_000 * 65536);
    assert_eq!(u(lv("vm-pool"), &["metadata_used_bytes"]), 4100 * 4096);
    assert_eq!(u(lv("vm-work-private"), &["mapped_bytes"]), 524_288 * 512);
    // The raw volumes: every vm-* LV but the volatile one; backup sources
    // with fstype raw at their image paths.
    let dms = arr(&v, &["storage", "dm_devices"]);
    let raw: Vec<&Value> = dms
        .iter()
        .filter(|d| d.get("raw_volume").is_some())
        .collect();
    assert_eq!(raw.len(), 25);
    assert!(
        dms.iter().any(
            |d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some("vm-work-volatile")
                && d.get("raw_volume").is_none()
        )
    );
    assert!(dms.iter().all(
        |d| d.at(&["dm", "lv"]).and_then(Value::as_str) != Some("root")
            || d.get("raw_volume").is_none()
    ));
    let w = raw
        .iter()
        .find(|d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some("vm-work-private"))
        .unwrap();
    assert_eq!(
        s(w, &["raw_volume", "image"]),
        "/.bko-holt/raw/qubes_dom0/vm-work-private.img"
    );
    assert_eq!(s(w, &["raw_volume", "qube"]), "work");
    let srcs = arr(&v, &["storage", "backup_sources"]);
    assert_eq!(
        srcs.iter()
            .filter(|b| b.get("fstype").and_then(Value::as_str) == Some("raw"))
            .count(),
        25
    );
    assert_eq!(s(&srcs[0], &["path"]), "/");
    assert!(srcs.iter().any(|b| s(b, &["path"])
        == "/.bko-holt/raw/qubes_dom0/vm-work-private-1794670270-back.img"
        && s(b, &["note"]).contains("`lvchange -ay -K` it first")));
    // fstab's UUID= finds the mounted root, not vault's private with the same UUID.
    let root_dm = dms
        .iter()
        .find(|d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some("root"))
        .and_then(|d| d.get("name"))
        .and_then(Value::as_str)
        .unwrap();
    assert_eq!(s(&v, &["storage", "fstab", "0", "resolves_to"]), root_dm);

    let b = qubes_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
    for p in ["root-pool", "vm-pool"] {
        assert!(asm.contains(&format!("--type thin-pool -n {p} ")), "{asm}");
    }
    let roots = 1 + qubes_lvs().iter().filter(|l| l.origin.is_none()).count();
    assert_eq!(
        asm.lines().filter(|l| l.contains("--type thin ")).count(),
        roots,
        "{asm}"
    );
    assert!(!asm.contains("--snapshot"), "{asm}");
    assert!(asm.contains("# thin pool qubes_dom0/vm-pool: made with 34.5 GiB of data and 36 MiB of metadata; the source used 11.6 GiB of its data and 16 MiB of its metadata; its 26 thin LVs (13 of them snapshots) add up to 176 GiB virtual"), "{asm}");
    let fmt: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(
        fmt.contains("/dev/mapper/qubes_dom0-root\n") && !fmt.contains("vm--"),
        "{fmt}"
    );
    // The restore's commands as their words (the scripts unquoted).
    let rs: String = b
        .stage(Stage::Restore)
        .iter()
        .map(|c| format!("{}\n", c.argv.join(" ")))
        .collect();
    assert!(
        b.stage(Stage::Restore).iter().any(|c| c
            .stdin
            .as_deref()
            .is_some_and(|g| g.contains("!/.bko-holt/raw/**\n"))),
        "{rs}"
    );
    // Each raw write runs the archiver's dump: tagged (holt-json.md).
    let writes: Vec<&Cmd> = b
        .stage(Stage::Restore)
        .iter()
        .filter(|c| c.argv.iter().any(|a| a.contains("raw-write --size")))
        .collect();
    assert!(
        writes.len() == 25 && writes.iter().all(|c| c.archiver),
        "{rs}"
    );
    assert_eq!(rs.matches("raw-write --size").count(), 25, "{rs}");
    assert_eq!(rs.matches(&format!("lvcreate --devicesfile '' --devices /dev/mapper/luks-{QUBES_LUKS} --snapshot qubes_dom0/")).count(), 13, "{rs}");
    // Each snapshot after its origin's image is written, and before its own.
    let at = |needle: &str| rs.find(needle).unwrap_or_else(|| panic!("{needle}: {rs}"));
    for l in qubes_lvs().iter().filter(|l| l.origin.is_some()) {
        let o = l.origin.unwrap();
        let snap = at(&format!(
            "--snapshot qubes_dom0/{o} -n {} --setactivationskip {}",
            l.name,
            if l.skip { "y" } else { "n" }
        ));
        let mapper = |n: &str| format!("/dev/mapper/qubes_dom0-{};", n.replace('-', "--"));
        assert!(
            at(&format!("--chunk 65536 {}", mapper(o))) < snap
                && snap < at(&format!("--chunk 65536 {}", mapper(l.name))),
            "{}: {rs}",
            l.name
        );
    }
    // The 20 GiB revision of a 10 GiB one gets its own size; activation
    // skip on, then activated to be written.
    assert!(
        rs.contains(
            "--yes --fs ignore -L 20480m qubes_dom0/vm-fedora-44-xfce-root-1794670062-back"
        ),
        "{rs}"
    );
    assert_eq!(rs.matches("lvresize").count(), 1, "{rs}");
    assert!(
        rs.contains("--ignoreactivationskip qubes_dom0/vm-work-private-1794670270-back"),
        "{rs}"
    );
    assert!(rs.contains("rustic-bko --repository /srv/bko-repo --no-progress dump latest:/.bko-holt/raw/qubes_dom0/vm-work-private.img"), "{rs}");
    assert!(b.stage(Stage::Restore).iter().any(|c| c.why.as_deref().is_some_and(|w| w.starts_with("thin snapshot qubes_dom0/vm-sys-net-root-snap: lvcreate -s of qubes_dom0/vm-fedora-44-xfce-root") && w.contains("a leftover -snap"))), "{rs}");
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let d = bt.find("dracut --force").expect(&bt);
    let mk = bt
        .find("chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n")
        .expect(&bt);
    let chk = bt.find("multiboot2").expect(&bt);
    let nv = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Qubes OS' --loader '\\EFI\\qubes\\grubx64.efi'\n").expect(&bt);
    assert!(d < mk && mk < chk && chk < nv, "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub2-install") && !bt.contains("grub-install"),
        "{bt}"
    );
    for n in [
        "Qubes: 25 volumes of 10 qubes come back as raw images",
        "qubes_dom0/vm-work-volatile: Qubes's volatile volume, made empty",
        "Qubes OS: GRUB 2 without shim (Secure Boot off)",
    ] {
        assert!(
            b.notes.iter().any(|x| x.starts_with(n)),
            "{n}: {:?}",
            b.notes
        );
    }
}

fn warning_texts(v: &Value) -> Vec<String> {
    arr(v, &["warnings"])
        .iter()
        .filter_map(|w| w.as_str().map(str::to_string))
        .collect()
}

/// LVs nothing read: inactive, and not among those lvs lists (as another
/// system's are not).  dump warns of them and load refuses to make them
/// without their content, the thin ones without an origin and the linear
/// ones; a volatile volume, meant to be empty, is neither.  `qubes_guest`
/// is the same tree with every LV active.
#[test]
fn qubes_inactive_lvs() {
    let (t, r) = qubes_tree_without(&["swap", "vm-vault-private", "vm-work-volatile"]);
    let calls = r.calls.clone();
    let v = run(&t, true, r);
    let w = warning_texts(&v);
    assert_eq!(
        w.iter()
            .filter(|x| x.starts_with("LVM: not active"))
            .collect::<Vec<_>>(),
        vec![
            "LVM: not active, so their content wasn't read and bko-holt load refuses this layout: qubes_dom0/swap (3.9 GiB), qubes_dom0/vm-vault-private (2 GiB, thin); activate them (lvchange -ay, with -K for activation skip) and dump again, remove what isn't needed, or give load --accept-empty VG/LV for what may come back empty"
        ],
        "{w:?}"
    );
    assert!(
        !calls
            .borrow()
            .iter()
            .any(|c| c.contains("vault") || c.contains("qubes_dom0/swap"))
    );
    let p = qubes_plan(&v).problems;
    let want = [
        "thin LV qubes_dom0/vm-vault-private (2 GiB) wasn't active when the dump was made, so the dump has no device for it and its content wasn't read: load would make it empty; activate it (lvchange -ay qubes_dom0/vm-vault-private), then dump and back up again, remove it if nothing needs it, or give --accept-empty qubes_dom0/vm-vault-private if it may come back empty",
        "LV qubes_dom0/swap (3.9 GiB) wasn't active when the dump was made, so the dump has no device for it and its content wasn't read: load would make it with whatever its place on the target disks holds; activate it (lvchange -ay qubes_dom0/swap), then dump and back up again, remove it if nothing needs it, or give --accept-empty qubes_dom0/swap if it may come back empty",
    ];
    for want in want {
        assert!(p.iter().any(|x| x == want), "{want}: {p:?}");
    }
    assert_eq!(
        p.iter().filter(|x| x.contains("wasn't active")).count(),
        2,
        "{p:?}"
    );

    // --accept-empty: notes instead, one LV each; the linear one's
    // signatures cleared once vgcfgrestore has made it.
    use crate::load::{Stage, commands::Cmd};
    let one = qubes_plan_with(&v, &["--accept-empty", "qubes_dom0/swap"]);
    assert_eq!(one.problems, vec![want[0].to_string()]);
    let args = [
        "--accept-empty",
        "qubes_dom0/swap",
        "--accept-empty",
        "qubes_dom0/vm-vault-private",
    ];
    let b = qubes_plan_with(&v, &args);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    for n in [
        "--accept-empty: LV qubes_dom0/swap (3.9 GiB) comes back without its content: its signatures and its first 4 MiB and last 1 MiB are cleared, and the rest holds whatever its place on the target disks held",
        "--accept-empty: thin LV qubes_dom0/vm-vault-private (2 GiB) comes back empty",
    ] {
        assert!(b.notes.iter().any(|x| x == n), "{n}: {:?}", b.notes);
    }
    let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
    let up = asm.find("vgchange ").expect(&asm);
    let wipe = asm
        .find("wipefs --all /dev/mapper/qubes_dom0-swap\n")
        .expect(&asm);
    let zero = asm
        .find("dd if=/dev/zero of=/dev/mapper/qubes_dom0-swap bs=1M count=4 conv=fsync")
        .expect(&asm);
    let pool = asm.find("--type thin-pool").expect(&asm);
    assert!(up < wipe && wipe < zero && zero < pool, "{asm}");
    assert!(
        asm.contains("--type thin -V 2048m -n vm-vault-private"),
        "{asm}"
    );
    assert!(!asm.contains("qubes_dom0-vm--vault"), "{asm}");
    // A name that isn't such an LV: one that was read, one that isn't there.
    for bad in ["qubes_dom0/vm-work-private", "qubes_dom0/vm-nope"] {
        let mut a = args.to_vec();
        a.extend(["--accept-empty", bad]);
        assert_eq!(
            qubes_plan_with(&v, &a).problems,
            vec![format!(
                "--accept-empty {bad}: not an LV whose content the dump couldn't read; those are qubes_dom0/swap, qubes_dom0/vm-vault-private"
            )]
        );
    }

    // A skip-flagged LV that couldn't be activated: its own warning alone.
    // Where lvs doesn't run, it's named like any other.
    let skip = "vm-work-private-1794670270-back";
    let (t, mut r) = qubes_tree_without(&[skip]);
    r.answers.retain(|k, _| !k.starts_with("lvchange "));
    let w = warning_texts(&run(&t, true, r));
    assert!(
        w.len() == 1 && w[0].contains("couldn't be activated read-only"),
        "{w:?}"
    );
    let (t, mut r) = qubes_tree_without(&[skip]);
    r.answers.retain(|k, _| !k.starts_with("lvs "));
    let v = run(&t, true, r);
    let w = warning_texts(&v);
    assert!(
        w.len() == 1 && w[0].contains(&format!("qubes_dom0/{skip} (2 GiB, thin, activation skip)")),
        "{w:?}"
    );

    // That snapshot accepted: an empty thin LV of its own, made with the
    // others before its place in the forest, never a snapshot; what is a
    // snapshot of it is still made from it.
    let full = format!("qubes_dom0/{skip}");
    let p = qubes_plan(&v).problems;
    assert!(
        p.len() == 1
            && p[0].starts_with(&format!("thin snapshot {full} "))
            && p[0].contains(&format!("--accept-empty {full} ")),
        "{p:?}"
    );
    let b = qubes_plan_with(&v, &["--accept-empty", &full]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.iter().any(
            |n| n.starts_with(&format!("--accept-empty: thin snapshot {full} of "))
                && n.contains("comes back as an empty thin LV of its own")
        ),
        "{:?}",
        b.notes
    );
    let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
    assert!(
        asm.contains(&format!(
            "--type thin -V 2048m -n {skip} --thinpool vm-pool"
        )),
        "{asm}"
    );
    let rs: String = b
        .stage(Stage::Restore)
        .iter()
        .map(|c| format!("{}\n", c.argv.join(" ")))
        .collect();
    assert!(!rs.contains(&format!("-n {skip} ")), "{rs}");
    assert_eq!(rs.matches("--snapshot qubes_dom0/").count(), 12, "{rs}");
}

/// Inactive LVs lvs lists: activated read-only for the dump and let go, so
/// read, and raw volumes whatever they hold (a container's ext4 on a thin
/// LV, an ext4 on a linear one; `qubes_tree` without Qubes: no qubes.xml).
/// load writes their images and makes no filesystem on them.  Swap is made.
/// One whose activation fails is warned of and refused; a volume group
/// Proxmox shares is left alone.
#[test]
fn inactive_lvs_read() {
    use crate::load::{Stage, commands::Cmd};
    let names = ["swap", "vm-vault-private"];
    let debian = |t: &Tree| {
        t.file(
            "/etc/os-release",
            "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n",
        );
    };
    let (t, r) = qubes_tree();
    debian(&t);
    let r = qubes_inactive_runner(r, &names);
    let calls = r.calls.clone();
    let v = run(&t, true, r);
    let dm = |v: &Value, lv: &str| {
        arr(v, &["storage", "dm_devices"])
            .iter()
            .find(|d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some(lv))
            .unwrap()
            .clone()
    };
    assert!(dm(&v, "swap").get("raw_volume").is_none());
    let vault = dm(&v, "vm-vault-private");
    assert_eq!(s(&vault, &["content", "type"]), "ext4");
    assert_eq!(
        s(&vault, &["raw_volume", "why"]),
        "it wasn't active, so no backup of files has its ext4"
    );
    assert_eq!(
        vault.at(&["raw_volume", "activated"]),
        Some(&Value::Bool(true))
    );
    let w = warning_texts(&v);
    assert!(
        w.iter().any(|x| x.starts_with("LVM: not active, so activated read-only for the dump and let go after it: qubes_dom0/vm-vault-private (")),
        "{w:?}"
    );
    assert!(
        !w.iter().any(|x| x.contains("refuses this layout")),
        "{w:?}"
    );
    // The thin one's device set read-only right after its lvchange.
    let all = calls.borrow().clone();
    let ro = all
        .iter()
        .position(|c| c == "blockdev --setro /dev/mapper/qubes_dom0-vm--vault--private")
        .unwrap();
    assert_eq!(
        all[ro - 1],
        "lvchange --activate y qubes_dom0/vm-vault-private"
    );
    // Activated before anything is read, let go at the end, in order.
    let changes: Vec<String> = calls
        .borrow()
        .iter()
        .filter(|c| c.starts_with("lvchange "))
        .map(|c| {
            let mut w = c.split(' ');
            let (on, name) = (w.nth(2).unwrap().to_string(), c.rsplit('/').next().unwrap());
            format!("{on} {name}")
        })
        .collect();
    assert_eq!(
        changes,
        vec![
            "y swap",
            "y vm-vault-private",
            "n swap",
            "n vm-vault-private"
        ]
    );
    assert!(
        calls
            .borrow()
            .iter()
            .position(|c| c.starts_with("dmsetup"))
            .unwrap()
            > calls
                .borrow()
                .iter()
                .position(|c| c.starts_with("lvchange"))
                .unwrap()
    );
    let b = qubes_plan(&v);
    let fmt: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(
        fmt.contains("mkswap") && !fmt.contains("vm--vault"),
        "{fmt}"
    );
    let rs: String = b
        .stage(Stage::Restore)
        .iter()
        .map(|c| format!("{}\n", c.argv.join(" ")))
        .collect();
    assert!(
        rs.contains("dump latest:/.bko-holt/raw/qubes_dom0/vm-vault-private.img")
            && rs.contains("--chunk 65536 /dev/mapper/qubes_dom0-vm--vault--private;"),
        "{rs}"
    );
    // The dump activated it: no word of --accept-empty's.
    assert!(
        qubes_plan_with(&v, &["--accept-empty", "qubes_dom0/vm-vault-private"])
            .problems
            .iter()
            .any(|p| p.ends_with("this layout has none"))
    );

    // The linear one holding ext4: raw, written with the linear ones.
    let (t, r) = qubes_tree();
    debian(&t);
    t.file(
        "/dev/dm-1",
        ext4_with("", "9b0e5c11-0000-4000-8000-0000000000aa"),
    );
    let v = run(&t, true, qubes_inactive_runner(r, &names));
    assert_eq!(
        s(&dm(&v, "swap"), &["raw_volume", "why"]),
        "it wasn't active, so no backup of files has its ext4"
    );
    let b = qubes_plan(&v);
    let fmt: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(!fmt.contains("qubes_dom0-swap"), "{fmt}");
    assert!(
        b.stage(Stage::Restore).iter().any(|c| c
            .argv
            .iter()
            .any(|a| a.contains("raw-write --size")
                && a.contains("--chunk 65536 /dev/mapper/qubes_dom0-swap;"))),
        "{:?}",
        b.notes
    );

    // Activation fails for one: its own warning, and load's refusal.
    let (t, r) = qubes_tree_without(&["vm-vault-private"]);
    debian(&t);
    let mut r = qubes_inactive_runner(r, &names);
    r.answers
        .retain(|k, _| !(k.starts_with("lvchange --activate y ") && k.contains("vault")));
    let v = run(&t, true, r);
    let w = warning_texts(&v);
    assert_eq!(
        w.iter().filter(|x| x.contains("vault")).collect::<Vec<_>>(),
        vec![
            "qubes_dom0/vm-vault-private isn't active and couldn't be activated read-only for the dump (lvchange -ay failed): its content wasn't read, and bko-holt load refuses this layout without --accept-empty qubes_dom0/vm-vault-private"
        ],
        "{w:?}"
    );
    assert!(
        qubes_plan(&v)
            .problems
            .iter()
            .any(|p| p.starts_with("thin LV qubes_dom0/vm-vault-private "))
    );

    // Proxmox's shared group: nothing of it activated, a warning says why.
    let (t, r) = qubes_tree_without(&["vm-vault-private"]);
    debian(&t);
    t.file(
        "/etc/pve/storage.cfg",
        "lvm: san\n\tvgname qubes_dom0\n\tshared 1\n",
    );
    let r = qubes_inactive_runner(r, &["vm-vault-private"]);
    let calls = r.calls.clone();
    let w = warning_texts(&run(&t, true, r));
    assert!(
        !calls.borrow().iter().any(|c| c.starts_with("lvchange ")),
        "{:?}",
        calls.borrow()
    );
    assert!(
        w.iter().any(|x| x.contains("qubes_dom0/vm-vault-private (2 GiB, thin); the dump left them alone, as volume group qubes_dom0 is Proxmox's shared storage san (/etc/pve/storage.cfg), so they may be in use on another machine; activate them")),
        "{w:?}"
    );
}

/// An LV that was active and mounted nowhere, holding a filesystem load
/// makes: made, and said to stay empty (a running container's); not swap,
/// nor the mounted root.
#[test]
fn unmounted_lv_is_said_to_stay_empty() {
    let (t, r) = qubes_tree();
    t.file(
        "/etc/os-release",
        "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n",
    );
    let v = run(&t, true, r);
    let b = qubes_plan(&v);
    let n: Vec<&String> = b
        .notes
        .iter()
        .filter(|n| n.contains("is made anew and stays empty"))
        .map(|n| n as &String)
        .collect();
    assert!(
        n.iter().any(|x| x.starts_with("qubes_dom0/vm-vault-private: its ext4 is made anew and stays empty: it was mounted nowhere when the dump was made")),
        "{n:?}"
    );
    assert!(
        !n.iter()
            .any(|x| x.starts_with("qubes_dom0/root:") || x.starts_with("qubes_dom0/swap:")),
        "{n:?}"
    );
}

/// A volume group that lies in a raw volume (a virtual machine's, its PV
/// straight on the LV): load makes nothing of it, as its bytes come back
/// with the volume's.
#[test]
fn inner_volume_group_comes_with_its_raw_volume() {
    use crate::load::{Stage, commands::Cmd};
    let (t, r) = qubes_tree();
    let v = run(&t, true, r);
    let mut w = v.clone();
    let vault = arr(&v, &["storage", "dm_devices"])
        .iter()
        .find(|d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some("vm-vault-private"))
        .map(|d| s(d, &["name"]))
        .unwrap();
    let inner = crate::json::parse(&format!(
        r#"{{"name": "guest", "id": "gggggg-gggg-gggg-gggg-gggg-gggg-gggggg", "extent_size_bytes": 4194304, "status": [], "flags": [],
            "physical_volumes": [{{"name": "pv0", "id": "hhhhhh-hhhh-hhhh-hhhh-hhhh-hhhh-hhhhhh", "device": "{vault}", "status": ["ALLOCATABLE"]}}],
            "logical_volumes": [{{"name": "r", "id": "x", "status": ["VISIBLE"], "flags": [], "segments": [{{"type": "raid1"}}]}},
             {{"name": "t", "id": "y", "status": ["VISIBLE"], "flags": [], "segments": [{{"type": "thin", "thin_pool": "p", "origin": "u"}}]}}]}}"#
    ))
    .unwrap();
    let mut vgs = arr(&v, &["storage", "lvm", "volume_groups"]).clone();
    vgs.push(inner);
    set_at(
        &mut w,
        &["storage", "lvm", "volume_groups"],
        Value::Arr(vgs),
    );
    let b = qubes_plan(&w);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
    assert!(!asm.contains("guest"), "{asm}");
}

/// The inactive LVs load makes empty: a volatile volume (no warning, no
/// problem, its note as ever; by its name when the dump has no
/// storage.qubes, but not on another system), and a thin LV the dump shows
/// to hold nothing, by its own mapped bytes or its pool's use.
#[test]
fn qubes_inactive_meant_empty() {
    let (t, r) = qubes_tree_without(&["vm-work-volatile"]);
    let v = run(&t, true, r);
    assert_eq!(warning_texts(&v), Vec::<String>::new());
    let volatile = |w: &Value| {
        let b = qubes_plan(w);
        (
            b.problems
                .iter()
                .filter(|x| x.contains("vm-work-volatile"))
                .count(),
            b.notes
                .iter()
                .filter(|x| x.starts_with("qubes_dom0/vm-work-volatile: Qubes's volatile volume"))
                .count(),
        )
    };
    assert!(qubes_plan(&v).problems.is_empty());
    assert_eq!(volatile(&v), (0, 1));
    let mut w = v.clone();
    set_at(&mut w, &["storage", "qubes"], Value::Null);
    assert_eq!(volatile(&w), (0, 1));
    set_at(&mut w, &["os", "id"], Value::from("fedora"));
    set_at(&mut w, &["os", "version_id"], Value::from("44"));
    assert_eq!(volatile(&w), (1, 0));

    let (t, r) = qubes_tree_without(&["vm-vault-private"]);
    let v = run(&t, true, r);
    let at = |n: &str, k: &str| {
        let i = arr(
            &v,
            &["storage", "lvm", "volume_groups", "0", "logical_volumes"],
        )
        .iter()
        .position(|l| l.get("name").and_then(Value::as_str) == Some(n))
        .unwrap()
        .to_string();
        let mut w = v.clone();
        set_in(
            &mut w,
            &[
                "storage",
                "lvm",
                "volume_groups",
                "0",
                "logical_volumes",
                &i,
                k,
            ],
            Value::from(0u64),
        );
        qubes_plan(&w).problems
    };
    assert_eq!(qubes_plan(&v).problems.len(), 1);
    assert!(at("vm-vault-private", "mapped_bytes").is_empty());
    assert!(at("vm-pool", "data_used_bytes").is_empty());
}

/// What load refuses on a Qubes dump: a thin LV with an external origin;
/// a pool whose source used more data than it is made with; a snapshot
/// whose origin isn't in the dump; Qubes's btrfs layout; Qubes 4.2.
#[test]
fn qubes_refusals() {
    let (t, r) = qubes_tree();
    let v = run(&t, true, r);
    let lvs = || {
        arr(
            &v,
            &["storage", "lvm", "volume_groups", "0", "logical_volumes"],
        )
        .clone()
    };
    let idx = |n: &str| {
        lvs()
            .iter()
            .position(|l| l.get("name").and_then(Value::as_str) == Some(n))
            .unwrap()
            .to_string()
    };
    let check = |w: Value, want: &str| {
        let p = qubes_plan(&w).problems;
        assert!(p.iter().any(|x| x.contains(want)), "{want}: {p:?}");
    };
    let mut w = v.clone();
    let i = idx("vm-vault-private");
    set_in(
        &mut w,
        &[
            "storage",
            "lvm",
            "volume_groups",
            "0",
            "logical_volumes",
            &i,
            "segments",
            "0",
            "external_origin",
        ],
        Value::from("ext"),
    );
    check(w, "has the external origin ext");
    let mut w = v.clone();
    set_in(
        &mut w,
        &[
            "storage",
            "lvm",
            "volume_groups",
            "0",
            "logical_volumes",
            &idx("vm-pool"),
            "data_used_bytes",
        ],
        Value::from(40u64 << 30),
    );
    check(
        w,
        "thin pool qubes_dom0/vm-pool: the source had 40 GiB of data in use, more than the 34.5 GiB",
    );
    let mut w = v.clone();
    let mut all = lvs();
    all.retain(|l| {
        l.get("name").and_then(Value::as_str) != Some("vm-fedora-44-xfce-root-1794670030-back")
    });
    set_in(
        &mut w,
        &["storage", "lvm", "volume_groups", "0", "logical_volumes"],
        Value::Arr(all),
    );
    check(
        w,
        "is a thin snapshot of vm-fedora-44-xfce-root-1794670030-back, which isn't a thin LV of pool vm-pool in the dump",
    );
    let mut w = v.clone();
    set_in(
        &mut w,
        &["storage", "fstab", "0", "type"],
        Value::from("btrfs"),
    );
    check(w, "Qubes OS on btrfs");
    let mut w = v.clone();
    set_at(&mut w, &["os", "version_id"], Value::from("4.2"));
    check(w, "restores Qubes OS 4.3 and later only");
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

// ---- raw GPT partitions (crate::rawpart, docs/design/gnome-os.md GN3) ----

const RAWPART_USR_A: &str = "a5a50001-0000-4000-8000-0000000000a1";
const RAWPART_VERITY_A: &str = "a5a50002-0000-4000-8000-0000000000a2";
const RAWPART_USR_B: &str = "a5a50003-0000-4000-8000-0000000000b1";

/// A Debian on GPT (ESP, ext4 root) whose disk also holds an A/B /usr of
/// Discoverable Partitions types, as a sysupdate system's: A's usr and
/// usr-verity with content bko-holt doesn't make, and B an empty slot
/// (`_empty`) still holding stale old bytes.  Generic: no system's names.
fn rawpart_tree() -> (Tree, Vec<u8>, Vec<u8>) {
    let usr_t = crate::rawpart::DPS_USR_TYPES[0];
    let verity_t = crate::rawpart::DPS_USR_TYPES[1];
    let t = Tree::new("scn-rawpart");
    t.debian13();
    let mut img = vec![0u8; 128 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "a5a50000-0000-4000-8000-00000000aaaa",
            parts: vec![
                (
                    ESP,
                    "a5a50000-0000-4000-8000-000000000001",
                    2048,
                    73727,
                    0,
                    "esp",
                ),
                (
                    LINUX,
                    "a5a50000-0000-4000-8000-000000000002",
                    73728,
                    204_799,
                    0,
                    "root",
                ),
                (usr_t, RAWPART_USR_A, 204_800, 212_991, 0, "os_usr_1.0"),
                (
                    verity_t,
                    RAWPART_VERITY_A,
                    212_992,
                    215_039,
                    0,
                    "os_usr_v_1.0",
                ),
                (usr_t, RAWPART_USR_B, 215_040, 223_231, 0, "_empty"),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1234_abcd, ""));
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    // A's bytes (zero runs in them, as an erofs has), B's stale old ones.
    let usr_a: Vec<u8> = (0..8192 * 512usize)
        .map(|i| {
            if (i / 4096) % 3 == 0 {
                0
            } else {
                (i % 241) as u8 + 1
            }
        })
        .collect();
    let verity_a: Vec<u8> = (0..2048 * 512usize).map(|i| (i % 199) as u8).collect();
    put(&mut img, 204_800, &usr_a);
    put(&mut img, 212_992, &verity_a);
    put(&mut img, 215_040, &vec![0x5au8; 8192 * 512]);
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 131_072, &img)
        .partition("vda", "vda3", "254:3", 3, 204_800, 8192, &img)
        .partition("vda", "vda4", "254:4", 4, 212_992, 2048, &img)
        .partition("vda", "vda5", "254:5", 5, 215_040, 8192, &img)
        .file("/sys/block/vda/device/model", "")
        .file("/proc/self/mountinfo", "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw,errors=remount-ro\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0077\n")
        .file("/etc/fstab", "UUID=10111213-1415-1617-1819-1a1b1c1d1e1f / ext4 errors=remount-ro 0 1\nUUID=1234-ABCD /boot/efi vfat umask=0077 0 1\n")
        .file("/boot/efi/EFI/debian/grubx64.efi", vec![2u8; 400])
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &format!("/sys/firmware/efi/efivars/SecureBoot-{}", crate::efi::GLOBAL),
            crate::efi::real::unhex("06000000 00"),
        )
        .file("/var/lib/dpkg/status", "Package: grub-efi-amd64-bin\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.12-9\n")
        .file("/usr/sbin/update-initramfs", "");
    (t, usr_a, verity_a)
}

fn rawpart_plan(v: &Value, repo: bool) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a: Vec<String> = vec!["l.json".into()];
    if repo {
        a.extend(["--repo".into(), "/srv/bko-repo".into()]);
    }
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

/// dump: the DPS /usr partitions are raw, each with its exact size and
/// the SHA-256 of its bytes; A's two are backup sources at
/// /.bko-holt/rawpart/<PARTUUID>.img, B (`_empty`) only its GPT entry.
/// load: format leaves them alone, the main restore leaves their images
/// out, the restore stage writes A's (size and SHA-256 checked) and zeros
/// B; a raw partition of another size, or without a SHA-256, is refused.
#[test]
fn raw_gpt_partitions() {
    use crate::load::{Stage, commands::Cmd};
    let (t, usr_a, verity_a) = rawpart_tree();
    let v = run(&t, true, FakeRunner::default());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let parts = arr(&v, &["storage", "disks", "0", "partitions"]);
    let raw = |n: usize| {
        parts[n]
            .get("raw_partition")
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert!(raw(0).is_null() && raw(1).is_null());
    assert_eq!(
        s(&raw(2), &["image"]),
        format!("/.bko-holt/rawpart/{RAWPART_USR_A}.img")
    );
    assert_eq!(u(&raw(2), &["size_bytes"]), 8192 * 512);
    assert_eq!(s(&raw(2), &["sha256"]), crate::bytes::sha256_hex(&usr_a));
    assert_eq!(s(&raw(3), &["sha256"]), crate::bytes::sha256_hex(&verity_a));
    assert_eq!(raw(4).get("empty"), Some(&Value::Bool(true)));
    assert!(raw(4).get("image").is_some_and(Value::is_null));
    assert!(raw(4).get("sha256").is_some_and(Value::is_null));
    let srcs = arr(&v, &["storage", "backup_sources"]);
    let rs: Vec<&Value> = srcs
        .iter()
        .filter(|b| b.get("fstype").and_then(Value::as_str) == Some("raw"))
        .collect();
    assert_eq!(rs.len(), 2);
    assert!(rs.iter().all(|b| b.get("from").is_some_and(Value::is_null)));
    assert_eq!(
        s(rs[0], &["source"]),
        format!("/dev/disk/by-partuuid/{RAWPART_USR_A}")
    );
    // Redacted, the PARTUUID in the image path is the redacted one.
    let (red, _) = crate::redact::redact(&v);
    let ru = s(&red, &["storage", "disks", "0", "partitions", "2", "uuid"]);
    assert_eq!(
        s(
            &red,
            &[
                "storage",
                "disks",
                "0",
                "partitions",
                "2",
                "raw_partition",
                "image"
            ]
        ),
        format!("/.bko-holt/rawpart/{ru}.img")
    );

    let b = rawpart_plan(&v, true);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let fmt: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    for p in ["vdb3", "vdb4", "vdb5"] {
        assert!(!fmt.contains(&format!("/dev/{p}")), "{fmt}");
    }
    let rest: String = b
        .stage(Stage::Restore)
        .iter()
        .map(|c| c.shell() + "\n")
        .collect();
    assert!(rest.contains("!/.bko-holt/rawpart/**"), "{rest}");
    for (u, n, img) in [
        (RAWPART_USR_A, "vdb3", &usr_a),
        (RAWPART_VERITY_A, "vdb4", &verity_a),
    ] {
        assert!(
            rest.contains(&format!(
                "dump latest:/.bko-holt/rawpart/{u}.img; echo $? > {RUN_DIR}/raw-dump.status; }} | {} raw-write --size {} --sha256 {} --chunk 1048576 /dev/{n};",
                unflag_exe(),
                img.len(),
                crate::bytes::sha256_hex(img)
            )),
            "{rest}"
        );
    }
    assert!(
        rest.contains(&format!(
            "raw-write --size 0 --chunk 1048576 /dev/vdb5 < /dev/null"
        )),
        "{rest}"
    );
    // Without --repo, the note says what to do by hand.
    let b = rawpart_plan(&v, false);
    let rest: String = b.stage(Stage::Restore).iter().map(Cmd::shell).collect();
    assert!(
        rest.contains("the 3 raw partitions are written only by the restore stage"),
        "{rest}"
    );

    // Sizes are exact; a SHA-256 is needed.
    let mut edited = v.clone();
    edited
        .at_mut(&["storage", "disks", "0", "partitions", "2"])
        .unwrap()
        .put("size_bytes", 4096 * 512u64);
    edited
        .at_mut(&["storage", "disks", "0", "partitions", "3", "raw_partition"])
        .unwrap()
        .put("sha256", Value::Null);
    let b = rawpart_plan(&edited, true);
    assert!(
        b.problems
            .iter()
            .any(|p| p.contains("vda3 is a raw partition") && p.contains("its size is exact")),
        "{:?}",
        b.problems
    );
    assert!(
        b.problems
            .iter()
            .any(|p| p.contains("vda4 is a raw partition, but the dump has no SHA-256")),
        "{:?}",
        b.problems
    );
}

fn raw_of<'a>(v: &'a Value, n: &str) -> Option<&'a Value> {
    v.at(&["storage", "disks", "0", "partitions", n, "raw_partition"])
}

fn shells(b: &crate::load::commands::Built, st: crate::load::Stage) -> String {
    b.stage(st)
        .iter()
        .map(|c| c.shell() + "\n")
        .collect::<String>()
}

/// GN3's review: a /usr of the DPS type holding an ext4, mounted read-only
/// itself, isn't raw: it is a backup source of files, and load formats it
/// and mounts it, as it did before raw partitions.
#[test]
fn raw_gpt_partitions_not_a_plain_ext4_usr() {
    use crate::load::Stage;
    let (t, _, _) = rawpart_tree();
    let ext4 = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "usr");
    // Another filesystem than the root's, by its UUID.
    let mut ext4 = ext4;
    ext4[1024 + 0x68] ^= 0xff;
    t.file("/dev/vda3", {
        let mut b = ext4.clone();
        b.resize(8192 * 512, 0);
        b
    });
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        format!("{mi}28 26 254:3 / /usr ro,relatime shared:3 - ext4 /dev/vda3 ro\n"),
    );
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        format!("{fstab}PARTUUID={RAWPART_USR_A} /usr ext4 ro 0 2\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(
        s(
            &v,
            &[
                "storage",
                "disks",
                "0",
                "partitions",
                "2",
                "content",
                "type"
            ]
        ),
        "ext4"
    );
    assert!(raw_of(&v, "2").is_none(), "{:?}", raw_of(&v, "2"));
    assert!(raw_of(&v, "3").is_some());
    let src = |p: &str| {
        arr(&v, &["storage", "backup_sources"])
            .iter()
            .filter(|b| b.get("path").and_then(Value::as_str) == Some(p))
            .count()
    };
    assert_eq!(src("/usr"), 1);
    let b = rawpart_plan(&v, true);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let fmt = shells(&b, Stage::Format);
    assert!(
        fmt.lines()
            .any(|l| l.contains("mke2fs") && l.contains("-t ext4") && l.contains("/dev/vdb3")),
        "{fmt}"
    );
    let mount = shells(&b, Stage::Mount);
    assert!(mount.contains("/dev/vdb3 /mnt/bko-target/usr"), "{mount}");
    let rest = shells(&b, Stage::Restore);
    assert!(!rest.contains("/dev/vdb3"), "{rest}");
}

/// GN3's review: a raw partition mounted read-only itself (a filesystem
/// load can't make) comes back as its image: its mount is no layout mount
/// and no backup source, and load's mount stage leaves fstab's line alone,
/// the partition being empty till the restore stage.
#[test]
fn raw_gpt_partitions_mounted_ro_is_its_image_only() {
    use crate::load::Stage;
    let (t, usr_a, _) = rawpart_tree();
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        format!("{mi}28 26 254:3 / /usr ro,relatime shared:3 - erofs /dev/vda3 ro\n"),
    );
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        format!("{fstab}PARTUUID={RAWPART_USR_A} /usr erofs ro 0 0\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert!(raw_of(&v, "2").is_some());
    for k in ["mounts", "backup_sources"] {
        assert!(
            !arr(&v, &["storage", k]).iter().any(|m| {
                ["target", "path"]
                    .iter()
                    .any(|f| m.get(f).and_then(Value::as_str) == Some("/usr"))
            }),
            "{k}: {:?}",
            v.at(&["storage", k])
        );
    }
    let b = rawpart_plan(&v, true);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let mount = shells(&b, Stage::Mount);
    assert!(!mount.contains("/dev/vdb3"), "{mount}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("fstab's /usr is on vda3, a raw partition")),
        "{:?}",
        b.notes
    );
    let rest = shells(&b, Stage::Restore);
    assert!(
        rest.contains(&format!(
            "raw-write --size {} --sha256 {} --chunk 1048576 /dev/vdb3;",
            usr_a.len(),
            crate::bytes::sha256_hex(&usr_a)
        )),
        "{rest}"
    );
}

/// GN3's review: rawpart_problems refuses by what the table is made from
/// (`sectors`), a size that is in neither place, a SHA-256 that isn't one,
/// and an image that isn't the PARTUUID's; a raw partition assemble would
/// make a container on; not one of an unmapped ZFS volume.
#[test]
fn raw_gpt_partitions_refusals() {
    let (t, usr_a, _) = rawpart_tree();
    let v = run(&t, true, FakeRunner::default());
    let part = ["storage", "disks", "0", "partitions", "2"];
    let raw = ["storage", "disks", "0", "partitions", "2", "raw_partition"];
    let with = |f: &dyn Fn(&mut Value)| {
        let mut e = v.clone();
        f(&mut e);
        rawpart_plan(&e, true).problems
    };
    let put = |path: &[&str], k: &str, x: Value| {
        let (path, k) = (path.to_vec(), k.to_string());
        with(&move |e: &mut Value| e.at_mut(&path).unwrap().put(&k, x.clone()))
    };
    let has = |ps: &[String], w: &str| {
        ps.iter()
            .any(|p| p.contains("vda3 is a raw partition") && p.contains(w))
    };
    assert!(with(&|_| {}).is_empty());
    // The plan of a redacted dump has no problem of its own.
    let (red, _) = crate::redact::redact(&v);
    assert!(rawpart_plan(&red, true).problems.is_empty());
    for n in [4096u64, 16384] {
        let ps = put(&part, "sectors", Value::from(n));
        assert!(has(&ps, "its size is exact"), "{n}: {ps:?}");
    }
    let ps = with(&|e: &mut Value| {
        for path in [&part[..], &raw[..]] {
            e.at_mut(path).unwrap().put("size_bytes", Value::Null);
        }
    });
    assert!(has(&ps, "its size is exact"), "{ps:?}");
    let sha = crate::bytes::sha256_hex(&usr_a);
    for bad in ["", &sha[..63], "nothex"] {
        let ps = put(&raw, "sha256", Value::from(bad));
        assert!(has(&ps, "SHA-256"), "{bad:?}: {ps:?}");
    }
    let ps = put(&raw, "sha256", Value::from(sha.to_ascii_uppercase()));
    assert!(ps.is_empty(), "{ps:?}");
    for bad in [
        Value::Null,
        Value::from("/etc/shadow"),
        Value::from(format!("/.bko-holt/rawpart/{RAWPART_VERITY_A}.img")),
    ] {
        let ps = put(&raw, "image", bad.clone());
        assert!(has(&ps, "its image"), "{bad:?}: {ps:?}");
    }
    let content = crate::json::parse(r#"{"type": "crypto_LUKS"}"#).unwrap();
    let ps = put(&part, "content", content);
    assert!(has(&ps, "it holds crypto_LUKS"), "{ps:?}");
    // An older dump's raw partition on a ZFS volume, which load makes no
    // table on: nothing to write, no problem.
    let zvol = crate::json::parse(&format!(
        r#"{{"name": "zd0", "kind": "disk", "links": ["/dev/zvol/tank/vm"], "size_bytes": 1048576, "logical_sector_size": 512, "partition_table": {{"type": "gpt"}}, "partitions": [{{"name": "zd0p3", "number": 3, "start_lba": 64, "sectors": 8, "size_bytes": 4096, "type": "{}", "uuid": "a5a50009-0000-4000-8000-000000000009", "content": null, "raw_partition": {{"image": "/.bko-holt/rawpart/a5a50009-0000-4000-8000-000000000009.img", "why": "w", "empty": false, "size_bytes": 4096, "sha256": "{sha}"}}}}]}}"#,
        crate::rawpart::DPS_USR_TYPES[0]
    ))
    .unwrap();
    let mut e = v.clone();
    e.at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .push(zvol);
    let b = rawpart_plan(&e, true);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let rest = shells(&b, crate::load::Stage::Restore);
    assert!(!rest.contains("a5a50009"), "{rest}");
}

/// GN3's review: neither /.bko-holt nor /.bko-holt/rawpart, the backup
/// tool's staging, is restored into the tree, and the glob file says what
/// it leaves out.
#[test]
fn raw_gpt_partitions_leave_no_staging_directory() {
    let (t, _, _) = rawpart_tree();
    let v = run(&t, true, FakeRunner::default());
    let b = rawpart_plan(&v, true);
    let globs = b.stage(crate::load::Stage::Restore).iter().find(|c| {
        c.write
            .as_deref()
            .is_some_and(|w| w.ends_with("restore.globs"))
    });
    let cmd = globs.expect("the glob file");
    let text = cmd.stdin.as_deref().unwrap_or("");
    for g in [
        "!/.bko-holt",
        "!/.bko-holt/rawpart",
        "!/.bko-holt/rawpart/**",
    ] {
        assert!(text.lines().any(|l| l == g), "{g}: {text}");
    }
    let why = cmd.why.as_deref().unwrap_or("");
    assert!(
        why.contains("the raw partitions' images, written to their partitions")
            && !why.contains("LV"),
        "{why}"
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
