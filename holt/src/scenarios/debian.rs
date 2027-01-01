//! Debian 13 machines (the debian13 test guests and their kin): BIOS btrfs,
//! UEFI shim, LUKS on LVM, md RAID1, whole-disk filesystems, unreadable devices.

use super::{
    MIB, RAID, arr, bios_btrfs, bios_btrfs_runner, luks_lvm_tree, put, run, run_tz, s, set_in, u,
    uefi_shim,
};
use crate::json::Value;
use crate::parttable::BIOS_BOOT;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, ext, lvm, md, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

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
        topo.contains("dm-0 (dm, 15 GiB, sda3_crypt) LVM2_member"),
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
    // The group's metadata text at the dump's seqno (load writes the file
    // vgcfgrestore reads at a lower one, `restore_seqno`), read back as
    // dump reads it.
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

/// Cinqcent-style md RAID1 over two disks' partitions, ext4 on md0.
pub(super) fn md_raid1_tree() -> Tree {
    md_raid1_tree_as("md0", "0")
}

/// `md_raid1_tree` with its array KNAME to the kernel, NAME to mdadm.
pub(super) fn md_raid1_tree_as(kname: &str, name: &str) -> Tree {
    let sysfs = |f: &str| format!("/sys/block/{kname}/{f}");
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
            &format!("cinqcent:{name}"),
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
        .file(&format!("/sys/block/sda/sda2/holders/{kname}"), "")
        .disk("sdb", "8:16", &b, 512)
        .partition("sdb", "sdb1", "8:17", 1, 34, 2014, &b)
        .partition("sdb", "sdb2", "8:18", 2, 2048, 30687, &b)
        .file(&format!("/sys/block/sdb/sdb2/holders/{kname}"), "")
        .disk(kname, "9:0", &array, 512)
        .file(&sysfs("slaves/sda2"), "")
        .file(&sysfs("slaves/sdb2"), "")
        .file(&sysfs("md/level"), "raid1\n")
        .file(&sysfs("md/raid_disks"), "2\n")
        .file(&sysfs("md/metadata_version"), "1.2\n")
        .file(&sysfs("md/array_state"), "clean\n")
        .file(&sysfs("md/degraded"), "0\n")
        .file(&sysfs("md/dev-sda2/slot"), "0\n")
        .file(&sysfs("md/dev-sda2/state"), "in_sync\n")
        .file(&sysfs("md/dev-sdb2/slot"), "1\n")
        .file(&sysfs("md/dev-sdb2/state"), "in_sync\n")
        .file("/run/udev/data/b9:0", format!("S:md/{name}\nE:MD_UUID=30313233:34353637:38393a3b:3c3d3e3f\nE:MD_NAME=cinqcent:{name}\nE:MD_DEVNAME={name}\n"))
        .file("/etc/mdadm/mdadm.conf", format!("HOMEHOST <system>\nARRAY /dev/md/{name} metadata=1.2 UUID=30313233:34353637:38393a3b:3c3d3e3f name=cinqcent:{name}\n"));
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

/// A disk with a filesystem straight on it (no table), a loop device, a
/// zram swap device and an empty CD drive.
pub(super) fn misc_tree() -> Tree {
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
