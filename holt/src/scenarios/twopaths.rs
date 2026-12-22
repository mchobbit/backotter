//! One disk the kernel has by two paths, with no multipath map over them
//! (`crate::onedisk`): the dump has it once.

use super::{arr, luks_lvm_tree, plan_text, run, s, warning_texts};
use crate::json::Value;
use crate::load::commands::{self, Built};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{Parsed, Stage};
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

/// What sda3 holds in `two_paths` (the LUKS mapping), held by sdb3; the
/// mount table TABLE.
fn by_sdb3(table: &str) -> Tree {
    let t = two_paths();
    std::fs::remove_file(t.p("/sys/block/sda/sda3/holders/dm-0")).unwrap();
    std::fs::remove_file(t.p("/sys/block/dm-0/slaves/sda3")).unwrap();
    t.file("/sys/block/sdb/sdb3/holders/dm-0", "")
        .file("/sys/block/dm-0/slaves/sdb3", "")
        .file("/proc/self/mountinfo", format!("{ROOT}{table}"));
    t
}

const ROOT: &str = "26 1 253:1 / / rw,relatime - ext4 /dev/mapper/vg0-root rw\n";

/// `two_paths`, the system using sdb.
fn by_sdb() -> Tree {
    by_sdb3(
        "27 26 8:18 / /boot rw - ext4 /dev/sdb2 rw\n28 27 8:17 / /boot/efi rw - vfat /dev/sdb1 rw\n",
    )
}

/// T's device NAME with the byte at AT changed.
fn change(t: &Tree, name: &str, at: usize) {
    let p = t.p(&format!("/dev/{name}"));
    let mut b = std::fs::read(&p).unwrap();
    b[at] ^= 0x55;
    std::fs::write(p, b).unwrap();
}

/// The warning of two disks of one WWN that V's dump has, if any.
fn unproven(v: &Value) -> Vec<String> {
    let mut w = warning_texts(v);
    w.retain(|w| w.contains("aren't shown to be one disk"));
    w
}

fn dump(t: &Tree) -> Value {
    run(t, true, FakeRunner::default())
}

fn disks(v: &Value) -> Vec<&str> {
    arr(v, &["storage", "disks"])
        .iter()
        .map(|d| s(d, &["name"]))
        .collect()
}

fn planned(v: &Value, pairs: &[(&str, &str)]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let pairs = pairs
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs,
            ..Mapping::default()
        },
    )
}

/// V's storage, but for each mount's `usage`-like numbers, which are the
/// test host's own and move.
fn storage(v: &Value) -> Vec<(String, String)> {
    let mounts: Vec<String> = arr(v, &["storage", "mounts"])
        .iter()
        .map(|m| {
            format!(
                "{:?}",
                ["target", "source", "devno", "device"].map(|k| m.get_str(k))
            )
        })
        .collect();
    v.get("storage")
        .and_then(Value::as_object)
        .unwrap()
        .iter()
        .filter(|(k, _)| k != "mounts")
        .map(|(k, x)| (k.clone(), x.pretty()))
        .chain([("mounts".to_string(), mounts.join("\n"))])
        .collect()
}

