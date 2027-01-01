//! Tests of commands/lvmtext.rs: the metadata that vgcfgrestore reads, and
//! what of a group is left to lvcreate, its thin pools.

use super::{
    at_mut, built_from, corpus, every_step, json, lv_mut, renamed_all, set, swapped_all, text,
    unset, vg_plan, vg0, vg0_read_only,
};
use crate::json::Value;
use crate::load::commands::lvmtext::{LvAttrs, Thin, ThinLv, ThinPool, thin_of, vg_metadata};
use crate::load::commands::vg::lvm_size;
use crate::load::{RUN_DIR, Stage};
use crate::probe::lvm::sample::thin_vg;

#[test]
fn a_groups_metadata_is_lvms_text() {
    // autorewritten
    let text = r#"vg0 {
	id = "AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA"
	seqno = 3
	format = "lvm2"
	status = ["READ", "WRITE"]
	flags = []
	extent_size = 8192
	max_lv = 0
	max_pv = 0
	metadata_copies = 0
	physical_volumes {
		pv0 {
			id = "PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP"
			device = "/dev/md0"
			status = ["ALLOCATABLE"]
			flags = []
			dev_size = 2097152
			pe_start = 2048
			pe_count = 255
		}
	}
	logical_volumes {
		root {
			id = "LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL"
			status = ["READ", "WRITE", "VISIBLE"]
			flags = []
			creation_host = "h"
			creation_time = 1700000000
			segment_count = 1
			segment1 {
				start_extent = 0
				extent_count = 100
				type = "striped"
				stripe_count = 1
				stripes = ["pv0", 0]
			}
		}
	}
}
"#;
    let metadata = vg_metadata(&vg0()).unwrap();
    assert!(metadata.starts_with(text), "{metadata}");
    let end = "contents = \"Text Format Volume Group\"\nversion = 1\n";
    assert_has!(metadata, end);
}

/// It is made writable and active, for format and restore; the LV's own
/// status and flags only, not the group's.
#[test]
fn a_read_only_lv_is_writable_in_the_metadata() {
    // autorewritten
    let vg = vg0_read_only();
    let attributes = LvAttrs::of(vg.at(&["logical_volumes", "0"]).unwrap());
    assert_eq!(
        attributes,
        LvAttrs {
            tags: vec![],
            activation_skip: true,
            read_only: true
        }
    );
    assert_eq!(vg_metadata(&vg), vg_metadata(&vg0()));
}

/// The one step of STEPS with PART: its index.
#[track_caller]
fn at_step(steps: &[String], part: &str) -> usize {
    // autorewritten
    let with = |(_, step): &(usize, &String)| step.contains(part);
    let found: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(with)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(found.len(), 1, "{part}: {steps:#?}");
    found[0]
}

/// Close sets both again, before the group's vgchange -an (closers run last
/// first), after the check of the seqno (`vg_restored_at_the_source_seqno`).
/// Each only when lvs finds the LV (audit review I-2: close run again, or
/// after a stop before the LV was made).
#[test]
fn close_makes_an_lv_read_only_and_skipped_again() {
    // autorewritten
    let closers = vg_plan(&vg0_read_only()).0;
    assert_eq!(closers.len(), 4, "{closers:#?}");
    let deactivate = at_step(&closers, "vgchange --devicesfile");
    assert_has!(closers[deactivate], " --activate n vg0");
    let check = at_step(&closers, "vg_seqno");
    assert!(deactivate < check, "{closers:#?}");
    for option in [
        " --setactivationskip y vg0/root",
        " --permission r vg0/root",
    ] {
        let change = at_step(&closers, option);
        assert!(check < change, "{closers:#?}");
        let start = "sh -c lvs --devicesfile '' --devices '<>' vg0/root >/dev/null 2>&1 || { echo 'vg0/root: not found, no flag to set'; exit 0; }; lvchange --devicesfile '' --devices '<>' ";
        assert!(closers[change].starts_with(start), "{}", closers[change]);
    }
    // A writable LV without the flag.
    assert_lacks!(vg_plan(&vg0()).0, "lvchange");
}

