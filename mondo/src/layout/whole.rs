//! From the fixtures to the finished layout: both halves together.

use super::gather::{Backup, fixture};
use super::testing::*;
use super::{Facts, Small, accept, facts, logfile, make};
use crate::json::{self, Value};
use std::collections::BTreeMap;

fn read(name: &str) -> Facts {
    facts::read(&fixture::load(name))
}

/// V as it was, but for what differs from backup to backup or from version
/// to version without a meaning.
fn plain(v: &Value) -> Value {
    let mut v = v.clone();
    set(&mut v, "/mondo/backup", Value::Null);
    set(&mut v, "/mondo/version", Value::Null);
    v
}

fn golden(name: &str) -> Value {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/layout");
    let text = std::fs::read_to_string(format!("{dir}/{name}.json")).unwrap();
    json::parse(&text).unwrap()
}

/// The layouts of the three machines, accepted, to the byte: what bko-holt
/// loads.  A change to one is a change to what is restored: by hand, with its
/// reason.
#[test]
fn the_real_backups_give_the_golden_layouts() {
    for name in fixture::ALL {
        let facts = read(name);
        let file = made(&facts, &[]);
        let judged = accept::judge(&file, &facts).unwrap();
        let mut got = accept::accept(&file, &judged, "2026-12-22T12:30:00Z");
        let want = golden(name);
        set(
            &mut got,
            "/mondo/version",
            at(&want, "/mondo/version").clone(),
        );
        for e in accept::compare(&got, &want) {
            eprintln!("{name} {}: golden {:?}, now {:?}", e.path, e.made, e.file);
        }
        assert_eq!(got.pretty().trim_end(), want.pretty().trim_end(), "{name}");
    }
}

/// `testing`'s facts, which the other tests change, are the real ones.
#[test]
fn the_facts_by_hand_are_those_of_the_backups() {
    for (name, by_hand) in [("deb", deb()), ("ubuefi", ubuefi()), ("rlvm", rlvm())] {
        let mut v = plain(&made(&read(name), &[]));
        let w = plain(&made(&by_hand, &[]));
        if name == "ubuefi" {
            // Written there without two of its options.
            let options = "/storage/mounts/1/options";
            set(&mut v, options, at(&w, options).clone());
        }
        assert_eq!(accept::compare(&v, &w), [], "{name}");
        assert_eq!(v.get("mondo"), w.get("mondo"), "{name}");
    }
}

/// What `sfdisk -d`, `blkid`, `dumpe2fs`, `xfs_info` and `lvs` said on the
/// machines themselves before the backup.
#[test]
fn the_layouts_are_the_machines() {
    let u = golden("ubuefi");
    let disk = at(&u, "/storage/disks/0");
    let id = "48334649-cf12-462e-ac15-9e95ec9245a6";
    assert_eq!(disk.str_at(&["partition_table", "disk_guid"]), Some(id));
    let row = |v: &Value, i: usize| {
        let p = at(v, &format!("/storage/disks/0/partitions/{i}")).clone();
        let n = |k| p.get_u64(k).unwrap();
        (
            n("start_lba"),
            n("sectors"),
            p.get_str("type").unwrap().to_string(),
        )
    };
    let esp = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b".to_string();
    assert_eq!(row(&u, 0), (2048, 1_562_624, esp));
    let linux = "0fc63daf-8483-4772-8e79-3d69d8477de4".to_string();
    assert_eq!(row(&u, 1), (1_564_672, 31_987_712, linux));
    let root = at(&u, "/storage/disks/0/partitions/1/content");
    let features = "has_journal ext_attr resize_inode dir_index filetype extent 64bit flex_bg \
                    sparse_super large_file huge_file dir_nlink extra_isize metadata_csum";
    let got = root.arr_at(&["features"]).iter().filter_map(Value::as_str);
    assert_eq!(got.collect::<Vec<_>>().join(" "), features);
    for (key, n) in [
        ("inodes", 999_744),
        ("blocks", 3_998_464),
        ("reserved_blocks", 199_923),
        ("block_size", 4096),
        ("inode_size", 256),
    ] {
        assert_eq!(root.get_u64(key), Some(n), "{key}");
    }

    let r = golden("rlvm");
    let id = "38593463-1ce1-4f69-b7fd-dc78158014ff";
    let table = at(&r, "/storage/disks/0/partition_table");
    assert_eq!(table.get_str("disk_guid"), Some(id));
    let bios = "21686148-6449-6e6f-744e-656564454649".to_string();
    assert_eq!(row(&r, 0), (2048, 2048, bios));
    let boot = "bc13c2ff-59e6-4262-a352-b275fd6f7172".to_string();
    assert_eq!(row(&r, 1), (4096, 2_097_152, boot));
    let lvm = "e6d6d379-f507-44c2-a23c-238f2a3df928".to_string();
    assert_eq!(row(&r, 2), (2_101_248, 31_451_136, lvm));
    let group = at(&r, "/storage/lvm/volume_groups/0").compact();
    for id in [
        "Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9",
        "c5h20L-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q",
        "Kz85h6-WNR2-UxAH-wJaT-jzpA-43Kh-iCVpV8",
    ] {
        assert!(group.contains(id), "{id}");
    }
    let xfs = "crc=1 finobt=1 sparse=1 rmapbt=1 reflink=1 bigtime=1 inobtcount=1 nrext64=1";
    for (path, blocks) in [
        ("/storage/disks/0/partitions/1/content", 262_144),
        ("/storage/dm_devices/0/content", 3_511_296),
    ] {
        let c = at(&r, path);
        assert_eq!(c.get_u64("blocks"), Some(blocks));
        let has = c.get("features").unwrap().compact();
        for f in xfs.split(' ') {
            let name = f.split('=').next().unwrap();
            assert!(has.contains(&format!("\"{name}\"")), "{name}: {has}");
        }
    }
}