/// The disk once, by the path the system uses, and all that is on it; the
/// other path is named in one warning.  Load asks for one target, and plans
/// what it plans for the machine with one path.
#[test]
fn a_disk_by_two_paths_is_dumped_once_and_planned_onto_one_target() {
    let (one, two) = (dump(&one_path()), dump(&two_paths()));
    assert_eq!(disks(&two), ["sda"]);
    assert_eq!(storage(&two), storage(&one));
    let mut warned = warning_texts(&two);
    let said = "sdb is sda by another path (the same disk): this dump has it once, as sda";
    assert_eq!(
        warned.iter().filter(|w| *w == said).count(),
        1,
        "{warned:?}"
    );
    warned.retain(|w| w != said);
    assert_eq!(warned, warning_texts(&one));
    let to = [("sda", "sdx")];
    let (a, b) = (planned(&one, &to), planned(&two, &to));
    assert!(
        b.stage(Stage::Partition)
            .iter()
            .any(|c| c.argv.iter().any(|a| a == "/dev/sdx"))
    );
    assert_eq!(plan_text(&b), plan_text(&a));
    assert_eq!(b.problems, a.problems);

    // The system uses the second.
    let v = dump(&by_sdb());
    assert_eq!(disks(&v), ["sdb"]);
    let (text, one_text) = (storage(&v), storage(&one));
    let by_sdb = |t: &str| {
        t.replace("sda3_crypt", "\u{1}")
            .replace("sda", "sdb")
            .replace("8:0\"", "8:16\"")
            .replace("8:1\"", "8:17\"")
            .replace("8:2\"", "8:18\"")
            .replace("8:3\"", "8:19\"")
            .replace("\u{1}", "sda3_crypt")
    };
    for ((k, got), (_, want)) in text.iter().zip(&one_text) {
        assert_eq!(*got, by_sdb(want), "{k}");
    }
    let b = planned(&v, &[("sdb", "sdx")]);
    assert_eq!(b.problems, a.problems);
    let own = |b: &Built| b.stage(Stage::Assemble).len() + b.stage(Stage::Mount).len();
    assert_eq!(own(&b), own(&a));
}

