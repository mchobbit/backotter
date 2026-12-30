//! Tests of commands/pool.rs.

use super::{
    at_mut, built_from, corpus_dump, corpus_value, fakes, leaf3, run_script, run_script_in, shells,
    text, without_label_hostid, zfs_corpus_json, zfsmirror_built, zfsmirror_json,
};
use crate::json::Value;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::pool::records_dev_strs;
use crate::load::commands::{Built, build};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{RUN_DIR, Stage};

/// A legacy pool (version 28) is made at its version, with no feature@
/// words; a feature-flags pool's command is as before, its version (`-`
/// or 5000) never named.
#[test]
fn legacy_pool_keeps_its_version() {
    fn set(v: &mut Value, path: &[&str], to: Value) {
        let Some((k, rest)) = path.split_first() else {
            *v = to;
            return;
        };
        match v {
            Value::Arr(a) => set(&mut a[k.parse::<usize>().unwrap()], rest, to),
            Value::Obj(o) => match o.iter_mut().find(|(n, _)| n == k) {
                Some((_, x)) => set(x, rest, to),
                None => {
                    o.push((k.to_string(), Value::Null));
                    set(&mut o.last_mut().unwrap().1, rest, to);
                }
            },
            _ => panic!("no {k}"),
        }
    }
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-zfs/src.json"
    ))
    .unwrap();
    let create = |v: &Value| {
        let t = text(built_from(&v.compact(), &[]).stage(Stage::Assemble));
        t.lines()
            .find(|l| l.contains("zpool create "))
            .unwrap_or_else(|| panic!("no zpool create in\n{t}"))
            .to_string()
    };
    let src = crate::json::parse(&j).unwrap();
    let pool = ["storage", "zfs", "tools", "imported_pools", "0"];
    let at = |k: &[&'static str]| -> Vec<&'static str> { pool.iter().chain(k).copied().collect() };
    let before = create(&src);
    assert!(
        before.contains("-o feature@async_destroy=enabled ") && !before.contains("version="),
        "{before}"
    );
    let mut v5000 = src.clone();
    set(&mut v5000, &at(&["properties", "version"]), "5000".into());
    assert_eq!(create(&v5000), before);
    // v28, its features listed (as zpool get lists them) and the version
    // set locally too: named once.
    for path in [
        &["properties", "version"][..],
        &["local_properties", "version"],
    ] {
        let mut v28 = src.clone();
        set(&mut v28, &at(path), "28".into());
        let a = create(&v28);
        assert_eq!(a.matches("version=").count(), 1, "{a}");
        assert!(
            a.contains(" -o version=28 ") && !a.contains("feature@"),
            "{a}"
        );
        assert_eq!(
            a.replace(" -o version=28", ""),
            before.split(" -o feature@").next().unwrap().to_string()
                + &before[before.find(" -O ").unwrap()..]
        );
    }
    let mut v28 = src.clone();
    set(&mut v28, &at(&["properties", "version"]), 28u64.into());
    assert!(create(&v28).contains(" -o version=28 "));
}

