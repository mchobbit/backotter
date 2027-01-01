//! ZFS as Linux's root: the debian13-zfs guest, Debian 13 machines without
//! zpool or zfs, and the 2026-12-14 audit's ZFS pool fidelity cases.

use super::{MIB, arr, put, run, s, u, zfs_root_tree};
use crate::json::Value;
use crate::parttable::build::mbr_entry;
use crate::probe::{luks, md, zfs};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

/// The debian13-zfs test guest read back.
#[test]
fn zfs_root() {
    let (t, runner) = zfs_root_tree();
    let v = run(&t, true, runner);
    let p3 = v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap();
    assert_eq!(s(p3, &["type_name"]), "Solaris");
    assert_eq!(s(p3, &["content", "type"]), "zfs_member");
    assert_eq!(s(p3, &["content", "label"]), "rpool");
    assert_eq!(u(p3, &["content", "labels_valid"]), 4);
    let pool = v.at(&["storage", "zfs", "pools_from_labels", "0"]).unwrap();
    assert_eq!(s(pool, &["name"]), "rpool");
    assert_eq!(s(pool, &["pool_guid"]), "777");
    assert_eq!(s(pool, &["top_level_vdevs", "0", "path"]), "/dev/vda3");
    assert_eq!(arr(pool, &["member_devices"])[0].as_str(), Some("vda3"));
    assert_eq!(
        u(&v, &["storage", "zfs", "zpool_cache", "rpool", "pool_guid"]),
        777
    );
    let tools = v.at(&["storage", "zfs", "tools"]).unwrap();
    assert_eq!(
        s(tools, &["imported_pools", "0", "properties", "ashift"]),
        "12"
    );
    assert!(
        tools
            .at(&["imported_pools", "0", "properties", "free"])
            .is_none()
    );
    // The pool's figures beside its properties (RT10m): those zpool get
    // gave, null for one it didn't.
    assert_eq!(u(tools, &["imported_pools", "0", "size"]), 62_277_025_792);
    assert_eq!(u(tools, &["imported_pools", "0", "free"]), 1);
    assert!(
        tools
            .at(&["imported_pools", "0", "allocated"])
            .unwrap()
            .is_null()
    );
    assert_eq!(
        s(tools, &["imported_pools", "0", "features", "encryption"]),
        "enabled"
    );
    assert_eq!(s(tools, &["datasets", "1", "name"]), "rpool/ROOT/debian");
    assert_eq!(s(tools, &["datasets", "1", "canmount"]), "noauto");
    assert_eq!(u(tools, &["datasets", "1", "recordsize"]), 131_072);
    assert!(tools.at(&["datasets", "1", "volsize"]).unwrap().is_null());
    assert_eq!(s(tools, &["datasets", "1", "casesensitivity"]), "sensitive");
    // Every local property, user properties too, with its source.
    assert_eq!(
        s(tools, &["datasets", "1", "properties", "canmount", "value"]),
        "noauto"
    );
    assert_eq!(
        s(
            tools,
            &["datasets", "0", "properties", "com.example:tag", "value"]
        ),
        "x y"
    );
    assert_eq!(
        s(
            tools,
            &["datasets", "0", "properties", "compression", "source"]
        ),
        "local"
    );
    assert!(
        tools
            .at(&["datasets", "0", "properties", "canmount"])
            .is_none()
    );
    // The pool's locally set properties, and its vdev tree from zpool status.
    assert_eq!(
        s(
            tools,
            &["imported_pools", "0", "local_properties", "ashift"]
        ),
        "12"
    );
    assert!(
        tools
            .at(&["imported_pools", "0", "local_properties", "size"])
            .is_none()
    );
    assert_eq!(
        s(
            tools,
            &[
                "imported_pools",
                "0",
                "vdevs",
                "vdevs",
                "rpool",
                "vdev_type"
            ]
        ),
        "root"
    );
    assert_eq!(
        s(
            tools,
            &[
                "imported_pools",
                "0",
                "vdevs",
                "vdevs",
                "rpool",
                "vdevs",
                "/dev/vda3",
                "path"
            ]
        ),
        "/dev/vda3"
    );
    assert!(
        tools
            .at(&["imported_pools", "0", "vdevs", "logs"])
            .unwrap()
            .is_null()
    );
    let mounts = arr(&v, &["storage", "mounts"]);
    assert_eq!(s(&mounts[0], &["fstype"]), "zfs");
    assert_eq!(s(&mounts[0], &["source"]), "rpool/ROOT/debian");
    assert_eq!(
        s(&v, &["boot", "cmdline", "storage", "root"]),
        "ZFS=rpool/ROOT/debian"
    );
}

#[test]
fn no_zfs_tools_no_section() {
    let t = Tree::new("scn-nozfs");
    t.debian13();
    let v = run(&t, true, FakeRunner::default());
    assert!(v.at(&["storage", "zfs", "tools"]).unwrap().is_null());
    assert!(v.at(&["storage", "zfs", "zpool_cache"]).unwrap().is_null());
    assert!(arr(&v, &["storage", "disks"]).is_empty());
    assert!(v.at(&["storage", "fstab"]).unwrap().is_null());
    assert_eq!(s(&v, &["boot", "loader", "name"]), "unknown");
}

/// The debian13-zfs guest's dump onto vdb.
fn zfs_root_plan(v: Value) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

/// / on ZFS and no zpool installed: no pools would be a wrong answer, so
/// the dump says why (and warns) and load refuses it.  The same for a zpool
/// that's there and fails, and for pools whose datasets a missing zfs
/// can't list.
#[test]
fn zfs_mounted_without_zpool_is_refused() {
    let (t, runner) = zfs_root_tree();
    let v = run(&t, true, runner.without("zpool"));
    let e = s(&v, &["storage", "zfs", "tools", "error"]).to_string();
    assert_eq!(
        e,
        "ZFS file systems are mounted, but zpool isn't installed, so the dump records no pools or datasets; bko-holt load refuses this dump: make zpool work and dump again"
    );
    assert!(
        arr(&v, &["warnings"])
            .iter()
            .any(|w| w.as_str() == Some(e.as_str())),
        "{:?}",
        v.get("warnings")
    );
    let b = zfs_root_plan(v);
    assert!(
        b.problems.contains(&format!("ZFS: {e}")),
        "{:?}",
        b.problems
    );

    let (t, mut runner) = zfs_root_tree();
    runner.answers.remove("zpool list -H -o name");
    let v = run(&t, true, runner);
    let e = s(&v, &["storage", "zfs", "tools", "error"]);
    assert!(e.starts_with("ZFS file systems are mounted, but `zpool list` failed, so the dump records no pools or datasets; "), "{e}");
    assert!(
        zfs_root_plan(v.clone())
            .problems
            .iter()
            .any(|p| p.starts_with("ZFS: ZFS file systems are mounted, but `zpool list` failed"))
    );

    let (t, runner) = zfs_root_tree();
    let v = run(&t, true, runner.without("zfs"));
    assert_eq!(
        s(
            &v,
            &["storage", "zfs", "tools", "imported_pools", "0", "name"]
        ),
        "rpool"
    );
    assert!(arr(&v, &["storage", "zfs", "tools", "datasets"]).is_empty());
    let e = s(&v, &["storage", "zfs", "tools", "error"]);
    assert_eq!(
        e,
        "ZFS pools are imported, but zfs isn't installed, so the dump records none of their datasets; bko-holt load refuses this dump: make zfs work and dump again"
    );
    assert!(
        zfs_root_plan(v.clone())
            .problems
            .contains(&format!("ZFS: {e}"))
    );

    // And for own properties zfs doesn't say: without mountpoint=/ and
    // canmount=noauto the root dataset would be made wrong (review F3 of
    // audit r2names-2, 2026-12-23).
    let (t, mut runner) = zfs_root_tree();
    runner.answers.remove(crate::sys::ZFS_OWN);
    let v = run(&t, true, runner);
    let e = s(&v, &["storage", "zfs", "tools", "error"]);
    assert_eq!(
        e,
        "ZFS pools are imported, but `zfs get` failed, so the dump records none of their datasets' own properties; bko-holt load refuses this dump: make zfs work and dump again"
    );
    assert_eq!(arr(&v, &["storage", "zfs", "tools", "datasets"]).len(), 2);
    assert!(
        zfs_root_plan(v.clone())
            .problems
            .contains(&format!("ZFS: {e}"))
    );

    // With both there, none of it.
    let (t, runner) = zfs_root_tree();
    let v = run(&t, true, runner);
    assert_eq!(v.at(&["storage", "zfs", "tools", "error"]), None);
    assert!(
        !zfs_root_plan(v)
            .problems
            .iter()
            .any(|p| p.starts_with("ZFS: "))
    );
}

/// No ZFS mounted, and neither zpool nor zfs installed (most Linux
/// systems): no ZFS, as before, and nothing said of it.
#[test]
fn no_zfs_mounted_without_zpool_is_fine() {
    let t = Tree::new("scn-nozpool");
    t.debian13();
    t.file(
        "/proc/self/mountinfo",
        "26 1 254:6 / / rw,relatime shared:1 - ext4 /dev/vda6 rw\n",
    );
    let v = run(
        &t,
        true,
        FakeRunner::default().without("zpool").without("zfs"),
    );
    assert!(v.at(&["storage", "zfs", "tools"]).unwrap().is_null());
    let w = arr(&v, &["warnings"]);
    assert!(
        !w.iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("zpool") || w.contains("ZFS")),
        "{w:?}"
    );
}