/// Tags (Nobara's read-only `nobara_reserve` has one): the group's and the LV's
/// are in the metadata, vgcfgrestore's to put back, the read-only LV's too;
/// close does what it did without them.
#[test]
fn tags_are_in_the_metadata() {
    // autorewritten
    let mut vg = vg0_read_only();
    let plain = vg_metadata(&vg).unwrap();
    assert_lacks!(plain, "tags");
    let closers = vg_plan(&vg).0;
    set(&mut vg, "tags", vec!["site.lab"]);
    let tags = vec!["nobara.rollback.reserve", "b"];
    set(lv_mut(&mut vg, "root"), "tags", tags);
    let of_group = "\tflags = []\n\ttags = [\"site.lab\"]\n\textent_size = 8192\n";
    let of_lv = "\t\t\tflags = []\n\t\t\ttags = [\"nobara.rollback.reserve\", \"b\"]\n\t\t\tcreation_host = ";
    let tagged = swapped_all(
        &plain,
        &[
            ("\tflags = []\n\textent_size = 8192\n", of_group),
            ("\t\t\tflags = []\n\t\t\tcreation_host = ", of_lv),
        ],
    );
    assert_eq!(vg_metadata(&vg).unwrap(), tagged);
    assert_eq!(vg_plan(&vg).0, closers);
}

/// An ID LVM wouldn't read back is refused at plan time, by what it is of
/// (pvcreate and vgcfgrestore run after the wipe): the group's, a PV's, an
/// LV's.  LVM's own `!` and `#` pass.
#[test]
fn an_id_lvm_refuses_is_refused_at_plan_time() {
    // autorewritten
    for (path, whose) in [
        ("id", "its"),
        ("physical_volumes.0.id", "PV pv0's"),
        ("logical_volumes.0.id", "LV root's"),
    ] {
        let with_id = |id: &str| {
            let mut vg = vg0();
            set(&mut vg, path, id);
            vg_metadata(&vg)
        };
        let odd = with_id("Ab0!9z-####-0000-0000-0000-0000-000000");
        assert!(odd.is_ok(), "{whose}: {odd:?}");
        for bad in ["", "not-an-id"] {
            let why = with_id(bad).unwrap_err();
            let start = format!("{whose} ID {bad:?} isn't one LVM takes");
            assert!(why.starts_with(&start), "{why}");
        }
    }
}

// In a plan: Rocky 10 on LVM, its group rl_host-1.

/// An LV's node under /dev/mapper is its dm name only when that is one
/// word LVM's split gives back as its own VG: never `../sda` or another
/// VG's LV for mkfs and mount (ext-audit 002).
#[test]
fn lv_nodes_are_their_vgs_mapper_names() {
    // autorewritten
    let mut v = corpus("rocky10-lvm");
    let name = "storage.dm_devices.0.dm.dm_name";
    assert_eq!(at_mut(&mut v, name).as_str(), Some("rl_host--1-root"));
    let b = built_from(&v, &[]);
    assert_lacks!(b.problems, "logical volume");
    assert_has!(every_step(&b), "/dev/mapper/rl_host--1-root");
    for bad in [
        "../sda",
        "rl_host--1-../../sda",
        "-x",
        "rl-root",
        "rl_host-1-root",
        ".",
    ] {
        set(&mut v, name, bad);
        let b = built_from(&v, &[]);
        let mut problems = b.problems.iter();
        let refused =
            problems.any(|p| p.contains("logical volume dm-0") && p.contains("can't be its name"));
        assert!(refused, "{bad}: {:?}", b.problems);
        for stage in [Stage::Assemble, Stage::Format, Stage::Mount, Stage::Boot] {
            let steps = text(b.stage(stage));
            assert_lacks!(steps, format!("/dev/mapper/{bad}"), "{bad}");
        }
    }
}

/// A volume group name LVM wouldn't make (a `..` in it would put its
/// metadata file outside `RUN_DIR/lvm`), or such a PV or LV name, is a
/// plan problem, and the group gets no step: no metadata written, no
/// vgcfgrestore (ext-audit 001).
#[test]
fn names_lvm_wouldnt_make_are_problems() {
    // autorewritten
    let good = built_from(&corpus("rocky10-lvm"), &[]);
    let assemble = text(good.stage(Stage::Assemble));
    let metadata = format!("cat > {RUN_DIR}/lvm/rl_host-1.vg <<");
    assert_has!(assemble, metadata);
    assert_has!(assemble, "vgcfgrestore");
    let of_group = |p: &&String| p.starts_with("volume group ");
    assert_eq!(good.problems.iter().find(of_group), None);

    let vg = "storage.lvm.volume_groups.0";
    for (field, name, what) in [
        ("name", "../../../etc/bko", "the name"),
        ("name", "-vg", "the name"),
        ("physical_volumes.0.name", "a/b", "PV"),
        ("logical_volumes.0.name", "[root]", "LV"),
    ] {
        let mut v = corpus("rocky10-lvm");
        set(&mut v, &format!("{vg}.{field}"), name);
        let b = built_from(&v, &[]);
        let problem = b.problems.iter().find(of_group).unwrap();
        let says = format!("{what} {name:?} isn't a name LVM makes");
        assert_has!(problem, says);
        let assemble = text(b.stage(Stage::Assemble));
        assert_lacks!(assemble, ".vg <<", "{name}");
        assert_lacks!(assemble, "vgcfgrestore", "{name}");
        assert_lacks!(assemble, "/etc/bko", "{name}");
    }
}

