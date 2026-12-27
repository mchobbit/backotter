//! Layouts that pass `verify::structure` and then stop `load` after the wipe,
//! or give a system that doesn't start.  Written from the design's list, not
//! by the builder of the checks.  Each was planned by `load` with exit 0 and,
//! where it says so, run with the real tool on a sparse file.

use super::fdisk::{Disk, TableKind};
use super::mountlist::RowSize;
use super::testing::*;
use super::verify::structure;
use super::{Answers, Facts, accept, make};
use crate::json::{self, Value};

const P: &str = "/storage/disks/0/partitions";
const G: &str = "/storage/lvm/volume_groups/0";
const NIL: &str = "\"00000000-0000-0000-0000-000000000000\"";

/// PATH in V becomes JSON, also where the key isn't there yet.
fn put(v: &mut Value, path: &str, json: &str) {
    let path = path.replace("{P}", P).replace("{G}", G);
    let (parent, key) = path.rsplit_once('/').unwrap();
    let steps: Vec<&str> = parent.split('/').skip(1).collect();
    let to = json::parse(json).unwrap();
    match v.at_mut(&steps).unwrap() {
        o @ Value::Obj(_) => o.put(key, to),
        Value::Arr(all) => all[key.parse::<usize>().unwrap()] = to,
        _ => panic!("{path}"),
    }
}

fn without(v: &Value, path: &str, feature: &str) -> String {
    let mut all = at(v, path).as_array().unwrap().clone();
    all.retain(|f| f.as_str() != Some(feature));
    Value::Arr(all).compact()
}

/// `deb` with 4096-byte sectors and a `/boot` of 400 MiB.
fn deb_4k() -> Facts {
    let mut f = deb();
    let parts = [
        "*1 256 102400 83",
        "2 102656 499968 82",
        "3 602624 3443968 83",
    ];
    here(&mut f.fdisk)[0] = Disk {
        sector_size: Some(4096),
        ..disk(
            "/dev/vda",
            17_179_869_184,
            TableKind::Dos,
            "6fbfc5db",
            &parts,
        )
    };
    for r in here(&mut f.mountlist)
        .iter_mut()
        .filter(|r| r.mount == "/boot")
    {
        r.size = RowSize::Kib(409_600);
    }
    here(&mut f.partitions)[1].1 = 409_600;
    here(&mut f.df).retain(|d| d.target != "/boot");
    here(&mut f.df_inodes)[1].all = 102_400;
    f
}

/// Without an answer or an edit: a sound Debian 12 on a 4Kn disk.
/// `mke2fs: Invalid argument while setting blocksize; too small for device`.
#[test]
fn blocks_are_no_smaller_than_the_disks_sectors() {
    let v = made(&deb_4k(), &[]);
    let block = at(&v, &format!("{P}/0/content/block_size")).as_u64();
    assert_eq!(block, Some(4096));
}

/// `tune2fs: reserved blocks count is too big`: it takes half at the most.
#[test]
fn a_damaged_df_gives_no_reserve_that_tune2fs_refuses() {
    let mut f = deb();
    // 804940 in the backup.
    here(&mut f.df)[1].available = 4_940;
    let v = made(&f, &[]);
    let c = at(&v, &format!("{P}/0/content"));
    let most = c.get_u64("blocks").unwrap() / 2;
    assert!(c.get_u64("reserved_blocks").is_none_or(|r| r <= most));
}

/// `mke2fs: reserved online resize blocks not supported on non-sparse
/// filesystem`.
#[test]
fn a_damaged_mke2fs_conf_gives_no_list_that_mke2fs_refuses() {
    let mut f = deb();
    let base = here(&mut f.mke2fs)
        .defaults
        .get_mut("base_features")
        .unwrap();
    *base = base.replace("sparse_super", "sparse_supes");
    let v = made(&f, &[]);
    let list = at(&v, &format!("{P}/0/content/features")).compact();
    assert!(list.contains("sparse_super") || !list.contains("resize_inode"));
}

/// What `--set` may not say: exit 2.
#[test]
fn answers_that_cannot_be() {
    let guid = "48334649-cf12-462e-ac15-000000000001";
    let same = [format!("vda1.uuid={guid}"), format!("vda2.uuid={guid}")];
    let nil = "vda2.type=00000000-0000-0000-0000-000000000000";
    let cases: [(&str, Facts, Vec<&str>); 5] = [
        // The kernel takes an entry of this type for an empty one.
        ("a nil type", ubuefi(), vec![nil]),
        (
            "one GUID on two partitions",
            ubuefi(),
            vec![&same[0], &same[1]],
        ),
        // 1.8 GiB of files, and more reserved than tune2fs takes.
        (
            "less than df has in use",
            deb(),
            vec!["vda3.sectors=2097152"],
        ),
        // `load` then runs update-initramfs, which Rocky hasn't.
        (
            "not installed",
            rlvm(),
            vec!["boot.generator=initramfs-tools"],
        ),
        // Debian 12's core.img is 53 sectors.
        ("no room for GRUB's core", rlvm(), vec!["vda1.sectors=1"]),
    ];
    let taken = cases
        .iter()
        // One that isn't in the form is refused before the media are read.
        .filter(|(_, f, set)| Answers::parse(set).is_ok_and(|a| make::make(f, &a).is_ok()));
    let taken: Vec<_> = taken.map(|c| c.0).collect();
    assert_eq!(taken, [""; 0]);
}

