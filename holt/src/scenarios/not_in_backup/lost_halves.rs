// ---- a pool that isn't imported, whose lost device holds something else ----
//
// The third review of 2026-12-24: mke2fs (without discard, as on a hard disk)
// leaves the two ZFS labels at a device's end.  Imported, the pool takes the
// device back by those and writes over the new filesystem (report/zfs.rs
// `remade`).

use super::*;

/// The device of a pool with this CFG after a mkfs that zeroed its start: FS
/// is there, the pool's labels at the end alone.
fn labels_at_the_end(cfg: &Value, fs: &[u8]) -> Vec<u8> {
    let mut b = zfs::pack::vdev(64 * MIB, cfg);
    let start = 512 << 10;
    b[..start].fill(0);
    let n = fs.len().min(start);
    b[..n].copy_from_slice(&fs[..n]);
    b
}

/// This system with a pool of a KIND on sdk1 and sdl1, sdk1 holding FIRST
/// since.
fn lost_half(kind: &str, first: &[u8]) -> Tree {
    let t = machine("not-in-backup-idle-remade", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(first));
    pool_disk(&t, "sdl", (8, 176), &of_two(kind, 1));
    t
}

/// What the dump says of the pool on sdl1, up to the ways out.
fn idle_sdl() -> String {
    idle(1).replace("sdk", "sdl")
}

/// What to do about sdk1, which NOW, before anything else.
fn save_first(now: &str) -> String {
    format!(
        "sdk1 was a device of this pool too and still has its labels, but {now}: don't import the pool yet, here or elsewhere, as ZFS would take sdk1 back by them and write over that; save what sdk1 holds first, then clear them (`zpool labelclear -f /dev/sdk1`; a new filesystem alone leaves them there), make sdk1 anew, then dump again, which says what to do about the pool"
    )
}

const WITHOUT_SDL: &str = "to leave the pool out, dump again without that disk (--exclude-disk sdl), which leaves out everything on it";

/// A mirror's other half, made ext4 since, still has the pool's labels at its
/// end: the warning says to save that first, not to import the pool.  Both
/// its ways end in a dump that load takes: the pool's disk left out; or the
/// labels cleared, and the pool imported after that.
#[test]
fn a_lost_half_that_was_made_anew_is_saved_before_the_pool_is_imported() {
    let new = ext4(0x33, "new");
    let first = labels_at_the_end(&of_two("mirror", 0), &new);
    let t = lost_half("mirror", &first);
    let v = run(&t, true, FakeRunner::default());
    let w = zfs_warning(&v);
    assert_eq!(
        w,
        format!(
            "{}{}; {WITHOUT_SDL}",
            idle_sdl(),
            save_first("sdk1 holds ext4 \"new\" now")
        )
    );
    assert!(!w.contains("zpool import"), "{w}");
    assert_eq!(refused_pools(&planned(&v)), ["tank"]);
    leave_out(&t, FakeRunner::default(), &w);

    // The labels cleared and the ext4 made anew: now the pool can be
    // imported, and what it has lost be detached, as nothing brings it back.
    let t = lost_half("mirror", &new);
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    let detach = "detach what it has lost, which `zpool status` shows as UNAVAIL (`zpool detach tank 10`), then dump";
    let import = IMPORT.replace("then dump", detach);
    let leave = WITHOUT_SDL.replace("the pool", "it");
    assert_eq!(w, format!("{}{import}; {leave}", idle_sdl()));
    let t = machine("not-in-backup-idle-remade-done", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&new));
    pool_disk(&t, "sdl", (8, 176), &pool("tank", 888, 0, "sdl1"));
    let v = run(&t, true, imported("tank", 888, "sdl1"));
    assert_eq!(zfs_warnings(&v), Vec::<String>::new());
    assert_eq!(planned(&v).problems, Vec::<String>::new());
}

/// The same of one that is mounted, that holds nothing the dump knows, that
/// this run leaves out, and of a RAID-Z's; and before what else is said of
/// importing the pool.
#[test]
fn a_lost_device_with_its_labels_is_said_wherever_the_pool_may_be_imported() {
    let new = ext4(0x33, "new");
    let holds = "sdk1 holds ext4 \"new\" now";
    let first = |kind: &str| labels_at_the_end(&of_two(kind, 0), &new);

    let t = lost_half("mirror", &first("mirror"));
    mounted(&t, "24 22 8:161 / /srv rw - ext4 /dev/sdk1 rw");
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    let on_srv = save_first(&format!("{holds}, mounted at /srv"));
    assert_eq!(w, format!("{}{on_srv}; {WITHOUT_SDL}", idle_sdl()));

    let t = lost_half("raidz", &first("raidz"));
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert!(w.contains(&save_first(holds)), "{w}");
    assert!(!w.contains("zpool import"), "{w}");

    let t = lost_half("mirror", &labels_at_the_end(&of_two("mirror", 0), &[]));
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    let may = save_first("sdk1 may hold something else now");
    assert!(w.contains(&may), "{w}");

    // Left out, with the labels at its end, or one at its start too.
    let some = made_over(&of_two("mirror", 0), &new);
    for first in [first("mirror"), some] {
        let t = lost_half("mirror", &first);
        let w = zfs_warning(&dump(&t, FakeRunner::default(), &["sdk"]));
        assert!(w.contains(&save_first(holds)), "{w}");
        assert!(!w.contains("zpool import"), "{w}");
        leave_out(&t, FakeRunner::default(), &w);
    }

    // Another system may have the pool: that first.
    let t = machine("not-in-backup-idle-remade", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&first("mirror")));
    let mut cfg = of_two("mirror", 1);
    set_in(&mut cfg, &["state"], Value::UInt(0));
    pool_disk(&t, "sdl", (8, 176), &cfg);
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert!(w.contains(&format!("{OLDNAS}{}", save_first(holds))), "{w}");

    // Beside an own tree the pool is to be backed up another way: not yet.
    let t = own_machine("KDE Linux");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&first("mirror")));
    pool_disk(&t, "sdl", (8, 176), &of_two("mirror", 1));
    let w = zfs_warning(&own_dump("KDE Linux", &t, &[]).unwrap());
    assert!(w.contains(&save_first(holds)), "{w}");
    assert!(!w.contains("back it up another way"), "{w}");
}

