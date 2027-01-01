//! Tests of commands/ext.rs: the mke2fs that makes an ext2, ext3 or ext4 as
//! the source's, and what the plan refuses or says of one.

use super::{built_from, changed, corpus_json, json, mount_of, problems_of, set, text};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::ext::{
    ext_bigalloc_problem, ext_cluster_ratio, ext_orphan_blocks, ext_size_problem, mke2fs,
    new_ext_orphan_blocks, resize_for,
};
use crate::load::commands::names::num;
use crate::load::fit::{By, Target, fit, fit_each};
use crate::load::layout::sample;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
const TIB: u64 = 1 << 40;

/// The mke2fs command of an ext4 with FIELDS (JSON) in the dump.
fn mke2fs_of(fields: &str) -> String {
    let ext4 = json(&format!(r#"{{"type": "ext4", {fields}}}"#));
    mke2fs("/dev/x", &ext4).join(" ")
}

/// The whole command, word for word.
#[test]
fn mke2fs_is_told_all_that_the_superblock_says() {
    // autorewritten
    let command = mke2fs_of(
        r#""uuid": "u1", "label": "data", "features": ["extent", "64bit", "flex_bg", "bigalloc", "resize_inode", "orphan_file"],
            "block_size": 4096, "blocks": 1048576, "inode_size": 256, "inodes": 65536, "cluster_size": 65536,
            "blocks_per_group": 524288, "flex_bg_size": 16, "errors_behavior": "remount-ro", "hash_seed": "s1",
            "raid_stride": 128, "raid_stripe_width": 256, "descriptor_size": 64, "reserved_gdt_blocks": 1, "orphan_file_blocks": 32"#,
    );
    assert_eq!(
        command,
        "mke2fs -F -q -t ext4 -O none,extent,64bit,flex_bg,bigalloc,resize_inode,orphan_file -U u1 -L data -b 4096 -I 256 -N 65536 -C 65536 -g 32768 -G 16 -e remount-ro -E hash_seed=s1,stride=128,stripe_width=256,desc_size=64,resize=4194304,orphan_file_size=32 /dev/x 4194304k"
    );
}

/// -E resize= gives the source's reserved GDT blocks to the block: each case
/// was made by mke2fs 1.47.2 with this resize= and read back (cinqcent,
/// 2026-11-17).  With 1 KiB blocks the old + first data block asked for one
/// more (`BackShot2`'s fail-004: 127 made 128).
#[test]
fn mke2fs_resize_reserves_the_sources_gdt_blocks() {
    // autorewritten
    // Block size, blocks, blocks a group, 64bit, reserved GDT blocks; resize=.
    let cases: [(u64, u64, u64, bool, u64, u64); 7] = [
        (1024, 1_048_576, 8192, true, 127, 17_694_720),
        (1024, 1_048_576, 8192, false, 127, 34_340_864),
        (1024, 1_048_577, 8192, true, 100, 14_286_848),
        (1024, 1_056_769, 8192, false, 37, 11_010_048),
        (1024, 8193, 8192, false, 3, 1_048_576),
        (4096, 3_538_432, 32768, true, 261, 551_550_976),
        (2048, 500_001, 16384, true, 50, 26_738_688),
    ];
    for (block_size, blocks, per_group, is_64bit, reserved, want) in cases {
        let features = if is_64bit {
            r#""features": ["resize_inode", "64bit"], "descriptor_size": 64"#
        } else {
            r#""features": ["resize_inode"]"#
        };
        let c = json(&format!(
            r#"{{"type": "ext4", "block_size": {block_size}, "blocks": {blocks}, "blocks_per_group": {per_group}, "reserved_gdt_blocks": {reserved}, {features}}}"#
        ));
        let case = format!("{block_size} {blocks} {per_group} {is_64bit} {reserved}");
        assert_eq!(resize_for(&c), Some(want), "{case}");
        let words = mke2fs("/dev/x", &c);
        let option = format!("resize={want}");
        assert!(
            words.iter().any(|w| w.ends_with(&option)),
            "{case}: {words:?}"
        );
    }
}

/// mke2fs would take the option as no request, or refuse it.
#[test]
fn no_resize_is_asked_for_with_nothing_reserved() {
    for (reserved, features) in [(0, r#"["resize_inode"]"#), (7, "[]")] {
        let c = json(&format!(
            r#"{{"block_size": 4096, "blocks": 32768, "blocks_per_group": 32768, "reserved_gdt_blocks": {reserved}, "features": {features}}}"#
        ));
        assert_eq!(resize_for(&c), None, "{reserved} {features}");
    }
}

/// ext-audit 011: a crafted dump's blocks near 2^64: no resize= past 2^64
/// blocks, and the size argument not wrapped round.
#[test]
fn a_crafted_block_count_does_not_wrap_round() {
    let huge = json(&format!(
        r#"{{"type": "ext4", "block_size": 4096, "blocks": {}, "blocks_per_group": 32768, "reserved_gdt_blocks": 1024, "features": ["resize_inode"]}}"#,
        u64::MAX
    ));
    assert_eq!(resize_for(&huge), None);
    let words = mke2fs("/dev/x", &huge);
    assert_lacks!(words, "resize=");
    assert_eq!(words.last().unwrap(), "73786976294838206460k");
}

/// A number, decimal text and 0x-hex text all read; a sign after "0x"
/// doesn't (`RustAudit1` H7-09: `get_u64_lenient`'s rule).
#[test]
fn mke2fs_reads_numbers_the_lenient_way() {
    // autorewritten
    for (stride, options) in [
        ("31", " -E stride=31"),
        (r#""31""#, " -E stride=31"),
        (r#""0x1f""#, " -E stride=31"),
        (r#""0x+1f""#, ""),
        (r#""0X1f""#, ""),
    ] {
        assert_eq!(
            mke2fs_of(&format!(r#""raid_stride": {stride}"#)),
            format!("mke2fs -F -q -t ext4 -O none,{options} /dev/x"),
            "{stride}"
        );
    }
}

/// cmds-5: e2fsprogs 1.42's default `uninit_bg` is asked of mke2fs, but not
/// beside `metadata_csum`, which supersedes it: mke2fs would clear it.
#[test]
fn mke2fs_is_asked_for_uninit_bg() {
    // autorewritten
    assert_eq!(
        mke2fs_of(
            r#""features": ["has_journal", "extent", "uninit_bg"], "errors_behavior": "continue""#
        ),
        "mke2fs -F -q -t ext4 -O none,has_journal,extent,uninit_bg /dev/x"
    );
    assert_eq!(
        mke2fs_of(
            r#""features": ["has_journal", "uninit_bg", "metadata_csum"], "errors_behavior": "continue""#
        ),
        "mke2fs -F -q -t ext4 -O none,has_journal,metadata_csum /dev/x"
    );
}

/// cmds-8: the superblock's errors behaviour goes to -e; mke2fs's own,
/// continue, and one that the probe couldn't name go unsaid.
#[test]
fn mke2fs_sets_the_errors_behaviour() {
    // autorewritten
    for (errors, option) in [
        ("remount-ro", " -e remount-ro"),
        ("panic", " -e panic"),
        ("continue", ""),
        ("unknown", ""),
    ] {
        let fields = format!(r#""features": ["has_journal"], "errors_behavior": "{errors}""#);
        assert_eq!(
            mke2fs_of(&fields),
            format!("mke2fs -F -q -t ext4 -O none,has_journal{option} /dev/x"),
            "{errors}"
        );
    }
}

#[test]
fn mke2fs_is_told_the_raids_stripes() {
    assert_eq!(
        mke2fs_of(r#""features": ["has_journal"], "raid_stride": 16, "raid_stripe_width": 48"#),
        "mke2fs -F -q -t ext4 -O none,has_journal -E stride=16,stripe_width=48 /dev/x"
    );
}

// The orphan file (the feature orphan_file): many kernels mount none of more
// than 512 blocks or 8 MiB.

/// An ext4 with `orphan_file`, BLOCKS blocks of `BLOCK_SIZE` bytes, and MORE
/// fields.
fn orphan_ext4(block_size: u64, blocks: u64, more: &str) -> Value {
    // autorewritten
    let bigalloc = if more.contains("cluster_size") {
        r#", "bigalloc""#
    } else {
        ""
    };
    json(&format!(
        r#"{{"type": "ext4", "block_size": {block_size}, "blocks": {blocks}, "blocks_per_group": {}, "hash_seed": "0b0e2c6e-1111-4222-8333-444455557777", "features": ["has_journal", "orphan_file", "extent"{bigalloc}]{more}}}"#,
        block_size * 8,
    ))
}

/// The mke2fs of that ext4 asks for WANT blocks of orphan file; for the rest
/// its words are those for the same ext4 without the feature.
#[track_caller]
fn assert_orphan_blocks(block_size: u64, blocks: u64, more: &str, want: Option<u64>) {
    // autorewritten
    let c = orphan_ext4(block_size, blocks, more);
    let case = format!("{block_size} {blocks} {more}");
    assert_eq!(ext_orphan_blocks(&c), want, "{case}");
    let words = mke2fs("/dev/x", &c).join(" ");
    assert_has!(words, ",orphan_file,", "{case}");
    let asked = words.matches("orphan_file_size=").count();
    assert_eq!(asked, usize::from(want.is_some()), "{case}");

    let option = want.map_or(String::new(), |n| format!(",orphan_file_size={n}"));
    let others = words.replace(",orphan_file,", ",").replace(&option, "");
    let without = json(&c.compact().replace(r#""orphan_file","#, ""));
    assert_eq!(others, mke2fs("/dev/x", &without).join(" "), "{case}");
}

/// Whenever the dump has the source's own size: whatever the filesystem's
/// size, and however small, up to what every kernel mounts.
#[test]
fn an_ext4s_orphan_file_is_as_big_as_the_sources() {
    // autorewritten
    let filesystem_blocks = [
        1, 131_071, 131_072, 525_311, 525_312, 1_050_623, 1_050_624, 2_097_151, 2_097_152,
        26_214_400,
    ];
    // 2 is what mke2fs 1.47.4 makes from 2^21 blocks on: kept too.
    let own_blocks = [
        1,
        2,
        32,
        127,
        128,
        129,
        244,
        255,
        256,
        257,
        511,
        512,
        513,
        8192,
        1 << 40,
    ];
    let block_sizes = [
        (1024, 512),
        (2048, 512),
        (4096, 512),
        (16384, 512),
        (32768, 256),
        (65536, 128),
    ];
    for (block_size, most) in block_sizes {
        for blocks in filesystem_blocks {
            for own in own_blocks {
                let more = format!(r#", "orphan_file_blocks": {own}"#);
                assert_orphan_blocks(block_size, blocks, &more, Some(own.min(most)));
            }
        }
    }
}

/// Not rounded up to a cluster.
#[test]
fn a_bigalloc_ext4s_orphan_file_is_as_big_as_the_sources() {
    // autorewritten
    for (block_size, blocks, cluster, own, want) in [
        (1024, 525_312, 16384, 32, 32),
        (4096, 1_024_000, 65536, 250, 250),
        (4096, 2_097_152, 65536, 512, 512),
        (4096, 2_097_152, 4_194_304, 1024, 512),
        (65536, 2_097_152, 1_048_576, 512, 128),
    ] {
        let more = format!(r#", "cluster_size": {cluster}, "orphan_file_blocks": {own}"#);
        assert_orphan_blocks(block_size, blocks, &more, Some(want));
    }
}

/// Where the dump doesn't say: 512 blocks (8 MiB at most) where mke2fs's own
/// may not mount, and from 2^21 blocks on, where 1.47.4 makes 2.  Between
/// those, and below, mke2fs is asked for nothing, as ever.
#[test]
fn an_orphan_file_of_unknown_size_is_the_usual_one() {
    // autorewritten
    for (block_size, blocks, more, want) in [
        // Both sides of each boundary.
        (1024, 131_071, "", None),
        (1024, 525_311, "", None),
        (1024, 525_312, "", Some(512)),
        (1024, 2_097_151, "", Some(512)),
        (1024, 2_097_152, "", Some(512)),
        (2048, 1_050_623, "", None),
        (2048, 1_050_624, "", Some(512)),
        (2048, 2_097_151, "", Some(512)),
        (2048, 2_097_152, "", Some(512)),
        (4096, 131_072, "", None),
        (4096, 2_097_151, "", None),
        (4096, 2_097_152, "", Some(512)),
        (4096, 26_214_400, "", Some(512)),
        (32768, 2_097_151, "", None),
        (32768, 2_097_152, "", Some(256)),
        (65536, 2_097_151, "", None),
        (65536, 2_097_152, "", Some(128)),
        (65536, 1 << 24, "", Some(128)),
        // 0 is no size.
        (1024, 999_424, r#", "orphan_file_blocks": 0"#, Some(512)),
        (4096, 2_097_151, r#", "orphan_file_blocks": 0"#, None),
        // bigalloc: mke2fs's own is rounded up to a cluster.
        (1024, 524_288, r#", "cluster_size": 16384"#, None),
        (1024, 525_312, r#", "cluster_size": 16384"#, Some(512)),
        (4096, 1_024_000, r#", "cluster_size": 2097152"#, None),
        (4096, 1_024_000, r#", "cluster_size": 4194304"#, Some(512)),
        (4096, 2_097_024, r#", "cluster_size": 65536"#, None),
        (4096, 2_097_152, r#", "cluster_size": 65536"#, Some(512)),
        (65536, 1_024_000, r#", "cluster_size": 67108864"#, Some(128)),
    ] {
        assert_orphan_blocks(block_size, blocks, more, want);
    }
}

/// An mke2fs too old for the feature isn't asked for a size either.
#[test]
fn an_ext4_without_the_feature_is_asked_for_no_orphan_file() {
    // autorewritten
    for (blocks, more) in [
        (999_424, ""),
        (2_097_152, ""),
        (2_097_152, r#", "orphan_file_blocks": 512"#),
    ] {
        let fields = format!(
            r#""block_size": 1024, "blocks": {blocks}, "features": ["has_journal", "extent"]{more}"#
        );
        assert_eq!(
            mke2fs_of(&fields),
            format!("mke2fs -F -q -t ext4 -O none,has_journal,extent -b 1024 /dev/x {blocks}k")
        );
    }
}

/// --reformat's, whose blocks mke2fs chooses.
#[test]
fn a_new_ext4_of_8_gib_or_more_is_asked_for_the_usual_orphan_file() {
    for (bytes, want) in [
        (8 * GIB - 1, None),
        (8 * GIB, Some(512)),
        (32 * TIB, Some(512)),
    ] {
        assert_eq!(new_ext_orphan_blocks(bytes), want, "{bytes}");
    }
}

/// A dump of one disk, vda, with one partition: an ext4 of WAS MiB in 4096-byte
/// blocks, whose orphan file is OWN blocks.  Also the size of a disk that
/// gives it so many MiB.
fn one_ext4(was: u64, own: Option<u64>) -> (Value, impl Fn(u64) -> u64) {
    // autorewritten
    let blocks = was * MIB / 4096;
    let inodes = blocks.div_ceil(32768) * 8192;
    let own = own.map_or(String::new(), |n| format!(r#", "orphan_file_blocks": {n}"#));
    let content = format!(
        r#"{{"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455556666", "label": null, "block_size": 4096, "blocks": {blocks}, "size_bytes": {}, "free_blocks": {}, "blocks_per_group": 32768, "first_data_block": 0, "inode_size": 256, "inodes_per_group": 8192, "inodes": {inodes}, "free_inodes": {}, "features": ["extent", "64bit", "orphan_file", "sparse_super"]{own}}}"#,
        was * MIB,
        blocks - 1000,
        inodes - 100
    );
    let (start, sectors) = (2048, was * 2048);
    let disk_of = move |mib: u64| (start + mib * 2048 + 34) * 512;
    let v = json(&format!(
        r#"{{"format": "bko-holt", "schema": 1, "storage": {{"disks": [{{"name": "vda", "size_bytes": {}, "logical_sector_size": 512, "partition_table": {{"type": "gpt", "uuid": "aa000000-0000-4000-8000-000000000001", "first_usable_lba": 34, "last_usable_lba": {}, "entry_count": 128}}, "partitions": [{{"name": "vda1", "number": 1, "start_lba": {start}, "end_lba": {}, "sectors": {sectors}, "start_bytes": {}, "size_bytes": {}, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "uuid": "aa000000-0000-4000-8000-000000000002", "partlabel": "", "attributes": "0x0000000000000000", "content": {content}}}]}}]}}}}"#,
        disk_of(was),
        start + sectors,
        start + sectors - 1,
        start * 512,
        sectors * 512,
    ));
    (v, disk_of)
}

/// --fit changes an ext4's number of blocks and never its block size: its
/// orphan file stays as big as the source's, as resize2fs leaves it.  Where
/// the dump doesn't say how big that is, the new number of blocks counts.
#[test]
fn a_fitted_ext4_keeps_the_sources_orphan_file() {
    // autorewritten
    // From MiB to MiB, shrunk and grown past 8 GiB.
    let (shrunk, grown) = ((9216, 7168), (7168, 9216));
    let fitted = |(was, now): (u64, u64), own: Option<u64>| {
        let (v, disk_of) = one_ext4(was, own);
        let to = Target {
            disk: "vda".into(),
            path: "/dev/sdz".into(),
            size_bytes: disk_of(now),
        };
        let f = fit(&v, &[to], 50);
        assert_empty!(f.problems);
        let v = f.v.unwrap();
        let content = "storage disks 0 partitions 0 content";
        let content = v.at(&content.split(' ').collect::<Vec<_>>()).unwrap();
        assert_eq!(num(content, "blocks"), Some(now * MIB / 4096));
        mke2fs("/dev/x", content).join(" ")
    };
    for sizes in [shrunk, grown] {
        for own in [2, 448, 512] {
            let words = fitted(sizes, Some(own));
            assert_has!(words, format!(" -E orphan_file_size={own} "), "{sizes:?}");
        }
    }
    assert_lacks!(fitted(shrunk, None), "orphan_file_size");
    assert_has!(fitted(grown, None), " -E orphan_file_size=512 ");
}

/// The notes on the orphan file of a plan whose /boot is `orphan_ext4`'s.
fn orphan_notes(block_size: u64, blocks: u64, more: &str) -> Vec<String> {
    let ext4 = orphan_ext4(block_size, blocks, more).compact();
    let boot = "storage.disks.0.partitions.0.content";
    let mut b = built_from(&changed(&sample::bios_mbr(), &[(boot, &ext4)]), &[]);
    let format = text(b.stage(Stage::Format));
    assert_eq!(format.matches("orphan_file_size=").count(), 1, "{format}");
    b.notes.retain(|n| n.contains("orphan file"));
    b.notes
}

#[test]
fn a_smaller_orphan_file_than_the_sources_is_said() {
    // autorewritten
    let kept = orphan_notes(1024, 999_424, r#", "orphan_file_blocks": 244"#);
    assert_empty!(kept);
    assert_eq!(
        orphan_notes(1024, 999_424, r#", "orphan_file_blocks": 976"#),
        [
            "vda1: its ext4's orphan file (the feature orphan_file) is 976 blocks (976 KiB), more than many kernels mount: it is made 512 blocks (512 KiB), the most that every kernel mounts (none of your files are in it)"
        ]
    );
    // 8 MiB is less than 512 blocks of 64 KiB.
    assert_eq!(
        orphan_notes(65536, 4096, r#", "orphan_file_blocks": 512"#),
        [
            "vda1: its ext4's orphan file (the feature orphan_file) is 512 blocks (32 MiB), more than many kernels mount: it is made 128 blocks (8 MiB), the most that every kernel mounts (none of your files are in it)"
        ]
    );
}

#[test]
fn an_orphan_file_of_unknown_size_is_said_where_it_may_differ() {
    // autorewritten
    // From 2^21 blocks on, 512 blocks of 32 or 64 KiB are more than 8 MiB, so
    // it most likely shrinks; and with a cluster of 1024 blocks mke2fs's own
    // was 1024.
    for (block_size, blocks, more, made) in [
        (1024, 999_424, "", "512 blocks (512 KiB)"),
        (32768, 2_097_152, "", "256 blocks (8 MiB)"),
        (65536, 2_097_152, "", "128 blocks (8 MiB)"),
        (
            4096,
            2_097_152,
            r#", "cluster_size": 4194304"#,
            "512 blocks (2 MiB)",
        ),
    ] {
        assert_eq!(
            orphan_notes(block_size, blocks, more),
            [format!(
                "vda1: the layout doesn't say how big its ext4's orphan file (the feature orphan_file) is: it is made {made}, the most that every kernel mounts (none of your files are in it)"
            )],
            "{block_size}{more}"
        );
    }
}

/// An older backup of 2^21 blocks and more: 512 blocks are what every mke2fs
/// but 1.47.4 makes there.  Nor is a small one that is kept.
#[test]
fn an_orphan_file_as_usual_is_not_said() {
    // autorewritten
    for (block_size, more) in [
        (1024, ""),
        (4096, ""),
        (16384, ""),
        (4096, r#", "cluster_size": 65536"#),
        (4096, r#", "orphan_file_blocks": 2"#),
    ] {
        let notes = orphan_notes(block_size, 2_097_152, more);
        assert_empty!(notes, "{block_size}{more}");
    }
}

// bigalloc (cmds-3): blocks are handed out in clusters.

/// mke2fs gets the cluster size (-C), and -g and -E resize= in clusters a
/// group, as it counts them.  A 512 MiB ext4 made with -C 16384 has 131072
/// blocks a group, 32768 clusters, and 15 reserved GDT blocks, which
/// resize=33554432 gives back.
#[test]
fn bigalloc_ext4_is_made_with_its_cluster_size() {
    // autorewritten
    let c = json(
        r#"{"type": "ext4", "block_size": 4096, "cluster_size": 16384, "blocks": 131072, "blocks_per_group": 131072, "reserved_gdt_blocks": 15, "descriptor_size": 64, "inodes": 32768, "features": ["has_journal", "resize_inode", "extent", "64bit", "flex_bg", "bigalloc"]}"#,
    );
    assert_eq!(ext_cluster_ratio(&c), 4);
    assert_eq!(ext_bigalloc_problem(&c), None);
    assert_eq!(resize_for(&c), Some(33_554_432));
    let words = mke2fs("/dev/x", &c).join(" ");
    for want in [" -C 16384 ", " -g 32768 ", "resize=33554432"] {
        assert_has!(words, want);
    }
}

/// Without the feature a `cluster_size` in the dump means nothing.
#[test]
fn an_ext4_without_bigalloc_has_no_clusters() {
    let c = json(
        r#"{"type": "ext4", "block_size": 4096, "cluster_size": 16384, "blocks": 131072, "blocks_per_group": 32768, "features": ["extent"]}"#,
    );
    assert_eq!(ext_cluster_ratio(&c), 1);
    assert_eq!(ext_bigalloc_problem(&c), None);
    let words = mke2fs("/dev/x", &c).join(" ");
    assert_lacks!(words, " -C ");
    assert_has!(words, " -g 32768 ");
}

/// In the plan, not left to mke2fs after partitioning.
#[test]
fn bigalloc_without_a_whole_cluster_size_is_refused() {
    // autorewritten
    for (what, fields) in [
        ("no cluster size", r#""blocks_per_group": 131072"#),
        (
            "less than a block",
            r#""cluster_size": 2048, "blocks_per_group": 131072"#,
        ),
        (
            "a group not whole clusters",
            r#""cluster_size": 16384, "blocks_per_group": 131070"#,
        ),
    ] {
        let c = json(&format!(
            r#"{{"type": "ext4", "block_size": 4096, {fields}, "features": ["bigalloc"]}}"#
        ));
        assert!(ext_bigalloc_problem(&c).is_some(), "{what}");
    }
}

/// Format's read-back holds a bigalloc ext4 to its cluster size.
#[test]
fn readback_holds_an_ext4_to_its_cluster_size() {
    // autorewritten
    let of = |cluster: u64| {
        json(&format!(
            r#"{{"type": "ext4", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "block_size": 4096, "cluster_size": {cluster}, "features": ["bigalloc"]}}"#
        ))
    };
    let differences =
        |got: &Value| crate::load::readback::differences("/dev/vdb1", &of(16384), got);
    assert_empty!(differences(&of(16384)));
    let found = differences(&of(65536));
    assert!(
        found
            .iter()
            .any(|d| d.contains("cluster_size") && d.contains("16384")),
        "{found:?}"
    );
}

// Sizes that mke2fs can't make (QA 53): refused in the plan, or load's failed
// at format, with the disk wiped.

/// endeavouros's root, an ext4.
const VDA2: &str = "storage.disks.0.partitions.1";

/// V fitted to fill a disk of BYTES, and what the fit says.
fn filled(v: &Value, bytes: u64) -> (Value, Vec<String>) {
    let to = Target {
        disk: "vda".into(),
        path: "/dev/vdb".into(),
        size_bytes: bytes,
    };
    let mut f = fit_each(v, &[(to, By::Fill)]);
    assert_empty!(f.problems);
    (f.v.unwrap(), f.disks.remove(0).notes)
}

fn vda2_bytes(v: &Value) -> u64 {
    let vda2: Vec<&str> = VDA2.split('.').collect();
    num(v.at(&vda2).unwrap(), "size_bytes").unwrap()
}

fn set_in_vda2s_ext4(v: &mut Value, field: &str, x: impl Into<Value>) {
    set(v, &format!("{VDA2}.content.{field}"), x);
}

fn vda2s_features(v: &Value) -> Vec<String> {
    let features = format!("{VDA2}.content.features");
    let features = v.at(&features.split('.').collect::<Vec<_>>());
    let features = features.and_then(Value::as_array).unwrap().iter();
    features.map(|f| f.as_str().unwrap().to_string()).collect()
}

/// The plan of V has one problem of size: vda2's, which says all of WORDS.
#[track_caller]
fn assert_vda2_refused(v: &Value, words: &[&str]) {
    let refused = problems_of(&built_from(v, &[]), "ext_size");
    assert_eq!(refused.len(), 1, "{words:?}: {refused:?}");
    assert_starts!(refused, "vda2: ");
    for word in words {
        assert_has!(refused[0], word);
    }
}

/// resize2fs can grow an unmounted ext4 past what mke2fs makes with its
/// features: from 10 to 20 TiB it keeps `resize_inode`, its reserved blocks
/// all used, and mke2fs leaves that out past 2^32 - 1 blocks.  Load's failed
/// at format's read-back then, at the same size as with --fit.  The plan
/// refuses both and says what to do; once that is done (`resize_inode` off)
/// it makes both.
#[test]
fn an_ext4_past_what_mke2fs_makes_is_refused_by_the_plan() {
    // autorewritten
    // vda2 on 20 TiB, and its ext4 as resize2fs leaves it there.
    let (mut v, _) = filled(&json(&corpus_json("endeavouros")), 20 * TIB);
    let bytes = vda2_bytes(&v);
    let blocks = bytes / 4096;
    set_in_vda2s_ext4(&mut v, "blocks", blocks);
    set_in_vda2s_ext4(&mut v, "size_bytes", bytes);
    set_in_vda2s_ext4(&mut v, "inodes", blocks.div_ceil(32768) * 8192);
    set_in_vda2s_ext4(&mut v, "reserved_gdt_blocks", 0_u64);
    let (bigger, notes) = filled(&v, 24 * TIB);
    let what_to_do = "tune2fs -O ^resize_inode";
    assert_vda2_refused(&v, &["20 TiB", "(resize_inode)", what_to_do]);
    assert_vda2_refused(&bigger, &["24 TiB", "(resize_inode)", what_to_do]);
    assert_lacks!(notes, "the most");

    let mut features = vda2s_features(&v);
    features.retain(|f| f != "resize_inode");
    set_in_vda2s_ext4(&mut v, "features", features);
    let (bigger, notes) = filled(&v, 24 * TIB);
    for v in [&v, &bigger] {
        assert_empty!(problems_of(&built_from(v, &[]), "ext_size"));
    }
    assert_lacks!(notes, "the most");
}

/// What the plan says of a TY of BLOCKS blocks, each of so many bytes and so
/// many to a group, with RESERVED GDT blocks.
fn size_problem(
    ty: &str,
    (block_size, per_group): (u64, u64),
    blocks: u64,
    reserved: u64,
) -> Option<String> {
    // autorewritten
    let first = u64::from(block_size == 1024);
    let inodes = (blocks - first).div_ceil(per_group) * 32;
    ext_size_problem(&json(&format!(
        r#"{{"type": "{ty}", "block_size": {block_size}, "first_data_block": {first}, "blocks": {blocks}, "blocks_per_group": {per_group}, "inodes": {inodes}, "inodes_per_group": 32, "inode_size": 256, "reserved_gdt_blocks": {reserved}, "descriptor_size": 64, "features": ["resize_inode", "extent", "64bit"]}}"#
    )))
}

/// 1 KiB blocks, grown from 500 to 900 GiB: too many descriptors for an ext4
/// without `meta_bg`, which tune2fs can't turn on, so it is to be shrunk.
#[test]
fn an_ext_with_too_many_descriptors_is_to_be_shrunk() {
    // autorewritten
    let kib = (1024, 8192);
    let gib = 1 << 20;
    for (ty, reformats) in [("ext4", true), ("ext3", false)] {
        let said = size_problem(ty, kib, 900 * gib, 0).unwrap();
        for want in [
            "(no meta_bg)",
            "unmounted, shrink it to 736 GiB or less (resize2fs), then",
        ] {
            assert_has!(said, want, "{ty}");
        }
        assert_eq!(said.contains("--reformat"), reformats, "{ty}: {said}");
    }
    assert_eq!(size_problem("ext4", kib, 736 * gib, 256), None);
    assert!(size_problem("ext4", kib, 736 * gib + 8192 + 1, 256).is_some());
}

/// Groups that hold no reserved blocks, which it would have when smaller.
#[test]
fn an_ext_with_too_small_groups_is_to_be_shrunk() {
    let said = size_problem("ext4", (4096, 1024), 250 << 18, 0).unwrap();
    assert_has!(
        said,
        "e2fsck -f), and shrink it to 192 GiB or less (resize2fs), then"
    );
}

/// A bigalloc ext4 that --fit makes smaller keeps its inodes, and mkfs.ext4 -O
/// bigalloc gives it as many a group as mke2fs makes: in fewer groups load's
/// failed.  The plan refuses it and says what it takes.  The sizes are mke2fs
/// 1.47.2's own.
#[test]
fn a_bigalloc_ext4_too_small_for_its_inodes_is_refused_by_the_plan() {
    // autorewritten
    let fitted = |v: &Value, mib: u64| {
        let (v, _) = filled(v, (2049 + mib + 1) * MIB);
        assert_eq!(vda2_bytes(&v), mib * MIB);
        v
    };
    let gib = 1024;
    // vda2 of 100 GiB, and what mkfs.ext4 -O bigalloc makes there.
    let mut v = fitted(&json(&corpus_json("endeavouros")), 100 * gib);
    let mounts = v.at_mut(&["storage", "mounts"]).unwrap();
    let mounts = mounts.as_array_mut().unwrap();
    let mut roots = mounts
        .iter_mut()
        .filter(|m| m.get_str("device") == Some("vda2"));
    roots.next().unwrap().put("size_bytes", 100 * GIB);
    let mut features = vda2s_features(&v);
    features.push("bigalloc".into());
    set_in_vda2s_ext4(&mut v, "features", features);
    for (field, n) in [
        ("cluster_size", 65536_u64),
        ("blocks_per_group", 524_288),
        ("inodes_per_group", 32768),
        ("inodes", 1_638_400),
        ("reserved_gdt_blocks", 127),
    ] {
        set_in_vda2s_ext4(&mut v, field, n);
    }

    // 50 groups hold them: the last is made from 9 MiB up.
    let as_it_was = v.clone();
    for v in [as_it_was, fitted(&v, 200 * gib), fitted(&v, 98 * gib + 9)] {
        let refused = problems_of(&built_from(&v, &[]), "ext_size");
        assert_empty!(refused, "{} bytes", vda2_bytes(&v));
    }
    for (mib, size) in [(98 * gib + 8, "98 GiB"), (58 * gib, "58 GiB")] {
        let words = ["1638400 inodes", size, "99 GiB or more"];
        assert_vda2_refused(&fitted(&v, mib), &words);
    }
}

/// cmds-8's follow-on: an ext whose superblock says panic (kept by format) is
/// mounted for the restore with errors=remount-ro, unless fstab names an
/// errors= of its own; the superblock's own errors behaviour is untouched.
#[test]
fn a_panicking_ext_is_mounted_for_the_restore_with_errors_remount_ro() {
    // autorewritten
    let errors_behaviour = "storage.disks.0.partitions.0.content.errors_behavior";
    let boot = |errors: Option<&str>, options: &str| {
        let mut v = json(&sample::bios_mbr());
        if let Some(errors) = errors {
            set(&mut v, errors_behaviour, errors);
        }
        set(&mut v, "storage.fstab.1.options", options);
        built_from(&v, &[])
    };
    for (errors, in_fstab, options) in [
        (Some("panic"), "defaults", "errors=remount-ro"),
        (Some("panic"), "noatime", "noatime,errors=remount-ro"),
        (Some("panic"), "errors=continue", "errors=continue"),
        (None, "defaults", "defaults"),
        (Some("continue"), "defaults", "defaults"),
        (Some("remount-ro"), "defaults", "defaults"),
    ] {
        let b = boot(errors, in_fstab);
        let mount = mount_of(&b, "/boot");
        let words = mount.argv[..5].join(" ");
        let case = format!("{errors:?} {in_fstab}");
        assert_eq!(words, format!("mount -t ext4 -o {options}"), "{case}");
        let why = mount.why.as_deref().unwrap_or_default();
        if options.ends_with("errors=remount-ro") {
            assert_has!(why, "panic", "{case}");
        } else {
            assert_empty!(why, "{case}");
        }
        if errors == Some("panic") {
            let format = text(b.stage(Stage::Format));
            assert_has!(format, " -e panic ", "{case}");
        }
    }
}