/// The review of F6 (illumos' min-ashift): a pool whose ashift property is
/// 0 (automatic) is made under the least ashift its vdevs' labels have:
/// Linux's zfs_vdev_min_auto_ashift, FreeBSD's vfs.zfs.vdev.min_auto_ashift (the
/// old vfs.zfs.min_auto_ashift where that isn't: its use warns on the console).
/// illumos' ZFS has no such setting (its vdevs take their disks'), so its
/// plan wrote Linux's /sys path, which isn't there: now nothing, and a note
/// where the source's ashift was more than 9.
#[test]
fn zfs_least_ashift_by_system() {
    fn obj<'a>(v: &'a mut Value, path: &[&str]) -> &'a mut Vec<(String, Value)> {
        let mut v = v;
        for k in path {
            v = match v {
                Value::Arr(a) => &mut a[k.parse::<usize>().unwrap()],
                Value::Obj(o) => &mut o.iter_mut().find(|(n, _)| n == k).unwrap().1,
                _ => panic!("no {k}"),
            };
        }
        match v {
            Value::Obj(o) => o,
            _ => panic!("not an object"),
        }
    }
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-zfs/src.json"
    ))
    .unwrap();
    let src = crate::json::parse(&j).unwrap();
    let plan = |family: Option<&str>, ashift: u64| {
        let mut v = src.clone();
        let pool = ["storage", "zfs", "tools", "imported_pools", "0"];
        obj(&mut v, &[&pool[..], &["local_properties"]].concat()).retain(|(k, _)| k != "ashift");
        let props = obj(&mut v, &[&pool[..], &["properties"]].concat());
        props.retain(|(k, _)| k != "ashift");
        props.push(("ashift".into(), "0".into()));
        let vdev = obj(
            &mut v,
            &[
                "storage",
                "zfs",
                "pools_from_labels",
                "0",
                "top_level_vdevs",
                "0",
            ],
        );
        vdev.retain(|(k, _)| k != "ashift");
        vdev.push(("ashift".into(), ashift.into()));
        if let Some(f) = family {
            obj(&mut v, &["os"]).push(("family".into(), f.into()));
        }
        let b = built_from(&v.compact(), &[]);
        let asm = text(b.stage(Stage::Assemble));
        let create = asm
            .lines()
            .find(|l| l.contains("zpool create "))
            .unwrap_or_else(|| panic!("{family:?}: {asm}"))
            .to_string();
        (create, b.notes.join("\n"))
    };
    let (linux, _) = plan(None, 12);
    assert!(
        linux.contains("old=$(cat /sys/module/zfs/parameters/zfs_vdev_min_auto_ashift); echo 12 > /sys/module/zfs/parameters/zfs_vdev_min_auto_ashift"),
        "{linux}"
    );
    let (freebsd, _) = plan(Some("freebsd"), 12);
    assert!(
        freebsd.contains("ak=vfs.zfs.vdev.min_auto_ashift; sysctl -n $ak >/dev/null 2>&1 || ak=vfs.zfs.min_auto_ashift; old=$(sysctl -n $ak); sysctl $ak=12 >/dev/null"),
        "{freebsd}"
    );
    assert!(
        freebsd.contains(r#"[ -z "$ak" ] || sysctl $ak=$old >/dev/null"#),
        "{freebsd}"
    );
    assert!(!freebsd.contains("/sys/"), "{freebsd}");
    for (ashift, note) in [(9, false), (12, true)] {
        let (illumos, notes) = plan(Some("illumos"), ashift);
        assert!(!illumos.contains("ashift"), "{illumos}");
        assert!(illumos.starts_with("zpool create "), "{illumos}");
        assert_eq!(
            notes.contains(&format!("the source's vdevs have ashift {ashift}, its pool property 0 (automatic); this system's ZFS has no least ashift to set")),
            note,
            "{ashift}: {notes}"
        );
    }
}

