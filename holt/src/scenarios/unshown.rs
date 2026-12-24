//! A disk whose partitions the kernel doesn't show: the dump lacks them,
//! and says so (`parttable::unshown`).

use super::audit_probe::planned;
use super::{luks_lvm_tree, run, warning_texts};
use crate::json::Value;
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const PART: &str = "cafe0000-0000-4000-8000-000000000001";
const SIZE: usize = 4 << 20;

fn gpt(ss: usize, first: u64) -> Vec<u8> {
    let mut img = vec![0u8; SIZE];
    write_gpt(
        &mut img,
        ss,
        &GptSpec {
            disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
            parts: vec![(LINUX, PART, first, first + 9, 0, "")],
        },
    );
    img
}

/// `gpt` for 512-byte sectors, its bytes FROM to TO zeroed.
fn zeroed(from: usize, to: usize) -> Vec<u8> {
    let mut img = gpt(512, 2048);
    img[from..to].fill(0);
    img
}

/// `gpt` for 512-byte sectors, its primary header and its backup damaged:
/// the protective MBR is left.
fn lost() -> Vec<u8> {
    let mut img = zeroed(512, 1024);
    img[SIZE - 512..].fill(0);
    img
}

fn dump(img: &[u8], more: impl Fn(&Tree)) -> Value {
    let t = luks_lvm_tree();
    t.disk("sdb", "8:16", img, 512);
    more(&t);
    run(&t, true, FakeRunner::default())
}

fn sdb(v: &Value) -> &Value {
    let d = v.at(&["storage", "disks"]).and_then(Value::as_array);
    let mut d = d.unwrap().iter();
    d.find(|d| d.get_str("name") == Some("sdb")).unwrap()
}

fn with(img: &[u8], more: impl Fn(&Tree)) -> Vec<String> {
    let mut w = warning_texts(&dump(img, more));
    w.retain(|w| w.starts_with("sdb"));
    w
}

#[test]
fn a_disk_whose_partitions_the_kernel_doesnt_show_is_said() {
    let mbr = |ptype: u8| {
        let mut img = vec![0u8; SIZE];
        mbr_entry(&mut img[..512], 0, 0, ptype, 2048, 1000);
        img
    };
    let damaged = "the primary copy of its GPT is damaged and the backup copy is good, so";
    for (img, what, way) in [
        (zeroed(512, 1024), damaged, "`partx -u /dev/sdb` shows it"),
        (zeroed(1024, 1152), damaged, "`partx -u /dev/sdb` shows it"),
        (
            zeroed(0, 1 << 16),
            "only the backup copy at its end is left",
            "repair the table",
        ),
        (
            zeroed(0, 512),
            "its GPT has no protective MBR",
            "repair the table",
        ),
        (
            gpt(4096, 256),
            "made for sectors of 4096 bytes and here it has sectors of 512",
            "without the dock",
        ),
        (
            gpt(512, 2048),
            "it has a GPT partition table with 1 partition the",
            "blockdev --rereadpt /dev/sdb",
        ),
        (
            mbr(0x83),
            "it has an MBR partition table with 1 partition the",
            "blockdev --rereadpt /dev/sdb",
        ),
        (lost(), "no copy of its GPT can be read", "repair the table"),
        (
            mbr(0x42),
            "it is a Windows dynamic disk",
            "blockdev --rereadpt /dev/sdb",
        ),
    ] {
        let mut w = with(&img, |_| ());
        // (What load can't make: scenarios/wholedisk.rs.)
        let refused = w.iter().position(|w| w.contains("refuses this layout"));
        if let Some(i) = refused {
            w.remove(i);
        }
        assert_eq!(w.len(), 1, "{what}: {w:?}");
        assert_eq!(
            refused.is_none(),
            w[0].contains("and a restore would make sdb without them")
        );
        for x in [what, way, "this dump has none of its partitions"] {
            assert!(w[0].contains(x), "{x}: {}", w[0]);
        }
    }
    // The primary is damaged and the disk has grown since.
    let mut grown = zeroed(512, 1024);
    grown.resize(2 * SIZE, 0);
    let w = with(&grown, |_| ());
    assert!(
        w.len() == 2 && w[0].contains("no copy of its GPT can be read"),
        "{w:?}"
    );
}

/// A disk that can't be opened, or its first sector read, isn't passed over.
#[test]
fn a_disk_that_cant_be_read_is_said() {
    let gone = |t: &Tree| std::fs::remove_file(t.p("/dev/sdb")).unwrap();
    let short = |t: &Tree| std::fs::write(t.p("/dev/sdb"), [0u8; 100]).unwrap();
    let good = gpt(512, 2048);
    for more in [&gone as &dyn Fn(&Tree), &short] {
        let w = with(&good, more);
        assert!(
            w.len() == 1 && w[0].contains("sdb: it can't be read, so whether it has partitions"),
            "{w:?}"
        );
        // Known by udev, or a card reader with no card.
        let known = |t: &Tree| {
            more(t);
            t.file("/run/udev/data/b8:16", "E:ID_FS_TYPE=ext4\n");
        };
        let w = with(&good, known);
        assert!(w.iter().all(|w| !w.contains("can't be read")), "{w:?}");
        let empty = |t: &Tree| {
            more(t);
            t.file("/sys/block/sdb/size", "0\n");
        };
        assert_eq!(with(&good, empty), [""; 0]);
    }
    let t = luks_lvm_tree();
    t.disk("sdb", "8:16", &good, 512);
    let w = warning_texts(&run(&t, false, FakeRunner::default()));
    assert!(w.iter().all(|w| !w.starts_with("sdb")), "{w:?}");
}

