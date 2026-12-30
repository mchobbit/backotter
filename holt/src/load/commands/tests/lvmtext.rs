//! Tests of commands/lvmtext.rs.

use super::{built_from, text, vg_plan};
use crate::json::Value;
use crate::load::commands::Built;
use crate::load::commands::lvmtext::{LvAttrs, Thin, ThinLv, ThinPool, thin_of, vg_metadata};
use crate::load::commands::vg::lvm_size;
use crate::load::{RUN_DIR, Stage};

/// An LV's node under /dev/mapper is its dm name only when that is one
/// word LVM's split gives back as its own VG: never `../sda` or another
/// VG's LV for mkfs and mount (ext-audit 002).
#[test]
fn lv_nodes_are_their_vgs_mapper_names() {
    let all = |b: &Built| {
        [Stage::Assemble, Stage::Format, Stage::Mount, Stage::Boot]
            .iter()
            .map(|st| text(b.stage(*st)))
            .collect::<String>()
    };
    let lvm = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/rocky10-lvm/src.json"
    ))
    .unwrap();
    let good = r#""dm_name": "rl_host--1-root""#;
    assert_eq!(lvm.matches(good).count(), 1);
    let b = built_from(&lvm, &[]);
    assert!(
        !b.problems.iter().any(|p| p.contains("logical volume")),
        "{:?}",
        b.problems
    );
    assert!(
        all(&b).contains("/dev/mapper/rl_host--1-root"),
        "the corpus changed"
    );
    for bad in [
        "../sda",
        "rl_host--1-../../sda",
        "-x",
        "rl-root",
        "rl_host-1-root",
        ".",
    ] {
        let j = lvm.replace(good, &format!(r#""dm_name": "{bad}""#));
        let b = built_from(&j, &[]);
        assert!(
            b.problems
                .iter()
                .any(|p| p.contains("logical volume dm-0") && p.contains("can't be its name")),
            "{bad}: {:?}",
            b.problems
        );
        assert!(!all(&b).contains(&format!("/dev/mapper/{bad}")), "{bad}");
    }
}

#[test]
fn vg_text() {
    let vg = crate::json::parse(
        r#"{"name": "vg0", "id": "AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA", "seqno": 3, "format": "lvm2", "status": ["READ", "WRITE"], "flags": [], "extent_size_bytes": 4194304,
                "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
                "physical_volumes": [{"name": "pv0", "id": "PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP", "device_hint": "/dev/md0", "dev_size_bytes": 1073741824, "pe_start_bytes": 1048576, "pe_count": 255, "status": ["ALLOCATABLE"]}],
                "logical_volumes": [{"name": "root", "id": "LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "creation_host": "h", "creation_time": 1700000000,
                  "segments": [{"start_extent": 0, "extent_count": 100, "type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]}]}]}"#,
    )
    .unwrap();
    let t = vg_metadata(&vg).unwrap();
    assert!(
        t.starts_with("vg0 {\n\tid = \"AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA\"\n\tseqno = 3\n"),
        "{t}"
    );
    assert!(t.contains("\textent_size = 8192\n"), "{t}");
    assert!(
        t.contains("\t\tpv0 {\n\t\t\tid = \"PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP\"\n\t\t\tdevice = \"/dev/md0\"\n"),
        "{t}"
    );
    assert!(
        t.contains("\t\t\tsegment_count = 1\n\t\t\tsegment1 {\n\t\t\t\tstart_extent = 0\n"),
        "{t}"
    );
    assert!(t.contains("stripes = [\"pv0\", 0]"), "{t}");
    assert!(
        t.contains("contents = \"Text Format Volume Group\"\nversion = 1\n"),
        "{t}"
    );
    // A read-only LV with ACTIVATION_SKIP (the LV's own status and
    // flags only, not the group's "flags": []): vgcfgrestore makes it
    // writable and active, for format and restore ...
    let c = vg.compact();
    let lv_from = "\"status\":[\"READ\",\"WRITE\",\"VISIBLE\"],\"flags\":[]";
    let changed = c.replacen(
        lv_from,
        "\"status\":[\"READ\",\"VISIBLE\"],\"flags\":[\"ACTIVATION_SKIP\"]",
        1,
    );
    assert_ne!(changed, c, "{lv_from}");
    let ro_skip = crate::json::parse(&changed).unwrap();
    assert_eq!(
        LvAttrs::of(
            &ro_skip
                .get("logical_volumes")
                .and_then(Value::as_array)
                .unwrap()[0]
        ),
        LvAttrs {
            tags: vec![],
            activation_skip: true,
            read_only: true
        }
    );
    let rt = vg_metadata(&ro_skip).unwrap();
    assert!(rt.contains("\t\troot {\n\t\t\tid = \"LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL\"\n\t\t\tstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\n\t\t\tflags = []\n"), "{rt}");
    assert!(!rt.contains("ACTIVATION_SKIP"), "{rt}");
    // ... and close sets both again, before the group's vgchange -an
    // (closers run last first).
    let closers = |vg: &Value| vg_plan(vg).0;
    let cl = closers(&ro_skip);
    let at = |w: &str| {
        cl.iter()
            .position(|c| c.contains(w))
            .unwrap_or_else(|| panic!("{w}: {cl:?}"))
    };
    let (an, skip, ro) = (
        at("vgchange --devicesfile"),
        at(" --setactivationskip y vg0/root"),
        at(" --permission r vg0/root"),
    );
    // Each only when lvs finds the LV (audit review I-2: close run again,
    // or after a stop before the LV was made).
    for c in [&cl[skip], &cl[ro]] {
        assert!(
            c.starts_with("sh -c lvs --devicesfile '' --devices '<>' vg0/root >/dev/null 2>&1 || { echo 'vg0/root: not found, no flag to set'; exit 0; }; lvchange --devicesfile '' --devices '<>' "),
            "{cl:?}"
        );
    }
    assert!(cl[an].contains(" --activate n vg0"), "{cl:?}");
    assert!(an < skip && an < ro, "{cl:?}");
    // The seqno's check, between them (`vg_restored_at_the_source_seqno`).
    let check = at("vg_seqno");
    assert!(an < check && check < skip && check < ro, "{cl:?}");
    assert_eq!(cl.len(), 4, "{cl:?}");
    // A writable LV without the flag: no lvchange.
    let cl = closers(&vg);
    assert!(!cl.iter().any(|c| c.contains("lvchange")), "{cl:?}");
    // Tags (Nobara's read-only nobara_reserve has one): the group's and
    // the LV's are in the metadata, vgcfgrestore's to put back, the
    // read-only LV's too; none where there are none, and close does what
    // it did without them.
    assert!(!t.contains("tags"), "{t}");
    let tagged = crate::json::parse(
        &ro_skip
            .compact()
            .replacen("\"flags\":[],", "\"flags\":[],\"tags\":[\"site.lab\"],", 1)
            .replacen(
                "\"flags\":[\"ACTIVATION_SKIP\"],",
                "\"flags\":[\"ACTIVATION_SKIP\"],\"tags\":[\"nobara.rollback.reserve\",\"b\"],",
                1,
            ),
    )
    .unwrap();
    let tt = vg_metadata(&tagged).unwrap();
    assert!(
        tt.contains("\tflags = []\n\ttags = [\"site.lab\"]\n\textent_size = 8192\n"),
        "{tt}"
    );
    assert!(tt.contains("\t\troot {\n\t\t\tid = \"LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL\"\n\t\t\tstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\n\t\t\tflags = []\n\t\t\ttags = [\"nobara.rollback.reserve\", \"b\"]\n"), "{tt}");
    assert_eq!(
        tt.replace("\ttags = [\"site.lab\"]\n", "")
            .replace("\t\t\ttags = [\"nobara.rollback.reserve\", \"b\"]\n", ""),
        rt
    );
    assert_eq!(closers(&tagged), closers(&ro_skip));
}

/// A volume group name LVM wouldn't make (a `..` in it would put its
/// metadata file outside `RUN_DIR/lvm`), or such a PV or LV name, is a
/// plan problem, and the group gets no step: no metadata written, no
/// vgcfgrestore (ext-audit 001).
#[test]
fn names_lvm_wouldnt_make_are_problems() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/rocky10-lvm/src.json"
    ))
    .unwrap();
    let good = built_from(&j, &[]);
    let t = text(good.stage(Stage::Assemble));
    assert!(
        t.contains(&format!("cat > {RUN_DIR}/lvm/rl_host-1.vg <<")) && t.contains("vgcfgrestore"),
        "{t}"
    );
    assert!(
        !good.problems.iter().any(|p| p.starts_with("volume group ")),
        "{:?}",
        good.problems
    );
    for (from, to, what) in [
        (
            "\"name\": \"rl_host-1\"",
            "\"name\": \"../../../etc/bko\"",
            "the name \"../../../etc/bko\"",
        ),
        (
            "\"name\": \"rl_host-1\"",
            "\"name\": \"-vg\"",
            "the name \"-vg\"",
        ),
        ("\"name\": \"pv0\"", "\"name\": \"a/b\"", "PV \"a/b\""),
        (
            "\"name\": \"root\"",
            "\"name\": \"[root]\"",
            "LV \"[root]\"",
        ),
    ] {
        let changed = j.replacen(from, to, 1);
        assert_ne!(changed, j, "{from}");
        let b = built_from(&changed, &[]);
        assert!(
            b.problems.iter().any(|p| p.starts_with("volume group ")
                && p.contains(&format!("{what} isn't a name LVM makes"))),
            "{to}: {:?}",
            b.problems
        );
        let t = text(b.stage(Stage::Assemble));
        assert!(
            !t.contains(".vg <<") && !t.contains("vgcfgrestore") && !t.contains("/etc/bko"),
            "{to}: {t}"
        );
    }
}

/// Vanilla OS's vos-root: vgcfgrestore's file has the PV, the group and
/// `init` only; `thin_of` has the pool at the dump's sizes, its thin LVs
/// in `device_id` order, and the spare.
#[test]
fn thin_pool_left_to_lvcreate() {
    let vg = crate::probe::lvm::sample::thin_vg();
    let t = vg_metadata(&vg).unwrap();
    assert!(
        t.starts_with("vos-root {\n\tid = \"VoSr00-tAAA-BBBB-CCCC-DDDD-EEEE-FFFFFF\"\n"),
        "{t}"
    );
    assert!(
        t.contains("\t\tpv0 {\n\t\t\tid = \"Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\n"),
        "{t}"
    );
    assert!(
        t.contains("\t\tinit {\n\t\t\tid = \"1n1t00-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\n"),
        "{t}"
    );
    for gone in [
        "\troot {",
        "root-a",
        "root-b",
        "pmspare",
        "root_tmeta",
        "root_tdata",
        "thin",
        "p00l00",
    ] {
        assert!(!t.contains(gone), "{gone}: {t}");
    }
    let th = thin_of(&vg).unwrap();
    assert!(th.spare);
    assert_eq!(
        th.dropped,
        vec![
            "root_tdata",
            "root_tmeta",
            "root",
            "root-a",
            "root-b",
            "lvol0_pmspare"
        ]
    );
    assert_eq!(
        th.pools,
        vec![ThinPool {
            name: "root".into(),
            data_bytes: 19 << 30,
            meta_bytes: 1 << 30,
            data_stripes: None,
            chunk_bytes: Some(64 << 10),
            discards: Some("passdown".into()),
            zero: true,
            error_when_full: false,
            attrs: LvAttrs::default(),
            thins: vec![
                ThinLv {
                    name: "root-a".into(),
                    bytes: 19 << 30,
                    device_id: 1,
                    attrs: LvAttrs::default(),
                    origin: None
                },
                ThinLv {
                    name: "root-b".into(),
                    bytes: 19 << 30,
                    device_id: 2,
                    attrs: LvAttrs::default(),
                    origin: None
                }
            ],
            data_used: None,
            meta_used: None,
        }]
    );
    assert_eq!(th.spare_note, None);
    let c = vg.compact();
    let with = |from: &str, to: &str| {
        let changed = c.replacen(from, to, 1);
        assert_ne!(changed, c, "{from}");
        thin_of(&crate::json::parse(&changed).unwrap()).unwrap()
    };
    // device_id order, not the metadata's.
    assert_eq!(
        with("\"device_id\":1", "\"device_id\":7").pools[0]
            .thins
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        vec!["root-b", "root-a"]
    );
    // lvm2 writes zero_new_blocks only when it is on.
    assert!(!with(",\"zero_new_blocks\":1", "").pools[0].zero);
    // ERROR_WHEN_FULL is the pool LV's flag; ACTIVATION_SKIP, tags and
    // read-only (no WRITE) a thin LV's.
    assert!(with("\"name\":\"root\",\"id\":\"p00l00-aaaa-bbbb-cccc-dddd-eeee-ffffff\",\"status\":[\"READ\",\"WRITE\",\"VISIBLE\"]", "\"name\":\"root\",\"id\":\"p00l00-aaaa-bbbb-cccc-dddd-eeee-ffffff\",\"status\":[\"READ\",\"WRITE\",\"VISIBLE\",\"ERROR_WHEN_FULL\"]").pools[0].error_when_full);
    let b = with(
        "\"status\":[\"READ\",\"WRITE\",\"VISIBLE\"],\"flags\":[],\"size_bytes\":20401094656,\"creation_host\":\"vanilla\",\"creation_time\":1762300003",
        "\"status\":[\"READ\",\"VISIBLE\"],\"flags\":[\"ACTIVATION_SKIP\"],\"size_bytes\":20401094656,\"creation_host\":\"vanilla\",\"creation_time\":1762300003,\"tags\":[\"keep\"]",
    );
    assert_eq!(
        b.pools[0].thins[1].attrs,
        LvAttrs {
            tags: vec!["keep".into()],
            activation_skip: true,
            read_only: true
        }
    );
    assert_eq!(b.pools[0].thins[0].attrs, LvAttrs::default());
    // A data LV striped over two PVs keeps its stripes.
    let at = c.find("\"name\":\"root_tdata\"").unwrap();
    let striped = format!(
        "{}{}",
        &c[..at],
        c[at..].replacen(
            "\"stripe_count\":1",
            "\"stripe_count\":2,\"stripe_size\":128",
            1
        )
    );
    assert_eq!(
        thin_of(&crate::json::parse(&striped).unwrap())
            .unwrap()
            .pools[0]
            .data_stripes,
        Some((2, 64 << 10))
    );
    // A spare smaller than the metadata: made again where the free
    // extents cover the difference, else left out with a note.
    let at = c.find("\"name\":\"lvol0_pmspare\"").unwrap();
    let small = format!(
        "{}{}",
        &c[..at],
        c[at..].replacen("\"extent_count\":256", "\"extent_count\":128", 1)
    );
    let roomy = thin_of(&crate::json::parse(&small).unwrap()).unwrap();
    assert!(roomy.spare && roomy.spare_note.is_none(), "{roomy:?}");
    let full = thin_of(
        &crate::json::parse(&small.replacen("\"pe_count\":5657", "\"pe_count\":5600", 1)).unwrap(),
    )
    .unwrap();
    assert!(!full.spare);
    assert_eq!(
        full.spare_note.as_deref(),
        Some(
            "volume group vos-root: its pool metadata spare (512 MiB) is smaller than the largest pool's metadata (1 GiB), and the group's 384 MiB free can't make up the 512 MiB a new one takes: the pools are made without a spare (--poolmetadataspare n); `lvconvert --repair` needs one, which `lvconvert --poolmetadataspare y` makes once there is room"
        )
    );
    // No thin pool: nothing dropped, the spare (a cache pool's) stays.
    let plain = crate::json::parse(
        &vg.compact()
            .replace("\"thin-pool\"", "\"striped\"")
            .replace("\"thin\"", "\"striped\""),
    )
    .unwrap();
    assert_eq!(thin_of(&plain).unwrap(), Thin::default());
    assert_eq!(lvm_size(19 << 30), "19456m");
    assert_eq!(lvm_size(64 << 10), "64k");
    assert_eq!(lvm_size(1536), "3s");
}

/// An ID LVM wouldn't read back is refused at plan time, by what it is of
/// (pvcreate and vgcfgrestore run after the wipe): the group's, a PV's, an
/// LV's.  LVM's own `!` and `#` pass.
#[test]
fn an_id_lvm_refuses_is_refused_at_plan_time() {
    let vg = crate::json::parse(
        r#"{"name": "vg0", "id": "AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA", "seqno": 3, "format": "lvm2", "status": ["READ", "WRITE"], "flags": [], "extent_size_bytes": 4194304,
                "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
                "physical_volumes": [{"name": "pv0", "id": "PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP", "device": "vda2", "dev_size_bytes": 1073741824, "pe_start_bytes": 1048576, "pe_count": 255, "status": ["ALLOCATABLE"]}],
                "logical_volumes": [{"name": "root", "id": "LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL", "status": ["READ", "WRITE", "VISIBLE"], "flags": [],
                  "segments": [{"start_extent": 0, "extent_count": 100, "type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]}]}]}"#,
    )
    .unwrap()
    .compact();
    let with = |id: &str, to: &str| {
        let changed = vg.replacen(id, to, 1);
        assert_ne!(changed, vg, "{id}");
        vg_metadata(&crate::json::parse(&changed).unwrap())
    };
    for (id, what) in [
        ("AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA", "its"),
        ("PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP", "PV pv0's"),
        ("LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL", "LV root's"),
    ] {
        assert!(
            with(id, "Ab0!9z-####-0000-0000-0000-0000-000000").is_ok(),
            "{what}"
        );
        for bad in ["", "not-an-id"] {
            let e = with(id, bad).unwrap_err();
            assert!(
                e.starts_with(&format!("{what} ID {bad:?} isn't one LVM takes")),
                "{e}"
            );
        }
    }
}

/// Refused, each by name: external origins, a snapshot of an LV not
/// in the pool, a pool on RAID or cached, a thin LV of no pool.
#[test]
fn thin_refusals() {
    let vg = crate::probe::lvm::sample::thin_vg().compact();
    let err = |from: &str, to: &str| {
        let changed = vg.replacen(from, to, 1);
        assert_ne!(changed, vg, "{from}");
        vg_metadata(&crate::json::parse(&changed).unwrap()).unwrap_err()
    };
    // A thin snapshot is made (in the restore stage, load/rawvol.rs):
    // after its origin, whatever their device ids; one of an LV not
    // in the pool, or a loop, is refused.
    let snap = vg.replacen(
        "\"device_id\":1",
        "\"device_id\":1,\"origin\":\"root-b\"",
        1,
    );
    let th = thin_of(&crate::json::parse(&snap).unwrap()).unwrap();
    assert_eq!(
        th.pools[0]
            .thins
            .iter()
            .map(|l| (l.name.as_str(), l.origin.as_deref()))
            .collect::<Vec<_>>(),
        vec![("root-b", None), ("root-a", Some("root-b"))]
    );
    let gone = err("\"device_id\":2", "\"device_id\":2,\"origin\":\"root-x\"");
    assert_eq!(
        gone,
        "thin LV vos-root/root-b is a thin snapshot of root-x, which isn't a thin LV of pool root in the dump: bko-holt load can't make it without its origin"
    );
    let looped = vg
        .replacen(
            "\"device_id\":1",
            "\"device_id\":1,\"origin\":\"root-b\"",
            1,
        )
        .replacen(
            "\"device_id\":2",
            "\"device_id\":2,\"origin\":\"root-a\"",
            1,
        );
    assert!(
        vg_metadata(&crate::json::parse(&looped).unwrap())
            .unwrap_err()
            .contains("are snapshots of each other in a loop")
    );
    let ext = err(
        "\"device_id\":2",
        "\"device_id\":2,\"external_origin\":\"init\"",
    );
    assert_eq!(
        ext,
        "thin LV vos-root/root-b has the external origin init; version 1 doesn't make thin LVs with one"
    );
    // The pool's use, where the dump has it (crate::qubes::thin_usage).
    let used = vg.replacen(
        "\"zero_new_blocks\":1}]",
        "\"zero_new_blocks\":1}],\"data_used_bytes\":1048576,\"metadata_used_bytes\":4096",
        1,
    );
    let p = &thin_of(&crate::json::parse(&used).unwrap()).unwrap().pools[0];
    assert_eq!((p.data_used, p.meta_used), (Some(1 << 20), Some(4096)));
    // root_tdata as RAID1 (its one segment's type).
    let at = vg.find("\"name\":\"root_tdata\"").unwrap();
    let raid = format!(
        "{}{}",
        &vg[..at],
        vg[at..].replacen("\"type\":\"striped\"", "\"type\":\"raid1\"", 1)
    );
    let e = vg_metadata(&crate::json::parse(&raid).unwrap()).unwrap_err();
    assert_eq!(
        e,
        "thin pool vos-root/root's data LV root_tdata has a raid1 segment; version 1 makes thin pools on linear and striped LVs only (not RAID or cache)"
    );
    let at = vg.find("\"name\":\"root_tmeta\"").unwrap();
    let cached = format!(
        "{}{}",
        &vg[..at],
        vg[at..].replacen("\"type\":\"striped\"", "\"type\":\"cache\"", 1)
    );
    assert!(
        vg_metadata(&crate::json::parse(&cached).unwrap())
            .unwrap_err()
            .starts_with("thin pool vos-root/root's metadata LV root_tmeta has a cache segment")
    );
    let orphan = err("\"thin_pool\":\"root\"", "\"thin_pool\":\"other\"");
    assert_eq!(
        orphan,
        "thin LV vos-root/root-a's pool other isn't a thin pool in the group"
    );
    let meta_striped = format!(
        "{}{}",
        &vg[..at],
        vg[at..].replacen(
            "\"stripe_count\":1",
            "\"stripe_count\":2,\"stripe_size\":128",
            1
        )
    );
    assert_eq!(
        vg_metadata(&crate::json::parse(&meta_striped).unwrap()).unwrap_err(),
        "thin pool vos-root/root's metadata LV is striped across 2 PVs; version 1 makes a pool's metadata LV linear only"
    );
    let at = vg.find("\"name\":\"root_tdata\"").unwrap();
    let mixed = vg[at..].replacen("\"segments\":[{", "\"segments\":[{\"start_extent\":0,\"extent_count\":1,\"type\":\"striped\",\"stripe_count\":2,\"stripe_size\":128,\"stripes\":[\"pv0\",0,\"pv0\",1]},{", 1);
    let e =
        vg_metadata(&crate::json::parse(&format!("{}{mixed}", &vg[..at])).unwrap()).unwrap_err();
    assert_eq!(
        e,
        "thin pool vos-root/root's data LV root_tdata has segments of different stripes; version 1 makes a pool's data LV with one stripe count and size"
    );
    let e = err("\"status\":[\"ALLOCATABLE\"]", "\"status\":[]");
    assert_eq!(
        e,
        "thin pool vos-root/root's data LV root_tdata is on pv0, which isn't allocatable (pvchange -x n): lvcreate can't make it there again"
    );
}

/// A volume group load can't count (sizes.rs `vg_impossible`), or one
/// whose PV doesn't say where its extents start, is refused by
/// `vg_metadata` with the field named, before any command is made: never a
/// size of 0 or a wrapped one in the group's metadata (the review of og2
/// 322f48a8244e45ed's fix).
#[test]
fn volume_group_sizes_that_cannot_be_are_refused() {
    let vg = crate::probe::lvm::sample::thin_vg().compact();
    let v = |vg: &str| crate::json::parse(vg).unwrap();
    assert!(vg_metadata(&v(&vg)).is_ok());
    // VG with its first K set TO.
    let set = |k: &str, to: &str| {
        let key = format!("\"{k}\":");
        let at = vg.find(&key).unwrap() + key.len();
        let end = at + vg[at..].find([',', '}']).unwrap();
        format!("{}{to}{}", &vg[..at], &vg[end..])
    };
    let no_ext = v(&set("extent_size_bytes", "null"));
    assert_eq!(vg_metadata(&no_ext).unwrap_err(), "no extent size");
    let e = thin_of(&no_ext).unwrap_err();
    assert!(
        e.contains("extent size (extent_size_bytes), so the size of "),
        "{e}"
    );
    let no_start = v(&set("pe_start_bytes", "null"));
    let e = vg_metadata(&no_start).unwrap_err();
    assert!(
        e.starts_with("the dump doesn't give where ")
            && e.ends_with("'s extents start (pe_start_bytes)"),
        "{e}"
    );
    assert!(thin_of(&no_start).is_ok());
    let e = vg_metadata(&v(&set("pe_count", &u64::MAX.to_string()))).unwrap_err();
    assert!(
        e.contains("pe_count of ") && e.contains(" past 2^64 bytes"),
        "{e}"
    );
}