/// F6 (the user's decision of 2026-12-16): the restored pool is made, and
/// imported again by the open stage, under the source's hostid (its label's
/// in the dump), spl's put back after, so every label it writes, its
/// export's too, carries the source's hostid, not the rescue system's.  A
/// label without one (or with one of more than 32 bits): as before.
#[test]
fn zfs_pool_made_and_imported_under_the_source_hostid() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-zfs/src.json"
    ))
    .unwrap();
    let src = crate::json::parse(&j).unwrap();
    let h = src
        .at(&["storage", "zfs", "pools_from_labels", "0", "hostid"])
        .and_then(Value::as_u64)
        .unwrap();
    let param = "/sys/module/spl/parameters/spl_hostid";
    let set = format!("{{ echo {h} > {param}; }} 2>/dev/null");
    let back = format!(r#"pb; exit $s"#);
    let b = built_from(&j, &[]);
    let asm = text(b.stage(Stage::Assemble));
    let create = asm
        .lines()
        .find(|l| l.contains("zpool create "))
        .expect(&asm);
    let (i, c, k) = (
        create.find(&set).expect(create),
        create.find("zpool create ").unwrap(),
        create.find(&back).expect(create),
    );
    assert!(create.starts_with("sh -c 'ho=; pb() { "), "{create}");
    assert!(create.contains(&format!(r#"[ -z "$ho" ] || {{ echo "$ho" > {param}; }} 2>/dev/null || echo "warning: spl_hostid can not be put back"#)), "{create}");
    assert!(i < c && c < k && create.ends_with("; exit $s'"), "{create}");
    assert!(create.contains(" 9>&-; s=$?; pb; exit $s'"), "{create}");
    assert!(
        asm.contains(&format!("under the source's hostid 0x{h:08x}")),
        "{asm}"
    );
    let open = text(b.stage(Stage::Open));
    let import = open
        .lines()
        .find(|l| l.contains("zpool import "))
        .expect(&open);
    let (i, c, k) = (
        import.find(&set).expect(import),
        import.find("zpool import ").unwrap(),
        import.find(&back).expect(import),
    );
    assert!(
        import.contains(">/dev/null 2>&1 && exit 0; ho=; pb() { "),
        "{import}"
    );
    assert!(
        i < c && c < k && import.ends_with(" 9>&-; s=$?; pb; exit $s'"),
        "{import}"
    );
    assert!(
        b.stage(Stage::Assemble)
            .iter()
            .chain(b.stage(Stage::Open))
            .any(|c| c.warns)
    );
    // No hostid in the label, or one spl can't hold: no spl_hostid anywhere.
    for to in [Value::Null, Value::from(1u64 << 32)] {
        let mut v = src.clone();
        if let Some(Value::Obj(o)) = v
            .get_mut("storage")
            .and_then(|s| s.get_mut("zfs"))
            .and_then(|z| z.get_mut("pools_from_labels"))
            .and_then(|p| match p {
                Value::Arr(a) => a.first_mut(),
                _ => None,
            })
        {
            o.retain(|(k, _)| k != "hostid");
            o.push(("hostid".into(), to.clone()));
        }
        let b = built_from(&v.compact(), &[]);
        let all = text(b.stage(Stage::Assemble))
            + &text(b.stage(Stage::Open))
            + &text(b.stage(Stage::Close));
        assert!(!all.contains("spl_hostid"), "{to:?}: {all}");
        assert!(all.lines().any(|l| l.starts_with("zpool create ")), "{all}");
    }
}

/// zfs-vdev-devid (docs/design/zfs-vdev-devid.md): which pools are
/// imported again by a scan.  A source vdev with a `devid` or `phys_path`
/// (a non-empty string), in its labels' tree or in `zpool status -j`'s,
/// at any depth (a mirror's children): yes; none, or null or empty: no.
#[test]
fn zfs_records_dev_strs_decides_from_the_dump() {
    let p = |j: &str| crate::json::parse(j).unwrap();
    let label = |vdev: &str| p(&format!(r#"{{"name":"tank","top_level_vdevs":[{vdev}]}}"#));
    let none = p(
        r#"{"name":"tank","vdevs":{"vdevs":{"tank":{"vdevs":{"/dev/vda3":{"path":"/dev/vda3"}}}}}}"#,
    );
    let cases: [(Option<Value>, &Value, bool); 9] = [
        (None, &none, false),
        (
            Some(label(r#"{"type":"disk","path":"/dev/vda3"}"#)),
            &none,
            false,
        ),
        (
            Some(label(
                r#"{"type":"disk","path":"/dev/vda3","devid":null,"phys_path":null}"#,
            )),
            &none,
            false,
        ),
        (
            Some(label(
                r#"{"type":"disk","path":"/dev/vda3","devid":"","phys_path":""}"#,
            )),
            &none,
            false,
        ),
        (
            Some(label(
                r#"{"type":"disk","path":"/dev/mapper/v","devid":"dm-uuid-CRYPT-LUKS2-a-v"}"#,
            )),
            &none,
            true,
        ),
        (
            Some(label(
                r#"{"type":"disk","path":"/dev/mapper/v","phys_path":"/dev/disk/by-uuid/7"}"#,
            )),
            &none,
            true,
        ),
        (
            Some(label(
                r#"{"type":"mirror","children":[{"type":"disk","path":"/dev/vda3"},{"type":"disk","path":"/dev/vdb3","devid":"ata-X-part3"}]}"#,
            )),
            &none,
            true,
        ),
        (
            None,
            &p(
                r#"{"name":"tank","vdevs":{"vdevs":{"tank":{"vdevs":{"/dev/vda3":{"path":"/dev/vda3","phys_path":"pci-0000:00:05.0"}}}}}}"#,
            ),
            true,
        ),
        (
            None,
            &p(
                r#"{"name":"tank","vdevs":{"vdevs":{"tank":{"vdevs":{"/dev/vda3":{"path":"/dev/vda3","devid":null}}}},"spares":null}}"#,
            ),
            false,
        ),
    ];
    for (i, (l, pool, want)) in cases.iter().enumerate() {
        assert_eq!(records_dev_strs(l.as_ref(), pool), *want, "case {i}");
    }
}

/// V (a dump) with DEVID and PHYS set on its pool labels' first top-level
/// vdev of pool POOL (at PATH below it: a mirror's child), and on the
/// matching leaf in `zpool status -j`'s tree.
fn with_dev_strs(v: &mut Value, pool: &str, path: &[&str], devid: &str, phys: &str) {
    let labels = at_mut(v, &["storage", "zfs", "pools_from_labels"]);
    let Value::Arr(ls) = labels else { panic!() };
    let l = ls
        .iter_mut()
        .find(|l| l.get("name").and_then(Value::as_str) == Some(pool))
        .unwrap();
    let leaf = at_mut(l, &[&["top_level_vdevs", "0"][..], path].concat());
    let Value::Obj(o) = leaf else { panic!() };
    o.retain(|(k, _)| k != "devid" && k != "phys_path");
    o.push(("devid".into(), devid.into()));
    o.push(("phys_path".into(), phys.into()));
}

/// zfs-vdev-devid: on Linux, a pool whose source vdevs record a `devid` or
/// `phys_path` is, after its reguid and its own dataset's unmount, exported
/// (udev shown its devices again, settled) and imported again by a scan
/// of its own devices, as open imports it (by its GUID, -N, cachefile=none,
/// under the source's hostid, F6): a cache-file import (the restored
/// system's first) never writes them.  The rest of the plan as before; a
/// pool without them, or FreeBSD's, as before.
#[test]
fn zfs_pool_with_source_devids_is_imported_again_by_a_scan() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-zfs/src.json"
    ))
    .unwrap();
    let src = crate::json::parse(&j).unwrap();
    let h = src
        .at(&["storage", "zfs", "pools_from_labels", "0", "hostid"])
        .and_then(Value::as_u64)
        .unwrap();
    let g = src
        .at(&["storage", "zfs", "pools_from_labels", "0", "pool_guid"])
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    let before = built_from(&j, &[]);
    let asm0 = text(before.stage(Stage::Assemble));
    assert!(
        !asm0.contains("zpool export") && !asm0.contains("zpool import"),
        "{asm0}"
    );
    let mut v = src.clone();
    with_dev_strs(
        &mut v,
        "rpool",
        &[],
        "virtio-bkodisk-part3",
        "virtio-pci-0000:00:05.0",
    );
    let b = built_from(&v.compact(), &[]);
    let asm = text(b.stage(Stage::Assemble));
    let lines: Vec<&str> = asm.lines().collect();
    let at = |w: &str| {
        lines
            .iter()
            .position(|l| l.contains(w))
            .unwrap_or_else(|| panic!("{w}: {asm}"))
    };
    let (reguid, unmount, export, import) = (
        at(&format!("zpool reguid -g {g} rpool")),
        at("zfs unmount"),
        at("zpool export rpool"),
        at("zpool import "),
    );
    assert!(
        reguid < unmount && unmount < export && export < import,
        "{asm}"
    );
    let ex = lines[export];
    assert!(
        ex.contains("until udevadm settle; zpool export rpool; do"),
        "{ex}"
    );
    assert!(
        ex.contains(
            "; udevadm trigger --action=change /dev/vdb3 || echo \"warning: udevadm trigger failed"
        ),
        "{ex}"
    );
    assert!(ex.ends_with("; udevadm settle || echo \"warning: udevadm settle failed, so the pool'\\''s vdevs may get no devid or phys_path\" >&2'"), "{ex}");
    let im = lines[import];
    assert!(
        im.contains(&format!(
            "zpool import -f -N -o cachefile=none -R /mnt/bko-target -d /dev/vdb3 {g} 9>&-"
        )),
        "{im}"
    );
    assert!(
        im.starts_with(
            "sh -c 'zpool list -H -o name rpool >/dev/null 2>&1 && exit 0; ho=; pb() { "
        ),
        "{im}"
    );
    assert!(
        im.contains(&format!(
            "{{ echo {h} > /sys/module/spl/parameters/spl_hostid; }}"
        )),
        "{im}"
    );
    assert!(asm.contains("# ZFS pool rpool: imported again by a scan of its own devices, nothing mounted, so that its vdevs' labels and the restored zpool.cache record their devid and phys_path"), "{asm}");
    assert!(b.stage(Stage::Assemble).iter().filter(|c| c.warns).count() >= 3);
    // The same import as open's, why aside.
    let open = text(b.stage(Stage::Open));
    assert!(open.lines().any(|l| l == im), "{open}\n{im}");
    // Nothing else changed: the plan is the one before, with the two steps.
    let strip = |cs: &[Cmd]| -> Vec<String> {
        cs.iter()
            .map(Cmd::shell)
            .filter(|c| !c.contains("zpool export rpool") && !c.contains("zpool import "))
            .collect()
    };
    for st in [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
        Stage::Boot,
        Stage::Close,
        Stage::Open,
    ] {
        assert_eq!(strip(before.stage(st)), strip(b.stage(st)), "{st:?}");
    }
    assert_eq!(
        b.stage(Stage::Assemble).len(),
        before.stage(Stage::Assemble).len() + 2
    );
    // FreeBSD: no rescan (its ZFS writes no such strings this way).
    let mut f = v.clone();
    if let Value::Obj(o) = at_mut(&mut f, &["os"]) {
        o.retain(|(k, _)| k != "family");
        o.push(("family".into(), "freebsd".into()));
    }
    let fb = text(built_from(&f.compact(), &[]).stage(Stage::Assemble));
    assert!(
        !fb.contains("zpool export") && !fb.contains("zpool import"),
        "{fb}"
    );
}

/// zfs-vdev-devid with more than one pool (Ubuntu's bpool and rpool): only
/// the pool whose source vdevs record them is imported again; and with a
/// mirror whose root is an encryption root (ubuntu26-zfsmirror): each of
/// its devices shown to udev and named to the import, and its key loaded
/// again after, before the datasets below it are made.
#[test]
fn zfs_rescan_is_per_pool_and_loads_the_roots_key() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/ubuntu26-zfs/src.json"
    ))
    .unwrap();
    let mut v = crate::json::parse(&j).unwrap();
    with_dev_strs(&mut v, "rpool", &[], "", "/dev/disk/by-uuid/1");
    let asm = text(built_from(&v.compact(), &[]).stage(Stage::Assemble));
    assert!(asm.contains("zpool export rpool;"), "{asm}");
    assert!(!asm.contains("zpool export bpool"), "{asm}");
    assert_eq!(asm.matches("zpool import ").count(), 1, "{asm}");
    assert!(asm.contains(" -d /dev/vdb4 "), "{asm}");
    assert!(!asm.contains(" -d /dev/vdb2 "), "{asm}");

    let mut v = crate::json::parse(&zfsmirror_json()).unwrap();
    with_dev_strs(&mut v, "rpool", &["children", "1"], "virtio-b-part3", "");
    let b = zfsmirror_built(&v.compact(), &[("vda", "sdq"), ("vdb", "sdr")]);
    let asm = text(b.stage(Stage::Assemble));
    let lines: Vec<&str> = asm.lines().collect();
    let at = |w: &str| {
        lines
            .iter()
            .position(|l| l.contains(w))
            .unwrap_or_else(|| panic!("{w}: {asm}"))
    };
    let (export, import, key) = (
        at("zpool export rpool"),
        at("zpool import "),
        at("zfs load-key -L "),
    );
    assert!(
        lines[export].contains("udevadm trigger --action=change /dev/sdq3 /dev/sdr3 ||"),
        "{}",
        lines[export]
    );
    assert!(
        lines[import].contains(" -d /dev/sdq3 -d /dev/sdr3 "),
        "{}",
        lines[import]
    );
    assert!(export < import && import < key, "{asm}");
    assert!(
        lines[key].contains(&format!(
            "keystatus rpool)\" = available ] || zfs load-key -L file://{RUN_DIR}/keys/rpool rpool"
        )),
        "{}",
        lines[key]
    );
    // Before any dataset below the root is made.
    let first_child = at("zfs create ");
    assert!(key < first_child, "{asm}");
}

/// zfs-vdev-devid review: the rescan's first step fails only when the
/// export does.  udev's trigger and settle after it (udevadm missing, or
/// its queue busy past settle's timeout) are warnings, so an exported pool
/// always goes on to the import; an export that keeps failing (busy) ends
/// the step 1, after settled_loop's tries, the pool still imported.
#[test]
fn zfs_rescan_export_step_fails_only_on_the_export() {
    let mut v = corpus_dump("debian13-zfs");
    with_dev_strs(&mut v, "rpool", &[], "virtio-bkodisk-part3", "");
    let b = built_from(&v.compact(), &[]);
    let script = b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| c.argv.len() == 3 && c.argv[2].contains("zpool export rpool"))
        .map(|c| c.argv[2].clone())
        .unwrap();
    let t = crate::testutil::TempDir::new("zfs-rescan-export");
    let (r, tmp) = (t.path().join("root"), t.path().join("tmp"));
    std::fs::create_dir_all(&r).unwrap();
    let log = t.path().join("calls");
    let rec = |ret: &str| format!("echo \"$(basename \"$0\") $*\" >> {}; {ret}", log.display());
    // udevadm fails every time (settle and trigger); the export works.
    let udev_fails = fakes(
        t.path(),
        &[
            ("udevadm", rec("exit 1")),
            ("zpool", rec("exit 0")),
            ("sleep", ":".into()),
        ],
    );
    for sh in shells() {
        let _ = std::fs::remove_file(&log);
        let o = run_script_in(&sh, &script, &udev_fails, &r, &tmp, None);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{sh:?}: {err}");
        assert!(
            err.contains("warning: udevadm trigger failed"),
            "{sh:?}: {err}"
        );
        assert!(
            err.contains("warning: udevadm settle failed"),
            "{sh:?}: {err}"
        );
        let calls = std::fs::read_to_string(&log).unwrap();
        assert_eq!(calls.matches("zpool export rpool").count(), 1, "{calls}");
        assert!(calls.trim_end().ends_with("udevadm settle"), "{calls}");
    }
    // The export fails every try: the step fails, and runs no udev step after.
    let busy = fakes(
        t.path(),
        &[
            ("udevadm", rec("exit 0")),
            ("zpool", rec("exit 1")),
            ("sleep", ":".into()),
        ],
    );
    let _ = std::fs::remove_file(&log);
    let o = run_script(&script, &busy, &r, &tmp, None);
    assert_eq!(o.status.code(), Some(1));
    let calls = std::fs::read_to_string(&log).unwrap();
    assert_eq!(calls.matches("zpool export rpool").count(), 5, "{calls}");
    assert!(!calls.contains("udevadm trigger"), "{calls}");
}

