//! Two disks with one WWN: one disk by two paths with no multipath map over
//! them, a copy, or two that were given one.  Nothing tells these apart for
//! sure, so the dump has them all, and says so (`report::warn_one_wwn`).

use super::{arr, luks_lvm_tree, run, s, warning_texts, without_sizes};
use crate::json::Value;
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

/// udev's records of sda and its partitions in `luks_lvm_tree`, as of a SAS
/// disk.
const UDEV: [&str; 4] = [
    "E:ID_BUS=scsi\nE:ID_SCSI_SERIAL=QM00001\nE:ID_SERIAL=35000c500a1b2c3d4\nE:ID_SERIAL_SHORT=5000c500a1b2c3d4\nE:ID_PART_TABLE_TYPE=gpt\n",
    "E:ID_FS_TYPE=vfat\nE:ID_FS_UUID=0000-0001\nE:ID_PART_ENTRY_UUID=aaaaaaaa-0000-0000-0000-000000000001\n",
    "E:ID_FS_TYPE=ext4\nE:ID_FS_UUID=B1\nE:ID_PART_ENTRY_UUID=aaaaaaaa-0000-0000-0000-000000000002\n",
    "E:ID_FS_TYPE=crypto_LUKS\nE:ID_FS_UUID=6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a\nE:ID_PART_ENTRY_UUID=aaaaaaaa-0000-0000-0000-000000000003\n",
];

/// `luks_lvm_tree`, its disk with a WWN.
fn one_path() -> Tree {
    let t = luks_lvm_tree();
    t.file("/sys/block/sda/device/wwid", "naa.5000c500a1b2c3d4\n");
    for (i, text) in UDEV.iter().enumerate() {
        t.file(&format!("/run/udev/data/b8:{i}"), text);
    }
    t
}

/// `one_path`'s disk again, as sdb.
fn two_paths() -> Tree {
    let t = one_path();
    let img = std::fs::read(t.p("/dev/sda")).unwrap();
    t.disk("sdb", "8:16", &img, 512)
        .partition("sdb", "sdb1", "8:17", 1, 2048, 32768, &img)
        .partition("sdb", "sdb2", "8:18", 2, 34816, 16384, &img)
        .partition("sdb", "sdb3", "8:19", 3, 51200, 79839, &img)
        .file("/sys/block/sdb/device/wwid", "naa.5000c500a1b2c3d4\n");
    for (i, text) in UDEV.iter().enumerate() {
        t.file(&format!("/run/udev/data/b8:{}", 16 + i), text);
    }
    t
}

/// T's device NAME with the byte at AT changed.
fn change(t: &Tree, name: &str, at: usize) {
    let p = t.p(&format!("/dev/{name}"));
    let mut b = std::fs::read(&p).unwrap();
    b[at] ^= 0x55;
    std::fs::write(p, b).unwrap();
}

fn dump(t: &Tree) -> Value {
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    without_sizes(crate::report::build(&sys, None, "2026-12-22T00:00:00Z"))
}

fn disks(v: &Value) -> Vec<&str> {
    arr(v, &["storage", "disks"])
        .iter()
        .map(|d| s(d, &["name"]))
        .collect()
}

/// V's warnings of disks with one WWN.
fn warned(v: &Value) -> Vec<String> {
    let mut w = warning_texts(v);
    w.retain(|w| w.contains(" have one WWN ("));
    w
}

/// All that a dump of the machine with one path has, and the other path's
/// disk whole beside it.
#[test]
fn a_disk_by_two_paths_is_there_twice_and_said() {
    let (one, two) = (
        run(&one_path(), true, FakeRunner::default()),
        run(&two_paths(), true, FakeRunner::default()),
    );
    assert_eq!(disks(&two), ["sda", "sdb"]);
    assert_eq!(
        arr(&two, &["storage", "disks"])[0].pretty(),
        arr(&one, &["storage", "disks"])[0].pretty()
    );
    let parts = |v: &Value, d: &str| arr(v, &["storage", "disks", d, "partitions"]).len();
    assert_eq!(parts(&two, "1"), parts(&two, "0"));
    let said = "sda and sdb have one WWN (naa.5000c500a1b2c3d4): they may be one disk by two paths, or one is a copy of the other (`cmp /dev/sda /dev/sdb` tells, while neither is in use: a difference means a copy). Each is in this dump, and a restore asks for a target for each; if they are one disk, shut the machine down, disconnect one path and dump again";
    assert_eq!(warned(&two), [said]);
    let mut rest = warning_texts(&two);
    rest.retain(|w| !w.contains(" have one WWN ("));
    // (The other path's /boot, which nothing mounts.)
    rest.retain(|w| !w.starts_with("sdb2 holds ext4 \"boot\" that nothing had mounted"));
    assert_eq!(rest, warning_texts(&one));
}