// Vanilla OS's vos-root (`thin_vg`): a PV, the LV init, and the thin pool root
// with its thin LVs root-a and root-b, its spare and its hidden LVs.

/// vgcfgrestore's file has the PV, the group and `init` only.
#[test]
fn a_thin_pool_is_not_in_the_metadata() {
    // autorewritten
    let metadata = vg_metadata(&thin_vg()).unwrap();
    let start = "vos-root {\n\tid = \"VoSr00-tAAA-BBBB-CCCC-DDDD-EEEE-FFFFFF\"\n";
    assert!(metadata.starts_with(start), "{metadata}");
    for kept in [
        "\t\tpv0 {\n\t\t\tid = \"Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\n",
        "\t\tinit {\n\t\t\tid = \"1n1t00-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\n",
    ] {
        assert_has!(metadata, kept);
    }
    for left_out in [
        "\troot {",
        "root-a",
        "root-b",
        "pmspare",
        "root_tmeta",
        "root_tdata",
        "thin",
        "p00l00",
    ] {
        assert_lacks!(metadata, left_out);
    }
}

/// At the dump's sizes, its thin LVs in `device_id` order, and the spare.
#[test]
fn a_thin_pool_is_left_to_lvcreate() {
    // autorewritten
    let thin_lv = |name: &str, device_id| ThinLv {
        name: name.into(),
        bytes: 19 << 30,
        device_id,
        attrs: LvAttrs::default(),
        origin: None,
    };
    let pool = ThinPool {
        name: "root".into(),
        data_bytes: 19 << 30,
        meta_bytes: 1 << 30,
        data_stripes: None,
        chunk_bytes: Some(64 << 10),
        discards: Some("passdown".into()),
        zero: true,
        error_when_full: false,
        attrs: LvAttrs::default(),
        thins: vec![thin_lv("root-a", 1), thin_lv("root-b", 2)],
        data_used: None,
        meta_used: None,
    };
    let thin = thin_of(&thin_vg()).unwrap();
    assert_eq!(thin.pools, [pool]);
    assert!(thin.spare);
    assert_eq!(thin.spare_note, None);
    let dropped = [
        "root_tdata",
        "root_tmeta",
        "root",
        "root-a",
        "root-b",
        "lvol0_pmspare",
    ];
    assert_eq!(thin.dropped, dropped);
}

/// `thin_vg` as EDIT changes it.
fn edited(edit: impl FnOnce(&mut Value)) -> Value {
    let mut vg = thin_vg();
    edit(&mut vg);
    vg
}

/// `thin_vg` with the field KEY of the one segment of the LV NAME.
fn with_segment(name: &str, key: &str, value: impl Into<Value>) -> Value {
    edited(|vg| set(lv_mut(vg, name), &format!("segments.0.{key}"), value))
}

/// The pool of the group VG.
#[track_caller]
fn pool_of(vg: &Value) -> ThinPool {
    thin_of(vg).unwrap().pools.remove(0)
}

/// Its thin LVs, each with its origin.
fn thins_of(vg: &Value) -> Vec<(String, Option<String>)> {
    let thins = pool_of(vg).thins.into_iter();
    thins.map(|t| (t.name, t.origin)).collect()
}

#[test]
fn thin_lvs_are_in_device_id_order() {
    let vg = with_segment("root-a", "device_id", 7u64);
    let thins = [("root-b".to_string(), None), ("root-a".to_string(), None)];
    assert_eq!(thins_of(&vg), thins);
}

