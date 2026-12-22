//! A disk whose partitions the kernel doesn't show: the dump lacks them,
//! and says so (`parttable::unshown`).

use super::{luks_lvm_tree, run, warning_texts};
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

fn with(img: &[u8], more: impl Fn(&Tree)) -> Vec<String> {
    let t = luks_lvm_tree();
    t.disk("sdb", "8:16", img, 512);
    more(&t);
    let mut w = warning_texts(&run(&t, true, FakeRunner::default()));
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
        (
            mbr(0x42),
            "it is a Windows dynamic disk",
            "blockdev --rereadpt /dev/sdb",
        ),
    ] {
        let w = with(&img, |_| ());
        assert_eq!(w.len(), 1, "{what}: {w:?}");
        for x in [what, way, "this dump has none of its partitions"] {
            assert!(w[0].contains(x), "{x}: {}", w[0]);
        }
    }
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
    assert_eq!(with(&ext4, |_| ()), [""; 0]);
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
    mbr_entry(&mut empty[..512], 0, 0, 0xee, 1, 8191);
    assert_eq!(with(&empty, |_| ()), [""; 0]);
}
