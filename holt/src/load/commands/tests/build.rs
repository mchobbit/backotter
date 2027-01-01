//! Tests of `build`.

use super::{at_mut, built, built_from, built_on, changed, corpus, json};
use crate::json::Value;
use crate::load::codes::ProblemCode;
use crate::load::commands::Built;
use crate::load::layout::sample;

/// The builders' coded problems come back in their places among the
/// rest, which are `other`; their texts are the problems' own.
#[test]
fn coded_problems_keep_their_places() {
    // autorewritten
    let minix = [("storage.disks.0.partitions.0.content.type", r#""minix""#)];
    let b = built_from(&changed(&sample::bios_mbr(), &minix), &["--new-uuids"]);
    let problems = b.coded_problems();
    assert_eq!(problems.texts(), b.problems);
    assert_one_is!(
        b.problems,
        "vda1: minix isn't a filesystem bko-holt load can make"
    );
    let unsupported = problems
        .iter()
        .filter(|p| p.code == ProblemCode::Unsupported);
    let what: Vec<&str> = unsupported.filter_map(|p| p.str_field("what")).collect();
    assert_eq!(what, ["--new-uuids", "minix"], "{problems:?}");
    let codes = [ProblemCode::Unsupported, ProblemCode::Other];
    assert!(
        problems.iter().all(|p| codes.contains(&p.code)),
        "{problems:?}"
    );
    assert_eq!(b.coded_notes().texts(), b.notes);
}

/// Each text names its flag.  (A new type has no figures to resize from.)
#[test]
fn reformat_refuses_either_fit() {
    let b = built(&["--reformat", "/=xfs", "--fit", "vda=fill"]);
    assert_starts!(b.problems, "--reformat and --fit don't go together");
    assert_lacks!(b.problems, "--fit-largest");
    let b = built(&["--reformat", "/=xfs", "--fit-largest", "10"]);
    assert_starts!(b.problems, "--reformat and --fit-largest don't go together");
    let b = built(&["--fit", "vda=fill"]);
    assert_lacks!(b.problems, "don't go together");
}

#[test]
fn only_an_illumos_has_boot_environments_to_leave_out() {
    let refused = "--no-inactive-bes is for an illumos layout's boot environments; this layout isn't illumos'";
    assert_one_is!(built(&["--no-inactive-bes"]).problems, refused);
}

// Numbers no dump holds, in a damaged or edited layout: a problem that names
// the place, before anything is written.

/// How many problems of B say WHAT.
fn said(b: &Built, what: &str) -> usize {
    b.problems.iter().filter(|p| p.contains(what)).count()
}

#[test]
fn an_array_of_more_disks_than_md_takes_is_a_problem() {
    // autorewritten
    let raid = |disks: Value| {
        let mut v = corpus("rocky10-raid5");
        at_mut(&mut v, "storage.md_arrays.1.md").put("raid_disks", disks);
        let on = [
            ("vda", "/dev/sdq"),
            ("vdb", "/dev/sdr"),
            ("vdc", "/dev/sds"),
        ];
        built_on(&v, &on, &[])
    };
    assert_lacks!(raid(1920u64.into()).problems, "raid_disks");
    for n in [1921, u64::from(u32::MAX), 1 << 62] {
        let what = format!("the layout gives it {n} devices (raid_disks), more than the 1920");
        // Numbers may come as strings.
        for disks in [Value::from(n), n.to_string().into()] {
            let b = raid(disks);
            assert_eq!(said(&b, &what), 1, "{:?}", b.problems);
            assert_eq!(said(&b, "raid_disks"), 1, "{:?}", b.problems);
        }
    }
}

/// The plan of a disk with one partition of SECTORS, with a file system TYPE
/// of `BLOCK_SIZE`; the target is of the source's own size, which no fit looks
/// at.
fn one_partition(ty: &str, block_size: u64, sectors: u64) -> Built {
    // autorewritten
    let key = match ty {
        "btrfs" => "sector_size",
        _ => "block_size",
    };
    let v = json(&format!(
        r#"{{"format": "bko-holt", "schema": 1, "privileged": true, "host": {{"hostname": "t"}},
             "os": {{"id": "debian", "version_id": "13"}}, "storage": {{"disks": [{{"name": "vda", "kind": "disk",
               "size_bytes": 1073741824, "logical_sector_size": 512, "partition_table": {{"type": "dos", "disk_signature": "0x00c0ffee"}},
               "partitions": [{{"name": "vda1", "number": 1, "start_lba": 2048, "sectors": {sectors}, "type": "0x83",
                 "content": {{"type": "{ty}", "uuid": "11111111-2222-4333-8444-555555555555", "{key}": {block_size}, "features": []}}}}],
               "content": null}}]}}}}"#
    ));
    built_on(&v, &[("vda", "/dev/sdq")], &[])
}