/// zfs-vdev-devid review, the rescan's import in its other forms: (a) a
/// pool renamed here (the system load runs on has an rpool) is imported
/// as `-t GUID HERE`, its root's key loaded under HERE, and both come
/// before the `zfs set mountpoint=/NAME HERE` of a pool whose own
/// mountpoint isn't local; (b) with no pool GUID in the dump it is imported
/// by its name; (c) with no source hostid, with no F6 wrapper.
#[test]
fn zfs_rescan_import_renamed_no_guid_no_hostid() {
    let lines_of = |b: &Built| text(b.stage(Stage::Assemble));
    let find = |asm: &str, w: &str| -> usize {
        asm.lines()
            .position(|l| l.contains(w))
            .unwrap_or_else(|| panic!("{w}: {asm}"))
    };
    // (a)
    let mut v = crate::json::parse(&zfsmirror_json()).unwrap();
    with_dev_strs(&mut v, "rpool", &[], "virtio-a-part3", "");
    let g = v
        .at(&["storage", "zfs", "pools_from_labels", "0", "pool_guid"])
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    if let Value::Arr(ds) = at_mut(&mut v, &["storage", "zfs", "tools", "datasets"]) {
        let root = ds
            .iter_mut()
            .find(|d| d.get("name").and_then(Value::as_str) == Some("rpool"))
            .unwrap();
        *at_mut(root, &["properties", "mountpoint", "source"]) = "default".into();
    }
    let l = Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "sdq".into()), ("vdb".into(), "sdr".into())],
        pool_names: vec![("rpool".into(), "rpool_bko".into())],
        ..Mapping::default()
    };
    let b = build(&l, &o, &m);
    let asm = lines_of(&b);
    let (export, import, key, set_mp) = (
        find(&asm, "zpool export rpool_bko;"),
        find(&asm, "zpool import "),
        find(&asm, "zfs load-key -L "),
        find(&asm, "zfs set mountpoint=/rpool rpool_bko"),
    );
    assert!(export < import && import < key && key < set_mp, "{asm}");
    let al: Vec<&str> = asm.lines().collect();
    assert!(
        al[import]
            .starts_with("sh -c 'zpool list -H -o name rpool_bko >/dev/null 2>&1 && exit 0; "),
        "{}",
        al[import]
    );
    assert!(
        al[import].contains(&format!(" -d /dev/sdq3 -d /dev/sdr3 -t {g} rpool_bko 9>&-")),
        "{}",
        al[import]
    );
    assert!(
        al[key].ends_with(&format!(
            "zfs load-key -L file://{RUN_DIR}/keys/rpool rpool_bko'"
        )),
        "{}",
        al[key]
    );
    assert!(
        !asm.contains("zpool export rpool;") && !asm.contains(" rpool'\n"),
        "{asm}"
    );

    // (b) and (c), on debian13-zfs.
    let base = || {
        let mut v = corpus_dump("debian13-zfs");
        with_dev_strs(&mut v, "rpool", &[], "virtio-bkodisk-part3", "");
        v
    };
    let import_of = |v: &Value| -> String {
        let asm = lines_of(&built_from(&v.compact(), &[]));
        asm.lines()
            .find(|l| l.contains("zpool import "))
            .unwrap_or_else(|| panic!("{asm}"))
            .to_string()
    };
    let mut no_guid = base();
    if let Value::Obj(o) = at_mut(&mut no_guid, &["storage", "zfs", "pools_from_labels", "0"]) {
        o.retain(|(k, _)| k != "pool_guid");
    }
    if let Value::Obj(o) = at_mut(
        &mut no_guid,
        &[
            "storage",
            "zfs",
            "tools",
            "imported_pools",
            "0",
            "properties",
        ],
    ) {
        o.retain(|(k, _)| k != "guid");
    }
    let asm = lines_of(&built_from(&no_guid.compact(), &[]));
    assert!(!asm.contains("zpool reguid"), "{asm}");
    let im = import_of(&no_guid);
    assert!(im.contains(" -d /dev/vdb3 rpool 9>&-"), "{im}");
    assert!(im.contains("/sys/module/spl/parameters/spl_hostid"), "{im}");

    let mut no_hostid = base();
    without_label_hostid(&mut no_hostid);
    let g = no_hostid
        .at(&["storage", "zfs", "pools_from_labels", "0", "pool_guid"])
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    assert_eq!(
        import_of(&no_hostid),
        format!(
            "sh -c 'zpool list -H -o name rpool >/dev/null 2>&1 || zpool import -f -N -o cachefile=none -R /mnt/bko-target -d /dev/vdb3 {g}'"
        )
    );
}

