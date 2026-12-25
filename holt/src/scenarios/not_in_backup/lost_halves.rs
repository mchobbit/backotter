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

/// Quiet cases: the labels at the end are another pool's, or of a device that
/// `zpool detach` took out, which ZFS passes over.  The advice is as ever, to
/// import the pool.
#[test]
fn labels_that_zfs_passes_over_at_a_devices_end_change_nothing() {
    let new = ext4(0x33, "new");
    let mut other = of_two("mirror", 0);
    set_in(&mut other, &["pool_guid"], Value::UInt(999));
    let mut detached = of_two("mirror", 0);
    set_in(&mut detached, &["txg"], Value::UInt(0));
    for cfg in [other, detached] {
        let t = lost_half("mirror", &labels_at_the_end(&cfg, &new));
        let w = zfs_warning(&run(&t, true, FakeRunner::default()));
        assert!(w.contains("import it without mounting it"), "{w}");
        assert!(w.contains("`zpool detach tank 10`"), "{w}");
        assert!(!w.contains("sdk1"), "{w}");
    }
}

/// Device I of the pool tank of two top-level vdevs, DEV: a data disk each, or
/// a LOG.  A label has its own top-level vdev alone, and how many there are.
fn of_tops(i: u64, dev: &str, log: bool) -> Value {
    let mut cfg = pool("tank", 888, 1, dev);
    let log = if log { r#", "is_log": 1"# } else { "" };
    let tree = format!(
        r#"{{"type": "disk", "id": {i}, "guid": 1{i}, "path": "/dev/{dev}", "ashift": 12{log}}}"#
    );
    set_in(&mut cfg, &["vdev_tree"], crate::json::parse(&tree).unwrap());
    set_in(&mut cfg, &["vdev_children"], Value::UInt(2));
    for k in ["guid", "top_guid"] {
        set_in(&mut cfg, &[k], Value::UInt(10 + i));
    }
    cfg
}

/// A cache (state 4) or spare (3) device's label, of vdev GUID.
fn aux(state: u64, guid: u64) -> Value {
    let label = format!(r#"{{"version": 5000, "state": {state}, "guid": {guid}, "ashift": 12}}"#);
    crate::json::parse(&label).unwrap()
}

/// How a pool that lacks a top-level vdev is imported.
fn import_without() -> String {
    let id = "`zpool import -N 888`";
    let log = "`zpool import -N 888`, with -m too if a log device of it is missing, which `zpool remove` takes out then";
    assert!(IMPORT.contains(id));
    IMPORT.replace(id, log)
}

/// A whole top-level vdev that was made ext4 since is named by no label of the
/// others (the fourth review of 2026-12-24): it is known by its own.  Without
/// one of data the pool can't be imported once its labels are gone, so what is
/// left in it is to be had before that; without a log it can.
#[test]
fn a_lost_top_level_vdev_is_saved_before_the_pool_is_imported() {
    let new = ext4(0x33, "new");
    let two = |second: &[u8], log: bool| {
        let t = machine("not-in-backup-idle-tops", "", "");
        data_disk(&t, "sdk", (8, 160), &mbr_disk(second));
        pool_disk(&t, "sdl", (8, 176), &of_tops(0, "sdl1", false));
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(refused_pools(&planned(&v)), ["tank"], "{log}");
        (t, zfs_warning(&v))
    };
    let holds = save_first("sdk1 holds ext4 \"new\" now");
    let salvage = "save what sdk1 holds first (the pool can't be imported without sdk1: if what may be left in it is wanted, import it after that, `zpool import -N 888`, which writes over sdk1, back it up another way and export it again), then clear them";
    for (log, said) in [
        (
            false,
            holds.replace("save what sdk1 holds first, then clear them", salvage),
        ),
        (true, holds.clone()),
    ] {
        let (t, w) = two(&labels_at_the_end(&of_tops(1, "sdk1", log), &new), log);
        assert_eq!(w, format!("{}{said}; {WITHOUT_SDL}", idle_sdl()));
        leave_out(&t, FakeRunner::default(), &w);

        // The labels cleared: how to import it, without a log too.
        let (_, w) = two(&new, log);
        let leave = WITHOUT_SDL.replace("the pool", "it");
        assert_eq!(w, format!("{}{}; {leave}", idle_sdl(), import_without()));
    }
}

/// A former cache or spare device's label doesn't say whose it was: it may be
/// this pool's, unless an imported pool has it.
#[test]
fn a_former_cache_or_spare_device_is_saved_first_too() {
    let new = ext4(0x33, "new");
    for state in [3, 4] {
        let first = labels_at_the_end(&aux(state, 77), &new);
        let t = machine("not-in-backup-idle-aux", "", "");
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&first));
        pool_disk(&t, "sdl", (8, 176), &pool("tank", 888, 1, "sdl1"));
        let w = zfs_warning(&run(&t, true, FakeRunner::default()));
        assert_eq!(
            w,
            format!(
                "{}sdk1 was a cache or spare device, maybe of this pool, and still has its labels, but sdk1 holds ext4 \"new\" now: don't import the pool yet, here or elsewhere, as ZFS may take sdk1 back by them and write over that; save what sdk1 holds first, then clear them (`zpool labelclear -f /dev/sdk1`; a new filesystem alone leaves them there), make sdk1 anew, then dump again, which says what to do about the pool; a cache or spare device that was its own is to be taken out of it once it is imported (`zpool remove tank 77`); {WITHOUT_SDL}",
                idle_sdl()
            )
        );
        leave_out(&t, FakeRunner::default(), &w);

        // With a lost half: both.
        let t = machine("not-in-backup-idle-aux", "", "");
        let half = labels_at_the_end(&of_two("mirror", 0), &new);
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&half));
        data_disk(&t, "sdm", (8, 192), &mbr_disk(&first));
        pool_disk(&t, "sdl", (8, 176), &of_two("mirror", 1));
        let w = zfs_warning(&run(&t, true, FakeRunner::default()));
        let both = "sdk1 was a device of this pool too, sdm1 was a cache or spare device, maybe of this pool, and they still have their labels, but sdk1 holds ext4 \"new\" now, sdm1 holds ext4 \"new\" now: don't import the pool yet";
        assert!(w.contains(both), "{w}");

        // An imported pool's, by its GUID or by where it is.
        for its in [r#""/dev/sdz1": {"guid": 77}"#, r#""/dev/sdk1": {}"#] {
            let t = machine("not-in-backup-idle-aux", "", "");
            data_disk(&t, "sdk", (8, 160), &mbr_disk(&first));
            pool_disk(&t, "sdl", (8, 176), &pool("tank", 888, 1, "sdl1"));
            pool_disk(&t, "sdm", (8, 192), &pool("vault", 999, 0, "sdm1"));
            let kind = if state == 3 { "spares" } else { "l2cache" };
            let r = imported_with("vault", 999, "sdm1", &format!(r#", "{kind}": {{{its}}}"#));
            let w = zfs_warning(&run(&t, true, r));
            assert!(w.contains("import it without mounting it"), "{w}");
            assert!(!w.contains("sdk1"), "{w}");
        }
    }

    // One that is whole is what the pool is to have back.
    let t = machine("not-in-backup-idle-aux", "", "");
    pool_disk(&t, "sdk", (8, 160), &aux(4, 77));
    pool_disk(&t, "sdl", (8, 176), &pool("tank", 888, 1, "sdl1"));
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert!(w.contains("import it without mounting it"), "{w}");
    assert!(!w.contains("sdk1"), "{w}");
}