/// Each value has the form `bko-holt dump` gives it: `load` reads no other.
/// The dumps are of the same three guests, on another day.
#[test]
fn the_layouts_have_the_form_of_a_dump() {
    fn kind(v: &Value) -> &'static str {
        match v {
            Value::Null => "null",
            Value::Bool(_) => "bool",
            Value::Str(_) => "string",
            Value::Arr(_) => "list",
            Value::Obj(_) => "object",
            _ => "number",
        }
    }
    fn same_entry(a: &Value, b: &Value) -> bool {
        ["name", "path", "file", "target"]
            .iter()
            .any(|k| a.get_str(k).is_some() && a.get_str(k) == b.get_str(k))
    }
    fn walk(at: &str, ours: &Value, dump: &Value, odd: &mut Vec<String>) {
        match (ours, dump) {
            (Value::Null, _) | (_, Value::Null) => {}
            (Value::Obj(o), Value::Obj(_)) => {
                for (k, v) in o {
                    let path = format!("{at}/{k}");
                    match dump.get(k) {
                        Some(d) => walk(&path, v, d, odd),
                        None => odd.push(path),
                    }
                }
            }
            (Value::Arr(o), Value::Arr(d)) => {
                for (i, v) in o.iter().enumerate() {
                    let named = d.iter().find(|d| same_entry(v, d));
                    if let Some(d) = named.or(d.get(i)) {
                        walk(at, v, d, odd);
                    }
                }
            }
            (o, d) if kind(o) == kind(d) => {}
            (o, d) => odd.push(format!("{at}: {}, not {}", kind(o), kind(d))),
        }
    }
    // Newer than those dumps, or left out by a dump where it means nothing.
    let known = [
        "/boot/cmdline/storage/resume_offset",
        "/os/machine",
        "/storage/disks/boot_code",
        "/storage/disks/partitions/bootable",
    ];
    for (name, guest) in [
        ("deb", "debian12"),
        ("ubuefi", "ubuntu24-uefi"),
        ("rlvm", "rocky10-lvm"),
    ] {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../holt/tests/corpus");
        let text = std::fs::read_to_string(format!("{corpus}/{guest}/src.json")).unwrap();
        let mut ours = golden(name);
        set(&mut ours, "/mondo", Value::Null);
        let mut odd = Vec::new();
        walk("", &ours, &json::parse(&text).unwrap(), &mut odd);
        odd.retain(|o| o != "/mondo" && !known.contains(&&o[..]));
        assert_eq!(odd, [""; 0], "{name}");
    }
}

/// Without a log, and without it being understood, the layout has the same
/// partitions, as guesses.
#[test]
fn without_the_log_the_places_are_guessed_right() {
    for name in fixture::ALL {
        let mut b = fixture::load(name);
        b.log = logfile::Log::default();
        let v = made(&facts::read(&b), &[]);
        assert!(open(&v).contains(&"starts"), "{name}: {:?}", open(&v));
        let want = golden(name);
        let path = "/storage/disks/0/partitions";
        let places = |v: &Value| -> Vec<(u64, String)> {
            let all = at(v, path).as_array().unwrap().iter();
            all.map(|p| {
                (
                    p.get_u64("start_lba").unwrap(),
                    p.get_str("type").unwrap().into(),
                )
            })
            .collect()
        };
        let mut want = places(&want);
        if name == "rlvm" {
            // Anaconda gave /boot a type of its own.  Nothing but the log
            // has that, and nothing looks for it: `types` tells of it.
            want[1].1 = "0fc63daf-8483-4772-8e79-3d69d8477de4".into();
        }
        assert_eq!(places(&v), want, "{name}");
    }
}