/// `ERROR_WHEN_FULL` is the pool LV's flag; `ACTIVATION_SKIP`, tags and read-only
/// (no WRITE) a thin LV's.
#[test]
fn a_thin_pools_flags_are_kept() {
    // autorewritten
    // lvm2 writes zero_new_blocks only when it is on.
    let vg = edited(|vg| unset(lv_mut(vg, "root"), "segments.0.zero_new_blocks"));
    assert!(!pool_of(&vg).zero);

    let full = vec!["READ", "WRITE", "VISIBLE", "ERROR_WHEN_FULL"];
    let vg = edited(|vg| set(lv_mut(vg, "root"), "status", full));
    assert!(pool_of(&vg).error_when_full);

    let vg = edited(|vg| {
        let root_b = lv_mut(vg, "root-b");
        set(root_b, "status", vec!["READ", "VISIBLE"]);
        set(root_b, "flags", vec!["ACTIVATION_SKIP"]);
        set(root_b, "tags", vec!["keep"]);
    });
    let thins = pool_of(&vg).thins;
    assert_eq!(thins[0].attrs, LvAttrs::default());
    let attributes = LvAttrs {
        tags: vec!["keep".into()],
        activation_skip: true,
        read_only: true,
    };
    assert_eq!(thins[1].attrs, attributes);
}

/// Where the dump has it (`crate::qubes::thin_usage`).
#[test]
fn a_thin_pools_use_is_the_dumps() {
    let pool = pool_of(&edited(|vg| {
        set(lv_mut(vg, "root"), "data_used_bytes", 1_048_576u64);
        set(lv_mut(vg, "root"), "metadata_used_bytes", 4096u64);
    }));
    assert_eq!(
        (pool.data_used, pool.meta_used),
        (Some(1 << 20), Some(4096))
    );
}

/// Over two PVs.
#[test]
fn a_striped_data_lv_keeps_its_stripes() {
    let vg = edited(|vg| {
        let data = lv_mut(vg, "root_tdata");
        set(data, "segments.0.stripe_count", 2u64);
        set(data, "segments.0.stripe_size", 128u64);
    });
    assert_eq!(pool_of(&vg).data_stripes, Some((2, 64 << 10)));
}

/// A spare smaller than the metadata: made again where the free extents cover
/// the difference, else left out with a note.
#[test]
fn a_spare_too_small_for_the_metadata_is_made_where_there_is_room() {
    // autorewritten
    let mut vg = with_segment("lvol0_pmspare", "extent_count", 128u64);
    let roomy = thin_of(&vg).unwrap();
    assert!(roomy.spare);
    assert_eq!(roomy.spare_note, None);

    assert_eq!(
        *at_mut(&mut vg, "physical_volumes.0.pe_count"),
        5657u64.into()
    );
    set(&mut vg, "physical_volumes.0.pe_count", 5600u64);
    let full = thin_of(&vg).unwrap();
    assert!(!full.spare);
    assert_eq!(
        full.spare_note.as_deref(),
        Some(
            "volume group vos-root: its pool metadata spare (512 MiB) is smaller than the largest pool's metadata (1 GiB), and the group's 384 MiB free can't make up the 512 MiB a new one takes: the pools are made without a spare (--poolmetadataspare n); `lvconvert --repair` needs one, which `lvconvert --poolmetadataspare y` makes once there is room"
        )
    );
}