/// A disk that ends where the pool's own partition does has that one's labels
/// at its end: it is no device that the pool has lost.
#[test]
fn the_disk_under_a_pools_device_is_not_a_lost_one() {
    let vdev = zfs::pack::vdev(64 * MIB, &pool("tank", 888, 1, "sdk1"));
    let mut img = mbr_disk(&vdev);
    img.truncate(usize::try_from(START).unwrap() * 512 + vdev.len());
    let labels = zfs::labels_of(&crate::bytes::MemSource(img.clone()));
    assert_eq!(labels.len(), 2, "{labels:?}");
    let t = machine("not-in-backup-idle-under", "", "");
    data_disk(&t, "sdk", (8, 160), &img);
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert!(w.contains("import it without mounting it"), "{w}");
    assert!(!w.contains("don't import"), "{w}");
}

/// A pool with an imported one's name takes the same care, and another name:
/// `zpool import` writes to what it lost, and mounts its datasets over this
/// system's.
#[test]
fn a_pool_with_an_imported_ones_name_is_imported_with_the_same_care() {
    let new = ext4(0x33, "new");
    let twin = |first: &[u8], add: &dyn Fn(&Tree)| {
        let t = lost_half("mirror", first);
        pool_disk(&t, "sdm", (8, 192), &pool("tank", 999, 0, "sdm1"));
        add(&t);
        zfs_warning(&run(&t, true, imported("tank", 999, "sdm1")))
    };
    let none = |_: &Tree| {};
    let said = |then: &str| {
        format!(
            "ZFS: an exported ZFS pool tank (GUID 888, on sdl1) has the imported tank's name but isn't it (GUID 999): it isn't imported, so nothing reads it and it isn't in the backup; load makes nothing on it, and refuses to restore in place onto a disk that holds it unless --accept-empty names its device; {then}; if it is an old install's leftover, clear its labels (`zpool labelclear`)"
        )
    };
    let half = labels_at_the_end(&of_two("mirror", 0), &new);
    let holds = save_first("sdk1 holds ext4 \"new\" now");
    assert_eq!(twin(&half, &none), said(&holds));
    let import = IMPORT
        .replace("import it without", "import it under another name without")
        .replace("-N 888", "-N 888 NEWNAME")
        .replace(
            "then dump",
            "detach what it has lost, which `zpool status` shows as UNAVAIL (`zpool detach NEWNAME 10`), then dump",
        );
    assert_eq!(twin(&new, &none), said(&import));

    // Its own device in use for something else: neither.
    let w = twin(&new, &|t| {
        let over = made_over(&of_two("mirror", 1), &new);
        data_disk(t, "sdl", (8, 176), &mbr_disk(&over));
        mounted(t, "24 22 8:177 / /srv rw - ext4 /dev/sdl1 rw");
    });
    assert!(
        w.starts_with("ZFS: sdl1 is in use (ext4 mounted at /srv), but still has the labels of an older ZFS pool, tank (GUID 888), that isn't imported: it has the imported tank's name but isn't it (GUID 999), and bko-holt load refuses this dump as it stands; don't import that pool or clear its labels on sdl1 yet, which would destroy what sdl1 holds now: save that first"),
        "{w}"
    );
}

