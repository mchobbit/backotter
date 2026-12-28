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

/// KDE Linux with `lvm_disk`'s nas on sdk1, and CONTENT on sdk2 beside it.
fn kde_sdk2(content: &[u8]) -> Tree {
    with_sdk2(kdelinux::kdelinux_tree(true), content)
}

/// T with the same.
fn with_sdk2(t: Tree, content: &[u8]) -> Tree {
    lvm_disk(&t, &[]);
    let mut img = std::fs::read(t.p("/dev/sdk")).unwrap();
    img.resize(144 * MIB, 0);
    mbr_entry(&mut img[..512], 1, 0, 0x83, 147_456, 131_072);
    put(&mut img, 147_456, content);
    t.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, 2048, 143_360, &img)
        .partition("sdk", "sdk2", "8:162", 2, 147_456, 131_072, &img);
    t
}

/// The label of the pool tank, GUID and STATE (1: exported), on DEV.
fn label(guid: u64, state: u64, dev: &str) -> Vec<u8> {
    zfs::pack::vdev(64 * MIB, &pool("tank", guid, state, dev))
}

/// Whether load of V takes ARGS on disks of the machine T itself (`itself`),
/// and what it prints.
fn takes(v: &Value, t: &Tree, disks: &[(&str, &str)], more: &[&str]) -> (bool, String) {
    let args = in_place(disks);
    let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
    args.extend(more);
    let (code, text) = load(v, &itself(t, disks), &args);
    assert!(
        code == EXIT_OK || code == EXIT_PLAN_PROBLEMS,
        "{code}: {text}"
    );
    (code == EXIT_OK, text)
}

const SYS: (&str, &str) = ("nvme0n1", "vdc");
const SDK: (&str, &str) = ("sdk", "vdd");

/// One on a partition beside the volume group's: refused too, and its disk can
/// be left out.
#[test]
fn a_pool_on_a_partition_beside_a_raw_volume_is_refused() {
    let t = kde_sdk2(&label(777, 0, "sdk2"));
    let v = run(&t, true, with_tank(kdelinux::kdelinux_runner(), "sdk2"));
    let p = refused_disks(&planned_on(&v, "nvme0n1"));
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(disks_in(&p[0], "disks"), ["sdk"]);
    let says = ", and the ZFS pool tank on sdk2, which was imported, would come back EMPTY; to leave the disk out ";
    assert!(p[0].text.contains(says), "{}", p[0].text);
    let (w, accept) = dump_warning(&v).unwrap();
    assert_eq!(accept, Some("--leave-out-disk"), "{w}");
    assert!(!takes(&v, &t, &[SYS, SDK], &[]).0);
    let (ok, text) = takes(&v, &t, &[SYS], &["--leave-out-disk", "sdk"]);
    assert!(ok && !text.contains("zpool create"), "{text}");
}

/// So on `SteamOS`, where the dump names the option as load does; also beside a
/// disk with a pool alone, which goes too.
#[test]
fn a_steamos_dump_says_what_load_does_of_a_disk_with_a_pool() {
    let st = steamos::Steam::default();
    for alone in [false, true] {
        let t = with_sdk2(steamos::steamos_tree(st), &label(777, 0, "sdk2"));
        if alone {
            pool_disk(&t, "sdl", (8, 176), &pool("old", 888, 1, "sdl1"));
        }
        let v = run(&t, true, with_tank(steamos::steamos_runner(st), "sdk2"));
        let p = refused_disks(&planned_on(&v, "vda"));
        assert_eq!(p.len(), 1, "{p:?}");
        let disks = &["sdk", "sdl"][..if alone { 2 } else { 1 }];
        assert_eq!(disks_in(&p[0], "disks"), disks);
        let said = refusals(&v);
        for d in disks {
            let of = format!("SteamOS: disk {d} isn't the system's");
            let of: Vec<_> = said.iter().filter(|(w, _)| w.starts_with(&of)).collect();
            assert_eq!(of.len(), 1, "{said:?}");
            assert_eq!(of[0].1.as_deref(), Some(LEAVE), "{said:?}");
            assert!(of[0].0.contains(&format!("{LEAVE} {d}")), "{said:?}");
        }
        let disks: Vec<String> = disks.iter().map(ToString::to_string).collect();
        let left = Layout::from_json(v).unwrap().leave_out_disks(&disks);
        assert_eq!(left.problems, Vec::<String>::new());
    }
}

/// On `ZimaOS` too: a raw volume whose image is in the backup, and a pool beside
/// it, imported or not.  The image isn't written then.
#[test]
fn a_pool_beside_a_raw_volume_on_zimaos() {
    for live in [true, false] {
        let t = with_sdk2(own_machine("ZimaOS"), &label(777, 0, "sdk2"));
        let more = if live {
            imported("tank", 777, "sdk2")
        } else {
            FakeRunner::default()
        };
        let v = own_dump_with("ZimaOS", &t, &[], more).unwrap();
        let p = refused_disks(&planned_on(&v, "vda"));
        assert_eq!(p.len(), 1, "{live}: {p:?}");
        assert_eq!(disks_in(&p[0], "disks"), ["sdk"], "{live}");
        assert_eq!(images_in(&p[0]), one_image("nas/blob", "sdk"), "{live}");
        let left = Layout::from_json(v)
            .unwrap()
            .leave_out_disks(&["sdk".to_string()]);
        assert_eq!(left.problems, Vec::<String>::new(), "{live}");
        assert!(left.notes[0].contains("isn't written, and stays in the backup"));
        let without = own_dump("ZimaOS", &own_machine("ZimaOS"), &[]).unwrap();
        as_without("ZimaOS", &left.layout, &without, "vda");
    }
}

/// What load says against leaving DISKS of V out.
fn against(v: &Value, disks: &[&str]) -> Vec<String> {
    let disks: Vec<String> = disks.iter().map(ToString::to_string).collect();
    let l = Layout::from_json(v.clone()).unwrap();
    l.leave_out_disks(&disks).problems
}

/// KDE Linux with a part of the pool tank on sdk1, and another, OTHER, on sdl1;
/// ZPOOL has it imported, or not.
fn on_two(other: &[u8], zpool: FakeRunner) -> (Tree, Value) {
    let t = kdelinux::kdelinux_tree(true);
    pool_disk(&t, "sdk", (8, 160), &pool("tank", 777, 0, "sdk1"));
    data_disk(&t, "sdl", (8, 176), &mbr_disk(other));
    let v = run(&t, true, kde_and(zpool));
    (t, v)
}