/// zfs-vdev-devid review: a pool's spare or cache device is shown to udev
/// and named to the import with its other devices.  (A file vdev isn't
/// planned at all: `leaf` refuses a path that isn't a layout device.)
#[test]
fn zfs_rescan_names_spare_and_cache_devices() {
    for k in ["spares", "l2cache"] {
        let mut v = corpus_value("proxmox9-mirror");
        without_label_hostid(&mut v);
        let pool = at_mut(
            &mut v,
            &["storage", "zfs", "tools", "imported_pools", "0", "vdevs"],
        );
        *at_mut(pool, &["vdevs", "rpool", "vdevs"]) = crate::json::parse(
            r#"{"/dev/vda3": {"name": "/dev/vda3", "vdev_type": "disk", "path": "/dev/vda3", "devid": "virtio-a-part3"}}"#,
        )
        .unwrap();
        *at_mut(pool, &[k]) = crate::json::parse(&format!("{{{}}}", leaf3("vdb"))).unwrap();
        let b = zfsmirror_built(&v.compact(), &[("vda", "vda"), ("vdb", "vdb")]);
        assert!(b.problems.is_empty(), "{k}: {:?}", b.problems);
        let asm = text(b.stage(Stage::Assemble));
        let ex = asm
            .lines()
            .find(|l| l.contains("zpool export rpool;"))
            .unwrap_or_else(|| panic!("{k}: {asm}"));
        assert!(
            ex.contains("udevadm trigger --action=change /dev/vda3 /dev/vdb3 ||"),
            "{k}: {ex}"
        );
        let im = asm.lines().find(|l| l.contains("zpool import ")).unwrap();
        assert!(im.contains(" -d /dev/vda3 -d /dev/vdb3 "), "{k}: {im}");
    }
}