/// Without zpool, what clears the labels zeroes those at the end too, which
/// an older wipefs leaves: 64 MiB are 256 labels' sizes.
#[test]
fn without_zpool_the_labels_at_the_end_are_zeroed_too() {
    let t = lost_half(
        "mirror",
        &labels_at_the_end(&of_two("mirror", 0), &ext4(0x33, "new")),
    );
    let w = zfs_warning(&run(&t, true, FakeRunner::default().without("zpool")));
    let clear = "(`wipefs -a /dev/sdk1 && dd if=/dev/zero of=/dev/sdk1 bs=1M count=1 && dd if=/dev/zero of=/dev/sdk1 bs=256K seek=254 count=2`; a new";
    assert!(w.contains(clear), "{w}");
}

/// A disk whose last partition was the pool's has the labels at its end too:
/// the partition is named, not the disk; and where the disk was the pool's,
/// and has partitions now, the disk.
#[test]
fn the_device_that_the_labels_are_of_is_named() {
    let new = ext4(0x33, "new");
    let vdev = labels_at_the_end(&of_two("mirror", 0), &new);
    let start = usize::try_from(START).unwrap() * 512;
    let mut img = mbr_disk(&vdev);
    img.truncate(start + vdev.len());
    let t = lost_half("mirror", &[]);
    data_disk(&t, "sdk", (8, 160), &img);
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    let holds = save_first("sdk1 holds ext4 \"new\" now");
    assert!(w.contains(&holds), "{w}");

    // Whole: its labels are at the end of the disk, past the partition.
    let mut img = mbr_disk(&new);
    let of = zfs::pack::vdev(img.len(), &of_two("mirror", 0));
    let end = img.len() - (512 << 10);
    img[end..].copy_from_slice(&of[end..]);
    let t = lost_half("mirror", &[]);
    data_disk(&t, "sdk", (8, 160), &img);
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    let disk = save_first("sdk1 holds partitions now").replace("sdk1", "sdk");
    assert!(w.contains(&disk), "{w}");
}

/// Quiet cases: the labels at the end are another pool's, or of another
/// device of this one.  The advice is as ever, to import the pool.
#[test]
fn labels_of_another_pool_at_a_devices_end_change_nothing() {
    let new = ext4(0x33, "new");
    let mut other = of_two("mirror", 0);
    set_in(&mut other, &["pool_guid"], Value::UInt(999));
    let mut third = of_two("mirror", 0);
    set_in(&mut third, &["guid"], Value::UInt(12));
    for cfg in [other, third] {
        let t = lost_half("mirror", &labels_at_the_end(&cfg, &new));
        let w = zfs_warning(&run(&t, true, FakeRunner::default()));
        assert!(w.contains("import it without mounting it"), "{w}");
        assert!(w.contains("`zpool detach tank 10`"), "{w}");
        assert!(!w.contains("sdk1"), "{w}");
    }
}

/// On FreeBSD, whose dump reads each partition through its disk.
#[test]
fn freebsds_lost_half_is_saved_first_too() {
    let t = Tree::new("not-in-backup-idle-remade-freebsd");
    let first = labels_at_the_end(&of_two("mirror", 0), &ext4(0x33, "new"));
    let img = mbr_disk(&first);
    t.file("/dev/ada1", &img);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let p = of_two("mirror", 1);
    let tree = p.get("vdev_tree").unwrap().compact();
    let v = crate::json::parse(&format!(
        r#"{{"storage": {{"disks": [
            {{"name": "ada1", "path": "/dev/ada1", "size_bytes": {}, "partitions": [
                {{"name": "ada1s1", "start_bytes": {}, "size_bytes": {}}}]}},
            {{"name": "ada2", "path": "/dev/ada2", "size_bytes": 1, "partitions": [
                {{"name": "ada2s1", "content": {{"type": "zfs_member", "vdev_guid": "11"}}}}]}}],
          "zfs": {{"pools_from_labels": [
            {{"name": "tank", "pool_guid": 888, "state": 1, "member_devices": ["ada2s1"],
              "top_level_vdevs": [{tree}]}}]}}}}}}"#,
        img.len(),
        START * 512,
        SECTORS * 512
    ))
    .unwrap();
    crate::report::idle_pool_warnings(&sys, Some(crate::other::Family::FreeBsd), &v);
    let w = sys.warnings();
    let said = save_first("sdk1 holds ext4 \"new\" now").replace("sdk1", "ada1s1");
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains(&said), "{w:?}");
}
