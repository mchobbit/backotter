//! Mounts that are no backup source of their own: loop mounts of files, erofs views,
//! and an ESP automount with no ESP device (review of K2).

use super::{arr, run, s};
use crate::json::Value;
use crate::probe::ext;
use crate::sys::FakeRunner;
use crate::testutil::Tree;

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
    // Load refuses the one on a disk of the layout only.
    let refused: Vec<&str> = arr(&v, &["restore_refused"])
        .iter()
        .map(|r| s(r, &["text"]))
        .filter(|w| w.contains(" is an erofs ("))
        .map(|w| &w[..6])
        .collect();
    assert_eq!(refused, ["/opt/c"]);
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
