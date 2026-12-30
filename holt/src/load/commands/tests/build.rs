//! Tests of `build`.

use super::{built, built_from, built_pairs, corpus_dump};
use crate::json::Value;
use crate::load::codes::ProblemCode;
use crate::load::commands::Built;
use crate::load::layout::sample;

/// The builders' coded problems come back in their places among the
/// rest, which are `other`; their texts are the problems' own.
#[test]
fn coded_problems_keep_their_places() {
    let b = built_from(
        &sample::bios_mbr().replacen(
            r#""content": {"type": "ext4""#,
            r#""content": {"type": "minix""#,
            1,
        ),
        &["--new-uuids"],
    );
    let p = b.coded_problems();
    assert_eq!(p.texts(), b.problems);
    let what: Vec<&str> = p
        .iter()
        .filter(|x| x.code == ProblemCode::Unsupported)
        .filter_map(|x| x.str_field("what"))
        .collect();
    assert_eq!(what, ["--new-uuids", "minix"], "{p:?}");
    assert!(
        p.iter()
            .any(|x| x.text == "vda1: minix isn't a filesystem bko-holt load can make"),
        "{p:?}"
    );
    assert!(
        p.iter()
            .all(|x| x.code == ProblemCode::Unsupported || x.code == ProblemCode::Other),
        "{p:?}"
    );
    let n = b.coded_notes();
    assert_eq!(n.texts(), b.notes);
}

/// --reformat with either fit flag is refused, each text naming its flag
/// (a new type has no figures to resize from).
#[test]
fn reformat_refuses_either_fit() {
    let b = built(&["--reformat", "/=xfs", "--fit", "vda=fill"]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("--reformat and --fit don't go together")),
        "{:?}",
        b.problems
    );
    assert!(
        !b.problems.iter().any(|p| p.contains("--fit-largest")),
        "{:?}",
        b.problems
    );
    let b = built(&["--reformat", "/=xfs", "--fit-largest", "10"]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("--reformat and --fit-largest don't go together")),
        "{:?}",
        b.problems
    );
    let b = built(&["--fit", "vda=fill"]);
    assert!(
        !b.problems.iter().any(|p| p.contains("don't go together")),
        "{:?}",
        b.problems
    );
}

/// Numbers no dump holds, in a damaged or edited layout: a problem that
/// names the place, before anything is written.
#[test]
fn numbers_no_source_has_are_problems() {
    let raid = |n: Value| {
        let mut v = corpus_dump("rocky10-raid5");
        let md = v.at_mut(&["storage", "md_arrays", "1", "md"]).unwrap();
        md.put("raid_disks", n);
        built_pairs(
            &v.compact(),
            &[
                ("vda", "/dev/sdq"),
                ("vdb", "/dev/sdr"),
                ("vdc", "/dev/sds"),
            ],
        )
    };
    let said = |b: &Built, what: &str| b.problems.iter().filter(|p| p.contains(what)).count();
    assert_eq!(said(&raid(Value::from(1920u64)), "raid_disks"), 0);
    for n in [1921, u64::from(u32::MAX), 1 << 62] {
        let b = raid(Value::from(n));
        assert_eq!(
            said(
                &b,
                &format!("the layout gives it {n} devices (raid_disks), more than the 1920")
            ),
            1,
            "{:?}",
            b.problems
        );
        // Numbers may come as strings.
        assert_eq!(said(&raid(Value::from(n.to_string())), "raid_disks"), 1);
    }

    for ty in ["ext2", "ext3", "ext4", "xfs", "nilfs2", "btrfs"] {
        let field = if ty == "btrfs" {
            "sector_size"
        } else {
            "block_size"
        };
        let with = |bs: u64, sectors: u64| {
            let v = crate::json::parse(&format!(
                r#"{{"format": "bko-holt", "schema": 1, "privileged": true, "host": {{"hostname": "t"}},
                     "os": {{"id": "debian", "version_id": "13"}}, "storage": {{"disks": [{{"name": "vda", "kind": "disk",
                       "size_bytes": 1073741824, "logical_sector_size": 512, "partition_table": {{"type": "dos", "disk_signature": "0x00c0ffee"}},
                       "partitions": [{{"name": "vda1", "number": 1, "start_lba": 2048, "sectors": {sectors}, "type": "0x83",
                         "content": {{"type": "{ty}", "uuid": "11111111-2222-4333-8444-555555555555", "{field}": {bs}, "features": []}}}}],
                       "content": null}}]}}}}"#
            ))
            .unwrap();
            built_pairs(&v.compact(), &[("vda", "/dev/sdq")])
        };
        let zero = format!("vda1: the layout gives its {ty} a block size of 0");
        let b = with(0, 2_095_104);
        assert_eq!(said(&b, &zero), 1, "{:?}", b.problems);
        assert_eq!(said(&with(4096, 2_095_104), " of 0"), 0);
        // On a disk of the source's own size, which no fit looks at.
        let b = with(4096, 0);
        assert_eq!(
            said(&b, "vda: the layout gives partition 1 a size of 0"),
            1,
            "{:?}",
            b.problems
        );
    }
}
