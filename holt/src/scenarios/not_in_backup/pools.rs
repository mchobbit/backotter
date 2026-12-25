// ---- an imported ZFS pool beside an own tree ----
//
// Found 2026-12-25 (the user: fix it): on a data disk that the backup has a
// raw volume's image of, a pool on another LV was made again EMPTY, with
// nothing said by dump or load, as the mount of a dataset names no device.  An
// ext4 there was refused already (load/unbacked.rs `outside`).

use super::super::refusals;
use super::*;
use crate::load::unbacked::dump_warning;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};

const TANK: &str = "91 1 0:77 / /tank rw,relatime shared:91 - zfs tank rw,xattr,posixacl";

/// `lvm_disk` with the pool tank on nas/share, as its labels have it; with a
/// dataset at /tank or none mounted.
fn tank_disk(t: &Tree, at_tank: bool) {
    let label = zfs::pack::vdev(64 * MIB, &pool("tank", 777, 0, "mapper/nas-share"));
    lvm_disk(t, &[("share", 16, label)]);
    if at_tank {
        mounted(t, TANK);
    }
}

/// R, which has the pool tank imported on DEV too.
fn with_tank(mut r: FakeRunner, dev: &str) -> FakeRunner {
    r.answers.extend(imported("tank", 777, dev).answers);
    r
}

/// KDE Linux with `tank_disk`, and its dump.
fn kde(at_tank: bool) -> (Tree, Value) {
    let t = kdelinux::kdelinux_tree(true);
    tank_disk(&t, at_tank);
    let r = with_tank(kdelinux::kdelinux_runner(), "mapper/nas-share");
    let v = run(&t, true, r);
    (t, v)
}

/// The dump warns of it, and load refuses the disk, in place and onto new
/// disks, until it is left out: then the plan has nothing of it.  With no
/// dataset mounted too: the pool was in use all the same.
#[test]
fn a_pool_beside_a_raw_volume_is_refused_until_its_disk_is_left_out() {
    for at_tank in [true, false] {
        let (t, v) = kde(at_tank);
        let said = refusals(&v);
        let warned = "KDE Linux: nothing of the backup's tree is on sdk (72 MiB), and the backup has only the image of the raw volume nas/blob: its files aren't in the backup, and bko-holt load refuses this layout unless given --leave-out-disk sdk";
        let accept = Some("--leave-out-disk".to_string());
        assert_eq!(said, [(warned.to_string(), accept)], "{at_tank}");
        let was = if at_tank {
            "which was mounted at /tank"
        } else {
            "which was imported"
        };
        let p = refused_disks(&planned_on(&v, "nvme0n1"));
        assert_eq!(p.len(), 1, "{at_tank}: {p:?}");
        assert_eq!(disks_in(&p[0], "disks"), ["sdk"]);
        assert_eq!(images_in(&p[0]), one_image("nas/blob", "sdk"));
        assert_eq!(
            p[0].text,
            format!(
                "KDE Linux: the dump has sdk (72 MiB) too, of which the backup has only the image of the raw volume nas/blob: its files aren't in the backup (the btrfs top level and the ESP only), so a restore would erase its target and write nothing back but that image, and the ZFS pool tank on nas/share, {was}, would come back EMPTY; to leave the disk out (no target, nothing erased or written there, so not that image either), give load --leave-out-disk sdk"
            )
        );
        let disks = [("nvme0n1", "vdc"), ("sdk", "vdd")];
        let new = ["--map", "nvme0n1=vdc", "--map", "sdk=vdd"].map(String::from);
        let (own, new) = (
            (itself(&t, &disks), in_place(&disks)),
            (rescue(&["vdc", "vdd"]), new),
        );
        let alone = [in_place(&disks[..1]), new.1[..2].to_vec()];
        for ((on, args), alone) in [(own.0, own.1), (new.0, new.1.to_vec())].iter().zip(alone) {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let (code, text) = load(&v, on, &args);
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{args:?}: {text}");
            assert!(text.contains(&p[0].text), "{args:?}: {text}");
            let mut args: Vec<&str> = alone.iter().map(String::as_str).collect();
            args.extend(["--leave-out-disk", "sdk"]);
            let (code, text) = load(&v, on, &args);
            assert_eq!(code, EXIT_OK, "{args:?}: {text}");
            let of_it = ["vdd", "sdk1", "dm-2", "blob.img", "zpool"];
            let of_it = |l: &&str| !l.starts_with('#') && of_it.iter().any(|x| l.contains(x));
            let of_it: Vec<&str> = text.lines().filter(of_it).collect();
            assert!(of_it.is_empty(), "{args:?}: {of_it:#?}");
            assert!(text.contains("the ZFS pool tank (on dm-21"), "{text}");
        }
    }
}

