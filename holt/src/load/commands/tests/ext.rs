//! Tests of commands/ext.rs.

use super::{built_from, text};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::ext::{
    ext_bigalloc_problem, ext_cluster_ratio, ext_orphan_blocks, ext_size_problem, mke2fs,
    new_ext_orphan_blocks, resize_for,
};
use crate::load::commands::names::{num, s};
use crate::load::layout::sample;

/// -E resize= gives the source's reserved GDT blocks to the block: each
/// (block size, blocks, blocks a group, 64bit, reserved) here was made
/// by mke2fs 1.47.2 with this resize= and read back (cinqcent,
/// 2026-11-17).  With 1 KiB blocks the old + first data block asked for
/// one more (`BackShot2`'s fail-004: 127 made 128).
#[test]
fn mke2fs_resize_reserves_the_sources_gdt_blocks() {
    let cases: [(u64, u64, u64, bool, u64, u64); 7] = [
        (1024, 1_048_576, 8192, true, 127, 17_694_720),
        (1024, 1_048_576, 8192, false, 127, 34_340_864),
        (1024, 1_048_577, 8192, true, 100, 14_286_848),
        (1024, 1_056_769, 8192, false, 37, 11_010_048),
        (1024, 8193, 8192, false, 3, 1_048_576),
        (4096, 3_538_432, 32768, true, 261, 551_550_976),
        (2048, 500_001, 16384, true, 50, 26_738_688),
    ];
    for (bs, n, bpg, b64, r, want) in cases {
        let (feats, desc) = if b64 {
            (r#""resize_inode", "64bit""#, r#", "descriptor_size": 64"#)
        } else {
            (r#""resize_inode""#, "")
        };
        let c = crate::json::parse(&format!(
            r#"{{"type": "ext4", "block_size": {bs}, "blocks": {n}, "blocks_per_group": {bpg}, "reserved_gdt_blocks": {r}, "features": [{feats}]{desc}}}"#
        ))
        .unwrap();
        assert_eq!(resize_for(&c), Some(want), "{bs} {n} {bpg} {b64} {r}");
        assert!(
            mke2fs("/dev/x", &c)
                .iter()
                .any(|a| a.ends_with(&format!("resize={want}")))
        );
    }
    // None reserved, or no resize_inode: no resize= (mke2fs would take
    // the one as no request, or refuse it).
    let none = crate::json::parse(r#"{"block_size": 4096, "blocks": 32768, "blocks_per_group": 32768, "reserved_gdt_blocks": 0, "features": ["resize_inode"]}"#).unwrap();
    assert_eq!(resize_for(&none), None);
    let off = crate::json::parse(r#"{"block_size": 4096, "blocks": 32768, "blocks_per_group": 32768, "reserved_gdt_blocks": 7, "features": []}"#).unwrap();
    assert_eq!(resize_for(&off), None);
    // ext-audit 011: a crafted dump's blocks near 2^64: no resize= past
    // 2^64 blocks, and the size argument not wrapped round.
    let huge = crate::json::parse(&format!(
        r#"{{"type": "ext4", "block_size": 4096, "blocks": {}, "blocks_per_group": 32768, "reserved_gdt_blocks": 1024, "features": ["resize_inode"]}}"#,
        u64::MAX
    ))
    .unwrap();
    assert_eq!(resize_for(&huge), None);
    let a = mke2fs("/dev/x", &huge);
    assert!(!a.iter().any(|x| x.contains("resize=")), "{a:?}");
    assert_eq!(a.last().map(String::as_str), Some("73786976294838206460k"));
}

#[test]
fn mke2fs_reads_numbers_the_lenient_way() {
    // A number, decimal text and 0x-hex text all read; a sign after
    // "0x" doesn't (RustAudit1 H7-09: get_u64_lenient's rule).
    for (x, want) in [
        ("31", Some("stride=31")),
        ("\"31\"", Some("stride=31")),
        ("\"0x1f\"", Some("stride=31")),
        ("\"0x+1f\"", None),
        ("\"0X1f\"", None),
    ] {
        let c = crate::json::parse(&format!(r#"{{"type": "ext4", "raid_stride": {x}}}"#)).unwrap();
        let a = mke2fs("/dev/x", &c);
        assert_eq!(
            a.iter().position(|e| e == "-E").map(|i| a[i + 1].as_str()),
            want,
            "{x}: {a:?}"
        );
    }
}

/// cmds-5 and cmds-8: an ext4's uninit_bg (e2fsprogs 1.42's default) is
/// asked of mke2fs, but not beside metadata_csum, where mke2fs leaves it
/// off; and its errors behaviour other than continue (mke2fs's own) is
/// set (-e).  A continue one's words are as before.
#[test]
fn mke2fs_keeps_uninit_bg_and_the_errors_behaviour() {
    let cmd = |c: &str| mke2fs("/dev/x", &crate::json::parse(c).unwrap()).join(" ");
    let old = cmd(
        r#"{"type":"ext4","features":["has_journal","extent","uninit_bg"],"errors_behavior":"remount-ro"}"#,
    );
    assert!(
        old.contains(" -O none,has_journal,extent,uninit_bg "),
        "{old}"
    );
    assert!(old.contains(" -e remount-ro "), "{old}");
    let csum = cmd(
        r#"{"type":"ext4","features":["has_journal","uninit_bg","metadata_csum"],"errors_behavior":"panic"}"#,
    );
    assert!(
        csum.contains(" -O none,has_journal,metadata_csum "),
        "{csum}"
    );
    assert!(csum.contains(" -e panic "), "{csum}");
    for e in ["continue", "unknown"] {
        let plain = cmd(&format!(
            r#"{{"type":"ext4","features":["has_journal"],"errors_behavior":"{e}"}}"#
        ));
        assert_eq!(plain, "mke2fs -F -q -t ext4 -O none,has_journal /dev/x");
    }
}

/// An ext4 with orphan_file, of BS-byte blocks, N of them, and MORE fields.
fn orphan_ext4(bs: u64, n: u64, more: &str) -> Value {
    crate::json::parse(&format!(
        r#"{{"type": "ext4", "block_size": {bs}, "blocks": {n}, "blocks_per_group": {}, "hash_seed": "0b0e2c6e-1111-4222-8333-444455557777", "features": ["has_journal", "orphan_file", "extent"{}]{more}}}"#,
        bs * 8,
        if more.contains("cluster_size") { r#", "bigalloc""# } else { "" },
    ))
    .unwrap()
}

/// The mke2fs of orphan_ext4(BS, N, MORE) asks for WANT blocks of orphan
/// file, and for nothing else but what it always did.
fn asks_for_orphan_blocks(bs: u64, n: u64, more: &str, want: Option<u64>) {
    let c = orphan_ext4(bs, n, more);
    let what = format!("{bs} {n} {more}");
    assert_eq!(ext_orphan_blocks(&c), want, "{what}");
    let a = mke2fs("/dev/x", &c);
    assert!(
        a.iter().any(|x| x.contains(",orphan_file,")),
        "{what}: {a:?}"
    );
    // Without the option, every word is as for the same ext4 without the
    // feature, but for the feature's name.
    let less = c.compact().replace(r#""orphan_file","#, "");
    let less = mke2fs("/dev/x", &crate::json::parse(&less).unwrap()).join(" ");
    let option = want.map_or(String::new(), |w| format!(",orphan_file_size={w}"));
    assert_eq!(
        a.join(" ")
            .replace(",orphan_file,", ",")
            .replace(&option, ""),
        less,
        "{what}"
    );
    assert_eq!(
        a.join(" ").matches("orphan_file_size=").count(),
        usize::from(want.is_some()),
        "{what}"
    );
}

/// The source's own size, whenever the dump has it: whatever the file
/// system's size, and however small, up to what every kernel mounts.
#[test]
fn an_ext4s_orphan_file_is_as_big_as_the_sources() {
    let sizes = [
        1, 131_071, 131_072, 525_311, 525_312, 1_050_623, 1_050_624, 2_097_151, 2_097_152,
        26_214_400,
    ];
    for (bs, most) in [
        (1024, 512),
        (2048, 512),
        (4096, 512),
        (16384, 512),
        (32768, 256),
        (65536, 128),
    ] {
        for n in sizes {
            // 2 is what mke2fs 1.47.4 makes from 2^21 blocks on: kept too.
            for own in [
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
            ] {
                let more = format!(r#", "orphan_file_blocks": {own}"#);
                asks_for_orphan_blocks(bs, n, &more, Some(own.min(most)));
            }
        }
    }
    // bigalloc: the source's too, not rounded up to a cluster.
    for (bs, n, cluster, own, want) in [
        (1024, 525_312, 16384, 32, 32),
        (4096, 1_024_000, 65536, 250, 250),
        (4096, 2_097_152, 65536, 512, 512),
        (4096, 2_097_152, 4_194_304, 1024, 512),
        (65536, 2_097_152, 1_048_576, 512, 128),
    ] {
        let more = format!(r#", "cluster_size": {cluster}, "orphan_file_blocks": {own}"#);
        asks_for_orphan_blocks(bs, n, &more, Some(want));
    }
}

/// Where the dump doesn't say: 512 blocks (8 MiB at most) where mke2fs's own
/// may not mount, and from 2^21 blocks on, where 1.47.4 makes 2.  Between
/// those, and below, mke2fs is asked for nothing, as ever.
#[test]
fn an_orphan_file_of_unknown_size_is_the_usual_one() {
    for (bs, n, more, want) in [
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
        asks_for_orphan_blocks(bs, n, more, want);
    }
    // An mke2fs too old for the feature isn't asked for either.
    for (n, more) in [
        (999_424, ""),
        (2_097_152, ""),
        (2_097_152, r#", "orphan_file_blocks": 512"#),
    ] {
        let c = crate::json::parse(&format!(
            r#"{{"type": "ext4", "block_size": 1024, "blocks": {n}, "features": ["has_journal", "extent"]{more}}}"#
        ))
        .unwrap();
        assert_eq!(
            mke2fs("/dev/x", &c).join(" "),
            format!("mke2fs -F -q -t ext4 -O none,has_journal,extent -b 1024 /dev/x {n}k")
        );
    }
    // --reformat's new ext4, whose blocks mke2fs chooses.
    const GIB: u64 = 1 << 30;
    for (bytes, want) in [
        (8 * GIB - 1, None),
        (8 * GIB, Some(512)),
        (1 << 45, Some(512)),
    ] {
        assert_eq!(new_ext_orphan_blocks(bytes), want, "{bytes}");
    }
}

/// --fit changes an ext4's number of blocks and never its block size: its
/// orphan file stays as big as the source's, as resize2fs leaves it.  Where
/// the dump doesn't say how big that is, the new number of blocks counts.
#[test]
fn a_fitted_ext4_keeps_the_sources_orphan_file() {
    use crate::load::fit::{Target, fit};
    const MIB: u64 = 1 << 20;
    // An ext4 of 4096-byte blocks and MIB_WAS MiB, on a disk of its own, onto
    // one so much bigger or smaller that it gets MIB_NOW: its mke2fs's words.
    let words = |was: u64, now: u64, own: Option<u64>| {
        let blocks = was * MIB / 4096;
        let groups = blocks.div_ceil(32768);
        let own = own.map_or(String::new(), |n| format!(r#", "orphan_file_blocks": {n}"#));
        let c = format!(
            r#"{{"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455556666", "label": null, "block_size": 4096, "blocks": {blocks}, "size_bytes": {}, "free_blocks": {}, "blocks_per_group": 32768, "first_data_block": 0, "inode_size": 256, "inodes_per_group": 8192, "inodes": {}, "free_inodes": {}, "features": ["extent", "64bit", "orphan_file", "sparse_super"]{own}}}"#,
            was * MIB,
            blocks - 1000,
            groups * 8192,
            groups * 8192 - 100
        );
        let (start, size) = (2048, was * 2048);
        let disk = |mib: u64| (start + mib * 2048 + 34) * 512;
        let v = crate::json::parse(&format!(
            r#"{{"format": "bko-holt", "schema": 1, "storage": {{"disks": [{{"name": "vda", "size_bytes": {}, "logical_sector_size": 512, "partition_table": {{"type": "gpt", "uuid": "aa000000-0000-4000-8000-000000000001", "first_usable_lba": 34, "last_usable_lba": {}, "entry_count": 128}}, "partitions": [{{"name": "vda1", "number": 1, "start_lba": {start}, "end_lba": {}, "sectors": {size}, "start_bytes": {}, "size_bytes": {}, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "uuid": "aa000000-0000-4000-8000-000000000002", "partlabel": "", "attributes": "0x0000000000000000", "content": {c}}}]}}]}}}}"#,
            disk(was),
            start + size,
            start + size - 1,
            start * 512,
            size * 512,
        ))
        .unwrap();
        let to = Target {
            disk: "vda".into(),
            path: "/dev/sdz".into(),
            size_bytes: disk(now),
        };
        let f = fit(&v, &[to], 50);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let v = f.v.unwrap();
        let c = v
            .at(&["storage", "disks", "0", "partitions", "0", "content"])
            .unwrap();
        assert_eq!(num(c, "blocks"), Some(now * MIB / 4096));
        mke2fs("/dev/x", c).join(" ")
    };
    // Shrunk and grown past 8 GiB.
    for (was, now) in [(9216, 7168), (7168, 9216)] {
        for own in [2, 448, 512] {
            let w = words(was, now, Some(own));
            assert!(
                w.contains(&format!(" -E orphan_file_size={own} ")),
                "{was} {now}: {w}"
            );
        }
    }
    let w = words(9216, 7168, None);
    assert!(!w.contains("orphan_file_size"), "{w}");
    let w = words(7168, 9216, None);
    assert!(w.contains(" -E orphan_file_size=512 "), "{w}");
}

/// The plan says so where the orphan file isn't the source's size, or the
/// layout doesn't give that; else it says nothing.
#[test]
fn a_note_says_when_the_orphan_file_isnt_the_sources_size() {
    let notes_of = |bs: u64, n: u64, more: &str| -> Vec<String> {
        let c = orphan_ext4(bs, n, more).compact();
        let json = sample::bios_mbr();
        let at = json.find(r#""content": {"type": "ext4""#).unwrap() + r#""content": "#.len();
        let end = at + json[at..].find('}').unwrap() + 1;
        let b = built_from(&format!("{}{c}{}", &json[..at], &json[end..]), &[]);
        let fmt = text(b.stage(Stage::Format));
        assert_eq!(fmt.matches("orphan_file_size=").count(), 1, "{fmt}");
        b.notes
            .into_iter()
            .filter(|n| n.contains("orphan file"))
            .collect()
    };
    let notes = |more: &str| notes_of(1024, 999_424, more);
    assert_eq!(
        notes(r#", "orphan_file_blocks": 244"#),
        Vec::<String>::new()
    );
    assert_eq!(
        notes(r#", "orphan_file_blocks": 976"#),
        [
            "vda1: its ext4's orphan file (the feature orphan_file) is 976 blocks (976 KiB), more than many kernels mount: it is made 512 blocks (512 KiB), the most that every kernel mounts (none of your files are in it)"
        ]
    );
    assert_eq!(
        notes(""),
        [
            "vda1: the layout doesn't say how big its ext4's orphan file (the feature orphan_file) is: it is made 512 blocks (512 KiB), the most that every kernel mounts (none of your files are in it)"
        ]
    );
    // 8 MiB is less than 512 blocks of 64 KiB.
    assert_eq!(
        notes_of(65536, 4096, r#", "orphan_file_blocks": 512"#),
        [
            "vda1: its ext4's orphan file (the feature orphan_file) is 512 blocks (32 MiB), more than many kernels mount: it is made 128 blocks (8 MiB), the most that every kernel mounts (none of your files are in it)"
        ]
    );
    // An older backup of 2^21 blocks and more: 512 blocks are what every
    // mke2fs but 1.47.4 makes there, so nothing is said.  Nor of a small one
    // that is kept.
    for (bs, more) in [
        (1024, ""),
        (4096, ""),
        (16384, ""),
        (4096, r#", "cluster_size": 65536"#),
    ] {
        assert_eq!(
            notes_of(bs, 2_097_152, more),
            Vec::<String>::new(),
            "{bs}{more}"
        );
    }
    assert_eq!(
        notes_of(4096, 2_097_152, r#", "orphan_file_blocks": 2"#),
        Vec::<String>::new()
    );
    // But 512 blocks of 32 or 64 KiB are more than 8 MiB, so it most likely
    // shrinks; and with a cluster of 1024 blocks mke2fs's own was 1024.
    for (bs, more, made) in [
        (32768, "", "256 blocks (8 MiB)"),
        (65536, "", "128 blocks (8 MiB)"),
        (4096, r#", "cluster_size": 4194304"#, "512 blocks (2 MiB)"),
    ] {
        assert_eq!(
            notes_of(bs, 2_097_152, more),
            [format!(
                "vda1: the layout doesn't say how big its ext4's orphan file (the feature orphan_file) is: it is made {made}, the most that every kernel mounts (none of your files are in it)"
            )],
            "{bs}{more}"
        );
    }
}

/// cmds-3: a bigalloc ext4's mke2fs gets its cluster size (-C), and -g and
/// -E resize= in clusters a group, as mke2fs counts them (a 512 MiB ext4
/// made with -C 16384: 131072 blocks a group, 32768 clusters, 15 reserved
/// GDT blocks, which resize=33554432 gives back).  Without bigalloc the
/// words are as before.
#[test]
fn bigalloc_ext4_is_made_with_its_cluster_size() {
    let c = crate::json::parse(
        r#"{"type": "ext4", "block_size": 4096, "cluster_size": 16384, "blocks": 131072, "blocks_per_group": 131072, "reserved_gdt_blocks": 15, "descriptor_size": 64, "inodes": 32768, "features": ["has_journal", "resize_inode", "extent", "64bit", "flex_bg", "bigalloc"]}"#,
    )
    .unwrap();
    assert_eq!(ext_cluster_ratio(&c), 4);
    assert_eq!(ext_bigalloc_problem(&c), None);
    assert_eq!(resize_for(&c), Some(33_554_432));
    let a = mke2fs("/dev/x", &c).join(" ");
    assert!(a.contains(" -C 16384 "), "{a}");
    assert!(a.contains(" -g 32768 "), "{a}");
    assert!(a.contains("resize=33554432"), "{a}");
    // No bigalloc: no -C, -g in blocks, though a cluster_size is there.
    let plain = crate::json::parse(
        r#"{"type": "ext4", "block_size": 4096, "cluster_size": 16384, "blocks": 131072, "blocks_per_group": 32768, "features": ["extent"]}"#,
    )
    .unwrap();
    assert_eq!(ext_cluster_ratio(&plain), 1);
    let a = mke2fs("/dev/x", &plain).join(" ");
    assert!(!a.contains(" -C "), "{a}");
    assert!(a.contains(" -g 32768 "), "{a}");
    assert_eq!(ext_bigalloc_problem(&plain), None);
    // bigalloc without the cluster size, or with one that isn't whole
    // blocks: refused in the plan, not left to mke2fs after partitioning.
    for bad in [
        r#"{"type": "ext4", "block_size": 4096, "blocks_per_group": 131072, "features": ["bigalloc"]}"#,
        r#"{"type": "ext4", "block_size": 4096, "cluster_size": 2048, "blocks_per_group": 131072, "features": ["bigalloc"]}"#,
        r#"{"type": "ext4", "block_size": 4096, "cluster_size": 16384, "blocks_per_group": 131070, "features": ["bigalloc"]}"#,
    ] {
        let c = crate::json::parse(bad).unwrap();
        assert!(ext_bigalloc_problem(&c).is_some(), "{bad}");
    }
}

/// resize2fs can grow an unmounted ext4 past what mke2fs makes with its
/// features (QA 53): from 10 to 20 TiB it keeps `resize_inode`, its reserved
/// blocks all used, and mke2fs leaves that out past 2^32 - 1 blocks.  Load's
/// failed format's read-back then, with the disk wiped, at the same size as
/// with --fit.  The plan refuses both and says what to do; once that is done
/// (`resize_inode` off) it makes both.
#[test]
fn an_ext4_past_what_mke2fs_makes_is_refused_by_the_plan() {
    use crate::load::fit::{By, Target, fit_each};
    const TIB: u64 = 1 << 40;
    let j = std::fs::read_to_string(format!(
        "{}/tests/corpus/endeavouros/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let fill = |v: &Value, size_bytes: u64| {
        let to = Target {
            disk: "vda".into(),
            path: "/dev/vdb".into(),
            size_bytes,
        };
        let mut f = fit_each(v, &[(to, By::Fill)]);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        (f.v.unwrap(), f.disks.remove(0).notes)
    };
    let refused = |v: &Value| -> Vec<String> {
        let b = built_from(&v.compact(), &[]);
        let p = b.coded_problems();
        p.iter()
            .filter(|p| p.str_field("what") == Some("ext_size"))
            .map(|p| p.text.clone())
            .collect()
    };
    // vda2 on 20 TiB, and its ext4 as resize2fs leaves it there.
    let (mut v, _) = fill(&crate::json::parse(&j).unwrap(), 20 * TIB);
    let vda2 = ["storage", "disks", "0", "partitions", "1"];
    let bytes = num(v.at(&vda2).unwrap(), "size_bytes").unwrap();
    let c = v.at_mut(&vda2).unwrap().get_mut("content").unwrap();
    c.put("blocks", bytes / 4096);
    c.put("size_bytes", bytes);
    c.put("inodes", (bytes / 4096).div_ceil(32768) * 8192);
    c.put("reserved_gdt_blocks", 0_u64);
    let (bigger, notes) = fill(&v, 24 * TIB);
    for (v, size) in [(&v, "20 TiB"), (&bigger, "24 TiB")] {
        let p = refused(v);
        assert!(
            p.len() == 1
                && p[0].starts_with("vda2: ")
                && [size, "(resize_inode)", "tune2fs -O ^resize_inode"]
                    .iter()
                    .all(|w| p[0].contains(w)),
            "{size}: {p:?}"
        );
    }
    assert!(!notes.iter().any(|n| n.contains("the most")), "{notes:?}");

    let c = v.at_mut(&vda2).unwrap().get_mut("content").unwrap();
    let feats: Vec<String> = c
        .get("features")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|f| f.as_str())
        .filter(|f| *f != "resize_inode")
        .map(str::to_string)
        .collect();
    c.put("features", feats);
    let (bigger, notes) = fill(&v, 24 * TIB);
    for v in [&v, &bigger] {
        assert_eq!(refused(v), Vec::<String>::new());
    }
    assert!(!notes.iter().any(|n| n.contains("the most")), "{notes:?}");

    // From 500 to 900 GiB with 1 KiB blocks: too many descriptors for one
    // without `meta_bg`, which tune2fs can't turn on, so it is to be shrunk.
    let says = |ty: &str, (bs, bpg): (u64, u64), blocks: u64, reserved: u64| {
        let first = u64::from(bs == 1024);
        let j = format!(
            r#"{{"type": "{ty}", "block_size": {bs}, "first_data_block": {first}, "blocks": {blocks}, "blocks_per_group": {bpg}, "inodes": {}, "inodes_per_group": 32, "inode_size": 256, "reserved_gdt_blocks": {reserved}, "descriptor_size": 64, "features": ["resize_inode", "extent", "64bit"]}}"#,
            (blocks - first).div_ceil(bpg) * 32
        );
        ext_size_problem(&crate::json::parse(&j).unwrap())
    };
    let kib = (1024, 8192);
    for (ty, reformats) in [("ext4", true), ("ext3", false)] {
        let p = says(ty, kib, 900 << 20, 0).unwrap();
        assert!(
            p.contains("(no meta_bg)")
                && p.contains("unmounted, shrink it to 736 GiB or less (resize2fs), then")
                && p.contains("--reformat") == reformats,
            "{p}"
        );
    }
    assert_eq!(says("ext4", kib, 736 << 20, 256), None);
    assert!(says("ext4", kib, (736 << 20) + 8192 + 1, 256).is_some());
    // Groups that hold no reserved blocks, which it would have when smaller.
    let p = says("ext4", (4096, 1024), 250 << 18, 0).unwrap();
    let both = "e2fsck -f), and shrink it to 192 GiB or less (resize2fs), then";
    assert!(p.contains(both), "{p}");
}

/// A bigalloc ext4 that --fit makes smaller keeps its inodes (QA 53), and
/// mkfs.ext4 -O bigalloc gives it as many a group as mke2fs makes: in fewer
/// groups load's failed, with the disk wiped.  The plan refuses it and says
/// what it takes.  The sizes are mke2fs 1.47.2's own.
#[test]
fn a_bigalloc_ext4_too_small_for_its_inodes_is_refused_by_the_plan() {
    use crate::load::fit::{By, Target, fit_each};
    let src = std::fs::read_to_string(format!(
        "{}/tests/corpus/endeavouros/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    // V with --fit vda=fill on a disk that gives vda2 so many MiB.
    let vda2 = ["storage", "disks", "0", "partitions", "1"];
    let fill = |v: &Value, mib: u64| {
        let to = Target {
            disk: "vda".into(),
            path: "/dev/vdb".into(),
            size_bytes: (2049 + mib + 1) << 20,
        };
        let f = fit_each(v, &[(to, By::Fill)]);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let v = f.v.unwrap();
        assert_eq!(num(v.at(&vda2).unwrap(), "size_bytes"), Some(mib << 20));
        v
    };
    let refused = |v: &Value| -> Vec<String> {
        let b = built_from(&v.compact(), &[]);
        let p = b.coded_problems();
        p.iter()
            .filter(|p| p.str_field("what") == Some("ext_size"))
            .map(|p| p.text.clone())
            .collect()
    };
    // vda2 of 100 GiB, and what mkfs.ext4 -O bigalloc makes there.
    let mut v = fill(&crate::json::parse(&src).unwrap(), 100 << 10);
    let mounts = v.at_mut(&["storage", "mounts"]).unwrap();
    let Value::Arr(mounts) = mounts else {
        unreachable!()
    };
    let root = mounts
        .iter_mut()
        .find(|m| s(m, "device").as_deref() == Some("vda2"));
    root.unwrap().put("size_bytes", 100_u64 << 30);
    let c = v.at_mut(&vda2).unwrap().get_mut("content").unwrap();
    let mut feats = c.get("features").and_then(Value::as_array).unwrap().clone();
    feats.push("bigalloc".into());
    c.put("features", feats);
    for (k, n) in [
        ("cluster_size", 65536_u64),
        ("blocks_per_group", 524_288),
        ("inodes_per_group", 32768),
        ("inodes", 1_638_400),
        ("reserved_gdt_blocks", 127),
    ] {
        c.put(k, n);
    }
    // 50 groups hold them: the last is made from 9 MiB up.
    for mib in [100 << 10, 200 << 10, (98 << 10) + 9] {
        let v = if mib == 100 << 10 {
            v.clone()
        } else {
            fill(&v, mib)
        };
        assert_eq!(refused(&v), Vec::<String>::new(), "{mib} MiB");
    }
    for (mib, size) in [((98 << 10) + 8, "98 GiB"), (58 << 10, "58 GiB")] {
        let p = refused(&fill(&v, mib));
        assert!(
            p.len() == 1
                && p[0].starts_with("vda2: ")
                && ["1638400 inodes", size, "99 GiB or more"]
                    .iter()
                    .all(|w| p[0].contains(w)),
            "{mib} MiB: {p:?}"
        );
    }
}

/// cmds-3: format's read-back holds a bigalloc ext4 to its cluster size.
#[test]
fn readback_holds_an_ext4_to_its_cluster_size() {
    let want = crate::json::parse(
        r#"{"type": "ext4", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "block_size": 4096, "cluster_size": 16384, "features": ["bigalloc"]}"#,
    )
    .unwrap();
    let got = crate::json::parse(
        r#"{"type": "ext4", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "block_size": 4096, "cluster_size": 65536, "features": ["bigalloc"]}"#,
    )
    .unwrap();
    let d = crate::load::readback::differences("/dev/vdb1", &want, &got);
    assert!(
        d.iter()
            .any(|x| x.contains("cluster_size") && x.contains("16384")),
        "{d:?}"
    );
    assert!(crate::load::readback::differences("/dev/vdb1", &want, &want).is_empty());
}

/// cmds-5: an ext4 with `uninit_bg` (e2fsprogs 1.42's default) is made with
/// it; beside `metadata_csum`, which supersedes it, it goes unasked (mke2fs
/// would clear it).  cmds-8: the superblock's errors behaviour goes to -e,
/// but mke2fs's own continue, and one the probe couldn't name, go unsaid.
#[test]
fn ext4_keeps_uninit_bg_and_its_errors_behaviour() {
    let make = |feats: &str, errors: &str| {
        let c = crate::json::parse(&format!(
            r#"{{"type": "ext4", "block_size": 4096, "blocks": 65536, "errors_behavior": "{errors}", "features": [{feats}]}}"#
        ))
        .unwrap();
        mke2fs("/dev/x", &c)
    };
    let opt = |a: &[String], o: &str| a.iter().position(|x| x == o).map(|i| a[i + 1].clone());
    let a = make(r#""has_journal", "extent", "uninit_bg""#, "continue");
    assert_eq!(
        opt(&a, "-O").as_deref(),
        Some("none,has_journal,extent,uninit_bg"),
        "{a:?}"
    );
    assert_eq!(opt(&a, "-e"), None, "{a:?}");
    let a = make(r#""has_journal", "uninit_bg", "metadata_csum""#, "continue");
    assert_eq!(
        opt(&a, "-O").as_deref(),
        Some("none,has_journal,metadata_csum"),
        "{a:?}"
    );
    for e in ["remount-ro", "panic"] {
        let a = make(r#""has_journal""#, e);
        assert_eq!(opt(&a, "-e").as_deref(), Some(e), "{a:?}");
    }
    assert_eq!(opt(&make(r#""has_journal""#, "unknown"), "-e"), None);
}

/// cmds-8's follow-on: an ext whose superblock says panic (kept by format)
/// is mounted for the restore with errors=remount-ro, unless fstab names an
/// errors= of its own; the superblock's own errors behaviour is untouched.
#[test]
fn a_panicking_ext_is_mounted_for_the_restore_with_errors_remount_ro() {
    let boot = |errors: Option<&str>, options: &str| {
        let mut j = sample::bios_mbr();
        if let Some(e) = errors {
            j = j.replacen(
                r#""reserved_blocks": 12211,"#,
                &format!(r#""reserved_blocks": 12211, "errors_behavior": "{e}","#),
                1,
            );
        }
        j = j.replacen(
            r#""file": "/boot", "type": "ext4", "options": "defaults""#,
            &format!(r#""file": "/boot", "type": "ext4", "options": "{options}""#),
            1,
        );
        let b = built_from(&j, &[]);
        let mk = b
            .stage(Stage::Format)
            .iter()
            .find(|c| c.argv.first().map(String::as_str) == Some("mke2fs"))
            .map(|c| c.argv.join(" "))
            .expect("the /boot mke2fs");
        let c = b
            .stage(Stage::Mount)
            .iter()
            .find(|c| {
                c.argv.first().map(String::as_str) == Some("mount")
                    && c.argv.last().map(String::as_str) == Some("/mnt/bko-target/boot")
            })
            .cloned()
            .expect("the /boot mount");
        (c.argv[2..5].join(" "), c.why.unwrap_or_default(), mk)
    };
    let (o, why, mk) = boot(Some("panic"), "defaults");
    assert_eq!(o, "ext4 -o errors=remount-ro");
    assert!(why.contains("panic"), "{why}");
    assert!(mk.contains(" -e panic "), "{mk}");
    assert_eq!(
        boot(Some("panic"), "noatime").0,
        "ext4 -o noatime,errors=remount-ro"
    );
    assert_eq!(
        boot(Some("panic"), "errors=continue").0,
        "ext4 -o errors=continue"
    );
    for e in [None, Some("continue"), Some("remount-ro")] {
        let (o, why, _) = boot(e, "defaults");
        assert_eq!(o, "ext4 -o defaults", "{e:?}");
        assert!(why.is_empty(), "{e:?}: {why}");
    }
}