/// Two disks, or two that can't be told to be one, stay two; where they have
/// one WWN, that is said, and why.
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
    const SERIAL: &str = "their serial numbers differ";
    const OWN: &str = "they give no serial number of their own";
    const USB: &str = "a USB bridge may give";
    const BYTES: &str = "the bytes on them differ";
    const USED: &str = "both are in use";
    const HOLD: &str = "they don't hold the same";
    let end = 131_072 * 512;
    type Change<'a> = &'a dyn Fn(&Tree);
    let cases: [(&str, &str, Change<'_>); 33] = [
        ("another WWN", "", &|t| {
            t.file("/sys/block/sdb/device/wwid", "naa.5000c500a1b2c3d5\n");
        }),
        ("no WWN", "", &|t| wwn(t, "t10.ATA QEMU")),
        ("a WWN of zeros", "", &|t| wwn(t, "naa.0000000000000000")),
        ("a maker's WWN of zeros", "", &|t| {
            wwn(t, "naa.5000000000000000")
        }),
        ("an EUI of zeros", "", &|t| wwn(t, "eui.0000000000000000")),
        ("a known default", "", &|t| wwn(t, "eui.0100000000000000")),
        ("a WWN given locally", "", &|t| {
            wwn(t, "naa.3000c500a1b2c3d4")
        }),
        ("another unit serial number", SERIAL, &|t| {
            t.file(
                "/run/udev/data/b8:16",
                udev0("SERIAL=QM00001", "SERIAL=QM00002"),
            );
        }),
        ("another serial number", SERIAL, &|t| {
            t.file(
                "/run/udev/data/b8:16",
                udev0("SHORT=5000c500a1b2c3d4", "SHORT=QM00002"),
            );
        }),
        ("another serial number, by the disk", SERIAL, &|t| {
            page(t, "sda", "QM00001");
            page(t, "sdb", "QM00002");
        }),
        ("no unit serial number", OWN, &|t| {
            both(t, &udev0("E:ID_SCSI_SERIAL=QM00001\n", ""));
        }),
        ("a unit serial number of one", OWN, &|t| {
            t.file(
                "/run/udev/data/b8:16",
                udev0("E:ID_SCSI_SERIAL=QM00001\n", ""),
            );
        }),
        ("the WWN as the unit serial number", OWN, &|t| {
            both(t, &udev0("SERIAL=QM00001", "SERIAL=5000C500A1B2C3D4"));
        }),
        ("a unit serial number of zeros", OWN, &|t| {
            both(t, &udev0("SERIAL=QM00001", "SERIAL=00000000"));
        }),
        ("one USB bridge", USB, &|t| {
            both(t, &udev0("ID_BUS=scsi", "ID_BUS=usb"));
        }),
        ("one USB bridge, its disks ATA", USB, &|t| {
            both(
                t,
                &udev0("ID_BUS=scsi", "ID_BUS=ata\nE:ID_USB_DRIVER=usb-storage"),
            );
        }),
        ("another size", "their sizes differ", &|t| {
            t.file("/sys/block/sdb/size", "131080\n");
        }),
        ("another sector size", "their sector sizes differ", &|t| {
            t.file("/sys/block/sdb/queue/logical_block_size", "4096\n");
        }),
        ("another UUID", HOLD, &|t| {
            t.file("/run/udev/data/b8:18", UDEV[2].replace("B1", "B2"));
        }),
        ("a pool's other member", HOLD, &|t| {
            t.file("/run/udev/data/b8:3", udev3("E:ID_FS_UUID_SUB=a\n"))
                .file("/run/udev/data/b8:19", udev3("E:ID_FS_UUID_SUB=b\n"));
        }),
        ("no udev", OWN, &|t| {
            for n in [0, 16] {
                std::fs::remove_file(t.p(&format!("/run/udev/data/b8:{n}"))).unwrap();
            }
        }),
        ("another first MiB", BYTES, &|t| change(t, "sdb", 300)),
        ("another last MiB", BYTES, &|t| change(t, "sdb", end - 1)),
        ("another filesystem", BYTES, &|t| {
            change(t, "sdb2", 1024 + 48)
        }),
        ("another end of a partition", BYTES, &|t| {
            change(t, "sdb2", 16384 * 512 - 1)
        }),
        ("another second LUKS header", BYTES, &|t| {
            change(t, "sdb3", 4 << 20)
        }),
        ("one that can't be read", "can't be read", &|t| {
            std::fs::remove_file(t.p("/dev/sdb3")).unwrap();
        }),
        ("one that is cut short", "their sizes differ", &|t| {
            std::fs::write(t.p("/dev/sdb3"), [1u8; 4096]).unwrap();
        }),
        (
            "held by one device",
            "one device is on the same part of both",
            &|t| {
                t.file("/sys/block/sdb/sdb3/holders/dm-0", "")
                    .file("/sys/block/dm-0/slaves/sdb3", "");
            },
        ),
        ("each with a dm-crypt of its own", USED, &|t| {
            t.disk("dm-7", "253:7", &[0u8; 4096], 512)
                .file("/sys/block/dm-7/dm/uuid", "CRYPT-PLAIN-b\n")
                .file("/sys/block/dm-7/dm/name", "b\n")
                .file("/sys/block/sdb/sdb3/holders/dm-7", "")
                .file("/sys/block/dm-7/slaves/sdb3", "");
        }),
        ("a swap on the other", USED, &|t| {
            t.file(
                "/proc/swaps",
                "Filename\tType\tSize\tUsed\tPriority\n/dev/sdb2\tpartition\t4\t0\t-2\n",
            );
        }),
        ("a btrfs's second device on the other", USED, &|t| {
            t.file("/sys/fs/btrfs/f5/devices/sdb2", "");
        }),
        ("a multipath map", "", &|t| {
            t.disk("dm-7", "253:7", &[0u8; 4096], 512)
                .file("/sys/block/dm-7/dm/uuid", "mpath-35000c500a1b2c3d4\n")
                .file("/sys/block/sdb/holders/dm-7", "")
                .file("/sys/block/dm-7/slaves/sdb", "");
        }),
    ];
    let look = |t: &Tree, root: bool| {
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), root);
        let (devs, unproven) = crate::onedisk::look(&sys, crate::blockdev::scan(&sys));
        let disks = devs.iter().filter(|d| d.name.len() == 3).count();
        (disks, unproven)
    };
    for (what, why, change) in cases {
        let t = two_paths();
        change(&t);
        let (disks, said) = look(&t, true);
        assert_eq!(disks, 2, "{what}");
        assert_eq!(said.len(), usize::from(!why.is_empty()), "{what}");
        for u in said {
            assert_eq!(u.disks, ["sda", "sdb"], "{what}");
            assert!(u.why.contains(why), "{what}: {}", u.why);
        }
    }
    // A dump that isn't root's can't read them.
    let (disks, said) = look(&two_paths(), false);
    assert_eq!(disks, 2);
    assert!(said[0].why.contains("can't be read"));
}

