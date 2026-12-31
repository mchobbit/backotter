//! Tests of commands/pool.rs: `zpool create`, and the second import that has
//! ZFS write the devices' own names (docs/design/zfs-vdev-devid.md).

use super::{
    Dump, at_mut, boot_text, built_from, built_on, corpus, dataset_mut, err_of, fakes, json, leaf,
    leaf3, line_of, mapping, options, owned, partition_content, run_script, run_script_in, set,
    shells, text, unset, without_label_hostid,
};
use crate::json::Value;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::pool::records_dev_strs;
use crate::load::commands::{Built, build};
use crate::load::target::Mapping;
use crate::load::{RUN_DIR, Stage};
use crate::testutil::TempDir;

/// The path of debian13-zfs's one pool, rpool, and of its label.
const DEBIANS_POOL: &str = "storage.zfs.tools.imported_pools.0";
const DEBIANS_LABEL: &str = "storage.zfs.pools_from_labels.0";

/// B's assemble stage.
fn assemble(b: &Built) -> String {
    text(b.stage(Stage::Assemble))
}

/// The `zpool create` line of V's plan.
#[track_caller]
fn zpool_create(v: &Value) -> String {
    let assemble = assemble(&built_from(v, &[]));
    line_of(&assemble, "zpool create ").to_string()
}