/// A further disk for `zfs_root_tree`, NAME (sdX-like, devices 254:MINOR
/// and the next): one partition, type bf, holding the vdev label LABEL, or
/// nothing.
fn zfs_more_disk(t: &Tree, name: &str, minor: u32, label: Option<&str>) {
    let mut img = vec![0u8; 16 * MIB];
    mbr_entry(&mut img[..512], 0, 0, 0xbf, 2048, 16384);
    img[440..444].copy_from_slice(&minor.to_le_bytes());
    if let Some(l) = label {
        let cfg = crate::json::parse(l).unwrap();
        put(&mut img, 2048, &zfs::pack::vdev(16384 * 512, &cfg));
    }
    let part = format!("{name}1");
    t.disk(name, &format!("254:{minor}"), &img, 512).partition(
        name,
        &part,
        &format!("254:{}", minor + 1),
        1,
        2048,
        16384,
        &img,
    );
}

/// `zfs_root_tree`'s answer to CMD, with MORE after it.
fn zfs_answer_more(runner: &mut FakeRunner, cmd: &str, more: &str) {
    let key = runner
        .answers
        .keys()
        .find(|k| k.starts_with(cmd))
        .unwrap_or_else(|| panic!("no answer to {cmd}"))
        .clone();
    runner.answers.get_mut(&key).unwrap().push_str(more);
}

/// `zfs_root_tree`'s `zpool status -j`, its root's vdevs VDEVS and the
/// pool's other sections OTHER.
fn zfs_status(runner: FakeRunner, vdevs: &str, other: &str) -> FakeRunner {
    runner.with(
        "zpool status -j --json-int -P rpool",
        &format!(
            r#"{{"pools": {{"rpool": {{"name": "rpool", "state": "ONLINE",
               "vdevs": {{"rpool": {{"name": "rpool", "vdev_type": "root", "vdevs": {{{vdevs}}}}}}}{other}}}}}}}"#
        ),
    )
}

/// A leaf of `zpool status -j`'s tree.
fn zfs_leaf(dev: &str) -> String {
    format!(r#""/dev/{dev}": {{"name": "/dev/{dev}", "vdev_type": "disk", "path": "/dev/{dev}"}}"#)
}

/// The plan of the dump V with its disks mapped by PAIRS.
fn zfs_plan_onto(v: Value, pairs: &[(&str, &str)], extra: &[&str]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: pairs
                .iter()
                .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
                .collect(),
            ..Mapping::default()
        },
    )
}

/// Every command of every stage of B, as load would print it.
fn all_cmds(b: &crate::load::commands::Built) -> String {
    b.stages
        .iter()
        .flat_map(|(_, c)| c)
        .map(crate::load::commands::Cmd::shell)
        .collect()
}

/// A live rpool and, on a second disk, the exported rpool of an earlier
/// install, whose GUID (700) sorts before the live one's (777).  The
/// restored pool gets the live pool's GUID, and load still says that the
/// old one, which it doesn't make, wasn't imported (a WARNING note since
/// audit b3 zfs-3-stale: a refusal had no way through at load time).
#[test]
fn audit_zfs3_a_stale_pool_of_the_same_name() {
    let dump = |old: &str| {
        let (t, mut runner) = zfs_root_tree();
        zfs_more_disk(
            &t,
            "vdb",
            16,
            Some(&format!(
                r#"{{"version": 5000, "name": "{old}", "state": 1, "txg": 9, "pool_guid": 700, "top_guid": 2, "guid": 2,
                "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": 12}}}}"#
            )),
        );
        // `zpool get all` gives the imported pool's own GUID.
        zfs_answer_more(&mut runner, "zpool get ", "\nguid\t777\t-\n");
        run(&t, true, runner)
    };
    let pairs = [("vda", "sdq"), ("vdb", "sdr")];
    let said = |b: &crate::load::commands::Built, pool: &str| {
        b.problems.iter().chain(&b.notes).any(|p| {
            p.trim_start_matches("WARNING: ").starts_with(&format!(
                "ZFS pool {pool} has labels on disk but wasn't imported"
            ))
        })
    };
    // Control: under another name the old pool is refused.
    let b = zfs_plan_onto(dump("oldpool"), &pairs, &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("ZFS pool oldpool has labels on disk but wasn't imported")),
        "{:?}",
        b.problems
    );

    let v = dump("rpool");
    let labels: Vec<&str> = arr(&v, &["storage", "zfs", "pools_from_labels"])
        .iter()
        .map(|p| s(p, &["pool_guid"]))
        .collect();
    assert_eq!(labels, ["700", "777"]);
    assert_eq!(
        s(
            &v,
            &[
                "storage",
                "zfs",
                "tools",
                "imported_pools",
                "0",
                "properties",
                "guid"
            ]
        ),
        "777"
    );
    let b = zfs_plan_onto(v, &pairs, &[]);
    let cmds = all_cmds(&b);
    let reguid = cmds
        .lines()
        .find(|l| l.starts_with("zpool reguid "))
        .unwrap_or_else(|| panic!("no reguid in\n{cmds}"));
    let on_old_disk: Vec<&str> = cmds.lines().filter(|l| l.contains("/dev/sdr")).collect();
    assert_eq!(
        (reguid, said(&b, "rpool")),
        ("zpool reguid -g 777 rpool", true),
        "(the GUID set, the old pool said); problems {:?}; notes {:?}; on the old pool's disk {on_old_disk:#?}",
        b.problems,
        b.notes
    );
}