/// Number of the check, a good layout, and the edits.
type Case<'a> = (u32, &'a Value, &'a [(&'a str, &'a str)]);

/// An edited file that `--check` calls good.
#[test]
fn edits_that_cannot_be() {
    let (d, u, r) = (made(&deb(), &[]), made(&ubuefi(), &[]), made(&rlvm(), &[]));
    let sparse = without(&d, &format!("{P}/0/content/features"), "sparse_super");
    let finobt = without(&r, &format!("{P}/1/content/features"), "finobt");
    let halves = "[\"pv0\", 0, \"pv0\", 205]";
    let exported = "[\"RESIZEABLE\", \"READ\", \"WRITE\", \"EXPORTED\"]";
    let not_a_loader = "\"\\\\EFI\\\\ubuntu\\\\grub.cfg\"";
    let cases: [Case<'_>; 17] = [
        (6, &u, &[("{P}/1/type", NIL)]),
        (
            7,
            &d,
            &[
                ("{P}/2/content/uuid", NIL),
                (
                    "/storage/fstab/0/spec",
                    "\"UUID=00000000-0000-0000-0000-000000000000\"",
                ),
            ],
        ),
        // Each of these made the tool fail, after sfdisk.
        (8, &d, &[("{P}/0/content/reserved_blocks", "130000")]),
        (8, &d, &[("{P}/0/content/features", &sparse)]),
        (8, &r, &[("{P}/1/content/features", &finobt)]),
        (8, &u, &[("{P}/0/content/fat_bits", "12")]),
        (8, &u, &[("{P}/0/content/fat_bits", "16")]),
        (8, &d, &[("{P}/1/sectors", "8")]),
        (8, &d, &[("{P}/1/content/page_size", "12345")]),
        (9, &u, &[("{P}/0/content/label", "\"a.b/c\"")]),
        // LVM's own reader wants stripe_size; `lvm.rs` knows these flags.
        (
            10,
            &r,
            &[
                ("{G}/logical_volumes/0/segments/0/stripe_count", "2"),
                ("{G}/logical_volumes/0/segments/0/stripes", halves),
            ],
        ),
        (10, &r, &[("{G}/status", exported)]),
        (10, &r, &[("{G}/status", "[\"x\"]")]),
        (10, &r, &[("{G}/logical_volumes/1/status", "[\"READ\"]")]),
        (13, &u, &[("/boot/efi/entries/0/file", not_a_loader)]),
        (14, &r, &[("{P}/0/sectors", "1")]),
        (
            15,
            &r,
            &[("/boot/initramfs/generator", "\"initramfs-tools\"")],
        ),
    ];
    let mut passed = Vec::new();
    for (check, good, edits) in cases {
        let mut v = good.clone();
        for (path, to) in edits {
            put(&mut v, path, to);
        }
        if structure(&v).is_empty() {
            passed.push(format!("check {check}: {} = {}", edits[0].0, edits[0].1));
        }
    }
    assert!(passed.is_empty(), "{passed:#?}");
}

/// sfdisk numbers logical partitions without gaps: this one becomes vda5, and
/// mkfs finds no vda6.
#[test]
fn logical_partitions_have_no_gap_in_their_numbers() {
    let mut v = made(&deb(), &[]);
    let extended = r#"{"name": "vda4", "number": 4, "start_lba": 6000640, "sectors": 27553792,
        "type": "0x05", "bootable": false, "content": null}"#;
    let mut root = at(&v, &format!("{P}/2")).clone();
    root.put("name", "vda6");
    root.put("number", 6u64);
    root.put("start_lba", 6_002_688u64);
    root.put("sectors", 27_551_744u64);
    put(&mut v, "{P}/2", extended);
    let steps = ["storage", "disks", "0", "partitions"];
    v.at_mut(&steps).unwrap().as_array_mut().unwrap().push(root);
    put(&mut v, "/storage/fstab/0/resolves_to", "\"vda6\"");
    let faults = structure(&v);
    assert!(
        faults.iter().any(|f| f.path.contains("/partitions/3")),
        "{faults:?}"
    );
}

/// A number past f64 is refused when the file is read; one that isn't is an edit.
#[test]
fn an_infinite_number_is_never_accepted() {
    let f = ubuefi();
    let file = made(&f, &[]);
    let j = accept::judge(&file, &f).unwrap();
    let mut file = accept::accept(&file, &j, "x");
    put(&mut file, "/storage/disks/0/serial", "1234567890");
    let j = accept::judge(&file, &f).unwrap();
    assert!(!j.accepted && j.edits.len() == 1);
    let text = file.compact().replace(":1234567890", ":1e999");
    assert!(text.contains(":1e999"));
    let why = json::parse(&text).unwrap_err();
    assert_eq!(why.message, "number out of range");
}