/// OpenBSD has no ZFS to write there, but the system that the disks would be
/// taken to has.
#[test]
fn openbsds_lost_half_is_saved_first_too() {
    let w = others_lost_half(crate::other::Family::OpenBsd);
    let said = "sd1p1 was a device of this pool too and still has its labels, but sd1p1 holds ext4 \"new\" now: don't import the pool yet, here or elsewhere, as ZFS would take sd1p1 back by them and write over that; save what sd1p1 holds first, then clear them (`dd if=/dev/zero of=DEVICE bs=1m count=1 && dd if=/dev/zero of=DEVICE bs=256k seek=254 count=2` for sd1p1; a new filesystem alone leaves them there), make sd1p1 anew, then dump again, which says what to do about the pool";
    assert!(w.ends_with(said), "{w}");
}

/// On FreeBSD, whose dump reads each partition through its disk.
#[test]
fn freebsds_lost_half_is_saved_first_too() {
    let w = others_lost_half(crate::other::Family::FreeBsd);
    let said = save_first("sdk1 holds ext4 \"new\" now").replace("sdk1", "sd1p1");
    assert!(w.contains(&said), "{w}");
}

/// What the dump of a system FAM says of a mirror whose other half has been
/// made ext4.
fn others_lost_half(fam: crate::other::Family) -> String {
    let t = Tree::new("not-in-backup-idle-remade-other");
    let first = labels_at_the_end(&of_two("mirror", 0), &ext4(0x33, "new"));
    let img = mbr_disk(&first);
    t.file("/dev/sd1", &img);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let p = of_two("mirror", 1);
    let tree = p.get("vdev_tree").unwrap().compact();
    let v = crate::json::parse(&format!(
        r#"{{"storage": {{"disks": [
            {{"name": "sd1", "path": "/dev/sd1", "size_bytes": {}, "partitions": [
                {{"name": "sd1p1", "start_bytes": {}, "size_bytes": {}}}]}},
            {{"name": "sd2", "path": "/dev/sd2", "size_bytes": 1, "partitions": [
                {{"name": "sd2p1", "content": {{"type": "zfs_member", "vdev_guid": "11"}}}}]}}],
          "zfs": {{"pools_from_labels": [
            {{"name": "tank", "pool_guid": 888, "state": 1, "member_devices": ["sd2p1"],
              "top_level_vdevs": [{tree}]}}]}}}}}}"#,
        img.len(),
        START * 512,
        SECTORS * 512
    ))
    .unwrap();
    crate::report::idle_pool_warnings(&sys, Some(fam), &v);
    let w = sys.warnings();
    assert_eq!(w.len(), 1, "{w:?}");
    w[0].clone()
}