/// Two disks with nothing the dump knows on them, or nothing at all, under
/// one WWN and one serial number.
#[test]
fn two_disks_with_nothing_known_on_them_stay_two() {
    let mut some = vec![0u8; 4 << 20];
    some[100..104].copy_from_slice(b"data");
    let mut other = some.clone();
    other[100] = b'x';
    for (a, b, n) in [
        (vec![0u8; 4 << 20], vec![0u8; 4 << 20], 3),
        (vec![0xff; 4 << 20], vec![0xff; 4 << 20], 3),
        (some.clone(), other, 3),
        (some.clone(), some, 2),
    ] {
        let t = one_path();
        t.disk("sdb", "8:16", &a, 512).disk("sdc", "8:32", &b, 512);
        for (d, no) in [("sdb", 16), ("sdc", 32)] {
            t.file(
                &format!("/sys/block/{d}/device/wwid"),
                "naa.5000c500a1b2c3d5\n",
            )
            .file(
                &format!("/run/udev/data/b8:{no}"),
                "E:ID_BUS=scsi\nE:ID_SCSI_SERIAL=QM00002\n",
            );
        }
        let v = dump(&t);
        assert_eq!(disks(&v).len(), n);
        assert_eq!(unproven(&v).len(), n - 2);
    }
}

/// A copy of the system's disk mounted beside it, changed or not, is a disk
/// of its own, and its mount stays its own.
#[test]
fn a_mounted_copy_of_the_systems_disk_stays() {
    for changed in [true, false] {
        let t = two_paths();
        if changed {
            change(&t, "sdb2", 1024 + 48);
        }
        t.file("/proc/self/mountinfo", format!("{ROOT}27 26 8:2 / /boot rw - ext4 /dev/sda2 rw\n28 27 8:1 / /boot/efi rw - vfat /dev/sda1 rw\n29 26 8:18 / /mnt/copy rw - ext4 /dev/sdb2 rw\n"));
        let v = dump(&t);
        assert_eq!(disks(&v), ["sda", "sdb"]);
        let copy = arr(&v, &["storage", "mounts"])
            .iter()
            .find(|m| m.get_str("target") == Some("/mnt/copy"))
            .unwrap();
        assert_eq!(copy.get_str("device"), Some("sdb2"));
        assert_eq!(copy.get_str("source"), Some("/dev/sdb2"));
        assert_eq!(
            unproven(&v),
            [
                "sda and sdb have one WWN (naa.5000c500a1b2c3d4) but aren't shown to be one disk: both are in use. One is a copy of the other, or two disks were given one WWN, or they are one disk by two paths. This dump has both, and a restore asks for a target for each"
            ]
        );
    }
}