/// The label of a hot spare (STATE 3) or a cache device (4), which has no
/// pool's name.
fn aux(state: u64) -> Vec<u8> {
    let cfg = format!(r#"{{"version": 5000, "state": {state}, "guid": 5}}"#);
    zfs::pack::vdev(64 * MIB, &crate::json::parse(&cfg).unwrap())
}

/// A pool on two data disks, a mirror or with its log, cache or spare on the
/// other: both are to be left out, and load takes that; one alone is refused,
/// and the other named.  Of one not imported too, as its labels have it.
#[test]
fn a_pool_on_two_disks_is_left_out_with_both() {
    let more = |class: &str| {
        let more = format!(r#", "{class}": {{{}}}"#, vdev("sdl1"));
        imported_with("tank", 777, "sdk1", &more)
    };
    let half = || label(777, 0, "sdl1");
    for (what, other, zpool) in [
        ("mirror", half(), paired("mirror", "sdk1", "sdl1")),
        ("log", half(), more("logs")),
        ("cache", aux(4), more("l2cache")),
        ("spare", aux(3), more("spares")),
        ("exported", half(), FakeRunner::default()),
        // (An offlined half, or one that was detached: its label alone has it.)
        ("lost", half(), imported("tank", 777, "sdk1")),
    ] {
        let (t, v) = on_two(&other, zpool);
        let p = refused_disks(&planned_on(&v, "nvme0n1"));
        assert_eq!(p.len(), 1, "{what}: {p:?}");
        assert_eq!(disks_in(&p[0], "disks"), ["sdk", "sdl"], "{what}");
        for (one, other) in [("sdk", "sdl"), ("sdl", "sdk")] {
            let no = against(&v, &[one]);
            assert_eq!(no.len(), 1, "{what} {one}: {no:?}");
            let says = match (what, one) {
                ("lost", "sdl") => "sdl1 has an old part of the ZFS pool tank, which is on sdk1 and isn't left out".to_string(),
                ("lost", _) => "sdl1 (not left out) has an old part of the ZFS pool tank, which is on sdk1; bko-holt".to_string(),
                _ => format!("ZFS pool tank is on kept and left-out disks (it is on {other}1 too)"),
            };
            let way = format!("; give --leave-out-disk {other} too");
            assert!(no[0].contains(&says) && no[0].ends_with(&way), "{what}: {no:?}");
            assert!(!takes(&v, &t, &[SYS], &[LEAVE, one]).0, "{what} {one}");
        }
        let (ok, text) = takes(&v, &t, &[SYS], &[LEAVE, "sdk", LEAVE, "sdl"]);
        assert!(ok && !text.contains("zpool create"), "{what}: {text}");
        // Nor does the system go onto one of them.
        let args = in_place(&[("nvme0n1", "vdd")]);
        let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
        args.extend([LEAVE, "sdk", LEAVE, "sdl"]);
        let (code, text) = load(&v, &itself(&t, &[SDK]), &args);
        let says = "the target is sdk, which --leave-out-disk leaves untouched; refused";
        assert!(code == EXIT_PLAN_PROBLEMS && text.contains(says), "{what}: {text}");
    }
    // Nothing tells whose a spare is, if its pool isn't imported: each disk may
    // be left out alone, and the other is still refused for itself.
    let (t, v) = on_two(&aux(3), FakeRunner::default());
    for (one, other) in [("sdk", "sdl"), ("sdl", "sdk")] {
        assert_eq!(against(&v, &[one]), Vec::<String>::new());
        let rest = Layout::from_json(v.clone())
            .unwrap()
            .leave_out_disks(&[one.to_string()]);
        let p = refused_disks(&plan_on(&rest.layout, &[("nvme0n1", "vdc")]));
        assert_eq!(p.len(), 1, "{one}");
        assert_eq!(disks_in(&p[0], "disks"), [other], "{one}");
    }
    assert!(takes(&v, &t, &[SYS], &[LEAVE, "sdk", LEAVE, "sdl"]).0);
}

/// A spare or a cache device that is a whole disk, with no partition table and
/// no serial: its label has no pool's GUID, but its own tells that it is the disk
/// left out, and the system doesn't go onto it.  Onto another pool's it does.
#[test]
fn a_left_out_spare_is_no_target() {
    for (state, class) in [(3, "spares"), (4, "l2cache")] {
        let t = kdelinux::kdelinux_tree(true);
        pool_disk(&t, "sdk", (8, 160), &pool("tank", 777, 0, "sdk1"));
        let on = |guid: u64| {
            let cfg = format!(r#"{{"version": 5000, "state": {state}, "guid": {guid}}}"#);
            let mut img = zfs::pack::vdev(64 * MIB, &crate::json::parse(&cfg).unwrap());
            img.resize(200 * MIB, 0);
            img
        };
        t.disk("sdl", "8:176", &on(5), 512);
        let more = format!(r#", "{class}": {{{}}}"#, vdev("sdl"));
        let v = run(&t, true, kde_and(imported_with("tank", 777, "sdk1", &more)));
        let args = in_place(&[("nvme0n1", "vdd")]);
        let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
        args.extend([LEAVE, "sdk", LEAVE, "sdl"]);
        let r = rescue(&["vdd"]);
        for (guid, refused) in [(5, true), (6, false)] {
            r.disk("vdd", "253:0", &on(guid), 512);
            let (code, text) = load(&v, &r, &args);
            let says = "the target is sdl, which --leave-out-disk leaves untouched; refused";
            assert_eq!(text.contains(says), refused, "{class} {guid}: {text}");
            assert_eq!(code == EXIT_PLAN_PROBLEMS, refused, "{class} {guid}: {text}");
        }
    }
}

/// One with a part on the system's own disk, imported or not: its data disk
/// can't be left out, and neither load nor dump says that it can.
#[test]
fn a_pool_partly_on_the_systems_disk_is_not_left_out() {
    for live in [true, false] {
        let t = kdelinux::kdelinux_tree(true);
        pool_disk(&t, "sdl", (8, 176), &pool("tank", 777, 0, "sdl1"));
        let p = extra_of(&t, "nvme0n1", None, [ZFS, "zfs"], &label(777, 0, "x"));
        let r = if live {
            paired("mirror", "sdl1", &p)
        } else {
            FakeRunner::default()
        };
        let v = run(&t, true, kde_and(r));
        let no = against(&v, &["sdl"]);
        assert_eq!(no.len(), 1, "{live}: {no:?}");
        let says = format!("(it is on {p} too); bko-holt load can't do half of it");
        assert!(no[0].ends_with(&says), "{live}: {no:?}");
        let refused = refused_disks(&planned(&v));
        assert_eq!(refused.len(), 1, "{live}: {refused:?}");
        assert_eq!(disks_in(&refused[0], "disks"), Vec::<String>::new());
        let way = "; load can't leave it out, as what is there is partly on nvme0n1: dump again with --only-disk nvme0n1";
        assert!(refused[0].text.contains(way), "{live}: {}", refused[0].text);
        for (w, accept) in refusals(&v) {
            assert!(!w.contains(LEAVE) && accept.as_deref() != Some(LEAVE), "{live}: {w}");
        }
        assert!(!takes(&v, &t, &[SYS], &[LEAVE, "sdl"]).0, "{live}");
    }
}

/// A pool that was imported with a device that the dump doesn't have, as the
/// other half's disk was left out of it, or as zpool names a cache by a path of
/// its own: nothing tells that the pool is on no kept disk, so its disk can't be
/// left out, and load and dump say why.
#[test]
fn a_pool_with_a_device_that_the_dump_lacks_is_not_left_out() {
    let half = || {
        let t = kdelinux::kdelinux_tree(true);
        pool_disk(&t, "sdk", (8, 160), &pool("tank", 777, 0, "sdk1"));
        pool_disk(&t, "sdl", (8, 176), &pool("tank", 777, 0, "sdl1"));
        let v = dump_of(&t, kde_and(paired("mirror", "sdk1", "sdl1")), &[], &["sdl"]);
        (t, v)
    };
    let cache = || {
        let t = kdelinux::kdelinux_tree(true);
        pool_disk(&t, "sdk", (8, 160), &pool("tank", 777, 0, "sdk1"));
        let more = format!(r#", "l2cache": {{{}}}"#, vdev("disk/by-vdev/shelf-3"));
        let v = run(&t, true, kde_and(imported_with("tank", 777, "sdk1", &more)));
        (t, v)
    };
    for ((t, v), dev) in [(half(), "/dev/sdl1"), (cache(), "/dev/disk/by-vdev/shelf-3")] {
        let why = format!("the ZFS pool tank has a device that the dump doesn't have ({dev})");
        assert_eq!(
            against(&v, &["sdk"]),
            [format!("--leave-out-disk: {why}, so whether all of it is on left-out disks isn't known; bko-holt load leaves out only a whole pool")]
        );
        let p = refused_disks(&planned_on(&v, "nvme0n1"));
        assert_eq!(p.len(), 1, "{dev}: {p:?}");
        assert_eq!(disks_in(&p[0], "disks"), Vec::<String>::new(), "{dev}");
        let way = format!("load can't leave it out, as {why}: dump again with --only-disk nvme0n1");
        assert!(p[0].text.contains(&way), "{}", p[0].text);
        let (w, accept) = dump_warning(&v).unwrap();
        assert!(w.contains(&way) && accept.is_none(), "{w}");
        assert!(!takes(&v, &t, &[SYS], &[LEAVE, "sdk"]).0, "{dev}");
    }
}

/// On `SteamOS`, a pool on a partition of the user's on its own disk, and on a
/// data disk an old half of it that the pool no longer has.  The new pool gets
/// the old one's GUID, so the disk isn't left out; the texts say that it is an
/// old part.
#[test]
fn an_old_part_of_a_pool_that_stays_is_not_left_out() {
    let st = steamos::Steam::default();
    let t = steamos::steamos_tree(st);
    let p = extra_of(&t, "vda", None, [ZFS, "zfs"], &label(777, 0, "x"));
    pool_disk(&t, "sdk", (8, 160), &pool("tank", 777, 0, "sdk1"));
    let v = run(&t, true, with_tank(steamos::steamos_runner(st), &p));
    let why = format!("sdk1 has an old part of the ZFS pool tank, which is on {p}");
    assert_eq!(
        against(&v, &["sdk"]),
        [format!("--leave-out-disk: {why} and isn't left out; bko-holt load leaves out only a whole pool")]
    );
    let refused = refused_disks(&planned_on(&v, "vda"));
    assert_eq!(refused.len(), 1, "{refused:?}");
    let way = format!("load can't leave it out, as {why}: dump again with --only-disk vda");
    assert!(refused[0].text.contains(&way), "{}", refused[0].text);
}

/// The other way round: all of the pool is on a data disk, and the system's own
/// has an old half of it.  The disk isn't left out; load and dump say that it is
/// an old part, and nothing says that the pool wasn't imported.
#[test]
fn a_pool_with_an_old_part_on_the_systems_disk_is_not_left_out() {
    let t = kdelinux::kdelinux_tree(true);
    pool_disk(&t, "sdk", (8, 160), &pool("tank", 777, 0, "sdk1"));
    let p = extra_of(&t, "nvme0n1", None, [ZFS, "zfs"], &label(777, 0, "x"));
    let v = run(&t, true, kde_and(imported("tank", 777, "sdk1")));
    let part = "has an old part of the ZFS pool tank, which is on sdk1";
    let no = format!("--leave-out-disk: {p} (not left out) {part}; bko-holt load leaves out only a whole pool");
    assert_eq!(against(&v, &["sdk"]), [no.clone()]);
    let (ok, text) = takes(&v, &t, &[SYS], &[LEAVE, "sdk"]);
    assert!(!ok && text.contains(&no), "{text}");
    assert!(!text.contains("wasn't imported"), "{text}");
    let refused = refused_disks(&planned_on(&v, "nvme0n1"));
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(disks_in(&refused[0], "disks"), Vec::<String>::new());
    let way = format!("load can't leave it out, as {p} {part} (if that old part isn't wanted, clear the labels on {p} first, with `zpool labelclear -f`): dump again with --only-disk nvme0n1 once no ZFS pool there is in use (`zpool export tank`)");
    assert!(refused[0].text.contains(&way), "{}", refused[0].text);
    let (w, accept) = dump_warning(&v).unwrap();
    assert!(w.contains(&way) && accept.is_none(), "{w}");
}

/// A pool still imported on a disk that --only-disk left out: load refuses the
/// dump, which says to export it first.
#[test]
fn a_pool_to_export_before_the_disks_are_left_out_of_a_dump() {
    let t = kdelinux::kdelinux_tree(true);
    pool_disk(&t, "sdl", (8, 176), &pool("tank", 777, 0, "sdl1"));
    let v = dump_of(&t, kde_and(imported("tank", 777, "sdl1")), &["nvme0n1"], &[]);
    let said = "KDE Linux: the ZFS pool tank is imported, but the dump has no device for its /dev/sdl1: bko-holt load refuses this layout; its files aren't in the backup, so export it (`zpool export tank`), then dump and back up again";
    assert_eq!(refusals(&v), [(said.to_string(), None)]);
    assert!(!takes(&v, &t, &[SYS], &[]).0);
    let v = dump_of(&t, kdelinux::kdelinux_runner(), &["nvme0n1"], &[]);
    assert_eq!(refusals(&v), []);
    assert!(takes(&v, &t, &[SYS], &[]).0);
}

/// One whose disk can't be left out, as a device of it is on the tree's disk
/// too (a cache alone, or half of a mirror), or as the backup has the image of
/// a raw partition beside it: dump warns of it, and load refuses it, until
/// --accept-empty names one of its devices.
#[test]
fn a_pool_whose_disk_cant_be_left_out_is_refused_until_accepted() {
    const USR: &str = "8484680c-9521-48c6-9c11-b0720656f69e";
    let dev = |d: &str| {
        format!(r#""/dev/{d}": {{"name": "/dev/{d}", "vdev_type": "disk", "path": "/dev/{d}"}}"#)
    };
    let two = |cache: bool| {
        let t = kdelinux::kdelinux_tree(true);
        tank_disk(&t, cache);
        let aux = crate::json::parse(r#"{"version": 5000, "state": 4, "guid": 5}"#).unwrap();
        let on = if cache {
            zfs::pack::vdev(64 * MIB, &aux)
        } else {
            label(777, 0, "x")
        };
        let p = extra_of(&t, "nvme0n1", None, [ZFS, "zfs"], &on);
        let share = "mapper/nas-share";
        let mut r = kdelinux::kdelinux_runner();
        r.answers.extend(if cache {
            let more = format!(r#", "l2cache": {{{}}}"#, dev(&p));
            imported_with("tank", 777, share, &more).answers
        } else {
            let mut r = imported("tank", 777, share);
            let status = r.answers.iter_mut().find(|(k, _)| k.starts_with("zpool status"));
            let status = status.unwrap().1;
            let one = dev(share);
            let mirror = format!(
                r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{one}, {}}}}}"#,
                dev(&p)
            );
            *status = status.replace(&one, &mirror);
            r.answers
        });
        let v = run(&t, true, r);
        (t, v, format!("nas/share and {p}"), "nas/share", p)
    };
    let usr = {
        let t = kdelinux::kdelinux_tree(true);
        let mut img = vec![0u8; 80 * MIB];
        let id = |n: u8| format!("{n}a7a7a7a-1111-4222-8333-444455556666");
        let (a, b, disk_guid) = (id(7), id(8), id(9));
        let parts = vec![
            (USR, a.as_str(), 2048, 4095, 0, "usr"),
            (LINUX, b.as_str(), 4096, 4096 + 131_071, 0, "data"),
        ];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: &disk_guid,
                parts,
            },
        );
        img[MIB..MIB + 10].copy_from_slice(b"some bytes");
        put(&mut img, 4096, &label(777, 0, "sdk2"));
        t.disk("sdk", "8:160", &img, 512)
            .partition("sdk", "sdk1", "8:161", 1, 2048, 2048, &img)
            .partition("sdk", "sdk2", "8:162", 2, 4096, 131_072, &img);
        mounted(&t, TANK);
        let v = run(&t, true, with_tank(kdelinux::kdelinux_runner(), "sdk2"));
        (t, v, "sdk2".to_string(), "sdk2", "sdk2".to_string())
    };
    for (t, v, on, name, other) in [two(true), two(false), usr] {
        let said = refusals(&v);
        assert_eq!(said.len(), 1, "{on}: {said:?}");
        let (w, accept) = &said[0];
        assert!(
            w.contains(&format!("the ZFS pool tank on {on}, which was ")),
            "{w}"
        );
        let end = format!(
            "would come back EMPTY: bko-holt load refuses this layout unless given --accept-empty {name}"
        );
        assert!(w.ends_with(&end), "{w}");
        assert_eq!(accept.as_deref(), Some("--accept-empty"));
        let p = refused_disks(&planned_on(&v, "nvme0n1"));
        assert_eq!(p.len(), 1, "{on}: {p:?}");
        assert_eq!(disks_in(&p[0], "disks"), Vec::<String>::new());
        let (ok, text) = takes(&v, &t, &[SYS, SDK], &[]);
        assert!(!ok && text.contains(&p[0].text), "{on}: {text}");
        for name in [name, other.as_str()] {
            let (ok, text) = takes(&v, &t, &[SYS, SDK], &["--accept-empty", name]);
            assert!(ok && text.contains("zpool create"), "{name}: {text}");
        }
    }
}

/// The type of a partition with a ZFS pool.
const ZFS: &str = "6a898cc3-1dd2-11b2-99a6-080020736631";

/// Load's problems of V on T with ARGS and MORE: the texts of
/// `disk_not_in_backup`, and of the others.
fn kept_and_others(v: &Value, t: &Tree, args: &[String], more: &[&str]) -> [Vec<String>; 2] {
    let p = problems(v, t, args, more).into_iter();
    let (kept, other): (Vec<_>, Vec<_>) = p.partition(|p| p.code == ProblemCode::DiskNotInBackup);
    [kept, other].map(|p| p.into_iter().map(|p| p.text).collect())
}

/// One wholly on the system's own disk, with a dataset mounted or not (the
/// user, 2026-12-25): the dump warns of it, and load refuses it, in place and
/// onto a new disk, until --accept-empty names it; then it is made, empty, and
/// a note says so.
#[test]
fn a_pool_on_the_systems_own_disk_is_refused_until_accepted() {
    for at_tank in [true, false] {
        for (os, disk, t) in that_take_extra() {
            let dev = extra_of(&t, disk, None, [ZFS, "zfs"], &label(777, 0, "x"));
            if at_tank {
                mounted(&t, TANK);
            }
            let v = dump_of_os_with(os, &t, imported("tank", 777, &dev));
            assert_eq!(dump_refused(&v), None, "{os}");
            let (_, tree) = crate::load::unbacked::own_tree(&v).unwrap();
            let was = if at_tank {
                "mounted at /tank"
            } else {
                "imported"
            };
            let what = format!(
                "{os}: the ZFS pool tank on {dev}, which was {was}, isn't in the backup ({tree}) and would come back EMPTY"
            );
            let warned = format!(
                "{what}: bko-holt load refuses this layout unless given --accept-empty {dev}"
            );
            let accept = Some("--accept-empty".to_string());
            assert_eq!(refusals(&v), [(warned, accept)], "{os}");
            let refused = format!(
                "{what}; load can't leave its disks out, as they have what the backup is of too: copy off what it holds, then give --accept-empty {dev} to restore with the pool made anew, empty"
            );
            let disks = [(disk, "vdc")];
            let new = ["--map".to_string(), format!("{disk}=vdc")];
            for (on, args) in [
                (itself(&t, &disks), in_place(&disks)),
                (rescue(&["vdc"]), new.to_vec()),
            ] {
                let [kept, other] = kept_and_others(&v, &on, &args, &[]);
                assert_eq!(kept, std::slice::from_ref(&refused), "{os} {args:?}");
                let yes = ["--accept-empty", dev.as_str()];
                let [kept, still] = kept_and_others(&v, &on, &args, &yes);
                assert_eq!((kept, &still), (vec![], &other), "{os} {args:?}");
                // (The other two's partitions are too small for what is in them.)
                let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
                assert_eq!(load(&v, &on, &args).0, EXIT_PLAN_PROBLEMS, "{os}");
                args.extend(yes);
                let (code, text) = load(&v, &on, &args);
                assert_eq!(code == EXIT_OK, os == "KDE Linux", "{os}: {text}");
                let note = format!("{what}: --accept-empty was given for it");
                assert!(text.contains(&note), "{os}: {text}");
                if code == EXIT_OK {
                    assert!(text.contains("zpool create"), "{text}");
                }
            }
        }
    }
}

/// Of two there, --accept-empty for one doesn't answer for the other.
#[test]
fn two_pools_on_the_systems_own_disk_are_each_accepted_alone() {
    // (Tiny Hat's MBR has no room for two more partitions.)
    let all = that_take_extra().into_iter();
    for (os, disk, t) in all.filter(|x| x.0 != "Tiny Hat") {
        let vault = zfs::pack::vdev(64 * MIB, &pool("vault", 888, 0, "y"));
        let a = extra_of(&t, disk, None, [ZFS, "zfs"], &label(777, 0, "x"));
        let b = extra_of(&t, disk, None, [ZFS, "zfs"], &vault);
        let mut r = imported("tank", 777, &a);
        r.answers.extend(imported("vault", 888, &b).answers);
        let r = r.with("zpool list -H -o name", "tank\nvault\n");
        let v = dump_of_os_with(os, &t, r);
        assert_eq!(refusals(&v).len(), 2, "{os}: {:?}", refusals(&v));
        let disks = [(disk, "vdc")];
        let (on, args) = (itself(&t, &disks), in_place(&disks));
        let left = |yes: &[&String]| {
            let yes = yes.iter().flat_map(|d| ["--accept-empty", d.as_str()]);
            let yes: Vec<&str> = yes.collect();
            let [kept, _] = kept_and_others(&v, &on, &args, &yes);
            let of = |p: &String| ["tank", "vault"].map(|n| p.contains(&format!("pool {n} on ")));
            kept.iter().map(of).collect::<Vec<_>>()
        };
        assert_eq!(left(&[]).len(), 2, "{os}");
        assert_eq!(left(&[&a]), [[false, true]], "{os}");
        assert_eq!(left(&[&b]), [[true, false]], "{os}");
        assert_eq!(left(&[&a, &b]).len(), 0, "{os}");
    }
}

/// KDE Linux's answers and R's.
fn kde_and(r: FakeRunner) -> FakeRunner {
    let mut k = kdelinux::kdelinux_runner();
    k.answers.extend(r.answers);
    k
}

/// How `zpool status` has the vdev DEV.
fn vdev(dev: &str) -> String {
    format!(r#""/dev/{dev}": {{"name": "/dev/{dev}", "vdev_type": "disk", "path": "/dev/{dev}"}}"#)
}

/// The pool tank imported on a vdev TY-0 of A and B.
fn paired(ty: &str, a: &str, b: &str) -> FakeRunner {
    let mut r = imported("tank", 777, a);
    let mut all = r.answers.iter_mut();
    let status = all.find(|(k, _)| k.starts_with("zpool status")).unwrap().1;
    let both = format!(
        r#""{ty}-0": {{"name": "{ty}-0", "vdev_type": "{ty}", "vdevs": {{{}, {}}}}}"#,
        vdev(a),
        vdev(b)
    );
    *status = status.replace(&vdev(a), &both);
    r
}

/// An MBR disk of 66 MiB with CONTENT on its one partition.
fn whole(content: &[u8]) -> Vec<u8> {
    let mut img = vec![0u8; 66 * MIB];
    mbr_entry(&mut img[..512], 0, 0, 0x83, 2048, 131_072);
    put(&mut img, 2048, content);
    img
}

/// The options that answer what the dump V says load refuses.
fn answers(v: &Value) -> Vec<Option<String>> {
    refusals(v).into_iter().map(|(_, a)| a).collect()
}

const LEAVE: &str = "--leave-out-disk";
const EMPTY: &str = "--accept-empty";

/// One on a volume of another pool is on that one's disks: on a data disk it is left out with it and has no refusal of its
/// own; a volume's on the system's disk has.
#[test]
fn a_pool_on_a_volume_is_on_the_disks_under_it() {
    let inner = zfs::pack::vdev(64 * MIB, &pool("inner", 999, 0, "zd0"));
    // (ZFS makes partitions on a volume that it is given whole.)
    for (own, part) in [(false, false), (false, true), (true, false), (true, true)] {
        let t = kdelinux::kdelinux_tree(true);
        let on = if own {
            extra_of(&t, "nvme0n1", None, [ZFS, "zfs"], &label(777, 0, "x"))
        } else {
            tank_disk(&t, false);
            "mapper/nas-share".to_string()
        };
        let dev = if part {
            let img = whole(&inner);
            t.disk("zd0", "230:0", &img, 512)
                .partition("zd0", "zd0p1", "259:9", 1, 2048, 131_072, &img);
            "zd0p1"
        } else {
            t.disk("zd0", "230:0", &inner, 512);
            "zd0"
        };
        t.file("/run/udev/data/b230:0", "S:zvol/tank/vol\n");
        let mut r = imported("tank", 777, &on);
        r.answers.extend(imported("inner", 999, dev).answers);
        let r = r.with("zpool list -H -o name", "tank\ninner\n");
        let v = run(&t, true, kde_and(r));
        let what = format!("{own} {part}: {:?}", refusals(&v));
        let options = |all: &[Option<&str>]| {
            let all: Vec<_> = all.iter().map(|a| a.map(String::from)).collect();
            assert_eq!(answers(&v), all, "{what}");
        };
        if !own {
            options(&[Some(LEAVE)]);
            assert_eq!(refused_disks(&planned_on(&v, "nvme0n1")).len(), 1, "{what}");
            let (ok, text) = takes(&v, &t, &[SYS], &[LEAVE, "sdk"]);
            assert!(ok && !text.contains("zpool create"), "{what}: {text}");
            continue;
        }
        options(&[Some(EMPTY), Some(EMPTY).filter(|_| !part)]);
        let [kept, _] = kept_and_others(&v, &itself(&t, &[SYS]), &in_place(&[SYS]), &[]);
        assert_eq!(kept.len(), if part { 1 } else { 2 }, "{what}: {kept:?}");
        assert!(!takes(&v, &t, &[SYS], &[EMPTY, &on]).0, "{what}");
        if !part {
            let (ok, text) = takes(&v, &t, &[SYS], &[EMPTY, &on, EMPTY, dev]);
            assert!(ok, "{what}: {text}");
            let made = text.lines().filter(|l| l.contains("zpool create"));
            assert_eq!(made.count(), 2, "{text}");
        }
    }
}

/// What is on a partition of an array is on the array's disks: a pool, a LUKS
/// container or a volume group there goes with both, and with one alone it is
/// refused.  One with a volume that the backup has the image of too, as load
/// makes no partition of an array.
#[test]
fn what_is_on_an_arrays_partition_is_left_out_with_its_disks() {
    let id = uuid(0x4c);
    let luks = crate::probe::luks::sample::luks2(&id, "");
    let dm = format!("CRYPT-LUKS2-{}-secret", id.replace('-', ""));
    let pv = |lv: Option<&[u8]>| {
        let t = kdelinux::kdelinux_tree(true);
        lvm_disk(&t, &[]);
        let sdk = std::fs::read(t.p("/dev/sdk")).unwrap();
        let blob = std::fs::read(t.p("/dev/dm-20")).unwrap();
        (sdk[MIB..65 * MIB].to_vec(), lv.map_or(blob, <[u8]>::to_vec))
    };
    let vm = pv(None);
    let share = pv(Some(&ext4(0x44, "share")));
    let lv = "LVM-Nasvggaaaabbbbccccddddeeeeffffffblobxxaaaabbbbccccddddeeeeffffff";
    let ext = ext4(0x45, "x");
    for (what, on, upper) in [
        ("pool", &label(777, 0, "md0p1"), None),
        ("ext4", &ext, None),
        ("luks", &luks, Some((["secret", dm.as_str()], &ext))),
        ("lvm", &share.0, Some((["nas-blob", lv], &share.1))),
        ("raw volume", &vm.0, Some((["nas-blob", lv], &vm.1))),
    ] {
        let t = kdelinux::kdelinux_tree(true);
        let img = whole(on);
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&[0u8; 512]));
        data_disk(&t, "sdl", (8, 176), &mbr_disk(&[0u8; 512]));
        array(&t, "1.2", &["sdk1", "sdl1"], &img);
        t.partition("md0", "md0p1", "259:0", 1, 2048, 131_072, &img);
        if let Some(([name, uuid], img)) = upper {
            let dev = "dm-30";
            t.disk(dev, "251:30", img, 512)
                .file("/sys/block/dm-30/dm/name", format!("{name}\n"))
                .file("/sys/block/dm-30/dm/uuid", format!("{uuid}\n"))
                .symlink(&format!("/dev/mapper/{name}"), "../dm-30")
                .file("/sys/block/dm-30/slaves/md0p1", "")
                .file("/sys/block/md0/md0p1/holders/dm-30", "");
        }
        let r = if what == "pool" {
            imported("tank", 777, "md0p1")
        } else {
            FakeRunner::default()
        };
        let v = run(&t, true, kde_and(r));
        let marks = answers(&v);
        assert!(marks.contains(&Some(LEAVE.into())), "{what}: {:?}", refusals(&v));
        let p = refused_disks(&planned_on(&v, "nvme0n1"));
        assert_eq!(p.len(), 1, "{what}: {p:?}");
        assert_eq!(disks_in(&p[0], "disks"), ["sdk", "sdl"], "{what}");
        assert_eq!(images_in(&p[0]).len(), usize::from(what == "raw volume"), "{what}");
        for (one, other) in [("sdk", "sdl"), ("sdl", "sdk")] {
            let no = against(&v, &[one]);
            let way = format!("; give --leave-out-disk {other} too");
            assert!(!no.is_empty() && no.iter().all(|n| n.ends_with(&way)), "{what}: {no:?}");
        }
        let (ok, text) = takes(&v, &t, &[SYS], &[LEAVE, "sdk", LEAVE, "sdl"]);
        assert!(ok, "{what}: {text}");
        let v = v.clone();
        let both = ["sdk", "sdl"].map(String::from);
        let left = Layout::from_json(v).unwrap().leave_out_disks(&both).layout;
        for list in [&["dm_devices"][..], &["md_arrays"], &["lvm", "volume_groups"]] {
            let path = [&["storage"][..], list].concat();
            assert_eq!(left.arr(&path).len(), 0, "{what} {list:?}");
        }
        let without = run(&kdelinux::kdelinux_tree(true), true, kde_and(FakeRunner::default()));
        as_without(what, &left, &without, "nvme0n1");
    }
}

/// A data disk with a table that load can't make, a partition of which starts at
/// sector 0: load and dump name all the disks to leave out together, those that
/// bko-rescue is given, say no word of files of theirs in the backup, and load
/// then takes it.  With a part of it on the system's disk neither says to.
#[test]
fn a_table_load_cant_make_names_every_disk_to_leave_out() {
    let at_0 = |t: &Tree, name: &str, minor: u32, on: &[u8]| {
        let mut img = vec![0u8; 66 * MIB];
        put(&mut img, 0, on);
        mbr_entry(&mut img[..512], 0, 0, 0x83, 0, 135_168);
        t.disk(name, &format!("8:{minor}"), &img, 512)
            .partition(name, &format!("{name}1"), &format!("8:{}", minor + 1), 1, 0, 135_168, &img);
    };
    let kde = || kdelinux::kdelinux_tree(true);
    let zeros = [0u8; 512];
    let md = {
        let t = kde();
        at_0(&t, "sdk", 160, &zeros);
        data_disk(&t, "sdl", (8, 176), &mbr_disk(&zeros));
        array(&t, "1.2", &["sdk1", "sdl1"], &ext4_of_48(0x44, "data"));
        mounted(&t, "94 1 9:0 / /media/data rw - ext4 /dev/md0 rw");
        (t, FakeRunner::default())
    };
    let btrfs = {
        let t = kde();
        at_0(&t, "sdk", 160, &btrfs_of_two(1));
        data_disk(&t, "sdl", (8, 176), &mbr_disk(&btrfs_of_two(2)));
        let fs = "/sys/fs/btrfs/e0e1e2e3-e4e5-e6e7-e8e9-eaebecedeeef";
        for d in ["sdk1", "sdl1"] {
            t.file(&format!("{fs}/devices/{d}"), "");
        }
        mounted(&t, "94 1 0:77 / /media/data rw - btrfs /dev/sdk1 rw,subvolid=5,subvol=/");
        (t, FakeRunner::default())
    };
    let zfs = {
        let t = kde();
        at_0(&t, "sdk", 160, &label(777, 0, "sdk1"));
        (t, imported("tank", 777, "sdk1"))
    };
    for (what, (t, r), disks) in [
        ("md", md, &["sdk", "sdl"][..]),
        ("btrfs", btrfs, &["sdk", "sdl"]),
        ("zfs", zfs, &["sdk"]),
    ] {
        let v = run(&t, true, kde_and(r));
        let flags = format!("{LEAVE} {}", disks.join(&format!(" {LEAVE} ")));
        let b = planned_on(&v, "nvme0n1");
        let p: Vec<_> = b.problems.iter().filter(|p| p.contains("can't make such a table")).collect();
        assert_eq!(p.len(), 1, "{what}: {:?}", b.problems);
        assert!(p[0].contains(&format!("give load {flags} to restore without")), "{what}: {}", p[0]);
        assert_eq!(disks_in(&refused_disks(&b)[0], "disks"), disks, "{what}");
        let said = refusals(&v);
        let w: Vec<_> = said.iter().filter(|(w, _)| w.contains("can't make such a table")).collect();
        assert_eq!(w.len(), 1, "{what}: {said:?}");
        assert!(w[0].0.contains(&format!("({flags})")), "{what}: {}", w[0].0);
        assert_eq!(w[0].1.as_deref(), Some(LEAVE), "{what}");
        for text in [p[0].as_str(), &w[0].0] {
            assert!(!text.contains("filesystem above") && !text.contains("by hand"), "{what}: {text}");
        }
        let args: Vec<&str> = disks.iter().flat_map(|d| [LEAVE, *d]).collect();
        let (ok, text) = takes(&v, &t, &[SYS], &args);
        assert!(ok, "{what}: {text}");
    }
    let t = kde();
    at_0(&t, "sdk", 160, &label(777, 0, "sdk1"));
    let p = extra_of(&t, "nvme0n1", None, [ZFS, "zfs"], &label(777, 0, "x"));
    let v = run(&t, true, kde_and(paired("mirror", "sdk1", &p)));
    let b = planned_on(&v, "nvme0n1");
    let said = refusals(&v).into_iter().map(|(w, _)| w);
    let said = said.chain(b.problems.iter().cloned());
    let said: Vec<String> = said.filter(|w| w.contains("can't make such a table")).collect();
    assert_eq!(said.len(), 2, "{said:?}");
    let way = "load can't leave it out, as what is there is partly on nvme0n1: dump again with --only-disk nvme0n1";
    assert!(said.iter().all(|w| w.contains(way) && !w.contains(LEAVE)), "{said:?}");
}

/// One on the system's disk that load can't make, whatever it is told, isn't
/// said to come back empty with --accept-empty: load has its own refusal, and
/// the dump names no option.
#[test]
fn a_pool_that_load_cant_make_is_not_one_to_accept() {
    let kde = || kdelinux::kdelinux_tree(true);
    let own = |t: &Tree| extra_of(t, "nvme0n1", None, [ZFS, "zfs"], &label(777, 0, "x"));
    let array = {
        let t = kde();
        let img = whole(&label(777, 0, "md0p1"));
        layers::On::Md.put(&t, "nvme0n1", &img, None);
        t.partition("md0", "md0p1", "259:0", 1, 2048, 131_072, &img);
        let v = run(&t, true, kde_and(imported("tank", 777, "md0p1")));
        let why = "which nothing in this layout makes";
        (t, v, "md0p1".to_string(), why)
    };
    let plain = {
        let t = kde();
        let dev = extra_of(&t, "nvme0n1", None, [LINUX, ""], &[7u8; 512]);
        t.disk("dm-30", "251:30", &label(777, 0, "mapper/secret"), 512)
            .file("/sys/block/dm-30/dm/name", "secret\n")
            .file("/sys/block/dm-30/dm/uuid", "CRYPT-PLAIN-secret\n")
            .symlink("/dev/mapper/secret", "../dm-30")
            .file(&format!("/sys/block/dm-30/slaves/{dev}"), "")
            .file(&format!("/sys/block/nvme0n1/{dev}/holders/dm-30"), "");
        let v = run(&t, true, kde_and(imported("tank", 777, "mapper/secret")));
        let why = "(plain dm-crypt isn't supported)";
        (t, v, "dm-30".to_string(), why)
    };
    let special = {
        let t = kde();
        let p = own(&t);
        let b = label(777, 0, "y");
        let q = extra_of(&t, "nvme0n1", None, [ZFS, "zfs"], &b);
        let more = format!(r#", "special": {{{}}}"#, vdev(&q));
        let v = run(&t, true, kde_and(imported_with("tank", 777, &p, &more)));
        (t, v, p, "has special vdevs; version 1 doesn't make them")
    };
    // (Its other half's disk was left out of the dump.)
    let half = {
        let t = kde();
        pool_disk(&t, "sdl", (8, 176), &pool("tank", 777, 0, "sdl1"));
        let p = own(&t);
        let r = kde_and(paired("mirror", &p, "sdl1"));
        let v = dump_of(&t, r, &["nvme0n1"], &[]);
        let why = "ZFS vdev /dev/sdl1 isn't a device the layout knows";
        (t, v, p, why)
    };
    for (t, v, dev, why) in [array, plain, special, half] {
        let said = refusals(&v);
        assert_eq!(answers(&v), [None], "{why}: {said:?}");
        assert!(!said[0].0.contains(EMPTY), "{why}: {said:?}");
        let [kept, _] = kept_and_others(&v, &itself(&t, &[SYS]), &in_place(&[SYS]), &[]);
        assert_eq!(kept, Vec::<String>::new(), "{why}");
        for more in [&[][..], &[EMPTY, dev.as_str()]] {
            let (ok, text) = takes(&v, &t, &[SYS], more);
            assert!(!ok && text.contains(why), "{why} {more:?}: {text}");
        }
    }
}

/// Of a pool dumped during `zpool replace`, load makes the one device that it
/// has once that is over, so the other's disk may be left out of the dump: the
/// pool is made, empty, once accepted, and the dump says that alone.
#[test]
fn a_replaced_device_not_in_the_dump_leaves_a_pool_to_accept() {
    let t = kdelinux::kdelinux_tree(true);
    pool_disk(&t, "sdl", (8, 176), &pool("tank", 777, 0, "sdl1"));
    let p = extra_of(&t, "nvme0n1", None, [ZFS, "zfs"], &label(777, 0, "x"));
    let r = kde_and(paired("replacing", "sdl1", &p));
    let v = dump_of(&t, r, &["nvme0n1"], &[]);
    assert_eq!(answers(&v), [Some(EMPTY.to_string())], "{:?}", refusals(&v));
    assert!(!takes(&v, &t, &[SYS], &[]).0);
    let (ok, text) = takes(&v, &t, &[SYS], &[EMPTY, &p]);
    assert!(ok && text.contains("zpool create"), "{text}");
}

/// `SteamOS` only warns of one on its own disk, as of any partition of the
/// user's own there (the user, 2026-12-24).
#[test]
fn a_pool_on_steamos_own_disk_is_only_warned_of() {
    let st = steamos::Steam::default();
    for at_tank in [true, false] {
        let t = steamos::steamos_tree(st);
        let dev = extra_of(&t, "vda", None, [ZFS, "zfs"], &label(777, 0, "x"));
        if at_tank {
            mounted(&t, TANK);
        }
        let v = run(&t, true, with_tank(steamos::steamos_runner(st), &dev));
        assert_eq!(refusals(&v), []);
        let b = plan_on(&Layout::from_json(v.clone()).unwrap(), &[("vda", "vdb")]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let says = format!(
            "SteamOS: WARNING: {dev} (zfs_member) of the system's disk is not in the backup, which is the eight SteamOS partitions only: "
        );
        let notes = b.notes.iter().filter(|n| n.starts_with(&says));
        assert_eq!(notes.count(), 1, "{:?}", b.notes);
        assert!(commands(&b).iter().any(|c| c.contains("zpool create")));
    }
}

/// No own-tree system has its own tree on ZFS: none of them, as it is, has a
/// pool that is refused or warned of.
#[test]
fn an_own_tree_alone_has_no_pool_to_refuse() {
    for (os, disk, v) in own_trees(&|t| share_disk(t, false)) {
        assert_eq!(crate::load::unbacked::pool_warnings(&v), [], "{os}");
        let zfs = crate::load::unbacked::source_devices(&Layout::from_json(v.clone()).unwrap())
            .into_iter()
            .filter(|d| {
                let l = Layout::from_json(v.clone()).unwrap();
                l.content(d).and_then(|c| c.get_str("type").map(str::to_string)).as_deref()
                    == Some("zfs_member")
            });
        assert_eq!(zfs.count(), 0, "{os}");
        let p = refused_disks(&planned_on(&v, disk));
        assert!(p.iter().all(|p| !p.text.contains("ZFS pool")), "{os}: {p:?}");
    }
}

/// Such a pool and one that wasn't imported, on LVs of one disk: each has its
/// own refusal, and --accept-empty for one doesn't answer the other's.
#[test]
fn a_kept_pool_and_one_not_imported_are_each_accepted_alone() {
    let t = kdelinux::kdelinux_tree(true);
    let on = |cfg: &Value| zfs::pack::vdev(64 * MIB, cfg);
    let old = on(&pool("old", 888, 1, "mapper/nas-old"));
    let share = on(&pool("tank", 777, 0, "mapper/nas-share"));
    lvm_disk(&t, &[("share", 16, share), ("old", 16, old)]);
    let aux = crate::json::parse(r#"{"version": 5000, "state": 4, "guid": 5}"#).unwrap();
    let cache = extra_of(&t, "nvme0n1", None, [ZFS, "zfs"], &on(&aux));
    let more = format!(
        r#", "l2cache": {{"/dev/{cache}": {{"name": "/dev/{cache}", "vdev_type": "disk", "path": "/dev/{cache}"}}}}"#
    );
    let mut r = kdelinux::kdelinux_runner();
    let tank = imported_with("tank", 777, "mapper/nas-share", &more);
    r.answers.extend(tank.answers);
    let v = run(&t, true, r);
    // The dump says both; an option answers the first alone there.
    let said = refusals(&v);
    let of = |x: &str| {
        let mut w = said.iter().filter(|(w, _)| w.contains(x));
        let one = w.next().unwrap_or_else(|| panic!("{x}: {said:?}"));
        assert!(w.next().is_none(), "{x}: {said:?}");
        one.1.as_deref()
    };
    assert_eq!(of("the ZFS pool tank on "), Some("--accept-empty"));
    assert_eq!(of("ZFS pool old "), None);

    let (args, rescue) = (in_place(&[SYS, SDK]), itself(&t, &[SYS, SDK]));
    let left = |accept: &[&str]| {
        let accept: Vec<&str> = accept.iter().flat_map(|d| ["--accept-empty", d]).collect();
        problems(&v, &rescue, &args, &accept)
    };
    let codes = |p: &[Problem]| p.iter().map(|p| p.code).collect::<Vec<_>>();
    let (kept, idle) = (ProblemCode::DiskNotInBackup, ProblemCode::ZfsNotImported);
    let both = left(&[]);
    let mut found = codes(&both);
    found.sort_by_key(|c| c.as_str());
    assert_eq!(found, [kept, idle], "{both:?}");
    let old = both.iter().find(|p| p.code == idle).unwrap();
    assert_eq!(old.str_field("pool"), Some("old"));
    let old = old.str_field("dev").unwrap();
    for name in ["nas/share", cache.as_str()] {
        let p = left(&[name]);
        assert_eq!(codes(&p), [idle], "{name}: {p:?}");
    }
    let p = left(&[old]);
    assert_eq!(codes(&p), [kept], "{old}: {p:?}");
    let yes = ["--accept-empty", "nas/share", "--accept-empty", old];
    let (ok, text) = takes(&v, &t, &[SYS, SDK], &yes);
    let made = text.lines().filter(|l| l.contains("zpool create"));
    let made: Vec<&str> = made.filter(|l| !l.starts_with('#')).collect();
    assert!(ok && made.len() == 1, "{text}");
    assert!(made[0].contains(" tank "), "{made:?}");
}

/// An exported pool on the system's disk that has the imported one's name isn't
/// that one: load leaves the other disk out, and does with the exported pool as
/// it did.
#[test]
fn a_namesake_on_the_system_disk_does_not_keep_the_disk_in() {
    let t = kdelinux::kdelinux_tree(true);
    tank_disk(&t, true);
    extra_of(
        &t,
        "nvme0n1",
        None,
        [ZFS, "zfs"],
        &label(888, 1, "nvme0n1p3"),
    );
    let r = with_tank(kdelinux::kdelinux_runner(), "mapper/nas-share");
    let v = run(&t, true, r);
    let l = Layout::from_json(v.clone()).unwrap();
    let left = l.leave_out_disks(&["sdk".to_string()]);
    assert_eq!(left.problems, Vec::<String>::new());
    let (_, accept) = dump_warning(&v).unwrap();
    assert_eq!(accept, Some("--leave-out-disk"));
    // It has its own refusal, where it is, as before.
    let left = ["--leave-out-disk", "sdk"];
    let args = ["--map", "nvme0n1=vdc", left[0], left[1]];
    let (code, text) = load(&v, &rescue(&["vdc"]), &args);
    assert!(code == EXIT_OK && !text.contains("zpool create"), "{text}");
    let stale = "nvme0n1p3: the exported ZFS pool tank (GUID 888) is on ";
    let (ok, text) = takes(&v, &t, &[SYS], &left);
    assert!(!ok && text.contains(stale), "{text}");
    let accept = [left[0], left[1], "--accept-empty", "nvme0n1p3"];
    let (ok, text) = takes(&v, &t, &[SYS], &accept);
    assert!(ok, "{text}");
}

/// With swap made over that exported pool's labels, load refuses it as another
/// pool than the imported one, and the disk left out changes nothing of that.
#[test]
fn a_namesake_under_something_else_is_one_with_the_disk_left_out_too() {
    let t = kdelinux::kdelinux_tree(true);
    tank_disk(&t, true);
    let swap = crate::probe::misc::sample::swap(16384, "");
    let over = made_over(&pool("tank", 888, 1, "nvme0n1p3"), &swap);
    extra_of(&t, "nvme0n1", None, [SWAP, "swap"], &over);
    let r = with_tank(kdelinux::kdelinux_runner(), "mapper/nas-share");
    let v = run(&t, true, r);
    let says = "nvme0n1p3 has the labels of a ZFS pool tank that wasn't imported when the dump was made (the imported tank is another), and ";
    let of_it = |disks: &[(&str, &str)], more: &[&str]| {
        let mut p = problems(&v, &itself(&t, disks), &in_place(disks), more);
        p.retain(|p| {
            p.text.contains("labels of a ZFS pool") || p.code == ProblemCode::ZfsNotImported
        });
        p.into_iter().map(|p| p.text).collect::<Vec<_>>()
    };
    let with = of_it(&[SYS, SDK], &[]);
    assert!(with.len() == 1 && with[0].starts_with(says), "{with:?}");
    assert_eq!(of_it(&[SYS], &["--leave-out-disk", "sdk"]), with);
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