/// What is over the first of the labels may be known to udev alone
/// (`BitLocker`): the advice is that of a filesystem there, not to import the
/// pool at once, which writes over it.  Of a lost device, udev's name is what it
/// holds now.
#[test]
fn what_only_udev_knows_over_a_pools_labels_is_saved_first() {
    let over = |ty: &str| {
        let t = machine("not-in-backup-idle-udev", "", "");
        let mut vdev = zfs::pack::vdev(64 * MIB, &pool("tank", 888, 1, "sdk1"));
        vdev[..256 << 10].fill(0x5a);
        vdev[..11].copy_from_slice(b"\xeb\x58\x90-FVE-FS-");
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&vdev));
        t.file("/run/udev/data/b8:161", format!("E:ID_FS_TYPE={ty}\n"));
        let w = zfs_warning(&run(&t, true, FakeRunner::default()));
        (t, w)
    };
    let (t, w) = over("BitLocker");
    assert_eq!(
        w,
        format!(
            "{}sdk1 has the signature of BitLocker too: make sure first which of the two it holds; if it isn't the pool, don't import that or clear its labels yet, which both write there: save what sdk1 holds first, then clear them (`zpool labelclear -f /dev/sdk1`; a new filesystem alone leaves them there), make sdk1 anew, then dump and back up again; otherwise, {IMPORT}; {WITHOUT_SDK}",
            idle(1)
        )
    );
    leave_out(&t, FakeRunner::default(), &w);
    // The pool alone; one that a probe here knows and didn't find is gone.
    for ty in ["zfs_member", "ext4", "mpath_member"] {
        let w = over(ty).1;
        assert_eq!(w, format!("{}{IMPORT}; {WITHOUT_SDK}", idle(1)), "{ty}");
    }

    let first = labels_at_the_end(&of_two("mirror", 0), b"\xeb\x58\x90-FVE-FS-");
    let t = lost_half("mirror", &first);
    t.file("/run/udev/data/b8:161", "E:ID_FS_TYPE=BitLocker\n");
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    let holds = save_first("sdk1 holds BitLocker now");
    assert_eq!(w, format!("{}{holds}; {WITHOUT_SDL}", idle_sdl()));
}