/// Everything a layout is made from, each with a way to put it back changed.
fn sources(b: &Backup) -> Vec<(String, Vec<u8>)> {
    let small = |m: &BTreeMap<String, Small>, of: &str| -> Vec<(String, Vec<u8>)> {
        let bytes = m.iter().filter_map(|(n, s)| match s {
            Small::Bytes(b) => Some((format!("{of} {n}"), b.clone())),
            _ => None,
        });
        bytes.collect()
    };
    let mut all = small(&b.records, "record");
    all.extend(small(&b.files, "file"));
    all
}

fn changed(b: &Backup, source: &str, data: Vec<u8>) -> Facts {
    let mut b = b.clone();
    let (of, name) = source.split_once(' ').unwrap();
    match of {
        "record" => b.records.insert(name.into(), Small::Bytes(data)),
        "file" => b.files.insert(name.into(), Small::Bytes(data)),
        _ => {
            b.log = logfile::read(&mut data.as_slice()).unwrap_or_default();
            None
        }
    };
    facts::read(&b)
}

/// What only one source has, so that nobody can see it is wrong: neither a
/// refusal nor an open point nor a note comes of damage to it.  All that
/// decides what is erased, or whether it starts, isn't here, but for a line
/// of fstab: see `mounted`.
const ONE_SOURCE: [&str; 17] = [
    "/boot/grub/default_grub/",
    "/boot/grub/grub_cfg/lang",
    "/boot/initramfs/resume",
    "/host/hostname",
    "/os/version_",
    "/storage/disks/0/partition_table/disk_guid",
    "/storage/fstab/",
    "/storage/mounts/",
    "/storage/swaps/",
    "/content/free_blocks",
    "/content/reserved_blocks",
    "/creation_host",
    "/creation_time",
    "/id",
    "/max_",
    "/metadata_copies",
    "/device_hint",
];

/// What is mounted where, in no order.
fn mounted(v: &Value) -> Vec<String> {
    let lines = v.arr_at(&["storage", "fstab"]).iter();
    let ours = lines.filter(|l| l.get_str("resolves_to").is_some());
    let get = |l: &Value, k| l.get_str(k).unwrap_or("").to_string();
    let mut all: Vec<String> = ours
        .map(|l| {
            format!(
                "{} {} {}",
                get(l, "resolves_to"),
                get(l, "file"),
                get(l, "type")
            )
        })
        .collect();
    all.sort();
    all.dedup();
    all
}

/// Every STEP-th way to damage each source of NAME's layout: it is refused,
/// or the layout is the same, or the user is told of something, or the value
/// is one of `ONE_SOURCE`.
fn damage(name: &str, step: usize) {
    let mut wrong: BTreeMap<String, usize> = BTreeMap::new();
    let b = fixture::load(name);
    let good = plain(&made(&facts::read(&b), &[]));
    let mut all = sources(&b);
    all.push(("log -".into(), fixture::log(name)));
    let mut n = 0;
    for (source, data) in all {
        fixture::damaged(&data, |bad| {
            n += 1;
            if n % step != 0 {
                return;
            }
            let mut say = |text: String| *wrong.entry(text).or_default() += 1;
            match make::make(&changed(&b, &source, bad), &answers(&[])) {
                Err(stop) if [make::USAGE, "self_check"].contains(&stop.why.code) => {
                    say(format!("{source}: {}: {:?}", stop.why.text, stop.faults));
                }
                Err(_) => {}
                Ok(v) => {
                    let v = plain(&v);
                    let same = |k| at(&v, k).compact() == at(&good, k).compact();
                    if !same("/mondo/open") || !same("/mondo/notes") {
                        return;
                    }
                    if mounted(&v) != mounted(&good) {
                        say(format!("{source}: {:?}", mounted(&v)));
                    }
                    for e in accept::compare(&v, &good) {
                        if !ONE_SOURCE.iter().any(|p| e.path.contains(p)) {
                            say(format!("{source}: {}", e.path));
                        }
                    }
                }
            }
        });
    }
    assert!(n > 1000);
    assert!(wrong.is_empty(), "{name}: {wrong:#?}");
}

#[test]
fn damage_to_deb_does_not_pass_in_silence() {
    damage("deb", 11);
}

#[test]
fn damage_to_ubuefi_does_not_pass_in_silence() {
    damage("ubuefi", 11);
}

#[test]
fn damage_to_rlvm_does_not_pass_in_silence() {
    damage("rlvm", 11);
}

#[test]
#[ignore = "takes minutes: every way, not one of eleven"]
fn no_damage_at_all_passes_in_silence() {
    for name in fixture::ALL {
        damage(name, 1);
    }
}