/// An md array on both paths, on another part by each: one disk, and the
/// array's members are named by the path that is kept.
#[test]
fn an_md_array_on_both_paths_is_on_the_one_that_is_kept() {
    let md = |held: [&str; 2]| {
        let t = two_paths();
        std::fs::remove_file(t.p("/sys/block/sda/sda3/holders/dm-0")).unwrap();
        std::fs::remove_file(t.p("/sys/block/dm-0/slaves/sda3")).unwrap();
        t.file("/proc/self/mountinfo", ROOT)
            .disk("md0", "9:0", &[0u8; 4096], 512)
            .file("/sys/block/md0/md/level", "raid1\n")
            .file("/sys/block/md0/md/raid_disks", "2\n")
            .file("/sys/block/md0/md/metadata_version", "1.2\n");
        for (i, p) in held.iter().enumerate() {
            t.file(&format!("/sys/block/{}/{p}/holders/md0", &p[..3]), "")
                .file(&format!("/sys/block/md0/slaves/{p}"), "")
                .file(&format!("/sys/block/md0/md/dev-{p}/slot"), format!("{i}\n"))
                .file(&format!("/sys/block/md0/md/dev-{p}/state"), "in_sync\n");
        }
        t
    };
    let v = dump(&md(["sda2", "sdb3"]));
    assert_eq!(disks(&v), ["sda"]);
    let members = |v: &Value| -> Vec<(String, String)> {
        arr(v, &["storage", "md_arrays", "0", "md", "members"])
            .iter()
            .map(|m| (s(m, &["device"]).to_string(), s(m, &["slot"]).to_string()))
            .collect()
    };
    let pair = |a: &str, b: &str| vec![(a.into(), "0".into()), (b.into(), "1".into())];
    assert_eq!(members(&v), pair("sda2", "sda3"));
    let of = |v: &Value| arr(v, &["storage", "md_arrays", "0", "slaves"]).len();
    assert_eq!(of(&v), 2);
    // With /boot/efi on the other path, both are in use: two disks, and the
    // layout has all the array is on.
    let t = md(["sdb2", "sdb3"]);
    t.file(
        "/proc/self/mountinfo",
        format!("{ROOT}28 27 8:1 / /boot/efi rw - vfat /dev/sda1 rw\n"),
    );
    let v = dump(&t);
    assert_eq!(disks(&v), ["sda", "sdb"]);
    assert_eq!(members(&v), pair("sdb2", "sdb3"));
    let b = planned(&v, &[("sda", "sdx"), ("sdb", "sdy")]);
    assert!(
        !b.problems
            .iter()
            .any(|p| p.contains("nothing in this layout makes")),
        "{:?}",
        b.problems
    );
}

/// --only-disk with either path or both keeps the disk; --exclude-disk of
/// the path that isn't used leaves it in, of the one that is, out.
#[test]
fn a_disk_by_two_paths_is_named_by_either() {
    let v = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
    let t = two_paths();
    t.symlink("/dev/disk/by-path/x-lun-1", "../../sdb");
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let choose =
        |only: &[&str], exclude: &[&str]| crate::report::choose_disks(&sys, &v(only), &v(exclude));
    for only in [
        &["sda"][..],
        &["sdb"],
        &["sda", "sdb"],
        &["sdb", "/dev/sda"],
        &["/dev/disk/by-path/x-lun-1"],
        &["35000c500a1b2c3d4"],
    ] {
        assert_eq!(choose(only, &[]), Ok((v(&["sda"]), Vec::new())), "{only:?}");
    }
    assert_eq!(choose(&[], &["sdb"]), Ok((Vec::new(), Vec::new())));
    assert_eq!(choose(&["sda"], &["sdb"]), Ok((v(&["sda"]), Vec::new())));
    for all in [&["sda"][..], &["sda", "sdb"]] {
        assert_eq!(
            choose(&[], all).unwrap_err(),
            "--exclude-disk leaves no disk here to dump"
        );
    }
    assert_eq!(
        choose(&["sdb3"], &[]).unwrap_err(),
        "--only-disk sdb3: names partition sdb3; give its disk, sda"
    );
    // With another disk here, one the system needs is still refused.
    t.disk("sdc", "8:32", &[0u8; 4096], 512);
    assert!(
        choose(&[], &["sda"])
            .unwrap_err()
            .contains("--exclude-disk sda: the system being dumped needs")
    );
    assert!(
        choose(&["sdc"], &[])
            .unwrap_err()
            .starts_with("--only-disk leaves out sda, which")
    );
    let only = |d: &[&str]| crate::report::build_only(&sys, None, "2026-12-22T00:00:00Z", &v(d));
    assert_eq!(disks(&only(&["sdb"])), ["sda"]);
    assert_eq!(disks(&only(&["sdc"])), ["sdc"]);
    // The path in use is the one the kernel has things on.
    let t = by_sdb();
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let got = crate::report::choose_disks(&sys, &v(&["sda", "sdb"]), &[]);
    assert_eq!(got, Ok((v(&["sdb"]), Vec::new())));
}