/// The whole command, word for word: the pool's own properties and its features
/// by -o, its root dataset's by -O; and under another name here (-t).
#[test]
fn a_pool_is_made_with_the_sources_properties_and_features() {
    // autorewritten
    let mut v = corpus("debian13-zfs");
    without_label_hostid(&mut v);
    let features =
        json(r#"{"lz4_compress": "active", "longname": "enabled", "draid": "disabled"}"#);
    set(&mut v, &format!("{DEBIANS_POOL}.features"), features);
    let made = "-o ashift=12 -o autotrim=on -o feature@lz4_compress=enabled -o feature@longname=enabled -O mountpoint=/ -O compression=lz4 -O canmount=off -O xattr=on -O dnodesize=auto -O acltype=posix -O relatime=on -O normalization=formD -O utf8only=on -R /mnt/bko-target rpool";
    assert_eq!(
        zpool_create(&v),
        format!("zpool create -f -d -o cachefile=none {made} /dev/vdb3")
    );
    assert_eq!(
        line_of(&assemble(&renamed_plan(&v)), "zpool create "),
        format!("zpool create -f -d -o cachefile=none -t rpool_bko {made} /dev/sdq3")
    );
}

/// A legacy pool (version 28) is made at its version, named once, with no
/// feature@ words, though its features are listed (as zpool get lists them)
/// and its version is set locally too.
#[test]
fn legacy_pool_keeps_its_version() {
    // autorewritten
    let debian = corpus("debian13-zfs");
    let with_features = zpool_create(&debian);
    let start = with_features.split(" -o feature@").next().unwrap();
    let end = &with_features[with_features.find(" -O ").unwrap()..];

    for (key, version) in [
        ("properties.version", Value::from("28")),
        ("local_properties.version", "28".into()),
        ("properties.version", 28u64.into()),
    ] {
        let mut v28 = debian.clone();
        set(&mut v28, &format!("{DEBIANS_POOL}.{key}"), version);
        let create = zpool_create(&v28);
        assert_eq!(create.matches("version=").count(), 1, "{create}");
        assert_has!(create, " -o version=28 ", "{key}");
        assert_lacks!(create, "feature@", "{key}");
        assert_eq!(
            create.replace(" -o version=28", ""),
            format!("{start}{end}"),
            "{key}"
        );
    }
}

/// Its version is `-` or 5000.
#[test]
fn a_pool_with_features_never_names_its_version() {
    let mut v = corpus("debian13-zfs");
    let create = zpool_create(&v);
    assert_has!(create, "-o feature@async_destroy=enabled ");
    assert_lacks!(create, "version=");
    let version = format!("{DEBIANS_POOL}.properties.version");
    set(&mut v, &version, "5000");
    assert_eq!(zpool_create(&v), create);
}

// The sector size, 2^ashift bytes.

/// debian13-zfs with the pool's ashift 0 (automatic) and its vdev's, in the
/// label, ASHIFT.
fn with_automatic_ashift(ashift: u64) -> Value {
    let mut v = corpus("debian13-zfs");
    unset(&mut v, &format!("{DEBIANS_POOL}.local_properties.ashift"));
    set(&mut v, &format!("{DEBIANS_POOL}.properties.ashift"), "0");
    let vdev = format!("{DEBIANS_LABEL}.top_level_vdevs.0.ashift");
    set(&mut v, &vdev, ashift);
    v
}

/// The review of F6 (illumos' min-ashift): a pool whose ashift property is
/// 0 (automatic) is made under the least ashift its vdevs' labels have:
/// Linux's `zfs_vdev_min_auto_ashift`, FreeBSD's `vfs.zfs.vdev.min_auto_ashift` (the
/// old `vfs.zfs.min_auto_ashift` where that isn't: its use warns on the console).
#[test]
fn zfs_least_ashift_by_system() {
    // autorewritten
    let mut v = with_automatic_ashift(12);
    let least = "/sys/module/zfs/parameters/zfs_vdev_min_auto_ashift";
    let linux = zpool_create(&v);
    assert_has!(linux, format!("old=$(cat {least}); echo 12 > {least}"));
    // Put back, in the function that its traps call.
    assert_has!(linux, format!("; echo $old > {least}; }}; trap pb EXIT"));
    set(&mut v, "os.family", "freebsd");
    let freebsd = zpool_create(&v);
    assert_has!(
        freebsd,
        "ak=vfs.zfs.vdev.min_auto_ashift; sysctl -n $ak >/dev/null 2>&1 || ak=vfs.zfs.min_auto_ashift; old=$(sysctl -n $ak); sysctl $ak=12 >/dev/null"
    );
    assert_has!(freebsd, r#"[ -z "$ak" ] || sysctl $ak=$old >/dev/null"#);
    assert_lacks!(freebsd, "/sys/");
}

/// illumos' ZFS has no such setting (its vdevs take their disks'), so its
/// plan wrote Linux's /sys path, which isn't there: now nothing, and a note
/// where the source's ashift was more than 9.
#[test]
fn illumos_has_no_least_ashift_to_set() {
    // autorewritten
    for (ashift, noted) in [(9, false), (12, true)] {
        let mut v = with_automatic_ashift(ashift);
        set(&mut v, "os.family", "illumos");
        let create = zpool_create(&v);
        assert_lacks!(create, "ashift");
        assert!(create.starts_with("zpool create "), "{create}");
        let note = format!(
            "the source's vdevs have ashift {ashift}, its pool property 0 (automatic); this system's ZFS has no least ashift to set"
        );
        let mut notes = built_from(&v, &[]).notes.into_iter();
        assert_eq!(notes.any(|n| n.contains(&note)), noted, "{ashift}");
    }
}

/// The same disks as the source's (512n) get its ashift 9, and a source of
/// ashift 12 gets 12 on 512e ones.
#[test]
fn a_pool_on_disks_like_the_sources_gets_its_ashift() {
    for ashift in [9, 12] {
        assert_eq!(ashift_made(&with_automatic_ashift(ashift), ashift), ashift);
    }
}

/// Audit r2numbers-2: a pool made on 512-byte-sector disks with the ashift
/// property 0 (automatic) has ashift 9 vdevs.  `min_auto_ashift` is only a
/// floor: `OpenZFS` takes a new vdev's ashift from the disk's physical sector
/// size where that is larger, so on a 512e replacement disk (logical 512,
/// physical 4096; load compares the logical sizes only) the pool comes back
/// ashift 12, and it can't be changed after.  The maximum over the vdevs
/// also raises the data vdevs to 12 where only a log vdev is 12, on disks
/// like the source's own.
#[test]
#[ignore = "r2numbers-2: an ashift 9 pool is made with another ashift"]
fn audit_r2numbers2_an_ashift_9_pool_is_made_ashift_9_again() {
    // autorewritten
    let nine = with_automatic_ashift(9);
    let logged = with_log_of_ashift_12(nine.clone());
    let made = [
        ("all vdevs 9, onto a 512e disk", ashift_made(&nine, 12)),
        (
            "data vdev 9 and log vdev 12, onto 512n disks",
            ashift_made(&logged, 9),
        ),
    ];
    let wrong: Vec<_> = made.iter().filter(|(_, ashift)| *ashift != 9).collect();
    assert_empty!(wrong, "the data vdev's ashift");
}

/// V, a debian13-zfs, with a log vdev on vda2 (its swap otherwise).
fn with_log_of_ashift_12(mut v: Value) -> Value {
    // autorewritten
    let vdevs = at_mut(&mut v, &format!("{DEBIANS_LABEL}.top_level_vdevs")).as_array_mut();
    vdevs.unwrap().push(json(
        r#"{"type": "disk", "id": 1, "guid": 7, "path": "/dev/vda2", "whole_disk": 0, "ashift": 12, "is_log": 1}"#,
    ));
    let logs = json(&format!("{{{}}}", leaf("/dev/vda2")));
    set(&mut v, &format!("{DEBIANS_POOL}.vdevs.logs"), logs);
    *partition_content(&mut v, "vda2") = json(r#"{"type": "zfs_member", "pool_name": "rpool"}"#);
    set(&mut v, "storage.swaps", Value::Arr(vec![]));
    let fstab = at_mut(&mut v, "storage.fstab").as_array_mut().unwrap();
    fstab.retain(|line| line.get_str("type") != Some("swap"));
    v
}

/// The data vdev's ashift when V's `zpool create` makes it on a disk of
/// 512-byte logical and 2^PHYSICAL-byte physical sectors.
///
/// The command is run by sh with a fake zpool that notes its words and the
/// module's two limits at that moment; vdev.c's rule (`OpenZFS` 2.4.5,
/// `vdev_open` and `vdev_ashift_optimize`) then gives the ashift.
fn ashift_made(v: &Value, physical: u64) -> u64 {
    // autorewritten
    let b = built_from(v, &[]);
    assert_empty!(b.problems);
    let creates = |c: &&Cmd| c.shell().contains("zpool create ");
    let command = b
        .stage(Stage::Assemble)
        .iter()
        .find(creates)
        .unwrap()
        .shell();

    let t = TempDir::new("audit-r2numbers2");
    let dir = t.path().display().to_string();
    // The module's defaults (vdev.c).
    std::fs::write(t.path().join("zfs_vdev_min_auto_ashift"), "9\n").unwrap();
    std::fs::write(t.path().join("zfs_vdev_max_auto_ashift"), "14\n").unwrap();
    let zpool = format!(
        "[ \"$1\" = create ] || exit 0\necho $(cat {dir}/zfs_vdev_min_auto_ashift {dir}/zfs_vdev_max_auto_ashift) \"$@\" >{dir}/made"
    );
    let bin = fakes(t.path(), &[("zpool", zpool)]);
    let script = command.replace("/sys/module/zfs/parameters", &dir);
    let out = run_script(&script, &bin, t.path(), &t.path().join("tmp"), None);
    assert_ran!(out, "{command}\n");

    let made = std::fs::read_to_string(t.path().join("made")).expect("zpool create ran");
    let words: Vec<&str> = made.split_whitespace().collect();
    let number = |word: &str| word.parse::<u64>().unwrap();
    let (min, max) = (number(words[0]), number(words[1]));
    let options = words.windows(2).filter(|pair| pair[0] == "-o");
    let mut asked = options.filter_map(|pair| pair[1].strip_prefix("ashift="));
    let asked = asked.next().map_or(0, number);
    let logical = 9;
    if asked >= logical {
        asked
    } else if logical < physical && physical <= max {
        max.max(logical).min(min.max(physical))
    } else {
        min.max(logical)
    }
}

// The hostid.

const SPL_HOSTID: &str = "/sys/module/spl/parameters/spl_hostid";

/// F6 (the user's decision of 2026-12-16): the restored pool is made, and
/// imported again by the open stage, under the source's hostid (its label's
/// in the dump), spl's put back after, so every label it writes, its
/// export's too, carries the source's hostid, not the rescue system's.
#[test]
fn zfs_pool_made_and_imported_under_the_source_hostid() {
    // autorewritten
    let mut v = corpus("debian13-zfs");
    let hostid = at_mut(&mut v, &format!("{DEBIANS_LABEL}.hostid")).as_u64();
    let hostid = hostid.unwrap();
    let source = format!("{{ echo {hostid} > {SPL_HOSTID}; }} 2>/dev/null");
    let b = built_from(&v, &[]);

    let assemble = assemble(&b);
    assert_has!(
        assemble,
        format!("under the source's hostid 0x{hostid:08x}")
    );
    let create = line_of(&assemble, "zpool create ");
    assert!(create.starts_with("sh -c 'ho=; pb() { "), "{create}");
    let put_back = format!(
        r#"[ -z "$ho" ] || {{ echo "$ho" > {SPL_HOSTID}; }} 2>/dev/null || echo "warning: spl_hostid can not be put back"#
    );
    assert_has!(create, put_back);
    assert_order!(
        create,
        [&source, "zpool create ", " 9>&-; s=$?; pb; exit $s'"]
    );
    assert!(create.ends_with("; exit $s'"), "{create}");

    let open = text(b.stage(Stage::Open));
    let import = line_of(&open, "zpool import ");
    assert_has!(import, ">/dev/null 2>&1 && exit 0; ho=; pb() { ");
    assert_order!(import, [&source, "zpool import ", "pb; exit $s"]);
    assert!(import.ends_with(" 9>&-; s=$?; pb; exit $s'"), "{import}");

    let mut steps = b.stage(Stage::Assemble).iter().chain(b.stage(Stage::Open));
    assert!(steps.any(|c| c.warns));
}

/// None, or one of more than 32 bits.
#[test]
fn a_label_without_a_hostid_that_spl_takes_changes_none() {
    // autorewritten
    for hostid in [Value::Null, Value::from(1u64 << 32)] {
        let mut v = corpus("debian13-zfs");
        set(&mut v, &format!("{DEBIANS_LABEL}.hostid"), hostid.clone());
        let b = built_from(&v, &[]);
        for stage in [Stage::Assemble, Stage::Open, Stage::Close] {
            assert_lacks!(text(b.stage(stage)), "spl_hostid", "{hostid:?}");
        }
        let create = zpool_create(&v);
        assert!(create.starts_with("zpool create "), "{create}");
    }
}

// zfs-vdev-devid: a pool whose source vdevs record a `devid` or `phys_path` is
// exported and imported again by a scan.

/// Which are: a source vdev with one of them (a non-empty string), in its
/// labels' tree or in `zpool status -j`'s, at any depth (a mirror's children).
#[test]
fn zfs_records_dev_strs_decides_from_the_dump() {
    // autorewritten
    const PLAIN: &str = r#"{"/dev/vda3": {"path": "/dev/vda3"}}"#;
    let pool = |vdevs: &str| {
        json(&format!(
            r#"{{"name": "tank", "vdevs": {{"vdevs": {{"tank": {{"vdevs": {vdevs}}}}}, "spares": null}}}}"#
        ))
    };
    for (vdev, recorded) in [
        (r#"{"type": "disk", "path": "/dev/vda3"}"#, false),
        (
            r#"{"type": "disk", "path": "/dev/vda3", "devid": null, "phys_path": null}"#,
            false,
        ),
        (
            r#"{"type": "disk", "path": "/dev/vda3", "devid": "", "phys_path": ""}"#,
            false,
        ),
        (
            r#"{"type": "disk", "path": "/dev/mapper/v", "devid": "dm-uuid-CRYPT-LUKS2-a-v"}"#,
            true,
        ),
        (
            r#"{"type": "disk", "path": "/dev/mapper/v", "phys_path": "/dev/disk/by-uuid/7"}"#,
            true,
        ),
        (
            r#"{"type": "mirror", "children": [{"type": "disk", "path": "/dev/vda3"}, {"type": "disk", "path": "/dev/vdb3", "devid": "ata-X-part3"}]}"#,
            true,
        ),
    ] {
        let label = json(&format!(
            r#"{{"name": "tank", "top_level_vdevs": [{vdev}]}}"#
        ));
        let is = records_dev_strs(Some(&label), &pool(PLAIN));
        assert_eq!(is, recorded, "label's {vdev}");
    }
    for (vdevs, recorded) in [
        (PLAIN, false),
        (
            r#"{"/dev/vda3": {"path": "/dev/vda3", "phys_path": "pci-0000:00:05.0"}}"#,
            true,
        ),
        (
            r#"{"/dev/vda3": {"path": "/dev/vda3", "devid": null}}"#,
            false,
        ),
    ] {
        let is = records_dev_strs(None, &pool(vdevs));
        assert_eq!(is, recorded, "status's {vdevs}");
    }
}

/// Sets what the label of POOL in V records of its first top-level vdev, or of
/// that one's CHILD (a mirror's).
#[track_caller]
fn set_dev_strs(v: &mut Value, pool: &str, child: Option<usize>, devid: &str, phys_path: &str) {
    // autorewritten
    let labels = at_mut(v, "storage.zfs.pools_from_labels").as_array_mut();
    let mut labels = labels.unwrap().iter_mut();
    let label = labels.find(|l| l.get_str("name") == Some(pool)).unwrap();
    let mut vdev = at_mut(label, "top_level_vdevs.0");
    if let Some(child) = child {
        vdev = at_mut(vdev, &format!("children.{child}"));
    }
    vdev.put("devid", devid);
    vdev.put("phys_path", phys_path);
}

/// debian13-zfs whose vdev records its devid, and its pool's GUID.
fn with_a_devid() -> (Value, String) {
    let mut v = corpus("debian13-zfs");
    set_dev_strs(&mut v, "rpool", None, "virtio-bkodisk-part3", "");
    let guid = at_mut(&mut v, &format!("{DEBIANS_LABEL}.pool_guid")).as_str();
    let guid = guid.unwrap().to_string();
    (v, guid)
}

/// On Linux, after the pool's reguid and its own dataset's unmount, it is
/// exported (udev shown its devices again, settled) and imported again by a
/// scan of its own devices, as open imports it (by its GUID, -N,
/// cachefile=none, under the source's hostid, F6): a cache-file import (the
/// restored system's first) never writes them.
#[test]
fn zfs_pool_with_source_devids_is_imported_again_by_a_scan() {
    // autorewritten
    let (mut v, guid) = with_a_devid();
    let hostid = at_mut(&mut v, &format!("{DEBIANS_LABEL}.hostid")).as_u64();
    let hostid = hostid.unwrap();
    let b = built_from(&v, &[]);
    let assemble = assemble(&b);
    let reguid = format!("zpool reguid -g {guid} rpool");
    let steps = [
        &*reguid,
        "zfs unmount",
        "zpool export rpool",
        "zpool import ",
    ];
    assert_order!(assemble, steps);

    let export = line_of(&assemble, "zpool export rpool");
    assert_has!(export, "until udevadm settle; zpool export rpool; do");
    assert_has!(
        export,
        "; udevadm trigger --action=change /dev/vdb3 || echo \"warning: udevadm trigger failed"
    );
    assert!(export.ends_with("; udevadm settle || echo \"warning: udevadm settle failed, so the pool'\\''s vdevs may get no devid or phys_path\" >&2'"), "{export}");

    assert_has!(
        assemble,
        "# ZFS pool rpool: imported again by a scan of its own devices, nothing mounted, so that its vdevs' labels and the restored zpool.cache record their devid and phys_path"
    );
    let import = line_of(&assemble, "zpool import ");
    let unless_imported =
        "sh -c 'zpool list -H -o name rpool >/dev/null 2>&1 && exit 0; ho=; pb() { ";
    assert!(import.starts_with(unless_imported), "{import}");
    assert_has!(import, format!("{{ echo {hostid} > {SPL_HOSTID}; }}"));
    assert_has!(
        import,
        format!("zpool import -f -N -o cachefile=none -R /mnt/bko-target -d /dev/vdb3 {guid} 9>&-")
    );
    let open = text(b.stage(Stage::Open));
    assert_eq!(line_of(&open, "zpool import "), import);

    let warning = b.stage(Stage::Assemble).iter().filter(|c| c.warns);
    assert!(warning.count() >= 3);
}

/// The rest of the plan is that of a pool without them.
#[test]
fn a_rescan_is_two_steps_more() {
    // autorewritten
    let without = built_from(&corpus("debian13-zfs"), &[]);
    let with = built_from(&with_a_devid().0, &[]);
    for stage in [
        Stage::Partition,
        Stage::Format,
        Stage::Mount,
        Stage::Boot,
        Stage::Close,
        Stage::Open,
    ] {
        assert_eq!(text(with.stage(stage)), text(without.stage(stage)));
    }
    let is_rescan = |c: &Cmd| {
        let shell = c.shell();
        shell.contains("zpool export") || shell.contains("zpool import")
    };
    let assembled = without.stage(Stage::Assemble);
    assert!(!assembled.iter().any(is_rescan), "{}", text(assembled));
    let steps = with.stage(Stage::Assemble).iter();
    let (rescan, rest): (Vec<&Cmd>, Vec<&Cmd>) = steps.partition(|c| is_rescan(c));
    assert_eq!(rescan.len(), 2);
    let shells = rest.iter().map(|c| c.shell());
    assert_eq!(shells.collect::<String>(), text(assembled));
}

/// FreeBSD's ZFS writes no such strings this way; illumos' dumps record them,
/// but its ZFS writes them at its own import.
#[test]
fn only_linux_makes_a_rescan() {
    // autorewritten
    let mut freebsd = with_a_devid().0;
    set(&mut freebsd, "os.family", "freebsd");
    let illumos = corpus("omnios58");
    let of = |path: &str| illumos.at(&path.split('.').collect::<Vec<_>>());
    let pool = of("storage.zfs.tools.imported_pools.0").unwrap();
    assert!(records_dev_strs(
        of("storage.zfs.pools_from_labels.0"),
        pool
    ));
    for b in [
        built_from(&freebsd, &[]),
        built_on(&illumos, &[("c3t0d0", "sdq")], &[]),
    ] {
        let assemble = assemble(&b);
        assert_has!(assemble, "zpool create ");
        assert_lacks!(assemble, "zpool export");
        assert_lacks!(assemble, "zpool import");
    }
}

/// With more than one pool (Ubuntu's bpool and rpool), only the one whose
/// source vdevs record them.
#[test]
fn a_rescan_is_of_one_pool() {
    let mut v = corpus("ubuntu26-zfs");
    set_dev_strs(&mut v, "rpool", None, "", "/dev/disk/by-uuid/1");
    let assemble = assemble(&built_from(&v, &[]));
    assert_has!(assemble, "zpool export rpool;");
    assert_lacks!(assemble, "zpool export bpool");
    assert_eq!(assemble.matches("zpool import ").count(), 1, "{assemble}");
    assert_has!(assemble, " -d /dev/vdb4 ");
    assert_lacks!(assemble, " -d /dev/vdb2 ");
}

/// A mirror whose root is an encryption root: each of its devices is shown to
/// udev and named to the import, and its key loaded again after, before any
/// dataset below the root is made.
#[test]
fn a_rescan_loads_the_roots_key() {
    // autorewritten
    let mut v = corpus("ubuntu26-zfsmirror");
    set_dev_strs(&mut v, "rpool", Some(1), "virtio-b-part3", "");
    let b = built_on(&v, &[("vda", "sdq"), ("vdb", "sdr")], &[]);
    let load_key = format!(
        "keystatus rpool)\" = available ] || zfs load-key -L file://{RUN_DIR}/keys/rpool rpool"
    );
    let assemble = assemble(&b);
    assert_order!(
        assemble,
        [
            "zpool export rpool",
            "udevadm trigger --action=change /dev/sdq3 /dev/sdr3 ||",
            "zpool import ",
            " -d /dev/sdq3 -d /dev/sdr3 ",
            &load_key,
            "zfs create ",
        ]
    );
    let made = assemble.find("zfs create ");
    assert!(assemble.find(&load_key) < made, "{assemble}");
    let loads = assemble.matches("zfs load-key -L ").count();
    assert_eq!(loads, 1, "one before the import: {assemble}");
}

/// A pool's spare or cache device is shown to udev and named to the import
/// with its other devices.  (A file vdev isn't planned at all: `leaf` refuses
/// a path that isn't a layout device.)
#[test]
fn zfs_rescan_names_spare_and_cache_devices() {
    // autorewritten
    for class in ["spares", "l2cache"] {
        let mut v = corpus("proxmox9-mirror");
        without_label_hostid(&mut v);
        let vdevs = at_mut(&mut v, "storage.zfs.tools.imported_pools.0.vdevs");
        let mut data = json(&format!("{{{}}}", leaf3("vda")));
        at_mut(&mut data, "/dev/vda3").put("devid", "virtio-a-part3");
        set(vdevs, "vdevs.rpool.vdevs", data);
        set(vdevs, class, json(&format!("{{{}}}", leaf3("vdb"))));
        let b = built_on(&v, &[("vda", "vda"), ("vdb", "vdb")], &[]);
        assert_empty!(b.problems, "{class}");
        let assemble = assemble(&b);
        let export = line_of(&assemble, "zpool export rpool;");
        let trigger = "udevadm trigger --action=change /dev/vda3 /dev/vdb3 ||";
        assert_has!(export, trigger, "{class}");
        let import = line_of(&assemble, "zpool import ");
        assert_has!(import, " -d /dev/vda3 -d /dev/vdb3 ", "{class}");
    }
}

/// zfs-vdev-devid review: the rescan's first step fails only when the
/// export does.  udev's trigger and settle after it (udevadm missing, or
/// its queue busy past settle's timeout) are warnings, so an exported pool
/// always goes on to the import; an export that keeps failing (busy) ends
/// the step 1, after `settled_loop`'s tries, the pool still imported.
#[test]
fn zfs_rescan_export_step_fails_only_on_the_export() {
    // autorewritten
    let b = built_from(&with_a_devid().0, &[]);
    let mut steps = b.stage(Stage::Assemble).iter();
    let exports = |c: &&Cmd| c.argv.len() == 3 && c.argv[2].contains("zpool export rpool");
    let script = &steps.find(exports).unwrap().argv[2];

    let t = TempDir::new("zfs-rescan-export");
    let (root, tmp) = (t.path().join("root"), t.path().join("tmp"));
    std::fs::create_dir_all(&root).unwrap();
    let log = t.path().join("calls");
    // What the step SH runs does when udevadm and zpool end with these.
    let run = |sh: &[&'static str], udevadm: u8, zpool: u8| {
        let _ = std::fs::remove_file(&log);
        let ends = |status: u8| {
            let log = log.display();
            format!("echo \"$(basename \"$0\") $*\" >> {log}; exit {status}")
        };
        let programs = [
            ("udevadm", ends(udevadm)),
            ("zpool", ends(zpool)),
            ("sleep", ":".into()),
        ];
        let bin = fakes(t.path(), &programs);
        let o = run_script_in(sh, script, &bin, &root, &tmp, None);
        (o, std::fs::read_to_string(&log).unwrap())
    };

    for sh in shells() {
        let (o, calls) = run(&sh, 1, 0);
        let err = err_of(&o);
        assert_ran!(o, "{sh:?}: {err}");
        assert_has!(err, "warning: udevadm trigger failed", "{sh:?}");
        assert_has!(err, "warning: udevadm settle failed", "{sh:?}");
        assert_eq!(calls.matches("zpool export rpool").count(), 1, "{calls}");
        assert!(calls.trim_end().ends_with("udevadm settle"), "{calls}");
    }

    let (o, calls) = run(&["sh"], 0, 1);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(calls.matches("zpool export rpool").count(), 5, "{calls}");
    assert_lacks!(calls, "udevadm trigger");
}

/// zfs-vdev-devid review: with no pool GUID in the dump it is imported by its
/// name.
#[test]
fn a_rescan_without_a_guid_is_by_name() {
    let mut v = with_a_devid().0;
    unset(&mut v, &format!("{DEBIANS_LABEL}.pool_guid"));
    unset(&mut v, &format!("{DEBIANS_POOL}.properties.guid"));
    let assemble = assemble(&built_from(&v, &[]));
    assert_lacks!(assemble, "zpool reguid");
    let import = line_of(&assemble, "zpool import ");
    assert_has!(import, " -d /dev/vdb3 rpool 9>&-");
    assert_has!(import, SPL_HOSTID);
}

/// With no source hostid, it has no F6 wrapper.
#[test]
fn a_rescan_without_a_hostid_is_plain() {
    // autorewritten
    let (mut v, guid) = with_a_devid();
    without_label_hostid(&mut v);
    let assemble = assemble(&built_from(&v, &[]));
    assert_eq!(
        line_of(&assemble, "zpool import "),
        format!(
            "sh -c 'zpool list -H -o name rpool >/dev/null 2>&1 || zpool import -f -N -o cachefile=none -R /mnt/bko-target -d /dev/vdb3 {guid}'"
        )
    );
}

// A pool renamed because the system load runs on has one of its name.

/// The plan for V, an ubuntu26-zfsmirror, onto sdq and sdr, its rpool made as
/// `rpool_bko`.
fn renamed_plan(v: &Value) -> Built {
    let onto = mapping(&[("vda", "sdq"), ("vdb", "sdr")]);
    let renamed = Mapping {
        pool_names: owned(&[("rpool", "rpool_bko")]),
        ..onto
    };
    build(&v.layout(), &options(&[]), &renamed)
}

/// The rescan imports it as `-t GUID HERE` and loads its root's key under
/// HERE, both before the `zfs set mountpoint=/NAME HERE` of a pool with no
/// mountpoint of its own (neither local nor received).
#[test]
fn a_renamed_pools_rescan_is_by_its_name_here() {
    // autorewritten
    let mut v = corpus("ubuntu26-zfsmirror");
    set_dev_strs(&mut v, "rpool", None, "virtio-a-part3", "");
    let root = dataset_mut(&mut v, "rpool");
    set(root, "properties.mountpoint.source", "default");
    let guid = at_mut(&mut v, "storage.zfs.pools_from_labels.0.pool_guid");
    let guid = guid.as_str().unwrap().to_string();
    let assemble = assemble(&renamed_plan(&v));

    let import = line_of(&assemble, "zpool import ");
    let unless_imported = "sh -c 'zpool list -H -o name rpool_bko >/dev/null 2>&1 && exit 0; ";
    assert!(import.starts_with(unless_imported), "{import}");
    let from = format!(" -d /dev/sdq3 -d /dev/sdr3 -t {guid} rpool_bko 9>&-");
    assert_has!(import, from);
    let load_key = line_of(&assemble, "zfs load-key -L ");
    let key = format!("zfs load-key -L file://{RUN_DIR}/keys/rpool rpool_bko'");
    assert!(load_key.ends_with(&key), "{load_key}");
    assert_order!(
        assemble,
        [
            "zpool export rpool_bko;",
            import,
            load_key,
            "zfs set mountpoint=/rpool rpool_bko",
        ]
    );
    assert_eq!(assemble.matches("zfs load-key -L ").count(), 1);
    assert_lacks!(assemble, "zpool export rpool;");
    assert_lacks!(assemble, " rpool'\n");
}

/// Its mountpoint is inherited again, and then it is exported; neither where it
/// isn't imported.
#[test]
fn close_exports_a_renamed_pool_with_its_own_mountpoint() {
    // autorewritten
    let mut v = corpus("ubuntu26-zfsmirror");
    let root = dataset_mut(&mut v, "rpool");
    set(root, "properties.mountpoint.source", "default");
    let b = renamed_plan(&v);
    let closers = b.stage(Stage::Close).iter().map(|c| c.argv.join(" "));
    let of_pool = closers.filter(|c| c.contains("zfs inherit") || c.contains("zpool export"));
    assert_eq!(
        of_pool.collect::<Vec<_>>(),
        [
            "sh -c zpool list -H -o name rpool_bko >/dev/null 2>&1 || exit 0; zfs inherit mountpoint rpool_bko",
            "sh -c zpool list -H -o name rpool_bko >/dev/null 2>&1 || { echo 'rpool_bko: not imported, nothing to export'; exit 0; }; i=0; until udevadm settle; zpool export rpool_bko; do i=$((i + 1)); [ $i -lt 5 ] || exit 1; sleep 1; done",
        ]
    );
}

/// A mountpoint of the pool's own, local or received, is the one it is made
/// with: nothing sets another, nor inherits it at close.
#[test]
fn a_renamed_pool_keeps_its_own_mountpoint() {
    for source in ["local", "received"] {
        let mut v = corpus("ubuntu26-zfsmirror");
        let root = dataset_mut(&mut v, "rpool");
        let own = format!(r#"{{"value": "/", "source": "{source}"}}"#);
        set(root, "properties.mountpoint", json(&own));
        let b = renamed_plan(&v);
        assert_empty!(b.problems, "{source}");
        let assemble = assemble(&b);
        let create = line_of(&assemble, "zpool create ");
        assert_has!(create, "mountpoint=/ ", "{source}");
        assert_lacks!(assemble, "zfs set mountpoint=/rpool rpool_bko", "{source}");
        let close = text(b.stage(Stage::Close));
        assert_lacks!(close, "zfs inherit mountpoint rpool_bko", "{source}");
    }
}

/// The boot stage's `zfs set keylocation` and `zpool set cachefile` name the
/// restored pool, never the running system's.
#[test]
fn boot_stage_zfs_sets_name_the_renamed_pool() {
    // autorewritten
    let boot = boot_text(&renamed_plan(&corpus("ubuntu26-zfsmirror")));
    for set in [
        "zfs set keylocation=file:///run/keystore/rpool/system.key rpool_bko\n",
        "zpool set cachefile=/mnt/bko-target/etc/zfs/zpool.cache rpool_bko\n",
    ] {
        assert_has!(boot, set);
    }
    let sets = |l: &&str| l.starts_with("zfs set") || l.starts_with("zpool set");
    for line in boot.lines().filter(sets) {
        assert!(!line.ends_with(" rpool"), "{line}");
        assert_lacks!(line, " rpool/");
    }
}
