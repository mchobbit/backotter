//! --only-disk and --exclude-disk on load: the debian13-zfs guest's dump
//! planned onto a blank disk while another disk stays attached, one that
//! has the source disk's own identity and holds a GPT, ext4, an md
//! member, an LVM PV and a vdev of an imported ZFS pool named like the
//! layout's.  Left alone, nothing load would run names it.

use super::{LINUX, MIB, RAID, put, run, s, zfs_root_tree};
use crate::load::codes::{NoteCode, ProblemCode};
use crate::load::{Parsed, layout::Layout, plan, target};
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, lvm, md, zfs};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

/// The source: `zfs_root_tree`'s vda, with an identity (serial and model)
/// that the bystander has too.
fn source_layout() -> Layout {
    let (t, runner) = zfs_root_tree();
    t.file("/sys/block/vda/device/serial", "SRC-ZFS\n")
        .file("/sys/block/vda/device/model", "QEMU HARDDISK\n");
    let v = run(&t, true, runner);
    assert_eq!(s(&v, &["storage", "disks", "0", "serial"]), "SRC-ZFS");
    Layout::from_json(v).unwrap()
}

/// The rescue system: the stick (sda), a blank target (vdb) and the
/// bystander (vdc), its pool rpool imported here.
fn rescue() -> (Tree, Sys) {
    let t = Tree::new("scn-bystander");
    t.disk("vdb", "254:16", &[], 512)
        .file("/sys/block/vdb/size", "131072\n")
        .disk("sda", "8:0", &[], 512)
        .file("/sys/block/sda/size", "30000000\n")
        .partition("sda", "sda3", "8:3", 3, 2048, 65536, &[])
        .file(
            "/run/udev/data/b8:3",
            "E:ID_FS_TYPE=vfat\nE:ID_FS_LABEL=BACKOTTER\n",
        );
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-0000000b1e55",
            parts: vec![
                (LINUX, "bbbbbbbb-0000-0000-0000-000000000001", 2048, 18431, 0, ""),
                (RAID, "bbbbbbbb-0000-0000-0000-000000000002", 18432, 34815, 0, ""),
                (LINUX, "bbbbbbbb-0000-0000-0000-000000000003", 34816, 51199, 0, ""),
                (LINUX, "bbbbbbbb-0000-0000-0000-000000000004", 51200, 116_735, 0, ""),
            ],
        },
    );
    put(&mut img, 2048, &ext::sample::image(0x4, 0x2 | 0x40, 0x1, "data"));
    put(&mut img, 18432, &md::sample::v1(16384 * 512, 4096, "other:0", 1, 0, 0));
    put(&mut img, 34816, &lvm::sample::pv(512, 1 << 20));
    let cfg = crate::json::parse(
        r#"{"version": 5000, "name": "rpool", "state": 0, "txg": 4, "pool_guid": 999, "hostname": "other", "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/vdc4", "whole_disk": 0, "ashift": 12}}"#,
    )
    .unwrap();
    put(&mut img, 51200, &zfs::pack::vdev(65536 * 512, &cfg));
    t.disk("vdc", "254:32", &img, 512)
        .partition("vdc", "vdc1", "254:33", 1, 2048, 16384, &img)
        .partition("vdc", "vdc2", "254:34", 2, 18432, 16384, &img)
        .partition("vdc", "vdc3", "254:35", 3, 34816, 16384, &img)
        .partition("vdc", "vdc4", "254:36", 4, 51200, 65536, &img)
        .file("/sys/block/vdc/device/serial", "SRC-ZFS\n")
        .file("/sys/block/vdc/device/model", "QEMU HARDDISK\n")
        .symlink("/dev/disk/by-id/virtio-SRC-ZFS", "../../vdc")
        .file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    let runner = FakeRunner::default()
        .with("zpool list -H -o name,altroot", "rpool\t-\n")
        .with(
            "zpool status -P",
            "  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME          STATE\n\trpool         ONLINE\n\t  /dev/vdc4   ONLINE\n",
        );
    let sys = Sys::new(t.root(), Box::new(runner), true);
    (t, sys)
}

fn planned(l: &Layout, sys: &Sys, args: &[&str]) -> plan::Planned {
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    // As `load::run` does first: every form of a disk's name resolved.
    let o = target::choose_disks(sys, &o).unwrap();
    plan::check(l, &o, sys)
}

/// Every command the plan holds, each in full (argv, file, input, why).
fn commands(p: &plan::Planned) -> Vec<String> {
    p.built
        .stages
        .iter()
        .flat_map(|(_, cmds)| cmds.iter().map(|c| format!("{c:?}")))
        .collect()
}