/// zfs-vdev-devid review: illumos' dumps record devid and phys_path, but
/// its load makes no rescan (illumos' ZFS writes them at its own import).
#[test]
fn zfs_rescan_not_on_illumos() {
    let v = corpus_dump("omnios58");
    let pool = v
        .at(&["storage", "zfs", "tools", "imported_pools", "0"])
        .unwrap();
    let labels = v.at(&["storage", "zfs", "pools_from_labels", "0"]);
    assert!(records_dev_strs(labels, pool));
    let b = zfsmirror_built(&v.compact(), &[("c3t0d0", "sdq")]);
    let asm = text(b.stage(Stage::Assemble));
    assert!(asm.contains("zpool create "), "{asm}");
    assert!(
        !asm.contains("zpool export") && !asm.contains("zpool import"),
        "{asm}"
    );
}

/// Audit r2numbers-2: a pool made on 512-byte-sector disks with the ashift
/// property 0 (automatic) has ashift 9 vdevs.  `min_auto_ashift` is only a
/// floor: OpenZFS takes a new vdev's ashift from the disk's physical sector
/// size where that is larger, so on a 512e replacement disk (logical 512,
/// physical 4096; load compares the logical sizes only) the pool comes back
/// ashift 12, and it can't be changed after.  The maximum over the vdevs
/// also raises the data vdevs to 12 where only a log vdev is 12, on disks
/// like the source's own.
///
/// The plan's `zpool create` is run by sh with a fake zpool that notes its
/// words and the module's two limits at that moment; vdev.c's rule (OpenZFS
/// 2.4.5, `vdev_open` and `vdev_ashift_optimize`) then gives the ashift of
/// the data vdev it makes.
#[test]
#[ignore = "r2numbers-2: an ashift 9 pool is made with another ashift"]
fn audit_r2numbers2_an_ashift_9_pool_is_made_ashift_9_again() {
    // debian13-zfs's dump with the pool's ashift 0 and its data vdev's 9;
    // LOG: a log vdev of that ashift on vda2 (its swap otherwise).
    let source = |log: Option<u64>| -> Value {
        let mut v = zfs_corpus_json("debian13-zfs");
        let pool = v
            .at_mut(&["storage", "zfs", "tools", "imported_pools", "0"])
            .unwrap();
        pool.at_mut(&["properties"]).unwrap().put("ashift", "0");
        match pool.at_mut(&["local_properties"]).unwrap() {
            Value::Obj(o) => o.retain(|(k, _)| k != "ashift"),
            _ => panic!("local_properties"),
        }
        let label = v
            .at_mut(&["storage", "zfs", "pools_from_labels", "0"])
            .unwrap();
        let vdevs = label
            .at_mut(&["top_level_vdevs"])
            .and_then(Value::as_array_mut)
            .unwrap();
        vdevs[0].put("ashift", 9_u64);
        if let Some(a) = log {
            vdevs.push(
                crate::json::parse(&format!(
                    r#"{{"type": "disk", "id": 1, "guid": 7, "path": "/dev/vda2", "whole_disk": 0, "ashift": {a}, "is_log": 1}}"#
                ))
                .unwrap(),
            );
            v.at_mut(&["storage", "zfs", "tools", "imported_pools", "0", "vdevs"])
                .unwrap()
                .put(
                    "logs",
                    crate::json::parse(
                        r#"{"/dev/vda2": {"vdev_type": "disk", "path": "/dev/vda2"}}"#,
                    )
                    .unwrap(),
                );
            v.at_mut(&["storage", "disks", "0", "partitions", "1"])
                .unwrap()
                .put(
                    "content",
                    crate::json::parse(r#"{"type": "zfs_member", "pool_name": "rpool"}"#).unwrap(),
                );
            v.at_mut(&["storage"])
                .unwrap()
                .put("swaps", Value::Arr(vec![]));
            v.at_mut(&["storage", "fstab"])
                .and_then(Value::as_array_mut)
                .unwrap()
                .retain(|e| e.get_str("type") != Some("swap"));
        }
        v
    };
    // The data vdev's ashift when the plan's zpool create makes it on a disk
    // of 512-byte logical and 2^PHYSICAL-byte physical sectors, and that
    // command.
    let made = |v: &Value, physical: u64| -> (u64, String) {
        let b = built_from(&v.compact(), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let cmd = b
            .stages
            .iter()
            .flat_map(|(_, c)| c)
            .map(Cmd::shell)
            .find(|c| c.contains("zpool create "))
            .expect("a zpool create");
        let t = crate::testutil::TempDir::new("audit-r2numbers2");
        let d = t.path().display().to_string();
        // The module's defaults (vdev.c).
        std::fs::write(t.path().join("zfs_vdev_min_auto_ashift"), "9\n").unwrap();
        std::fs::write(t.path().join("zfs_vdev_max_auto_ashift"), "14\n").unwrap();
        let bin = fakes(
            t.path(),
            &[(
                "zpool",
                format!(
                    "[ \"$1\" = create ] || exit 0\necho $(cat {d}/zfs_vdev_min_auto_ashift {d}/zfs_vdev_max_auto_ashift) \"$@\" >{d}/made"
                ),
            )],
        );
        let out = run_script(
            &cmd.replace("/sys/module/zfs/parameters", &d),
            &bin,
            t.path(),
            &t.path().join("tmp"),
            None,
        );
        assert!(out.status.success(), "{cmd}\n{out:?}");
        let call = std::fs::read_to_string(t.path().join("made")).expect("zpool create ran");
        let words: Vec<&str> = call.split_whitespace().collect();
        let (min, max): (u64, u64) = (words[0].parse().unwrap(), words[1].parse().unwrap());
        let asked = words
            .windows(2)
            .find(|w| w[0] == "-o" && w[1].starts_with("ashift="))
            .map_or(0, |w| w[1]["ashift=".len()..].parse::<u64>().unwrap());
        let logical = 9;
        let ashift = if asked >= logical {
            asked
        } else if logical < physical && physical <= max {
            max.max(logical).min(min.max(physical))
        } else {
            min.max(logical)
        };
        (ashift, cmd)
    };
    // Controls: the same disks as the source's (512n) get its ashift 9, and
    // a source of ashift 12 gets 12 on 512e ones.
    assert_eq!(made(&source(None), 9).0, 9);
    let mut twelve = source(None);
    twelve
        .at_mut(&[
            "storage",
            "zfs",
            "pools_from_labels",
            "0",
            "top_level_vdevs",
            "0",
        ])
        .unwrap()
        .put("ashift", 12_u64);
    assert_eq!(made(&twelve, 12).0, 12);

    let mut wrong = Vec::new();
    for (what, log, physical) in [
        ("all vdevs 9, onto a 512e disk", None, 12),
        ("data vdev 9 and log vdev 12, onto 512n disks", Some(12), 9),
    ] {
        let (ashift, cmd) = made(&source(log), physical);
        if ashift != 9 {
            wrong.push(format!(
                "{what}: the data vdev comes back ashift {ashift}\n{cmd}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A pool renamed because the system load runs on has one of its name: the
/// boot stage's `zfs set keylocation` and `zpool set cachefile` name the
/// restored pool, never the running system's.
#[test]
fn boot_stage_zfs_sets_name_the_renamed_pool() {
    let l = Layout::from_json(crate::json::parse(&zfsmirror_json()).unwrap()).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "vdc".into()), ("vdb".into(), "vdd".into())],
        pool_names: vec![("rpool".into(), "rpool_bko".into())],
        ..Mapping::default()
    };
    let bt = text(build(&l, &o, &m).stage(Stage::Boot));
    assert!(
        bt.contains("zfs set keylocation=file:///run/keystore/rpool/system.key rpool_bko\n"),
        "{bt}"
    );
    assert!(
        bt.contains("zpool set cachefile=/mnt/bko-target/etc/zfs/zpool.cache rpool_bko\n"),
        "{bt}"
    );
    for l in bt
        .lines()
        .filter(|l| l.starts_with("zfs set") || l.starts_with("zpool set"))
    {
        assert!(!l.ends_with(" rpool") && !l.contains(" rpool/"), "{l}");
    }
}