/// The path the system uses is kept, whatever uses it, and the names of the
/// other are links to it.
#[test]
fn the_path_in_use_is_the_one_kept() {
    let swap = "Filename\tType\tSize\tUsed\tPriority\n/dev/sdb2\tpartition\t4\t0\t-2\n";
    let zfs = |t: &Tree| {
        for n in [2, 18] {
            t.file(
                &format!("/run/udev/data/b8:{n}"),
                "E:ID_FS_TYPE=zfs_member\n",
            );
        }
        t.file("/proc/spl/kstat/zfs/tank/state", "ONLINE\n");
    };
    let none = || {
        let t = by_sdb3("");
        std::fs::remove_file(t.p("/sys/block/sdb/sdb3/holders/dm-0")).unwrap();
        std::fs::remove_file(t.p("/sys/block/dm-0/slaves/sdb3")).unwrap();
        t.symlink("/dev/disk/by-path/x-part2", "../../sdb2").file(
            "/run/udev/data/b8:18",
            format!("{}S:disk/by-path/x-part2\n", UDEV[2]),
        );
        t
    };
    let kept = |t: &Tree, r: FakeRunner| {
        let v = run(t, true, r);
        disks(&v).join(" ")
    };
    let f = FakeRunner::default;
    let t = none();
    let v = dump(&t);
    assert_eq!(disks(&v), ["sda"]);
    let links = arr(&v, &["storage", "disks", "0", "partitions", "1", "links"]);
    assert_eq!(links[0].as_str(), Some("/dev/disk/by-path/x-part2"));
    t.file("/proc/swaps", swap);
    assert_eq!(kept(&t, f()), "sdb");
    let t = none();
    t.file("/sys/fs/btrfs/f5/devices/sdb2", "");
    assert_eq!(kept(&t, f()), "sdb");
    let t = none();
    t.disk("loop0", "7:0", &[0u8; 4096], 512)
        .file("/sys/block/loop0/loop/backing_file", "/dev/sdb2\n");
    assert_eq!(kept(&t, f()), "sdb");
    let t = none();
    zfs(&t);
    let status = "config:\n\n\tNAME\n\ttank\n\t  /dev/disk/by-path/x-part2  ONLINE\n";
    assert_eq!(kept(&t, f().with("zpool status -P", status)), "sdb");
    // Which path its pool is on isn't known: either may be in use.
    assert_eq!(kept(&t, f()), "sda sdb");
}

/// A mount the dump itself triggers may take the path that isn't used.
#[test]
fn a_mount_of_the_other_path_is_the_kept_ones() {
    let t = two_paths();
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let devs = crate::onedisk::once(&sys, crate::blockdev::scan(&sys));
    let mi = "28 27 8:17 / /boot/efi rw - vfat /dev/sdb1 rw\n29 26 0:44 / /srv rw - btrfs /dev/sdb2 rw\n";
    let got = crate::onedisk::mounts(&devs, crate::mounts::parse_mountinfo(mi));
    let got: Vec<_> = got
        .iter()
        .map(|m| (m.devno.as_str(), m.source.as_str()))
        .collect();
    assert_eq!(got, [("8:1", "/dev/sda1"), ("0:44", "/dev/sda2")]);
}