/// The dump marks every pool that load refuses it for as not imported, and
/// no other, whether zpool answers or not and whatever state the labels have
/// it in (F2 of 904f1d11's review: silent for those exported or destroyed,
/// and for all while zpool answered).
#[test]
fn pools_not_imported_are_marked_as_load_refuses_them() {
    let dump = |of: &str, answers: bool| {
        let (t, mut runner) = zfs_root_tree();
        let label = format!(
            r#"{{"version": 5000, {of}, "txg": 9, "top_guid": 2, "guid": 2,
                "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": 12}}}}"#
        );
        zfs_more_disk(&t, "vdb", 16, Some(&label));
        zfs_answer_more(&mut runner, "zpool get ", "\nguid\t777\t-\n");
        if !answers {
            runner.answers.retain(|k, _| !k.starts_with("zpool list "));
        }
        run(&t, true, runner)
    };
    let mut wrong = Vec::new();
    for (of, answers, refused) in [
        (r#""name": "old", "pool_guid": 700, "state": 0"#, true, &["old"][..]),
        (r#""name": "old", "pool_guid": 700, "state": 1"#, true, &["old"]),
        (r#""name": "old", "pool_guid": 700, "state": 2"#, true, &["old"]),
        (r#""name": "old", "pool_guid": 700, "state": 1"#, false, &["old", "rpool"]),
        // An imported pool's namesake, more of that one, and a cache device.
        (r#""name": "rpool", "pool_guid": 700, "state": 1"#, true, &[]),
        (r#""name": "rpool", "pool_guid": 777, "state": 0"#, true, &[]),
        (r#""state": 4"#, true, &[]),
    ] {
        let v = dump(of, answers);
        let marked: Vec<String> = super::refusals(&v)
            .iter()
            .filter_map(|(t, _)| t.split_once(" have the pool ").or_else(|| t.split_once(" ZFS pool ")))
            .filter_map(|(_, of)| of.split(' ').next().map(str::to_string))
            .collect();
        let b = zfs_plan_onto(v, &[("vda", "sdq"), ("vdb", "sdr")], &[]);
        let load: Vec<String> = b
            .problems
            .iter()
            .filter_map(|p| p.strip_prefix("ZFS pool ")?.split_once(" has labels on disk but wasn't imported").map(|x| x.0.to_string()))
            .collect();
        if load != refused || marked != refused {
            wrong.push(format!("{of}, zpool answers {answers}: load {load:?}, the dump {marked:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `zpool create tank mirror a b` then `zpool add -f tank c`: the single
/// disk isn't taken into the mirror by `zpool create`'s words, which give
/// every device after `mirror` to it.
#[test]
fn audit_zfs5_a_single_disk_beside_a_mirror() {
    let (t, runner) = zfs_root_tree();
    zfs_more_disk(&t, "vdb", 16, None);
    zfs_more_disk(&t, "vdc", 32, None);
    let mirror = format!(
        r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{}, {}}}}}, {}"#,
        zfs_leaf("vda3"),
        zfs_leaf("vdb1"),
        zfs_leaf("vdc1")
    );
    let v = run(&t, true, zfs_status(runner, &mirror, ""));
    let b = zfs_plan_onto(v, &[("vda", "sdq"), ("vdb", "sdr"), ("vdc", "sds")], &[]);
    let cmds = all_cmds(&b);
    let create = cmds
        .lines()
        .find(|l| l.starts_with("zpool create "))
        .unwrap_or_else(|| panic!("no zpool create in\n{cmds}"));
    // The vdev group each device of the command is in: the last mirror,
    // raidz or class word before it (none: a top-level disk).
    let mut group = None;
    let mut of = std::collections::BTreeMap::new();
    for w in create.split(' ') {
        if w == "mirror" || w.starts_with("raidz") || ["log", "cache", "spare"].contains(&w) {
            group = Some(w);
        } else if w.starts_with("/dev/") {
            of.insert(w, group);
        }
    }
    assert_eq!(of.get("/dev/sdq3"), Some(&Some("mirror")), "{create}");
    assert_eq!(of.get("/dev/sdr1"), Some(&Some("mirror")), "{create}");
    let added = cmds
        .lines()
        .any(|l| l.starts_with("zpool add ") && l.ends_with(" rpool /dev/sds1"));
    assert!(
        added || of.get("/dev/sds1") == Some(&None),
        "the single disk joins the mirror: {create}; problems {:?}",
        b.problems
    );
}

/// A pool with a hot spare and an L2ARC device.  Their labels hold a
/// version, a state, the device's GUID and its path, no pool name or GUID
/// (OpenZFS's `vdev_aux_label_generate`); they aren't a pool of their own,
/// and load makes them as the pool's spare and cache vdevs.
#[test]
fn audit_zfs6_a_hot_spare_and_an_l2arc() {
    let (t, runner) = zfs_root_tree();
    zfs_more_disk(
        &t,
        "vdb",
        16,
        Some(r#"{"version": 5000, "state": 3, "guid": 5001, "path": "/dev/vdb1"}"#),
    );
    zfs_more_disk(
        &t,
        "vdc",
        32,
        Some(r#"{"version": 5000, "state": 4, "guid": 5002, "ashift": 12, "path": "/dev/vdc1"}"#),
    );
    let other = format!(
        r#", "l2cache": {{{}}}, "spares": {{{}}}"#,
        zfs_leaf("vdc1"),
        zfs_leaf("vdb1")
    );
    let v = run(&t, true, zfs_status(runner, &zfs_leaf("vda3"), &other));
    let b = zfs_plan_onto(v, &[("vda", "sdq"), ("vdb", "sdr"), ("vdc", "sds")], &[]);
    let cmds = all_cmds(&b);
    let create = cmds
        .lines()
        .find(|l| l.starts_with("zpool create "))
        .unwrap_or_else(|| panic!("no zpool create in\n{cmds}"));
    assert!(
        create.ends_with(" rpool /dev/sdq3 cache /dev/sds1 spare /dev/sdr1"),
        "{create}"
    );
    let unimported: Vec<&String> = b
        .problems
        .iter()
        .filter(|p| p.contains("wasn't imported"))
        .collect();
    assert!(unimported.is_empty(), "{unimported:?}");
}

/// Datasets that aren't mounted when the dump is made have no backup
/// source, so they come back empty: an archive with canmount=noauto, and
/// one whose key (typed at a prompt) isn't loaded.  The dump or load says
/// so of each, as they do of such a boot environment.
#[test]
fn audit_zfs8_unmounted_datasets_are_said() {
    let (t, mut runner) = zfs_root_tree();
    zfs_answer_more(
        &mut runner,
        "zfs list ",
        "rpool/archive\tfilesystem\t5000000000\t2000\t5000000000\t/archive\tnoauto\tno\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\n\
         rpool/private\tfilesystem\t5000000000\t2000\t5000000000\t/private\ton\tno\taes-256-gcm\trpool/private\tpassphrase\tprompt\tunavailable\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\n",
    );
    zfs_answer_more(
        &mut runner,
        "zfs get ",
        "rpool/archive\tmountpoint\t/archive\tlocal\nrpool/archive\tcanmount\tnoauto\tlocal\n\
         rpool/private\tmountpoint\t/private\tlocal\nrpool/private\tkeylocation\tprompt\tlocal\n",
    );
    let v = run(&t, true, runner);
    let datasets = ["rpool/archive", "rpool/private"];
    // Neither is in the backup.
    for src in arr(&v, &["storage", "backup_sources"]) {
        assert!(
            !datasets.contains(&s(src, &["source"])),
            "{}",
            src.compact()
        );
    }
    let mut said: Vec<String> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let b = zfs_plan_onto(
        v,
        &[("vda", "vdb")],
        &["--key-file", "rpool/private=/root/private.key"],
    );
    let cmds = all_cmds(&b);
    said.extend(b.problems.iter().cloned());
    said.extend(b.notes.iter().cloned());
    for ds in datasets {
        // Load makes it.
        assert!(
            cmds.lines()
                .any(|l| l.starts_with("zfs create ") && l.ends_with(&format!(" {ds}"))),
            "{ds} isn't made:\n{cmds}"
        );
    }
    let unsaid: Vec<&str> = datasets
        .into_iter()
        .filter(|ds| !said.iter().any(|m| m.contains(ds)))
        .collect();
    assert!(
        unsaid.is_empty(),
        "made empty with no word from dump or load: {unsaid:?}; all they say: {said:#?}"
    );
}

/// zfs-3's other half: a stale same-named rpool whose GUID sorts after the
/// live one's is said too, with what to do, and the live pool's vdevs'
/// ashift (its property 0) comes from its own labels, not from the stale
/// pool's, whichever sorts first.  Audit b3 zfs-3-stale: it is a WARNING
/// note, not a refusal (origin/main restored such a machine and it booted;
/// a refusal had no way through at load time); nothing is made on the
/// stale pool's device, and status's close check doesn't want it made.
#[test]
fn zfs3_the_live_pools_labels_by_its_guid() {
    let dump = |old_guid: u64, old_ashift: u64| {
        let (t, mut runner) = zfs_root_tree();
        zfs_more_disk(
            &t,
            "vdb",
            16,
            Some(&format!(
                r#"{{"version": 5000, "name": "rpool", "state": 1, "txg": 9, "pool_guid": {old_guid}, "top_guid": 2, "guid": 2,
                "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": {old_ashift}}}}}"#
            )),
        );
        let key = runner
            .answers
            .keys()
            .find(|k| k.starts_with("zpool get "))
            .unwrap()
            .clone();
        let a = runner.answers.get_mut(&key).unwrap();
        assert!(a.contains("ashift\t12\tlocal"));
        *a = a.replace("ashift\t12\tlocal", "ashift\t0\tdefault") + "\nguid\t777\t-\n";
        run(&t, true, runner)
    };
    let pairs = [("vda", "sdq"), ("vdb", "sdr")];
    let refused = |b: &crate::load::commands::Built| {
        // (The fake tree has problems of its own: its /boot and initramfs.)
        assert!(
            !b.problems.iter().any(|p| p.contains("wasn't imported")),
            "{:?}",
            b.problems
        );
        assert_eq!(b.zfs_set_aside, ["vdb1"]);
        b.notes
            .iter()
            .find(|p| {
                p.starts_with("WARNING: ZFS pool rpool has labels on disk but wasn't imported")
            })
            .cloned()
    };
    // The stale pool's GUID after the live one's.
    let b = zfs_plan_onto(dump(900, 9), &pairs, &[]);
    let p = refused(&b).unwrap_or_else(|| panic!("{:?}", b.notes));
    assert!(
        p.contains("isn't the imported rpool (GUID 777) but another pool of that name (GUID 900, on vdb1)")
            && p.contains("nothing is made on vdb1")
            && p.contains("zpool labelclear")
            && p.contains("--exclude-disk"),
        "{p}"
    );
    let cmds = all_cmds(&b);
    assert!(cmds.lines().any(|l| l == "zpool reguid -g 777 rpool"), "{cmds}");
    assert!(
        !cmds.lines().any(|l| l.starts_with("zpool ") && l.contains("/dev/sdr1")),
        "{cmds}"
    );
    // ... and before it, with another ashift than the live pool's 12.
    let b = zfs_plan_onto(dump(700, 9), &pairs, &[]);
    assert!(refused(&b).is_some(), "{:?}", b.notes);
    let cmds = all_cmds(&b);
    assert!(cmds.contains("echo 12 > /sys/module/zfs/parameters/zfs_vdev_min_auto_ashift"), "{cmds}");
    assert!(cmds.lines().any(|l| l == "zpool reguid -g 777 rpool"), "{cmds}");
}

/// `zfs_root_tree` with, on vdb1, an exported pool named rpool (GUID 900,
/// not the imported rpool's 777), or (STALE false) vdb1 empty; dumped.
fn zfs_stale_dump(stale: bool) -> (Tree, Value) {
    let (t, mut runner) = zfs_root_tree();
    zfs_more_disk(
        &t,
        "vdb",
        16,
        stale.then_some(
            r#"{"version": 5000, "name": "rpool", "state": 1, "txg": 9, "pool_guid": 900, "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": 9}}"#,
        ),
    );
    zfs_answer_more(&mut runner, "zpool get ", "\nguid\t777\t-\n");
    let v = run(&t, true, runner);
    (t, v)
}

/// A rescue system whose vdc holds the source's vda as found and vdd
/// VDB (vdb's image as found, or another).
fn zfs_stale_rescue(src: &Tree, name: &str, vdb: &[u8]) -> Tree {
    let t = Tree::new(name);
    let vda = std::fs::read(src.p("/dev/vda")).unwrap();
    t.disk("vdc", "253:32", &vda, 512)
        .partition("vdc", "vdc1", "253:33", 1, 2048, 8192, &vda)
        .partition("vdc", "vdc2", "253:34", 2, 10240, 4096, &vda)
        .partition("vdc", "vdc3", "253:35", 3, 14336, 116_736, &vda)
        .disk("vdd", "253:48", vdb, 512)
        .partition("vdd", "vdd1", "253:49", 1, 2048, 16384, vdb)
        .file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    t
}

/// `zfs_stale_rescue` with the kernel's names moved: VDB is on vdc, vda's
/// target, and vdd is blank.
fn zfs_stale_moved(src: &Tree, name: &str, vdb: &[u8]) -> Tree {
    let t = zfs_stale_rescue(src, name, &vec![0u8; 16 * MIB]);
    let mut img = vdb.to_vec();
    img.resize(64 * MIB, 0);
    for n in ["vdc1", "vdc2", "vdc3"] {
        std::fs::remove_dir_all(t.p(&format!("/sys/block/vdc/{n}"))).unwrap();
    }
    t.disk("vdc", "253:32", &img, 512)
        .partition("vdc", "vdc1", "253:33", 1, 2048, 16384, &img);
    t
}

/// The plan of V on rescue system T (vda onto vdc, vdb onto vdd, both
/// named with --erase), with EXTRA: its problems and notes.
fn zfs_stale_plan(
    v: &Value,
    t: &Tree,
    extra: &[&str],
) -> (Vec<crate::load::codes::Problem>, Vec<String>) {
    use crate::load::{Parsed, layout::Layout};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a: Vec<String> = [
        "/run/x/l.json",
        "--map",
        "vda=vdc",
        "--map",
        "vdb=vdd",
        "--erase",
        "/dev/vdc",
        "--erase",
        "/dev/vdd",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let p = crate::load::plan::check(&l, &o, &sys);
    let notes = p.notes.0.iter().map(|n| n.text.clone()).collect();
    (p.problems.0, notes)
}

/// Audit list A entry 6 (A14 in place, FIXES Batch 3 concern 2): the
/// stale same-named pool's device restored in place with --erase, its
/// label on the target right now, is refused (`zfs_stale_pool`, exit 4,
/// nothing written): the partition stage would zero its labels, and no
/// backup has it.  Both GUIDs, the device and the ways on are named;
/// `--accept-empty vdb1` lets it be erased.  Not refused: a blank target
/// for it (the WARNING note alone, as before), a run that wipes nothing,
/// a dump with no stale pool.  The dump itself warns, naming it.
#[test]
fn a14_in_place_a_stale_same_named_pool_is_not_erased_unasked() {
    use crate::load::codes::ProblemCode;
    let (src, v) = zfs_stale_dump(true);
    let vdb = std::fs::read(src.p("/dev/vdb")).unwrap();
    let stale = |p: &[crate::load::codes::Problem]| -> Vec<crate::load::codes::Problem> {
        p.iter()
            .filter(|x| x.code == ProblemCode::ZfsStalePool)
            .cloned()
            .collect()
    };
    let warned = |n: &[String]| {
        n.iter().any(|x| {
            x.starts_with("WARNING: ZFS pool rpool has labels on disk but wasn't imported")
        })
    };

    // In place: refused.
    let t = zfs_stale_rescue(&src, "rescue-a14-inplace", &vdb);
    let (p, notes) = zfs_stale_plan(&v, &t, &[]);
    let s = stale(&p);
    assert_eq!(s.len(), 1, "{p:?}");
    let f = |k: &str| s[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("target"), f("pool"), f("guid"), f("live_guid")),
        (
            Some("vdb1".into()),
            Some("vdd".into()),
            Some("rpool".into()),
            Some("900".into()),
            Some("777".into())
        )
    );
    for w in [
        "vdb1: the exported ZFS pool rpool (GUID 900) is on /dev/vdd1 right now",
        "not the imported rpool (GUID 777)",
        "no backup has it",
        "erase it",
        "zpool import -N 900 NEWNAME",
        "--accept-empty vdb1",
    ] {
        assert!(s[0].text.contains(w), "{w:?}: {}", s[0].text);
    }
    assert!(warned(&notes), "{notes:?}");
    // `--only plan` says the same.
    assert_eq!(zfs_stale_plan(&v, &t, &["--only", "plan"]), (p, notes));
    // The way through: named, it is erased as before; nothing else refused.
    let (p, notes) = zfs_stale_plan(&v, &t, &["--accept-empty", "vdb1"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    assert!(
        !p.iter().any(|x| x.text.contains("--accept-empty vdb1")),
        "{p:?}"
    );
    assert!(warned(&notes), "{notes:?}");
    // A run that wipes nothing.
    let (p, _) = zfs_stale_plan(&v, &t, &["--only", "mount"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    // On the other source disk's target.
    let t = zfs_stale_moved(&src, "rescue-a14-moved", &vdb);
    let (p, _) = zfs_stale_plan(&v, &t, &[]);
    let s = stale(&p);
    assert_eq!(s.len(), 1, "{p:?}");
    assert_eq!(s[0].str_field("target"), Some("vdc"));
    assert!(
        s[0].text.contains("is on /dev/vdc1 right now"),
        "{}",
        s[0].text
    );

    // Neighbours: a blank target for vdb (new disks): the WARNING note
    // alone, as before.
    let t = zfs_stale_rescue(&src, "rescue-a14-blank", &vec![0u8; 16 * MIB]);
    let (p, notes) = zfs_stale_plan(&v, &t, &[]);
    assert!(stale(&p).is_empty(), "{p:?}");
    assert!(warned(&notes), "{notes:?}");
    // ... and the in-place problems are the blank one's plus this one.
    let inplace = zfs_stale_rescue(&src, "rescue-a14-inplace2", &vdb);
    let (pi, _) = zfs_stale_plan(&v, &inplace, &[]);
    let others = |p: &[crate::load::codes::Problem]| -> Vec<String> {
        p.iter()
            .filter(|x| x.code != ProblemCode::ZfsStalePool)
            .map(|x| x.text.clone())
            .collect()
    };
    assert_eq!(others(&pi), others(&p));

    // No stale pool: nothing said, in place or not.
    let (src0, v0) = zfs_stale_dump(false);
    let vdb0 = std::fs::read(src0.p("/dev/vdb")).unwrap();
    let t = zfs_stale_rescue(&src0, "rescue-a14-none", &vdb0);
    let (p, notes) = zfs_stale_plan(&v0, &t, &[]);
    assert!(stale(&p).is_empty(), "{p:?}");
    assert!(!warned(&notes), "{notes:?}");
    assert!(
        !arr(&v0, &["warnings"])
            .iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("rpool")),
        "{:?}",
        v0.get("warnings")
    );
    // --accept-empty vdb1 then names nothing.
    let (p, _) = zfs_stale_plan(&v0, &t, &["--accept-empty", "vdb1"]);
    assert!(
        p.iter().any(|x| x.text.starts_with("--accept-empty vdb1: not")),
        "{p:?}"
    );

    // The dump warns at backup time, naming the stale pool, its GUID,
    // its device and the live pool's GUID.
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|w| w.contains("GUID 900"))
        .collect();
    assert_eq!(w.len(), 1, "{:?}", v.get("warnings"));
    for x in ["exported ZFS pool rpool", "on vdb1", "GUID 777", "isn't in the backup"] {
        assert!(w[0].contains(x), "{x:?}: {}", w[0]);
    }
}

/// QA 2: a pool of another name that wasn't imported at the dump (tank,
/// GUID 900, on vdb1; bko-backup's setup can leave one out) is refused,
/// naming the way through: `--accept-empty` with its device, after which
/// nothing is made on it, said, and status doesn't look for its label
/// there.  A destroyed pool's label is asked about too.
#[test]
fn a_pool_not_imported_comes_back_empty_when_told() {
    use crate::load::codes::ProblemCode;
    let dump = |state: u64| {
        let (t, runner) = zfs_root_tree();
        let label = format!(
            r#"{{"version": 5000, "name": "tank", "state": {state}, "txg": 9, "pool_guid": 900, "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": 9}}}}"#
        );
        zfs_more_disk(&t, "vdb", 16, Some(&label));
        run(&t, true, runner)
    };
    let pairs = [("vda", "sdq"), ("vdb", "sdr")];
    let of = |b: &crate::load::commands::Built| -> Vec<crate::load::codes::Problem> {
        let p = b.coded_problems().0;
        p.into_iter().filter(|p| p.text.contains("tank") || p.text.contains("vdb1")).collect()
    };
    let b = zfs_plan_onto(dump(1), &pairs, &[]);
    let p = of(&b);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].code, ProblemCode::ZfsNotImported);
    let f = |k: &str| p[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("pool"), f("guid")),
        (Some("vdb1".into()), Some("tank".into()), Some("900".into()))
    );
    assert!(
        p[0].text.starts_with("ZFS pool tank has labels on disk but wasn't imported when the dump was made, so its properties and datasets weren't recorded")
            && p[0].text.contains("--accept-empty vdb1"),
        "{}",
        p[0].text
    );
    for (state, extra, says) in [
        (1, &["--accept-empty", "vdb1"][..], "--accept-empty: ZFS pool tank (on vdb1) isn't made again"),
        (2, &["--accept-empty", "vdb1"][..], "--accept-empty: ZFS pool tank (on vdb1) isn't made again"),
    ] {
        let b = zfs_plan_onto(dump(state), &pairs, extra);
        assert!(of(&b).is_empty(), "{:?}", of(&b));
        assert_eq!(b.zfs_set_aside, ["vdb1"]);
        assert_eq!(b.notes.iter().filter(|n| n.contains("tank")).count(), 1, "{:?}", b.notes);
        assert!(b.notes.iter().any(|n| n.starts_with(says)), "{:?}", b.notes);
        assert!(!all_cmds(&b).contains("tank"));
    }
}

/// `dump --only-disk` says once which mounts it leaves out, by their own disk,
/// through an array or a LUKS container, or in a pool, and nothing else of
/// them: not that zpool gives no answer about a pool that isn't in the dump,
/// for which load would refuse it.
#[test]
fn only_disk_says_which_mounts_it_leaves_out() {
    let text = |how: &str, only: &[&str]| {
        let (t, mut runner) = zfs_root_tree();
        let label = r#"{"version": 5000, "name": "my tank", "state": 0, "txg": 9, "pool_guid": 900, "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": 9}}"#;
        zfs_more_disk(&t, "vdb", 16, (how == "pool").then_some(label));
        let on = |d: &str| {
            t.disk(d, "253:0", &[0; 4096], 512)
                .file(&format!("/sys/block/{d}/slaves/vdb1"), "")
                .file(&format!("/sys/block/vdb/vdb1/holders/{d}"), "");
        };
        let more = match how {
            "plain" => "90 26 254:17 / /data rw - ext4 /dev/vdb1 rw\n91 26 254:17 /sub /sub rw - ext4 /dev/vdb1 rw\n92 26 254:17 / /my\\040data rw - ext4 /dev/vdb1 rw\n",
            // (A device number of its own.)
            "btrfs" => "90 26 0:55 / /data rw - btrfs /dev/vdb1 rw\n",
            "luks" => {
                on("dm-0");
                t.file("/sys/block/dm-0/dm/name", "data\n");
                "90 26 253:0 / /data rw - ext4 /dev/mapper/data rw\n"
            }
            "md" => {
                on("md0");
                "90 26 253:0 / /data rw - ext4 /dev/md0 rw\n"
            }
            _ => {
                zfs_answer_more(&mut runner, "zpool list -H -o name", "my tank\n");
                let none = |p: &str, d: &str| {
                    format!("  pool: {p}\n state: ONLINE\nconfig:\n\n\tNAME  STATE\n\t{p}  ONLINE\n\t  /dev/{d}  ONLINE\n\n")
                };
                runner = runner
                    .with("zpool list -H -o name,altroot", "rpool\t-\nmy tank\t-\n")
                    .with("zpool status -P", &(none("rpool", "vda3") + &none("my tank", "vdb1")));
                "90 26 0:90 / /data rw - zfs my\\040tank rw\n"
            }
        };
        let m = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        t.file("/proc/self/mountinfo", m + more);
        let sys = Sys::new(t.root(), Box::new(runner), true);
        let os = crate::osrel::read(&sys);
        let only: Vec<String> = only.iter().map(ToString::to_string).collect();
        let v = crate::report::build_only(&sys, os.as_ref(), "2026-12-25T00:00:00Z", &only);
        let said = |w: &&String| {
            // (Nothing is on this vdb1, which is said where it stays.)
            ["tank", "disks left out"].iter().any(|x| w.contains(x))
        };
        super::warning_texts(&v).iter().filter(said).cloned().collect::<Vec<String>>()
    };
    let data = "/data is on disks left out: not in the backup";
    for how in ["btrfs", "luks", "md", "pool"] {
        assert_eq!(text(how, &["vda"]), [data], "{how}");
    }
    assert_eq!(
        text("plain", &["vda"]),
        [r#"/data, "/my data" are on disks left out: not in the backup"#]
    );
    assert!(crate::report::warns_of_disks_left_out(data));
    for how in ["plain", "luks", "md"] {
        assert_eq!(text(how, &["vda", "vdb"]), [""; 0], "{how}");
        assert_eq!(text(how, &[]), [""; 0], "{how}");
    }
    // Of a pool that stays, zpool's silence is said.
    let w = text("pool", &["vda", "vdb"]);
    assert!(w.iter().any(|w: &String| w.contains("zpool status my tank failed")), "{w:?}");
}

/// QA 22: what bko-backup left out is asked about with `--pools` too, which
/// takes the disk of another pool out of the layout, and the answer is taken.
#[test]
fn what_was_left_out_is_asked_about_with_pools_too() {
    let (src, runner) = zfs_root_tree();
    let label = r#"{"version": 5000, "name": "tank", "state": 1, "txg": 9, "pool_guid": 900, "top_guid": 2, "guid": 2,
        "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": 9}}"#;
    zfs_more_disk(&src, "vdb", 16, Some(label));
    let mut v = run(&src, true, runner);
    v.at_mut(&["storage"]).unwrap().put("left_out", vec!["ZFS pool tank"]);
    let vdb = std::fs::read(src.p("/dev/vdb")).unwrap();
    let t = zfs_stale_rescue(&src, "rescue-left-out-pools", &vdb);
    let about_vdc = |answer: &[&str]| -> Vec<String> {
        let (p, _) = zfs_stale_plan(&v, &t, &[&["--pools", "rpool"], answer].concat());
        p.into_iter().map(|p| p.text).filter(|t| t.contains("/dev/vdc")).collect()
    };
    let asked = about_vdc(&[]);
    assert!(asked.len() == 1 && asked[0].contains("left it out: ZFS pool tank; "), "{asked:?}");
    assert_eq!(about_vdc(&["--accept-empty", "/dev/vdc"]), [""; 0]);
}

/// An exported pool with the imported one's name isn't in bko-backup's list
/// (its setup passes it over), so the question about the whole disk doesn't
/// name it: it keeps its own, whatever is said to the other.
#[test]
fn an_old_pool_is_asked_about_beside_what_was_left_out() {
    use crate::load::codes::ProblemCode::{OnlyCopy, ZfsStalePool};
    let (src, mut v) = zfs_stale_dump(true);
    v.at_mut(&["storage"]).unwrap().put("left_out", vec!["/data"]);
    let vdb = std::fs::read(src.p("/dev/vdb")).unwrap();
    let t = zfs_stale_rescue(&src, "rescue-left-out-old-pool", &vdb);
    let (disk, pool) = (["--accept-empty", "/dev/vdd"], ["--accept-empty", "vdb1"]);
    for (answers, asked) in [
        (vec![], vec![ZfsStalePool, OnlyCopy]),
        (disk.to_vec(), vec![ZfsStalePool]),
        (pool.to_vec(), vec![OnlyCopy]),
        ([disk, pool].concat(), vec![]),
    ] {
        let (p, _) = zfs_stale_plan(&v, &t, &answers);
        let on_it = p.iter().filter(|p| p.str_field("target") == Some("vdd"));
        assert_eq!(on_it.map(|p| p.code).collect::<Vec<_>>(), asked, "{answers:?}");
    }
}

/// QA 22: a pool `tank` exported (GUID 900) on vdb, which --only-disk
/// keeps, and another `tank` imported (GUID 555) on vdc, which it leaves
/// out: the other goes with its disk, volume and mount, the exported one
/// stays in the dump, and load doesn't make vdb anew unasked.
#[test]
fn a_same_named_pool_on_a_left_out_disk_is_another() {
    use crate::load::codes::ProblemCode;
    let label = |guid: u64, dev: &str, state: u32| {
        format!(
            r#"{{"version": 5000, "name": "tank", "state": {state}, "txg": 9, "pool_guid": {guid}, "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": 2, "path": "/dev/{dev}", "ashift": 9}}}}"#
        )
    };
    let (t, mut runner) = zfs_root_tree();
    zfs_more_disk(&t, "vdb", 16, Some(&label(900, "vdb1", 1)));
    zfs_more_disk(&t, "vdc", 32, Some(&label(555, "vdc1", 0)));
    t.disk("zd0", "230:0", &[0u8; 8192], 512)
        .file("/run/udev/data/b230:0", "S:zvol/tank/vm\n");
    let mounts = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file("/proc/self/mountinfo", mounts + "90 1 0:90 / /tank rw - zfs tank rw\n");
    zfs_answer_more(&mut runner, "zpool list -H -o name", "tank\n");
    zfs_answer_more(&mut runner, "zpool get ", "\nguid\t777\t-\n");
    let runner = runner
        .with("zpool list -H -o name,altroot", "rpool\t-\ntank\t-\n")
        .with(
            "zpool status -P",
            "  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME  STATE\n\trpool  ONLINE\n\t  /dev/vda3  ONLINE\n\n  \
             pool: tank\n state: ONLINE\nconfig:\n\n\tNAME  STATE\n\ttank  ONLINE\n\t  /dev/vdc1  ONLINE\n",
        )
        .with("zpool get -H -p -o property,value,source all tank", "guid\t555\t-\n");
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let os = crate::osrel::read(&sys);
    let only = ["vda", "vdb"].map(String::from);
    let v = crate::report::build_only(&sys, os.as_ref(), "2026-12-23T00:00:00Z", &only);
    let all = |at: &[&str], key: &str| -> Vec<String> {
        arr(&v, at).iter().map(|x| s(x, &[key]).to_string()).collect()
    };
    let zfs = |k: &'static str| ["storage", "zfs", k];
    assert_eq!(all(&["storage", "zfs", "tools", "imported_pools"], "name"), ["rpool"]);
    assert_eq!(all(&zfs("pools_from_labels"), "pool_guid"), ["777", "900"]);
    assert_eq!(all(&["storage", "disks"], "name"), ["vda", "vdb"]);
    assert!(!all(&["storage", "backup_sources"], "path").contains(&"/tank".to_string()));
    let b = zfs_plan_onto(v, &[("vda", "sdq"), ("vdb", "sdr")], &[]);
    let p = b.coded_problems().0;
    let tank: Vec<_> = p.iter().filter(|p| p.text.contains("tank")).collect();
    assert_eq!(tank.len(), 1, "{p:?}");
    assert_eq!(tank[0].code, ProblemCode::ZfsNotImported);
    assert_eq!(tank[0].str_field("guid"), Some("900"));
}

/// The place of the stale pool can't be read: not known isn't "not there",
/// so it is asked about too (`zfs_stale_pool` with `unread`).
#[test]
fn a_stale_pool_on_a_disk_that_cant_be_read_is_asked_about() {
    use crate::load::codes::ProblemCode;
    let (src, v) = zfs_stale_dump(true);
    // vdb's table, and nothing recognisable in vdd1.
    let mut img = std::fs::read(src.p("/dev/vdb")).unwrap();
    img[2048 * 512..].fill(0);
    let t = zfs_stale_rescue(&src, "rescue-a14-unread", &img);
    let stale = |extra: &[&str]| {
        let (p, _) = zfs_stale_plan(&v, &t, extra);
        p.into_iter()
            .filter(|x| x.code == ProblemCode::ZfsStalePool)
            .collect::<Vec<_>>()
    };
    assert!(stale(&[]).is_empty());
    crate::bytes::fail_read(&t.p("/dev/vdd1"), 0);
    let s = stale(&[]);
    assert_eq!(s.len(), 1, "{s:?}");
    let f = |k: &str| s[0].str_field(k).unwrap_or_default().to_string();
    assert_eq!(
        [f("dev"), f("target"), f("pool"), f("guid"), f("live_guid")],
        ["vdb1", "vdd", "rpool", "900", "777"]
    );
    assert!(
        f("unread").starts_with("vdd1 can't be read at byte 0 ("),
        "{s:?}"
    );
    for w in [
        "so it isn't known whether the exported ZFS pool rpool (GUID 900) is still there",
        "no backup has it",
        "--accept-empty vdb1",
    ] {
        assert!(s[0].text.contains(w), "{w:?}: {}", s[0].text);
    }
    assert!(stale(&["--accept-empty", "vdb1"]).is_empty());
    assert!(stale(&["--only", "mount"]).is_empty());
}

/// On illumos and NetBSD a partition as the scan names it is no node in
/// /dev: the check goes by what the scan read (a stale pool's label it
/// found is refused, as on Linux), and a node that isn't there is no read
/// error; a disk the scan couldn't read is asked about.
#[test]
fn a_stale_pool_is_found_where_partitions_have_no_node() {
    use crate::load::{Parsed, layout::Layout, target, unbacked};
    use crate::other::Family;
    let (src, v) = zfs_stale_dump(true);
    let vdb = std::fs::read(src.p("/dev/vdb")).unwrap();
    let t = zfs_stale_rescue(&src, "rescue-a14-no-node", &vdb);
    let l = Layout::from_json(v).unwrap();
    let args = [
        "/run/x/l.json",
        "--map",
        "vda=vdc",
        "--map",
        "vdb=vdd",
        "--erase",
        "/dev/vdc",
        "--erase",
        "/dev/vdd",
    ];
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let mut p = target::prepare(&l, &o, &sys);
    let mut built = crate::load::commands::build(&p.layout, &o, &p.mapping);
    std::fs::remove_file(t.p("/dev/vdd1")).unwrap();
    for fam in [Family::Illumos, Family::NetBsd] {
        let stale = |p: &target::Prepared<'_>, built: &crate::load::commands::Built| {
            unbacked::stale_pool_problems(
                Some(fam),
                &p.layout,
                &o,
                &sys,
                &p.system,
                &p.mapping,
                built,
            )
        };
        let s = stale(&p, &built);
        assert_eq!(s.len(), 1, "{fam:?}: {s:?}");
        assert!(
            s[0].text.contains("(GUID 900) is on vdd1 right now"),
            "{}",
            s[0].text
        );
        assert_eq!(s[0].str_field("unread"), None);
        // Nothing of it found, and everything read; then a read error.
        let d = p
            .system
            .disks
            .iter_mut()
            .position(|d| d.b.name == "vdd")
            .unwrap();
        let found = std::mem::take(&mut p.system.disks[d].signatures);
        assert!(stale(&p, &built).is_empty(), "{fam:?}");
        p.system.disks[d].unread = Some("vdd can't be read at byte 0 (test)".into());
        let s = stale(&p, &built);
        assert_eq!(s.len(), 1, "{fam:?}: {s:?}");
        assert_eq!(
            s[0].str_field("unread"),
            Some("vdd can't be read at byte 0 (test)")
        );
        // Something else is where the pool was: the bad sector is elsewhere.
        p.system.disks[d].signatures = vec!["vdd1: ufs2 UUID=5f5f5f5f".into()];
        assert!(stale(&p, &built).is_empty(), "{fam:?}");
        // The same for a pool on the whole disk.
        let dev = std::mem::replace(&mut built.zfs_stale[0].dev, "vdb".into());
        assert_eq!(stale(&p, &built).len(), 1, "{fam:?}");
        p.system.disks[d].signatures = vec!["vdd: ufs2 UUID=5f5f5f5f".into()];
        assert!(stale(&p, &built).is_empty(), "{fam:?}");
        built.zfs_stale[0].dev = dev;
        p.system.disks[d].unread = None;
        p.system.disks[d].signatures = found;
    }
}

/// What a probe of IMG finds first, as the dump writes a device's content.
fn probed(img: &[u8]) -> Value {
    crate::probe::probe_all(&crate::bytes::MemSource(img.to_vec()))
        .first()
        .unwrap_or_else(|| panic!("nothing probed"))
        .to_json()
}

/// `zfs_stale_dump(true)`'s V with the stale pool moved off vdb1 into a
/// stack on it (review-today P-5): vdb1's content BASE, and STACK, each a
/// (name, md array or not, its dm target, its slaves) from the bottom up,
/// the last one holding the stale pool's label (GUID 900).
fn stale_stacked(v: &Value, base: &Value, stack: &[(&str, bool, &str, &[&str])]) -> Value {
    let mut v = v.clone();
    let parts = v
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .find(|d| d.get_str("name") == Some("vdb"))
        .and_then(|d| d.get_mut("partitions"))
        .and_then(Value::as_array_mut)
        .unwrap();
    let p = parts
        .iter_mut()
        .find(|p| p.get_str("name") == Some("vdb1"))
        .unwrap();
    let pool = p.get("content").unwrap().clone();
    assert_eq!(pool.get_str("type"), Some("zfs_member"));
    p.put("content", base.clone());
    let top = stack.last().unwrap().0;
    for (i, (name, md, target, slaves)) in stack.iter().enumerate() {
        let slaves: Vec<Value> = slaves.iter().map(|s| Value::from(*s)).collect();
        let mut e = crate::json::parse(&format!(
            r#"{{"name": "{name}", "path": "/dev/{name}", "kind": "{}", "size_bytes": 7340032, "holders": [], "partition_table": null, "partitions": []}}"#,
            if *md { "md" } else { "dm" }
        ))
        .unwrap();
        e.put("slaves", slaves.clone());
        if *md {
            let members: Vec<Value> = slaves
                .iter()
                .enumerate()
                .map(|(n, s)| {
                    crate::json::Obj::new()
                        .set("device", s.clone())
                        .set("slot", n.to_string())
                        .set("state", "in_sync")
                        .build()
                })
                .collect();
            e.put(
                "md",
                crate::json::Obj::new()
                    .set("level", "raid1")
                    .set("raid_disks", 1)
                    .set("metadata_version", "1.2")
                    .set("members", members)
                    .build(),
            );
        } else {
            e.put(
                "dm",
                crate::json::Obj::new()
                    .set("dm_name", format!("old{i}"))
                    .set("target", *target)
                    .build(),
            );
        }
        if *name == top {
            e.put("content", pool.clone());
        } else {
            e.put("content", Value::Null);
        }
        let sect = if *md { "md_arrays" } else { "dm_devices" };
        if v.at(&["storage", sect]).and_then(Value::as_array).is_none() {
            v.get_mut("storage").unwrap().put(sect, Vec::<Value>::new());
        }
        v.at_mut(&["storage", sect])
            .and_then(Value::as_array_mut)
            .unwrap()
            .push(e);
    }
    for l in v
        .at_mut(&["storage", "zfs", "pools_from_labels"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .filter(|l| l.get_str("pool_guid") == Some("900"))
    {
        l.put("member_devices", vec![Value::from(top)]);
    }
    v
}

/// Review-today P-5 (LA6's `zfs_stale_pool` saw a stale pool only on a
/// disk or partition): the stale same-named pool is on LUKS or md on vdb1,
/// restored in place with --erase.  Refused (exit 4, nothing written) where
/// the target holds right now the container whose wipe erases the pool:
/// a LUKS container load formats anew (also under LVM), an md array whose
/// labels the partition stage zeroes on its members.  The problem names
/// the device, the container and where it is (`container`,
/// `container_at`); `--accept-empty DEV` goes on.  Not refused: another
/// LUKS UUID or another md creation time there (not that container), a
/// blank target, a run that wipes nothing, a LUKS2 header the dump kept, an
/// md array whose data begins past the stage's 4 MiB (its front labels
/// stay), an LV on a plain PV (vgcfgrestore puts it back where it was).
#[test]
fn p5_in_place_a_stale_pool_on_luks_or_md_is_not_erased_unasked() {
    use crate::load::codes::{Problem, ProblemCode};
    let (src, v) = zfs_stale_dump(true);
    let stale = |p: &[Problem]| -> Vec<Problem> {
        p.iter()
            .filter(|x| x.code == ProblemCode::ZfsStalePool)
            .cloned()
            .collect()
    };
    // vdd: the 16 MiB disk, vdd1 at sector 2048 holding IMG.
    let rescue = |name: &str, img: Option<&[u8]>| {
        let mut vdd = vec![0u8; 16 * MIB];
        let vdb = std::fs::read(src.p("/dev/vdb")).unwrap();
        vdd[..512].copy_from_slice(&vdb[..512]);
        if let Some(i) = img {
            put(&mut vdd, 2048, i);
        }
        zfs_stale_rescue(&src, name, &vdd)
    };
    const LUKS_U: &str = "5ca1ab1e-0000-4000-8000-0000000000aa";
    let luks_img = luks::sample::luks2(LUKS_U, "old");
    let luks_base = probed(&luks_img);
    assert_eq!(luks_base.get_str("type"), Some("crypto_LUKS"));
    let on_luks: &[(&str, bool, &str, &[&str])] = &[("dm-9", false, "crypt", &["vdb1"])];

    // LUKS in place: refused, naming the container.
    let vl = stale_stacked(&v, &luks_base, on_luks);
    let t = rescue("rescue-p5-luks", Some(&luks_img));
    let (p, _) = zfs_stale_plan(&vl, &t, &[]);
    let s = stale(&p);
    assert_eq!(s.len(), 1, "{p:?}");
    let f = |k: &str| s[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("target"), f("pool"), f("guid"), f("live_guid")),
        (
            Some("dm-9".into()),
            Some("vdd".into()),
            Some("rpool".into()),
            Some("900".into()),
            Some("777".into())
        )
    );
    assert_eq!(
        (f("container"), f("container_at")),
        (Some("crypto_LUKS".into()), Some("vdd1".into()))
    );
    for w in [
        "dm-9: the exported ZFS pool rpool (GUID 900) is on dm-9, over the LUKS container vdb1",
        &format!("(UUID {LUKS_U}), which is on /dev/vdd1 right now"),
        "not the imported rpool (GUID 777)",
        "no backup has it",
        "the partition stage wipes /dev/vdd, and with it that LUKS container",
        "zpool import -N 900 NEWNAME",
        "--accept-empty dm-9",
    ] {
        assert!(s[0].text.contains(w), "{w:?}: {}", s[0].text);
    }
    // The way through, and a run that wipes nothing.
    let (p, _) = zfs_stale_plan(&vl, &t, &["--accept-empty", "dm-9"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    assert!(
        !p.iter().any(|x| x.text.starts_with("--accept-empty dm-9")),
        "{p:?}"
    );
    let (p, _) = zfs_stale_plan(&vl, &t, &["--only", "mount"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    // On the other source disk's target.
    let vdd = std::fs::read(t.p("/dev/vdd")).unwrap();
    let moved = zfs_stale_moved(&src, "rescue-p5-luks-moved", &vdd);
    let (p, _) = zfs_stale_plan(&vl, &moved, &[]);
    let s = stale(&p);
    assert_eq!(s.len(), 1, "{p:?}");
    let f = |k: &str| s[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("target"), f("container_at")),
        (Some("vdc".into()), Some("vdc1".into()))
    );
    // Neighbours: another LUKS container there, a blank target.
    let other = luks::sample::luks2("5ca1ab1e-0000-4000-8000-0000000000bb", "old");
    let t2 = rescue("rescue-p5-luks-other", Some(&other));
    assert!(stale(&zfs_stale_plan(&vl, &t2, &[]).0).is_empty());
    let t3 = rescue("rescue-p5-luks-blank", None);
    let (pb, _) = zfs_stale_plan(&vl, &t3, &[]);
    assert!(stale(&pb).is_empty(), "{pb:?}");
    // Its place can't be read: asked about, naming the container.
    let t4 = rescue("rescue-p5-luks-unread", None);
    crate::bytes::fail_read(&t4.p("/dev/vdd1"), 0);
    let s = stale(&zfs_stale_plan(&vl, &t4, &[]).0);
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!(s[0].str_field("container"), Some("crypto_LUKS"));
    assert!(
        s[0].str_field("unread")
            .unwrap()
            .starts_with("vdd1 can't be read"),
        "{s:?}"
    );
    assert!(
        s[0].text.contains(&format!(
            "whether the LUKS container vdb1 (UUID {LUKS_U}) is still there"
        )) && s[0].text.contains("--accept-empty dm-9"),
        "{}",
        s[0].text
    );
    assert!(stale(&zfs_stale_plan(&vl, &t4, &["--accept-empty", "dm-9"]).0).is_empty());
    // ... and the in-place problems are the blank one's plus this one.
    let others = |p: &[Problem]| -> Vec<String> {
        p.iter()
            .filter(|x| x.code != ProblemCode::ZfsStalePool)
            .map(|x| x.text.clone())
            .collect()
    };
    assert_eq!(others(&zfs_stale_plan(&vl, &t, &[]).0), others(&pb));
    // A header the dump kept: luksHeaderRestore keeps the volume key.
    let mut kept = vl.clone();
    kept.get_mut("storage").unwrap().put(
        "luks_headers",
        vec![
            crate::json::Obj::new()
                .set("device", "vdb1")
                .set("file", "vdb1.luks")
                .build(),
        ],
    );
    assert!(stale(&zfs_stale_plan(&kept, &t, &[]).0).is_empty());

    // LVM on LUKS: the LUKS container under it.
    let lvm_on_luks: &[(&str, bool, &str, &[&str])] = &[
        ("dm-8", false, "crypt", &["vdb1"]),
        ("dm-9", false, "lvm", &["dm-8"]),
    ];
    let vll = stale_stacked(&v, &luks_base, lvm_on_luks);
    let s = stale(&zfs_stale_plan(&vll, &t, &[]).0);
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!(s[0].str_field("dev"), Some("dm-9"));
    assert_eq!(s[0].str_field("container"), Some("crypto_LUKS"));
    // An LV on a plain PV: put back where it was, not refused.
    let pv = crate::json::parse(
        r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-0000aa", "label": null, "version": "LVM2 001"}"#,
    )
    .unwrap();
    let on_pv: &[(&str, bool, &str, &[&str])] = &[("dm-9", false, "lvm", &["vdb1"])];
    assert!(stale(&zfs_stale_plan(&stale_stacked(&v, &pv, on_pv), &t, &[]).0).is_empty());

    // md in place, its data 1 MiB into the member: refused.
    let md_img = md::sample::v1(8 * MIB, 4096, "old:9", 1, 0, 0);
    let md_base = |off: u64, created: Option<u64>| {
        let mut c = probed(&md_img);
        assert_eq!(c.get_str("type"), Some("linux_raid_member"));
        c.put("data_offset_bytes", off);
        c.put("component_size_bytes", 8 * MIB as u64 - off - 65536);
        if let Some(n) = created {
            c.put("creation_time", n);
        }
        c
    };
    let on_md: &[(&str, bool, &str, &[&str])] = &[("md9", true, "", &["vdb1"])];
    let tm = rescue("rescue-p5-md", Some(&md_img));
    let vm = stale_stacked(&v, &md_base(1 << 20, None), on_md);
    let s = stale(&zfs_stale_plan(&vm, &tm, &[]).0);
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!(
        (
            s[0].str_field("dev"),
            s[0].str_field("container"),
            s[0].str_field("container_at")
        ),
        (Some("md9"), Some("linux_raid_member"), Some("vdd1"))
    );
    assert!(
        s[0].text.contains("over the md array member vdb1")
            && s[0].text.contains("--accept-empty md9"),
        "{}",
        s[0].text
    );
    let (p, _) = zfs_stale_plan(&vm, &tm, &["--accept-empty", "md9"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    // Neighbours: its data 5 MiB in (the front labels stay); another
    // array's member (made at another time) there.
    let vm5 = stale_stacked(&v, &md_base(5 << 20, None), on_md);
    assert!(stale(&zfs_stale_plan(&vm5, &tm, &[]).0).is_empty());
    let here = probed(&md_img).get("creation_time").and_then(Value::as_u64);
    let vmt = stale_stacked(&v, &md_base(1 << 20, Some(here.unwrap_or(0) + 1)), on_md);
    assert!(stale(&zfs_stale_plan(&vmt, &tm, &[]).0).is_empty());

    // The pool on a partition of the array (ZFS partitions an md device it
    // is given whole: md9p1; the VM check's case): load makes no partitions
    // inside an md array, and the array's table goes with its front.
    let on_part = |v: &Value| {
        let mut v = v.clone();
        let a = v
            .at_mut(&["storage", "md_arrays"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .iter_mut()
            .find(|a| a.get_str("name") == Some("md9"))
            .unwrap();
        let pool = a.get("content").unwrap().clone();
        a.put("content", Value::Null);
        let mut part = crate::json::parse(
            r#"{"name": "md9p1", "path": "/dev/md9p1", "number": 1, "start_lba": 2048, "size_bytes": 4194304}"#,
        )
        .unwrap();
        part.put("content", pool);
        a.put("partitions", vec![part]);
        for l in v
            .at_mut(&["storage", "zfs", "pools_from_labels"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .iter_mut()
            .filter(|l| l.get_str("pool_guid") == Some("900"))
        {
            l.put("member_devices", vec![Value::from("md9p1")]);
        }
        v
    };
    let vp = on_part(&vm);
    let s = stale(&zfs_stale_plan(&vp, &tm, &[]).0);
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!(
        (
            s[0].str_field("dev"),
            s[0].str_field("container"),
            s[0].str_field("container_at")
        ),
        (Some("md9p1"), Some("linux_raid_member"), Some("vdd1"))
    );
    assert!(s[0].text.contains("--accept-empty md9p1"), "{}", s[0].text);
    let (p, _) = zfs_stale_plan(&vp, &tm, &["--accept-empty", "md9p1"]);
    assert!(stale(&p).is_empty(), "{p:?}");
    // Its data 5 MiB in: the array's table stays, and the partition.
    assert!(stale(&zfs_stale_plan(&on_part(&vm5), &tm, &[]).0).is_empty());
}

/// Labels of another pool of the imported rpool's name, or rpool's own on a
/// device that it no longer has, under an xfs that is there now: load's
/// question about the pool alone (`--accept-empty`) would give the xfs up, and
/// on another disk it wasn't made at all.  Refused, whatever is accepted.
#[test]
fn an_xfs_over_labels_of_rpool_is_refused() {
    use crate::load::codes::ProblemCode;
    use crate::probe::xfs;
    for (guid, which) in [
        (900, "a ZFS pool rpool that wasn't imported when the dump was made (the imported rpool is another)"),
        (777, "ZFS pool rpool, which was imported without it when the dump was made"),
    ] {
        for (mounted, holds) in [(true, "is in use (xfs mounted at /srv)"), (false, "has the signature of xfs too")] {
            let (t, mut runner) = zfs_root_tree();
            zfs_answer_more(&mut runner, "zpool get ", "\nguid\t777\t-\n");
            let label = format!(
                r#"{{"version": 5000, "name": "rpool", "state": 0, "txg": 9, "pool_guid": {guid}, "top_guid": 2, "guid": 2,
                "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdb1", "ashift": 9}}}}"#
            );
            zfs_more_disk(&t, "vdb", 16, Some(&label));
            let mut img = std::fs::read(t.p("/dev/vdb")).unwrap();
            img[2048 * 512..2048 * 512 + 4096].copy_from_slice(&xfs::sample::image("srv")[..4096]);
            t.disk("vdb", "254:16", &img, 512)
                .partition("vdb", "vdb1", "254:17", 1, 2048, 16384, &img);
            if mounted {
                let m = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
                t.file("/proc/self/mountinfo", m + "90 26 254:17 / /srv rw - xfs /dev/vdb1 rw\n");
            }
            let v = run(&t, true, runner);
            let why = format!("vdb1 has the labels of {which}, and {holds}");
            // The dump says once that load refuses it, and marks it so.
            let refuses = |w: &&str| {
                w.starts_with("ZFS: ") && w.contains("vdb1") && w.contains("bko-holt load refuses this dump as it stands")
            };
            let warned = super::warning_texts(&v);
            let warned = warned.iter().map(|w| &**w).filter(refuses).count();
            let marked = v.arr_at(&["restore_refused"]).iter();
            let marked = marked.filter_map(|r| r.get_str("text")).filter(refuses).count();
            assert_eq!((warned, marked), (1, 1), "{why}");
            let r = zfs_stale_rescue(&t, "rescue-under-xfs", &img);
            for extra in [&[][..], &["--accept-empty", "vdb1"]] {
                let in_place = zfs_stale_plan(&v, &r, extra).0;
                let onto = zfs_plan_onto(v.clone(), &[("vda", "sdq"), ("vdb", "sdr")], extra);
                assert!(onto.zfs_set_aside.is_empty(), "{why}");
                for p in [in_place, onto.coded_problems().0] {
                    let of_it = |p: &&crate::load::codes::Problem| p.text.starts_with(&why);
                    let of_it: Vec<_> = p.iter().filter(of_it).map(|p| p.code).collect();
                    assert_eq!(of_it, [ProblemCode::Other], "{p:?}");
                    assert!(!p.iter().any(|p| p.code == ProblemCode::ZfsStalePool), "{p:?}");
                }
            }
        }
    }
}

/// zfs-6's other half: a hot spare's label on a device no imported pool
/// has as its spare (`zpool remove` leaves it) isn't refused either; it is
/// said, and nothing is made there.
#[test]
fn zfs6_a_spare_label_of_no_pool_is_said() {
    let (t, runner) = zfs_root_tree();
    zfs_more_disk(
        &t,
        "vdb",
        16,
        Some(r#"{"version": 5000, "state": 3, "guid": 5001, "path": "/dev/vdb1"}"#),
    );
    let v = run(&t, true, runner);
    let b = zfs_plan_onto(v, &[("vda", "sdq"), ("vdb", "sdr")], &[]);
    assert!(
        !b.problems.iter().any(|p| p.contains("wasn't imported")),
        "{:?}",
        b.problems
    );
    assert!(
        b.notes.iter().any(|n| n
            == "vdb1: a ZFS hot spare's or cache device's label, of no pool the dump has imported: nothing is made there"),
        "{:?}",
        b.notes
    );
    let create = all_cmds(&b);
    let create = create.lines().find(|l| l.starts_with("zpool create ")).unwrap();
    assert!(create.ends_with(" rpool /dev/sdq3"), "{create}");
}

/// zfs-8's controls: an unmounted dataset no bigger than an empty one (a
/// container) isn't said to be lost, only named in a note of its own; one the
/// dump lists a backup source for isn't said.  In a dump that lists no backup
/// sources (an older one) what was mounted decides, so the same is said.
#[test]
fn zfs8_only_unbacked_unmounted_data_is_said() {
    let (t, mut runner) = zfs_root_tree();
    zfs_answer_more(
        &mut runner,
        "zfs list ",
        "rpool/empty\tfilesystem\t98304\t2000\t98304\t/empty\tnoauto\tno\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\n\
         rpool/archive\tfilesystem\t5000000000\t2000\t5000000000\t/archive\tnoauto\tno\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\n",
    );
    let v = run(&t, true, runner);
    let said = |v: &Value| {
        let b = zfs_plan_onto(v.clone(), &[("vda", "vdb")], &[]);
        b.notes
            .iter()
            .filter(|n| n.starts_with("ZFS datasets that weren't mounted"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let small = |n: &String| n.contains("take no more room than an empty one");
    let (of_small, notes): (Vec<_>, Vec<_>) = said(&v).into_iter().partition(small);
    assert_eq!((notes.len(), of_small.len()), (1, 1), "{notes:?} {of_small:?}");
    assert!(notes[0].contains("rpool/archive (4.7 GiB)") && !notes[0].contains("rpool/empty"), "{notes:?}");
    assert!(of_small[0].contains("rpool/empty (96 KiB)") && !of_small[0].contains("rpool/archive"), "{of_small:?}");
    // A source for it (a BE's, say): unsaid.
    let mut with = v.clone();
    with.at_mut(&["storage", "backup_sources"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .push(crate::json::parse(r#"{"path": "/archive", "fstype": "zfs", "source": "rpool/archive"}"#).unwrap());
    assert!(said(&with).iter().all(|n| small(n) && !n.contains("rpool/archive")), "{:?}", said(&with));
    // No backup sources in the dump: the same is said.
    let mut old = v.clone();
    if let Some(Value::Obj(st)) = old.at_mut(&["storage"]) {
        st.retain(|(k, _)| k != "backup_sources");
    }
    assert_eq!(said(&old), said(&v));
}

/// Audit 2026-12-14, r2fields-3: `zfs get all` leaves out userquota@,
/// groupquota@ and projectquota@ (zfsprops(7)), and a delegation (`zfs
/// allow`) is no property at all, so dump has to ask for each by itself.
#[test]
fn audit_r2fields3_zfs_space_quotas_and_delegations_are_asked_for() {
    let (t, runner) = zfs_root_tree();
    // (Any ZFS that has user quotas answers this one: the files' owners.)
    let runner = runner.with(
        "zfs userspace -H -p -n -t all -o type,name,quota,objquota,objused rpool",
        "POSIX User\t0\t0\t0\t2\n",
    );
    let calls = std::rc::Rc::clone(&runner.calls);
    let v = run(&t, true, runner);
    // Control: the zfs tools answered, and the datasets were read.
    let tools = v.at(&["storage", "zfs", "tools"]).unwrap();
    assert_eq!(s(tools, &["datasets", "0", "name"]), "rpool");
    let calls = calls.borrow();
    let ran = |p: &str| calls.iter().any(|c| c.starts_with(p));
    let got = |p: &str| {
        calls
            .iter()
            .any(|c| c.starts_with("zfs get ") && c.contains(p))
    };
    let mut never = Vec::new();
    if !(ran("zfs userspace ") || got("userquota@")) {
        never.push("per-user quotas");
    }
    let all_types = calls
        .iter()
        .any(|c| c.starts_with("zfs userspace ") && c.contains(" -t "));
    if !(ran("zfs groupspace ") || all_types || got("groupquota@")) {
        never.push("per-group quotas");
    }
    if !(ran("zfs projectspace ") || got("projectquota@")) {
        never.push("per-project quotas");
    }
    if !ran("zfs allow ") {
        never.push("delegations (zfs allow)");
    }
    let zfs: Vec<&String> = calls.iter().filter(|c| c.starts_with("zfs ")).collect();
    assert!(
        never.is_empty(),
        "dump never asks for {never:?}; it ran {zfs:#?}"
    );
}