#[test]
fn a_bystander_is_never_named() {
    let l = source_layout();
    let (_t, sys) = rescue();
    // Without either flag the bystander, which has the source's identity,
    // is the target: what --exclude-disk is for.
    let p = planned(&l, &sys, &[]);
    assert_eq!(p.mapping.pairs, [("vda".to_string(), "vdc".to_string())]);
    // Left alone, by any form of its name: no target by identity, and no
    // command names it.
    for args in [
        &["--exclude-disk", "/dev/disk/by-id/virtio-SRC-ZFS"][..],
        &["--exclude-disk", "SRC-ZFS"],
        &["--only-disk", "vdb"],
    ] {
        let p = planned(&l, &sys, args);
        assert!(p.mapping.pairs.is_empty(), "{args:?}");
        assert!(
            p.problems.0.iter().any(|x| x.code == ProblemCode::NotMapped
                && x.text.contains("its own disk, /dev/vdc, is left alone")),
            "{args:?}: {:?}",
            p.problems
        );
        for c in commands(&p) {
            assert!(!c.contains("vdc"), "{args:?}: {c}");
        }
    }
    // Mapped onto the blank disk: the whole plan, and still nothing names
    // the bystander; the pool of the layout's name imported from it is
    // left as it is, the layout's made under another name.
    for args in [
        &["--map", "vda=vdb", "--exclude-disk", "vdc"][..],
        &["--map", "vda=/dev/vdb", "--only-disk", "/dev/vdb"],
    ] {
        let p = planned(&l, &sys, args);
        assert_eq!(p.mapping.pairs, [("vda".to_string(), "vdb".to_string())], "{args:?}");
        let cmds = commands(&p);
        assert!(cmds.iter().any(|c| c.contains("/dev/vdb")), "{args:?}");
        assert!(cmds.iter().any(|c| c.contains("rpool_bko")), "{args:?}");
        for c in &cmds {
            assert!(!c.contains("vdc"), "{args:?}: {c}");
        }
        for x in &p.problems.0 {
            assert!(
                !matches!(
                    x.code,
                    ProblemCode::TargetBystander
                        | ProblemCode::EraseBystander
                        | ProblemCode::BystanderTouched
                ),
                "{args:?}: {x:?}"
            );
        }
        let note = p
            .notes
            .0
            .iter()
            .find(|n| n.code == NoteCode::Bystanders)
            .unwrap_or_else(|| panic!("{args:?}: no bystanders note: {:?}", p.notes));
        assert!(note.text.contains("/dev/vdc (64 MiB, QEMU HARDDISK, serial SRC-ZFS)"), "{}", note.text);
        assert!(p.notes.0.iter().any(|n| n.code == NoteCode::PoolRenamed), "{args:?}");
    }
    // --map onto it, or --erase of it, is refused.
    let p = planned(&l, &sys, &["--map", "vda=vdc", "--exclude-disk", "vdc"]);
    assert!(p.problems.0.iter().any(|x| x.code == ProblemCode::TargetBystander));
    let p = planned(&l, &sys, &["--map", "vda=vdb", "--erase", "/dev/vdc", "--only-disk", "vdb"]);
    assert!(p.problems.0.iter().any(|x| x.code == ProblemCode::EraseBystander));
    for c in commands(&p) {
        assert!(!c.contains("vdc"), "{c}");
    }
}

/// status lists the bystanders, the text's line and the document's field
/// (absent without either flag); report-bug's pairs are the run's own.
#[test]
fn status_and_report_bug_name_them() {
    let l = source_layout();
    let (_t, sys) = rescue();
    let opts = |args: &[&str]| {
        let mut a = vec!["l.json".to_string()];
        a.extend(args.iter().map(ToString::to_string));
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
            unreachable!()
        };
        target::choose_disks(&sys, &o).unwrap()
    };
    let st = ["--map", "vda=vdb", "--only", "status"];
    let (_, text, _) = crate::load::status::run(&l, &opts(&[&st[..], &["--exclude-disk", "SRC-ZFS"]].concat()), &sys);
    assert!(
        text.contains("# left alone (--only-disk, --exclude-disk): /dev/vdc (64 MiB, QEMU HARDDISK, serial SRC-ZFS)"),
        "{text}"
    );
    let doc = |args: &[&str]| {
        let (_, out, _) = crate::load::status::json_run(&l, &opts(&[&st[..], &["--json"], args].concat()), &sys);
        crate::json::parse(out.trim()).unwrap()
    };
    assert_eq!(
        doc(&["--exclude-disk", "vdc"]).at(&["bystanders"]).map(crate::json::Value::compact).as_deref(),
        Some(r#"[{"disk":"vdc","flag":"--exclude-disk","about":"/dev/vdc (64 MiB, QEMU HARDDISK, serial SRC-ZFS)"}]"#)
    );
    let only = doc(&["--only-disk", "vdb"]);
    let by: Vec<&str> = only
        .at(&["bystanders"])
        .and_then(crate::json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| b.get("disk").and_then(crate::json::Value::as_str))
        .collect();
    assert_eq!(by, ["sda", "vdc"]);
    assert!(doc(&[]).at(&["bystanders"]).is_none());
    // report-bug's pairs: the run's own; none when a disk's name doesn't
    // resolve (load itself would stop, exit 2).
    let text = l.v.pretty();
    let raw = |args: &[&str]| {
        let mut a = vec!["l.json".to_string()];
        a.extend(args.iter().map(ToString::to_string));
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
            unreachable!()
        };
        o
    };
    assert_eq!(
        crate::load::disk_pairs(&raw(&["--map", "vda=vdb", "--exclude-disk", "SRC-ZFS"]), &text, &sys).0,
        [("vda".to_string(), "vdb".to_string())]
    );
    assert!(crate::load::disk_pairs(&raw(&["--exclude-disk", "/dev/vdc1"]), &text, &sys).0.is_empty());
    assert!(crate::load::disk_pairs(&raw(&["--exclude-disk", "NOSUCH"]), &text, &sys).0.is_empty());
}