/// So on Tiny Hat; `SteamOS`, which refuses any second disk, names the pool.
#[test]
fn a_pool_beside_a_raw_volume_on_other_own_trees() {
    let th = tinyhat::live_tree(&tinyhat::Th::default());
    let st = steamos::Steam::default();
    let deck = steamos::steamos_tree(st);
    let of_th = tinyhat::runner("/dev/vda2", "/dev/vda3");
    for (t, r) in [(th, of_th), (deck, steamos::steamos_runner(st))] {
        tank_disk(&t, true);
        let v = run(&t, true, with_tank(r, "mapper/nas-share"));
        let said = refusals(&v);
        let of_sdk = |(w, a): &&(String, Option<String>)| {
            w.contains("sdk") && a.as_deref() == Some("--leave-out-disk")
        };
        assert_eq!(said.iter().filter(of_sdk).count(), 1, "{said:?}");
        let p = refused_disks(&planned_on(&v, "vda"));
        let says = ", and the ZFS pool tank on nas/share, which was mounted at /tank, would come back EMPTY; to leave the disk out ";
        assert!(p.len() == 1 && p[0].text.contains(says), "{p:?}");
        let left = Layout::from_json(v)
            .unwrap()
            .leave_out_disks(&["sdk".to_string()]);
        assert!(left.problems.is_empty(), "{:?}", left.problems);
        let b = plan_on(&left.layout, &[("vda", "vdb")]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(!commands(&b).iter().any(|c| c.contains("zpool create")));
    }
}

/// One on a partition beside the volume group's: refused too, though load can't
/// leave out a disk with a pool's label on a partition, and says so.
#[test]
fn a_pool_on_a_partition_beside_a_raw_volume_is_refused() {
    let t = kdelinux::kdelinux_tree(true);
    lvm_disk(&t, &[]);
    let mut img = std::fs::read(t.p("/dev/sdk")).unwrap();
    img.resize(144 * MIB, 0);
    mbr_entry(&mut img[..512], 1, 0, 0x83, 147_456, 131_072);
    let label = zfs::pack::vdev(64 * MIB, &pool("tank", 777, 0, "sdk2"));
    put(&mut img, 147_456, &label);
    t.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, 2048, 143_360, &img)
        .partition("sdk", "sdk2", "8:162", 2, 147_456, 131_072, &img);
    let r = with_tank(kdelinux::kdelinux_runner(), "sdk2");
    let v = run(&t, true, r);
    let p = refused_disks(&planned_on(&v, "nvme0n1"));
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(disks_in(&p[0], "disks"), Vec::<String>::new());
    let says = ", and the ZFS pool tank on sdk2, which was imported, would come back EMPTY; load can't leave it out, as a ZFS pool's vdev is on sdk: dump again with --only-disk nvme0n1 once no volume group there is in use (`vgchange -an nas`)";
    assert!(p[0].text.ends_with(says), "{}", p[0].text);
    let (w, accept) = dump_warning(&v).unwrap();
    assert!(accept.is_none() && w.contains("sdk (144 MiB)"), "{w}");
}

/// A pool whose devices the dump doesn't know is refused as on any system, the
/// disk left out or not: nothing tells which disk it is on.
#[test]
fn a_pool_on_unknown_devices_beside_a_raw_volume_is_refused() {
    let t = kdelinux::kdelinux_tree(true);
    tank_disk(&t, true);
    let gone = with_tank(kdelinux::kdelinux_runner(), "mapper/elsewhere");
    let mut none = with_tank(kdelinux::kdelinux_runner(), "mapper/nas-share");
    none.answers.retain(|k, _| !k.starts_with("zpool status"));
    for (r, why) in [
        (gone, "/dev/mapper/elsewhere"),
        (none, "ZFS pool tank: its vdev tree isn't in the dump"),
    ] {
        let l = Layout::from_json(run(&t, true, r)).unwrap();
        let left = l.leave_out_disks(&["sdk".to_string()]).layout;
        for l in [l, left] {
            let b = plan_on(&l, &[("nvme0n1", "vdb"), ("sdk", "vdc")]);
            assert!(
                b.problems.iter().any(|p| p.contains(why)),
                "{:?}",
                b.problems
            );
        }
    }
}

/// Where the mounts are the backup, the pool is in it: made and filled.
#[test]
fn a_pool_beside_a_raw_volume_that_is_backed_up_is_not_said() {
    let t = machine("not-in-backup-pool", "", "");
    tank_disk(&t, true);
    let v = run(
        &t,
        true,
        with_tank(FakeRunner::default(), "mapper/nas-share"),
    );
    assert_eq!(refusals(&v), []);
    let b = planned_on(&v, "sda");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(not_restored(&b).is_empty(), "{:?}", b.notes);
    assert!(commands(&b).iter().any(|c| c.contains("zpool create")));
}
