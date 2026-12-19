//! ZFS as Linux's root: the debian13-zfs guest, and Debian 13 machines without zpool or zfs.

use super::{arr, run, s, u, zfs_root_tree};
use crate::json::Value;
use crate::sys::FakeRunner;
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