const FILE_SYSTEMS: [&str; 6] = ["ext2", "ext3", "ext4", "xfs", "nilfs2", "btrfs"];

#[test]
fn a_block_size_of_0_is_a_problem() {
    for ty in FILE_SYSTEMS {
        let b = one_partition(ty, 0, 2_095_104);
        let zero = format!("vda1: the layout gives its {ty} a block size of 0");
        assert_eq!(said(&b, &zero), 1, "{ty}: {:?}", b.problems);
        assert_lacks!(one_partition(ty, 4096, 2_095_104).problems, " of 0", "{ty}");
    }
}

#[test]
fn a_partition_of_size_0_is_a_problem() {
    for ty in FILE_SYSTEMS {
        let b = one_partition(ty, 4096, 0);
        let zero = "vda: the layout gives partition 1 a size of 0";
        assert_eq!(said(&b, zero), 1, "{ty}: {:?}", b.problems);
    }
}

// The corpus: real systems' dumps.

/// GUEST's plan from the corpus, each of its disks onto another of its kind.
fn plan_of(guest: &str) -> Built {
    // autorewritten
    let v = corpus(guest);
    let disks = v.arr_at(&["storage", "disks"]);
    let names: Vec<&str> = disks.iter().filter_map(|d| d.get_str("name")).collect();
    let targets: Vec<String> = names.iter().map(|n| other_disk(n)).collect();
    let pairs: Vec<(&str, &str)> = names
        .iter()
        .copied()
        .zip(targets.iter().map(String::as_str))
        .collect();
    built_on(&v, &pairs, &[])
}

/// vdq for vda, vdr for vdb; nvme8n1 for nvme0n1.
fn other_disk(name: &str) -> String {
    match name.strip_prefix("nvme0") {
        Some(rest) => format!("nvme8{rest}"),
        None => {
            let (class, last) = name.split_at(name.len() - 1);
            format!("{class}{}", char::from(last.as_bytes()[0] + 16))
        }
    }
}

/// But for the keys and kept headers that only its owner can give, and one
/// dump cut short.
#[test]
fn every_system_of_the_corpus_has_a_plan_without_a_problem() {
    // autorewritten
    let no_header = "the LUKS2 header the dump kept: ./luks2-header-";
    let no_key = "its LUKS2 header is kept, so it opens only with a key it already has";
    let refused = |guest: &str| match guest {
        "deepin25" => vec![("nvme0n1p3", no_header), ("nvme0n1p3", no_key)],
        "freebsd15-geli-ufs" => vec![("vtbd0p3", "the source's GELI key slot 1 is in use")],
        "gnomeos51-tpm" => vec![("vda6", no_header), ("vda6", no_key)],
        "tinyhat64" => vec![("Tiny Hat", "the MBR's boot code in the dump isn't")],
        "uc24-fde" => vec![
            ("vda5", no_header),
            ("vda5", no_key),
            ("vda4", no_header),
            ("vda4", no_key),
        ],
        "void-zbm-enc" => vec![("ZFS encryption root zroot", "give its new key")],
        _ => vec![],
    };
    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
    let mut guests = 0;
    for entry in std::fs::read_dir(corpus).unwrap() {
        let entry = entry.unwrap();
        if !entry.path().join("src.json").exists() {
            continue;
        }
        let guest = entry.file_name().into_string().unwrap();
        let problems = plan_of(&guest).problems;
        let refused = refused(&guest);
        assert_eq!(problems.len(), refused.len(), "{guest}: {problems:?}");
        for (problem, (what, why)) in problems.iter().zip(refused) {
            let start = format!("{what}: {why}");
            assert!(problem.starts_with(&start), "{guest}: {problem}");
        }
        guests += 1;
    }
    assert!(guests > 100, "{guests} dumps in {corpus}");
}