/// Nothing is dropped; the spare (a cache pool's) stays.
#[test]
fn a_group_without_a_thin_pool_is_all_vgcfgrestores() {
    let striped = [
        (r#""thin-pool""#, r#""striped""#),
        (r#""thin""#, r#""striped""#),
    ];
    let vg = json(&renamed_all(&thin_vg().compact(), &striped));
    assert_eq!(thin_of(&vg).unwrap(), Thin::default());
}

/// A thin snapshot is made (in the restore stage, load/rawvol.rs): after its
/// origin, whatever their device ids; one of an LV not in the pool, or a loop,
/// is refused.
#[test]
fn a_thin_snapshot_comes_after_its_origin() {
    // autorewritten
    let mut vg = with_segment("root-a", "origin", "root-b");
    let thins = [
        ("root-b".to_string(), None),
        ("root-a".to_string(), Some("root-b".to_string())),
    ];
    assert_eq!(thins_of(&vg), thins);

    set(lv_mut(&mut vg, "root-b"), "segments.0.origin", "root-a");
    let why = vg_metadata(&vg).unwrap_err();
    assert_has!(why, "are snapshots of each other in a loop");

    let orphan = with_segment("root-b", "origin", "root-x");
    assert_eq!(
        vg_metadata(&orphan).unwrap_err(),
        "thin LV vos-root/root-b is a thin snapshot of root-x, which isn't a thin LV of pool root in the dump: bko-holt load can't make it without its origin"
    );
}

/// Each by name: external origins, a pool on RAID, cached or of odd stripes, a
/// thin LV of no pool, a PV that takes no new extents.
#[test]
fn thin_pools_that_load_cant_make_are_refused() {
    // autorewritten
    let striped_metadata = edited(|vg| {
        let metadata = lv_mut(vg, "root_tmeta");
        set(metadata, "segments.0.stripe_count", 2u64);
        set(metadata, "segments.0.stripe_size", 128u64);
    });
    let other_stripes = json(
        r#"{"start_extent": 0, "extent_count": 1, "type": "striped", "stripe_count": 2, "stripe_size": 128, "stripes": ["pv0", 0, "pv0", 1]}"#,
    );
    let mixed_stripes = edited(|vg| {
        let segments = at_mut(lv_mut(vg, "root_tdata"), "segments").as_array_mut();
        segments.unwrap().insert(0, other_stripes);
    });
    let not_allocatable = edited(|vg| set(vg, "physical_volumes.0.status", Vec::<String>::new()));
    for (vg, why) in [
        (
            with_segment("root-b", "external_origin", "init"),
            "thin LV vos-root/root-b has the external origin init; version 1 doesn't make thin LVs with one",
        ),
        (
            with_segment("root_tdata", "type", "raid1"),
            "thin pool vos-root/root's data LV root_tdata has a raid1 segment; version 1 makes thin pools on linear and striped LVs only (not RAID or cache)",
        ),
        (
            with_segment("root_tmeta", "type", "cache"),
            "thin pool vos-root/root's metadata LV root_tmeta has a cache segment; version 1 makes thin pools on linear and striped LVs only (not RAID or cache)",
        ),
        (
            with_segment("root-a", "thin_pool", "other"),
            "thin LV vos-root/root-a's pool other isn't a thin pool in the group",
        ),
        (
            striped_metadata,
            "thin pool vos-root/root's metadata LV is striped across 2 PVs; version 1 makes a pool's metadata LV linear only",
        ),
        (
            mixed_stripes,
            "thin pool vos-root/root's data LV root_tdata has segments of different stripes; version 1 makes a pool's data LV with one stripe count and size",
        ),
        (
            not_allocatable,
            "thin pool vos-root/root's data LV root_tdata is on pv0, which isn't allocatable (pvchange -x n): lvcreate can't make it there again",
        ),
    ] {
        assert_eq!(vg_metadata(&vg).unwrap_err(), why);
    }
}

/// A volume group load can't count (sizes.rs `vg_impossible`), or one
/// whose PV doesn't say where its extents start, is refused by
/// `vg_metadata` with the field named, before any command is made: never a
/// size of 0 or a wrapped one in the group's metadata (the review of og2
/// 322f48a8244e45ed's fix).
#[test]
fn volume_group_sizes_that_cannot_be_are_refused() {
    // autorewritten
    assert!(vg_metadata(&thin_vg()).is_ok());

    let vg = edited(|vg| set(vg, "extent_size_bytes", Value::Null));
    assert_eq!(vg_metadata(&vg).unwrap_err(), "no extent size");
    let why = thin_of(&vg).unwrap_err();
    assert_has!(why, "extent size (extent_size_bytes), so the size of ");

    let vg = edited(|vg| set(vg, "physical_volumes.0.pe_start_bytes", Value::Null));
    let why = vg_metadata(&vg).unwrap_err();
    assert!(why.starts_with("the dump doesn't give where "), "{why}");
    let end = "'s extents start (pe_start_bytes)";
    assert!(why.ends_with(end), "{why}");
    assert!(thin_of(&vg).is_ok());

    let vg = edited(|vg| set(vg, "physical_volumes.0.pe_count", u64::MAX));
    let why = vg_metadata(&vg).unwrap_err();
    assert_has!(why, "pe_count of ");
    assert_has!(why, " past 2^64 bytes");
}

/// In the largest unit that says it exactly.
#[test]
fn sizes_are_in_lvms_units() {
    assert_eq!(lvm_size(19 << 30), "19456m");
    assert_eq!(lvm_size(64 << 10), "64k");
    assert_eq!(lvm_size(1536), "3s");
}