/// An array's table too (Intel's firmware RAID), but not an LV's, which is a
/// guest's.
#[test]
fn an_md_array_whose_partitions_arent_shown_is_said() {
    let of = |name: &str, more: &dyn Fn(&Tree)| {
        let t = luks_lvm_tree();
        t.disk(name, "9:126", &zeroed(512, 1024), 512);
        more(&t);
        let mut w = warning_texts(&run(&t, true, FakeRunner::default()));
        w.retain(|w| w.contains("GPT"));
        w
    };
    let md = |t: &Tree| {
        t.file("/sys/block/md126/md/level", "raid1\n");
    };
    let w = of("md126", &md);
    assert!(
        w.len() == 1 && w[0].starts_with("md126: the primary copy of its GPT is damaged"),
        "{w:?}"
    );
    let lv = |t: &Tree| {
        t.file("/sys/block/dm-8/dm/uuid", "LVM-x\n")
            .file("/sys/block/dm-8/dm/name", "vg0-guest\n");
    };
    assert_eq!(of("dm-8", &lv), [""; 0]);
}

#[test]
fn a_healthy_disk_or_one_in_use_as_a_whole_is_not() {
    let part = |t: &Tree, img: &[u8]| {
        t.partition("sdb", "sdb1", "8:17", 1, 2048, 10, img);
    };
    let good = gpt(512, 2048);
    assert_eq!(with(&good, |t| part(t, &good)), [""; 0]);
    // Shown, by `partx -u` or `gpt` on the kernel's command line.
    let bad = zeroed(512, 1024);
    let w = with(&bad, |t| part(t, &bad));
    assert_eq!(w.len(), 1);
    assert!(
        w[0].contains("may show none of its partitions at the next boot"),
        "{w:?}"
    );
    // An older table under a filesystem, a member, a multipath path, a
    // volume of a pool, a mounted disk.
    let mut ext4 = zeroed(0, 1 << 16);
    let fs = crate::probe::ext::sample::image(0x4, 0x2 | 0x40, 0x1, "data");
    ext4[..fs.len().min(1 << 16)].copy_from_slice(&fs[..fs.len().min(1 << 16)]);
    let big = |t: &Tree| super::wholeitself::roomy(t, &["sdb"]);
    let v = dump(&ext4, big);
    assert_eq!(sdb(&v).get("partition_table"), Some(&Value::Null));
    assert_eq!(sdb(&v).at(&["content", "type"]), Some(&Value::from("ext4")));
    let w = with(&ext4, big);
    assert!(
        w.len() == 2
            && w[0].starts_with("sdb: ext4 is on the disk itself, in use by nothing here")
            && w[0].contains("older GPT lists 1 partition, which the kernel doesn't show")
            && w[0].contains("repair the table")
            && !w.iter().any(|w| w.contains("GPT is damaged")),
        "{w:?}"
    );
    assert!(w[1].contains("makes it anew, empty"), "{w:?}");
    for img in [&good, &bad] {
        for udev in ["E:ID_FS_TYPE=linux_raid_member\n", "S:zvol/tank/v\n"] {
            let w = with(img, |t| {
                t.file("/run/udev/data/b8:16", udev);
            });
            assert_eq!(w, [""; 0], "{udev}");
        }
        let w = with(img, |t| {
            t.disk("dm-9", "253:9", &[0u8; 4096], 512)
                .file("/sys/block/sdb/holders/dm-9", "")
                .file("/sys/block/dm-9/slaves/sdb", "");
        });
        assert_eq!(w, [""; 0]);
    }
    // Nothing in the table.
    let mut empty = vec![0u8; SIZE];
    let disk_guid = "cafe0000-0000-4000-8000-0000000000d0";
    let none = GptSpec {
        disk_guid,
        parts: vec![],
    };
    write_gpt(&mut empty, 512, &none);
    assert_eq!(with(&empty, |_| ()), [""; 0]);
}

/// A GPT made over a FAT leaves its boot sector, which udev still calls
/// vfat: the table is judged all the same.  A FAT made over a GPT is what the
/// disk holds, whatever the backup copy at its end still lists, which is said.
#[test]
fn an_old_fat_under_a_gpt_hides_nothing() {
    let fat = crate::probe::fat::sample::fat32(8192, 7, "OLD");
    let vfat = |t: &Tree| {
        t.file("/run/udev/data/b8:16", "E:ID_FS_TYPE=vfat\n");
    };
    for (mut img, what) in [
        (zeroed(512, 1024), "the primary copy of its GPT is damaged"),
        (lost(), "no copy of its GPT can be read"),
    ] {
        img[..446].copy_from_slice(&fat[..446]);
        let w = with(&img, vfat);
        assert!(w.iter().any(|w| w.contains(what)), "{what}: {w:?}");
    }
    // One made since.
    let mut img = zeroed(512, 1024);
    img[..512].copy_from_slice(&fat[..512]);
    let v = dump(&img, vfat);
    assert_eq!(
        sdb(&v).at(&["partition_table", "whole_disk"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(sdb(&v).at(&["content", "type"]), Some(&Value::from("vfat")));
    // Load has no more against it than against this machine with sdb blank.
    let blank = dump(&vec![0; SIZE], |_| ());
    assert_eq!(planned(&v).problems, planned(&blank).problems);
    let w = with(&img, vfat);
    assert!(
        w.len() == 2
            && w[0].starts_with("sdb: vfat is on the disk itself, in use by nothing here")
            && w[0].contains("older GPT lists 1 partition, which the kernel doesn't show")
            && w[0].contains("this dump has vfat and not the table")
            && w[1].contains("makes it anew, empty"),
        "{w:?}"
    );
}
