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
    "E:ID_BUS=scsi\nE:ID_SERIAL_SHORT=QM00001\nE:ID_PART_TABLE_TYPE=gpt\n",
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

/// `two_paths`, the system using sdb for its LUKS volume and /boot, and
/// sda for its ESP.
fn mixed() -> Tree {
    let t = two_paths();
    std::fs::remove_file(t.p("/sys/block/sda/sda3/holders/dm-0")).unwrap();
    std::fs::remove_file(t.p("/sys/block/dm-0/slaves/sda3")).unwrap();
    t.file("/sys/block/sdb/sdb3/holders/dm-0", "")
        .file("/sys/block/dm-0/slaves/sdb3", "")
        .file("/proc/self/mountinfo", "26 1 253:1 / / rw,relatime - ext4 /dev/mapper/vg0-root rw\n27 26 8:18 / /boot rw - ext4 /dev/sdb2 rw\n28 27 8:1 / /boot/efi rw - vfat /dev/sda1 rw\n");
    t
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

    // The system uses both paths: everything is named by one.
    let v = dump(&mixed());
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

/// Two disks, or two that can't be told to be one, stay two.
#[test]
fn two_disks_alike_stay_two() {
    let udev3 = |more: &str| format!("{}{more}", UDEV[3]);
    let cases: [(&str, &dyn Fn(&Tree)); 9] = [
        ("another WWN", &|t| {
            t.file("/sys/block/sdb/device/wwid", "naa.5000c500a1b2c3d5\n");
        }),
        ("no WWN", &|t| {
            for d in ["sda", "sdb"] {
                t.file(&format!("/sys/block/{d}/device/wwid"), "t10.ATA QEMU\n");
            }
        }),
        ("another serial number", &|t| {
            t.file("/run/udev/data/b8:16", "E:ID_SERIAL_SHORT=QM00002\n");
        }),
        ("another size", &|t| {
            t.file("/sys/block/sdb/size", "131080\n");
        }),
        ("another UUID", &|t| {
            t.file("/run/udev/data/b8:18", UDEV[2].replace("B1", "B2"));
        }),
        ("a pool's other member", &|t| {
            t.file("/run/udev/data/b8:3", udev3("E:ID_FS_UUID_SUB=a\n"))
                .file("/run/udev/data/b8:19", udev3("E:ID_FS_UUID_SUB=b\n"));
        }),
        ("no udev", &|t| {
            for n in [0, 16] {
                std::fs::remove_file(t.p(&format!("/run/udev/data/b8:{n}"))).unwrap();
            }
        }),
        ("held by one device", &|t| {
            t.file("/sys/block/sdb/sdb3/holders/dm-0", "")
                .file("/sys/block/dm-0/slaves/sdb3", "");
        }),
        ("a multipath map", &|t| {
            t.disk("dm-7", "253:7", &[0u8; 4096], 512)
                .file("/sys/block/dm-7/dm/uuid", "mpath-35000c500a1b2c3d4\n")
                .file("/sys/block/sdb/holders/dm-7", "")
                .file("/sys/block/dm-7/slaves/sdb", "");
        }),
    ];
    for (what, change) in cases {
        let t = two_paths();
        change(&t);
        let v = dump(&t);
        assert_eq!(disks(&v), ["sda", "sdb"], "{what}");
        assert!(
            !warning_texts(&v).iter().any(|w| w.contains("another path")),
            "{what}"
        );
    }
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
        &["QM00001"],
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
    let t = mixed();
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let got = crate::report::choose_disks(&sys, &v(&["sda", "sdb"]), &[]);
    assert_eq!(got, Ok((v(&["sdb"]), Vec::new())));
}

/// Swap and a btrfs on the path that isn't used are on the one that is.
#[test]
fn swap_and_a_btrfs_source_of_the_other_path_are_the_used_ones() {
    let t = two_paths();
    t.file(
        "/proc/swaps",
        "Filename\tType\tSize\tUsed\tPriority\n/dev/sdb2\tpartition\t4\t0\t-2\n",
    )
    .file("/proc/self/mountinfo", "26 1 253:1 / / rw,relatime - ext4 /dev/mapper/vg0-root rw\n28 27 8:1 / /boot/efi rw - vfat /dev/sda1 rw\n29 26 0:44 / /srv rw - btrfs /dev/sdb2 rw\n");
    let v = dump(&t);
    assert_eq!(disks(&v), ["sda"]);
    assert_eq!(s(&v, &["storage", "swaps", "0", "device"]), "sda2");
    assert_eq!(s(&v, &["storage", "mounts", "2", "source"]), "/dev/sda2");
    assert_eq!(s(&v, &["storage", "mounts", "2", "device"]), "sda2");
}