/// Whatever two disks have in common, both are dumped; those with one WWN
/// are named, with nothing said of which to take away: it may be in use.
#[test]
fn two_disks_alike_stay_two() {
    let udev0 = |from: &str, to: &str| UDEV[0].replace(from, to);
    let udev3 = |more: &str| format!("{}{more}", UDEV[3]);
    let wwn = |t: &Tree, w: &str| {
        for d in ["sda", "sdb"] {
            t.file(&format!("/sys/block/{d}/device/wwid"), format!("{w}\n"));
        }
    };
    let both = |t: &Tree, text: &str| {
        t.file("/run/udev/data/b8:0", text)
            .file("/run/udev/data/b8:16", text);
    };
    let page = |t: &Tree, d: &str, serial: &str| {
        let mut b = vec![0, 0x80, 0, u8::try_from(serial.len()).unwrap()];
        b.extend(serial.bytes());
        t.file(&format!("/sys/block/{d}/device/vpd_pg80"), b);
    };
    let end = 131_072 * 512;
    type Change<'a> = &'a dyn Fn(&Tree);
    let cases: [(&str, bool, Change<'_>); 33] = [
        ("another WWN", false, &|t| {
            t.file("/sys/block/sdb/device/wwid", "naa.5000c500a1b2c3d5\n");
        }),
        ("no WWN", false, &|t| wwn(t, "t10.ATA QEMU")),
        ("a WWN of zeros", false, &|t| wwn(t, "naa.0000000000000000")),
        ("a maker's WWN of zeros", false, &|t| {
            wwn(t, "naa.5000000000000000")
        }),
        ("an EUI of zeros", false, &|t| {
            wwn(t, "eui.0000000000000000")
        }),
        ("a known default", false, &|t| {
            wwn(t, "eui.0100000000000000")
        }),
        ("a WWN given locally", false, &|t| {
            wwn(t, "naa.3000c500a1b2c3d4")
        }),
        ("another unit serial number", true, &|t| {
            t.file(
                "/run/udev/data/b8:16",
                udev0("SERIAL=QM00001", "SERIAL=QM00002"),
            );
        }),
        ("another serial number", true, &|t| {
            t.file(
                "/run/udev/data/b8:16",
                udev0("SHORT=5000c500a1b2c3d4", "SHORT=QM00002"),
            );
        }),
        ("another serial number, by the disk", true, &|t| {
            page(t, "sda", "QM00001");
            page(t, "sdb", "QM00002");
        }),
        ("no unit serial number", true, &|t| {
            both(t, &udev0("E:ID_SCSI_SERIAL=QM00001\n", ""));
        }),
        ("a unit serial number of one", true, &|t| {
            t.file(
                "/run/udev/data/b8:16",
                udev0("E:ID_SCSI_SERIAL=QM00001\n", ""),
            );
        }),
        ("the WWN as the unit serial number", true, &|t| {
            both(t, &udev0("SERIAL=QM00001", "SERIAL=5000C500A1B2C3D4"));
        }),
        ("a unit serial number of zeros", true, &|t| {
            both(t, &udev0("SERIAL=QM00001", "SERIAL=00000000"));
        }),
        ("one USB bridge", true, &|t| {
            both(t, &udev0("ID_BUS=scsi", "ID_BUS=usb"));
        }),
        ("one USB bridge, its disks ATA", true, &|t| {
            both(
                t,
                &udev0("ID_BUS=scsi", "ID_BUS=ata\nE:ID_USB_DRIVER=usb-storage"),
            );
        }),
        ("another size", true, &|t| {
            t.file("/sys/block/sdb/size", "131080\n");
        }),
        ("another sector size", true, &|t| {
            t.file("/sys/block/sdb/queue/logical_block_size", "4096\n");
        }),
        ("another UUID", true, &|t| {
            t.file("/run/udev/data/b8:18", UDEV[2].replace("B1", "B2"));
        }),
        ("a pool's other member", true, &|t| {
            t.file("/run/udev/data/b8:3", udev3("E:ID_FS_UUID_SUB=a\n"))
                .file("/run/udev/data/b8:19", udev3("E:ID_FS_UUID_SUB=b\n"));
        }),
        ("no udev", true, &|t| {
            for n in [0, 16] {
                std::fs::remove_file(t.p(&format!("/run/udev/data/b8:{n}"))).unwrap();
            }
        }),
        ("another first MiB", true, &|t| change(t, "sdb", 300)),
        ("another last MiB", true, &|t| change(t, "sdb", end - 1)),
        ("another filesystem", true, &|t| {
            change(t, "sdb2", 1024 + 48)
        }),
        ("another end of a partition", true, &|t| {
            change(t, "sdb2", 16384 * 512 - 1)
        }),
        ("another second LUKS header", true, &|t| {
            change(t, "sdb3", 4 << 20)
        }),
        ("one that can't be read", true, &|t| {
            std::fs::remove_file(t.p("/dev/sdb3")).unwrap();
        }),
        ("one that is cut short", true, &|t| {
            std::fs::write(t.p("/dev/sdb3"), [1u8; 4096]).unwrap();
        }),
        ("held by one device", true, &|t| {
            t.file("/sys/block/sdb/sdb3/holders/dm-0", "")
                .file("/sys/block/dm-0/slaves/sdb3", "");
        }),
        ("each with a dm-crypt of its own", true, &|t| {
            t.disk("dm-7", "253:7", &[0u8; 4096], 512)
                .file("/sys/block/dm-7/dm/uuid", "CRYPT-PLAIN-b\n")
                .file("/sys/block/dm-7/dm/name", "b\n")
                .file("/sys/block/sdb/sdb3/holders/dm-7", "")
                .file("/sys/block/dm-7/slaves/sdb3", "");
        }),
        ("a swap on the other", true, &|t| {
            t.file(
                "/proc/swaps",
                "Filename\tType\tSize\tUsed\tPriority\n/dev/sdb2\tpartition\t4\t0\t-2\n",
            );
        }),
        ("a btrfs's second device on the other", true, &|t| {
            t.file("/sys/fs/btrfs/f5/devices/sdb2", "");
        }),
        ("a multipath map", false, &|t| {
            t.disk("dm-7", "253:7", &[0u8; 4096], 512)
                .file("/sys/block/dm-7/dm/uuid", "mpath-35000c500a1b2c3d4\n")
                .file("/sys/block/sdb/holders/dm-7", "")
                .file("/sys/block/dm-7/slaves/sdb", "");
        }),
    ];
    for (what, one_wwn, change) in cases {
        let t = two_paths();
        change(&t);
        let v = dump(&t);
        assert_eq!(disks(&v), ["sda", "sdb"], "{what}");
        let said = warned(&v);
        assert_eq!(said.len(), usize::from(one_wwn), "{what}: {said:?}");
        for w in said {
            assert!(
                w.contains("shut the machine down, disconnect one path"),
                "{what}: {w}"
            );
            assert!(
                !w.contains("delete") && !w.contains("unplug"),
                "{what}: {w}"
            );
        }
    }
}

/// Two disks with nothing the dump knows on them, or nothing at all.
#[test]
fn two_disks_with_nothing_known_on_them_stay_two() {
    let mut some = vec![0u8; 4 << 20];
    some[100..104].copy_from_slice(b"data");
    let mut other = some.clone();
    other[100] = b'x';
    for (a, b) in [
        (vec![0u8; 4 << 20], vec![0u8; 4 << 20]),
        (some.clone(), other),
        (some.clone(), some),
    ] {
        let t = one_path();
        t.disk("sdb", "8:16", &a, 512).disk("sdc", "8:32", &b, 512);
        for d in ["sdb", "sdc"] {
            t.file(
                &format!("/sys/block/{d}/device/wwid"),
                "naa.5000c500a1b2c3d5\n",
            );
        }
        let v = dump(&t);
        assert_eq!(disks(&v), ["sda", "sdb", "sdc"]);
        assert_eq!(warned(&v).len(), 1);
    }
}

/// A copy of the system's disk mounted beside it, changed or not, keeps its
/// mount.
#[test]
fn a_mounted_copy_keeps_its_mount() {
    for changed in [true, false] {
        let t = two_paths();
        if changed {
            change(&t, "sdb2", 1024 + 48);
        }
        t.file("/proc/self/mountinfo", "26 1 253:1 / / rw,relatime - ext4 /dev/mapper/vg0-root rw\n27 26 8:2 / /boot rw - ext4 /dev/sda2 rw\n28 27 8:1 / /boot/efi rw - vfat /dev/sda1 rw\n29 26 8:18 / /mnt/copy rw - ext4 /dev/sdb2 rw\n");
        let v = dump(&t);
        assert_eq!(disks(&v), ["sda", "sdb"]);
        let copy = arr(&v, &["storage", "mounts"])
            .iter()
            .find(|m| m.get_str("target") == Some("/mnt/copy"))
            .unwrap();
        assert_eq!(copy.get_str("device"), Some("sdb2"));
        assert_eq!(warned(&v).len(), 1);
    }
}

/// NVMe's `wwid` is the namespace's own, not its device's.  `cmp` is for two.
#[test]
fn three_nvme_paths_are_said_once() {
    let t = one_path();
    for i in 0..3 {
        let d = format!("nvme{i}n1");
        t.disk(&d, &format!("259:{i}"), &[0u8; 4096], 512)
            .file(&format!("/sys/block/{d}/wwid"), "eui.0025384361a08d76\n");
    }
    let w = warned(&dump(&t));
    assert_eq!(w.len(), 1);
    assert!(
        w[0].starts_with("nvme0n1 and nvme1n1 and nvme2n1 have one") && !w[0].contains("cmp"),
        "{w:?}"
    );
}

/// `--only-disk` with one of them: the other is named, as it may be a copy.
#[test]
fn a_left_out_disk_with_the_same_wwn_is_named() {
    let of = |t: &Tree, only: &[&str]| {
        let only: Vec<String> = only.iter().map(ToString::to_string).collect();
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let luks = crate::luksheader::Options::default();
        let v = crate::report::build_with(&sys, None, "2026-12-22T00:00:00Z", &only, &[], &luks).unwrap();
        let mut w = warning_texts(&v);
        w.retain(|w| w.contains("WWN"));
        w
    };
    let t = two_paths();
    assert_eq!(
        of(&t, &["sda"]),
        [
            "sdb, left out of this dump, has the WWN of sda: if it is that disk by another path, nothing is missing; if it is a copy, what was changed on it isn't in the backup"
        ]
    );
    t.file("/sys/block/sdb/device/wwid", "naa.5000c500a1b2c3d5\n");
    assert_eq!(of(&t, &["sda"]), [""; 0]);
}

/// NVMe multipath, on by default: the kernel's own path nvme0c0n1 is hidden
/// (no /dev node, no I/O of its own), so it is neither a second path to
/// disconnect, nor a disk left out, nor one that can't be read.
#[test]
fn a_hidden_nvme_path_is_no_other_disk() {
    let t = one_path();
    for (d, no) in [("nvme0c0n1", "259:0"), ("nvme0n1", "259:1")] {
        t.disk(d, no, &[0u8; 4096], 512)
            .file(&format!("/sys/block/{d}/wwid"), "eui.0025384361a08d76\n");
    }
    t.file("/sys/block/nvme0n1/hidden", "0\n")
        .file("/sys/block/nvme0c0n1/hidden", "1\n");
    std::fs::remove_file(t.p("/dev/nvme0c0n1")).unwrap();
    for only in [&[][..], &["nvme0n1".to_string()]] {
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let luks = crate::luksheader::Options::default();
        let v = crate::report::build_with(&sys, None, "2026-12-22T00:00:00Z", only, &[], &luks).unwrap();
        let mut w = warning_texts(&v);
        w.retain(|w| w.contains("nvme0"));
        assert_eq!(w, [""; 0], "{only:?}");
        // Listed as before.
        let disks = arr(&v, &["storage", "disks"]);
        let listed = disks.iter().any(|d| s(d, &["name"]) == "nvme0c0n1");
        assert_eq!(listed, only.is_empty());
    }
}
