//! Tests of commands/xfs.rs.

use super::{built_from, text};
use crate::load::Stage;
use crate::load::codes::ProblemCode;
use crate::load::commands::Built;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::xfs::{
    XFS_TEST_ENV, XfsMade, mkfs_xfs, xfs_group_past_fs, xfs_log_room, xfs_made, xfs_one_group_left,
};

#[test]
fn mkfs_xfs_keeps_data_and_ag_size() {
    // rocky10-raid5's root: Anaconda's mkfs left it 3 MiB short of its LV.
    let c = crate::json::parse(r#"{"block_size":4096,"blocks":7333888,"ag_blocks":458368,"ag_count":16,"stripe_unit":128,"stripe_width":256}"#).unwrap();
    let a = mkfs_xfs("/dev/x", &c, None).join(" ");
    assert!(
        a.contains("-d size=30039605248,agsize=1877475328,sunit=1024,swidth=2048"),
        "{a}"
    );
    assert!(!a.contains("agcount"), "{a}");
    // Without the sizes, the AG count as before.
    let c = crate::json::parse(r#"{"block_size":4096,"ag_count":8}"#).unwrap();
    assert!(
        mkfs_xfs("/dev/x", &c, None)
            .join(" ")
            .contains("-d agcount=8")
    );
}

/// A small XFS (under 300 MiB, or with an internal log under 64 MiB:
/// docs/design/tinyhat.md) is made with fstests' variables, which mkfs.xfs
/// needs to make it at all; every other XFS's command is as it was.
#[test]
fn mkfs_xfs_small_ones_behind_the_test_variables() {
    let xfs = |blocks: u64, log: u64| {
        crate::json::parse(&format!(
            r#"{{"block_size":4096,"blocks":{blocks},"ag_blocks":{},"log_blocks":{log},"label":"X"}}"#,
            blocks / 4
        ))
        .unwrap()
    };
    let env = [
        "env",
        "TEST_DIR=1",
        "TEST_DEV=1",
        "QA_CHECK_FS=xfs",
        "mkfs.xfs",
    ];
    for (what, c, logdev, want) in [
        // Tiny Hat's TINYHAT: 716 MiB, a 4 MiB log.
        ("TINYHAT", xfs(183_296, 1024), None, true),
        // THDATA: 7.3 GiB, a 16 MiB log; and 64 MiB, the least persist makes.
        ("THDATA", xfs(1_918_720, 4096), None, true),
        ("THDATA 64 MiB", xfs(16_384, 4096), None, true),
        // 200 MiB with a 64 MiB log: the size alone.
        ("small", xfs(51_200, 16_384), None, true),
        // Exactly the minimums, and a big one: as before.
        ("300 MiB, 64 MiB log", xfs(76_800, 16_384), None, false),
        ("rocky10 /", xfs(3_407_616, 16_384), None, false),
        // An external log isn't the -l size= mkfs is given.
        ("external log", xfs(3_407_616, 1024), Some("/dev/y"), false),
    ] {
        let a = mkfs_xfs("/dev/x", &c, logdev);
        if want {
            assert_eq!(a[..5], env, "{what}: {a:?}");
        } else {
            assert_eq!(a[0], "mkfs.xfs", "{what}: {a:?}");
            assert!(!a.iter().any(|w| w.contains("TEST_")), "{what}: {a:?}");
        }
        assert_eq!(a.last().map(String::as_str), Some("/dev/x"));
    }
    // Without its sizes (--reformat's xfs, the kernel check's scratch
    // image): as before.
    let c = crate::json::parse(r#"{"block_size":4096,"ag_count":8}"#).unwrap();
    assert_eq!(mkfs_xfs("/dev/x", &c, None)[0], "mkfs.xfs");
    // The plan's program is mkfs.xfs, through env.
    let cmd = Cmd::new(
        &mkfs_xfs("/dev/x", &xfs(183_296, 1024), None)
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_eq!(
        crate::load::jsonout::program_of(&cmd).as_deref(),
        Some("mkfs.xfs")
    );
}

/// One allocation group bigger than its filesystem (`xfs_group_past_fs`,
/// the user's decision of 2026-12-23) is made the filesystem's size:
/// agsize= is size=, to the byte, behind fstests' variables as every XFS of
/// one group is (mkfs.xfs 6.13.0 refuses one group without them, whatever
/// its log: "Filesystem must have at least 2 superblocks for redundancy!").
/// More groups than one, or none named, keep the dump's AG size (sizes.rs
/// refuses them), and an XFS of more groups is made as before.
#[test]
fn mkfs_xfs_makes_one_group_bigger_than_its_filesystem_its_size() {
    // chimera's 13 GiB root as COUNT groups of AG blocks each.
    let xfs = |count: &str, ag: u64| {
        crate::json::parse(&format!(
            r#"{{"block_size":4096,"blocks":3407616,"ag_count":{count},"ag_blocks":{ag},"log_blocks":16384,"stripe_unit":0,"stripe_width":0}}"#
        ))
        .unwrap()
    };
    let env = [
        "env",
        "TEST_DIR=1",
        "TEST_DEV=1",
        "QA_CHECK_FS=xfs",
        "mkfs.xfs",
    ];
    let data = |a: &[String]| {
        let i = a.iter().position(|w| w == "-d").expect("-d");
        a[i + 1].clone()
    };
    // One group of 14 GiB: made one of the filesystem's 13 GiB, exactly.
    let past = xfs("1", 3_670_016);
    assert_eq!(xfs_group_past_fs(&past), Some((3_670_016, 3_407_616, 4096)));
    let a = mkfs_xfs("/dev/x", &past, None);
    assert_eq!(a[..5], env, "{a:?}");
    assert_eq!(data(&a), "size=13957595136,agsize=13957595136");
    // So it is the command of one group the filesystem's own size; a
    // count spelled as text is the same count.
    assert_eq!(xfs_group_past_fs(&xfs("1", 3_407_616)), None);
    assert_eq!(mkfs_xfs("/dev/x", &xfs("1", 3_407_616), None), a);
    assert_eq!(mkfs_xfs("/dev/x", &xfs(r#""1""#, 3_670_016), None), a);
    // Its log elsewhere: one group still needs the variables.
    assert_eq!(mkfs_xfs("/dev/x", &past, Some("/dev/y"))[..5], env);
    // More groups than one, or none named: the dump's AG size, unclamped.
    for count in ["4", "null"] {
        let c = xfs(count, 3_670_016);
        assert_eq!(xfs_group_past_fs(&c), None, "{count}");
        assert_eq!(
            data(&mkfs_xfs("/dev/x", &c, None)),
            "size=13957595136,agsize=15032385536",
            "{count}"
        );
    }
    // Its own four groups: as before, without the variables.
    let a = mkfs_xfs("/dev/x", &xfs("4", 851_904), None);
    assert_eq!(a[0], "mkfs.xfs", "{a:?}");
    assert_eq!(data(&a), "size=13957595136,agsize=3489398784");
    // agcount=1 alone (no sizes) is one group too; agcount=8 isn't.
    let one = crate::json::parse(r#"{"block_size":4096,"ag_count":1}"#).unwrap();
    let a = mkfs_xfs("/dev/x", &one, None);
    assert!(a[..5] == env && data(&a) == "agcount=1", "{a:?}");
}

/// tests/fixtures/chimera-xfs-ag-past-fs.json: chimera's dump (the corpus's)
/// with its root XFS, vda3, one 14 GiB allocation group over its 13 GiB, as
/// a superblock whose dblocks was written smaller by hand gives it.  It is
/// no problem; its plan makes the group the filesystem's size, with a note
/// that names the source's 14 GiB, and is otherwise the plan of the same
/// XFS as one group of its own size.  As four groups, or none named, it is
/// refused as before.
#[test]
fn an_xfs_group_bigger_than_its_filesystem_is_made_its_size() {
    let past = include_str!("../../../../tests/fixtures/chimera-xfs-ag-past-fs.json");
    let ag = r#""ag_blocks": 3670016"#;
    assert_eq!(past.matches(ag).count(), 1);
    assert!(crate::load::sizes::problems(&crate::json::parse(past).unwrap()).is_empty());
    let b = built_from(past, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let format = text(b.stage(Stage::Format));
    let mkfs: Vec<&str> = format.lines().filter(|l| l.contains("mkfs.xfs")).collect();
    assert_eq!(mkfs.len(), 1, "{format}");
    assert!(
        mkfs[0].starts_with("env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs mkfs.xfs ")
            && mkfs[0].contains(" -d size=13957595136,agsize=13957595136 ")
            && mkfs[0].ends_with(" /dev/vdb3"),
        "{}",
        mkfs[0]
    );
    let note = "vda3: its XFS is one allocation group of 14 GiB (3670016 blocks) in the dump, more than the filesystem itself, 13 GiB (3407616 blocks); mkfs.xfs makes no group bigger than its filesystem, so the group is made 13 GiB: the restored XFS's ag_blocks is 3407616, not the source's 3670016";
    assert_eq!(
        b.notes.iter().filter(|n| *n == note).count(),
        1,
        "{:?}",
        b.notes
    );
    // One group the filesystem's own size: every stage the same, and the
    // notes but that one.
    let own = built_from(&past.replacen(ag, r#""ag_blocks": 3407616"#, 1), &[]);
    let all = |b: &Built| {
        b.stages
            .iter()
            .map(|(s, c)| format!("{s:?}\n{}", text(c)))
            .collect::<String>()
    };
    assert_eq!(all(&own), all(&b));
    let others: Vec<&String> = b.notes.iter().filter(|n| *n != note).collect();
    assert_eq!(own.notes.iter().collect::<Vec<_>>(), others);
    // Four groups (chimera's own count), or none named: refused as before.
    for count in [r#""ag_count": 4"#, r#""ag_count": null"#] {
        let v = crate::json::parse(&past.replacen(r#""ag_count": 1"#, count, 1)).unwrap();
        let p = crate::load::sizes::problems(&v);
        assert_eq!(p.len(), 1, "{count}: {p:?}");
        assert!(
            p[0].starts_with("vda3: the dump's xfs has ag_blocks 3670016, more than its blocks 3407616: mkfs.xfs makes no such XFS"),
            "{count}: {}",
            p[0]
        );
    }
}

/// One group bigger than its filesystem is made its size only up to 1 TiB
/// (`XFS_AG_MAX_BYTES`; F1 of the review of a2d4dc7c5): past it the
/// superblock is damaged (the kernel's check refuses it), and mkfs.xfs
/// would refuse the agsize after the wipe once the filesystem is 1 TiB or
/// more.  Within it the filesystem, smaller, is an agsize mkfs.xfs takes:
/// (2^40 - 1) >> the block size's log at most.
#[test]
fn an_xfs_group_past_1_tib_isnt_made_its_filesystems_size() {
    let xfs = |b: u64, n: u64, ag: u64| {
        crate::json::parse(&format!(
            r#"{{"block_size":{b},"blocks":{n},"ag_count":1,"ag_blocks":{ag},"log_blocks":16384}}"#
        ))
        .unwrap()
    };
    let data = |a: &[String]| {
        let i = a.iter().position(|w| w == "-d").expect("-d");
        a[i + 1].clone()
    };
    for b in [1024, 4096, 65536] {
        let tib = (1u64 << 40) / b;
        // A group of 1 TiB exactly, over a filesystem a block short of it.
        let c = xfs(b, tib - 1, tib);
        assert_eq!(xfs_group_past_fs(&c), Some((tib, tib - 1, b)), "{b}");
        assert_eq!(
            xfs_made(&c),
            Some(XfsMade {
                groups: 1,
                blocks: tib - 1,
                ag: tib - 1
            }),
            "{b}"
        );
        let size = (tib - 1) * b;
        assert_eq!(
            data(&mkfs_xfs("/dev/x", &c, None)),
            format!("size={size},agsize={size}"),
            "{b}"
        );
        // A block more: past 1 TiB, damaged, not made.
        assert_eq!(xfs_group_past_fs(&xfs(b, tib - 1, tib + 1)), None, "{b}");
        assert_eq!(xfs_made(&xfs(b, tib - 1, tib + 1)), None, "{b}");
        // The two the review names: a filesystem of 1 TiB or more, and a
        // 2 TiB group over 32 MiB.
        assert_eq!(xfs_group_past_fs(&xfs(b, tib, tib + 256)), None, "{b}");
        assert_eq!(
            xfs_group_past_fs(&xfs(b, (32 << 20) / b, 2 * tib)),
            None,
            "{b}"
        );
    }
    // The most a superblock's be32 gives, at 4 KiB: 16 TiB.
    assert_eq!(
        xfs_group_past_fs(&xfs(4096, 8192, u64::from(u32::MAX))),
        None
    );
    // Not one either where the block size is past every product.
    assert_eq!(xfs_group_past_fs(&xfs(u64::MAX, 1, 2)), None);
}

/// What mkfs.xfs makes of size= and agsize= (`xfs_made`; F3 of the review
/// of a2d4dc7c5): a last group under 16 MiB, as `xfs_growfs` leaves, is left
/// out, with its blocks (mkfs.xfs 6.13.0 and 6.18.0, at 1, 4 and 64 KiB).
/// So one whole group and such a stub is one group, which mkfs.xfs makes
/// only behind fstests' variables ("Filesystem must have at least 2
/// superblocks for redundancy!" without them, after the wipe, for 1034 MiB
/// in 1 GiB groups with a 64 MiB log): `mkfs_xfs` sets them only for its
/// size or log, as before, and `xfs_one_group_left` names the rest, which
/// the plan refuses.
#[test]
fn mkfs_xfs_leaves_out_a_last_group_under_16_mib_as_mkfs_xfs_does() {
    let with_log = |n: u64, ag: u64, log: u64| {
        crate::json::parse(&format!(
            r#"{{"block_size":4096,"blocks":{n},"ag_count":{},"ag_blocks":{ag},"log_blocks":{log},"stripe_unit":0,"stripe_width":0}}"#,
            n.div_ceil(ag)
        ))
        .unwrap()
    };
    let xfs = |n: u64, ag: u64| with_log(n, ag, 16384);
    let made = |groups, blocks, ag| Some(XfsMade { groups, blocks, ag });
    let gib = 262_144; // 1 GiB of 4 KiB blocks
    // 1034 MiB: one group of 1024 MiB, which mkfs.xfs refuses without the
    // variables, and nothing here sets them.
    let one = xfs(gib + 2560, gib);
    assert_eq!(xfs_made(&one), made(1, gib, gib));
    assert_eq!(mkfs_xfs("/dev/x", &one, None)[0], "mkfs.xfs");
    assert_eq!(xfs_one_group_left(&one, None), made(1, gib, gib));
    // Its log on a device of its own: the same.
    assert_eq!(xfs_one_group_left(&one, Some("/dev/y")), made(1, gib, gib));
    // A log under 64 MiB sets them, and mkfs.xfs makes the one group.
    let small = with_log(gib + 2560, gib, 2560);
    let cmd = mkfs_xfs("/dev/x", &small, None);
    assert_eq!(
        cmd[..5],
        [
            "env",
            "TEST_DIR=1",
            "TEST_DEV=1",
            "QA_CHECK_FS=xfs",
            "mkfs.xfs"
        ],
        "{cmd:?}"
    );
    assert_eq!(xfs_one_group_left(&small, None), None);
    // 2058 MiB: two of 1 GiB, 2048 MiB, made as before (no variables).
    let two = xfs(2 * gib + 2560, gib);
    assert_eq!(xfs_made(&two), made(2, 2 * gib, gib));
    assert_eq!(mkfs_xfs("/dev/x", &two, None)[0], "mkfs.xfs");
    assert_eq!(xfs_one_group_left(&two, None), None);
    // 16 MiB exactly is a group; a block less isn't.
    assert_eq!(xfs_made(&xfs(gib + 4096, gib)), made(2, gib + 4096, gib));
    assert_eq!(xfs_made(&xfs(gib + 4095, gib)), made(1, gib, gib));
    assert_eq!(
        mkfs_xfs("/dev/x", &xfs(gib + 4096, gib), None)[0],
        "mkfs.xfs"
    );
    assert_eq!(xfs_one_group_left(&xfs(gib + 4096, gib), None), None);
    // One group bigger than its filesystem is made its size, behind them.
    assert_eq!(
        xfs_one_group_left(&with_log(gib, 2 * gib, 16384), None),
        None
    );
    // Whole groups, and the least growfs leaves (64 blocks).
    assert_eq!(xfs_made(&xfs(4 * gib, gib)), made(4, 4 * gib, gib));
    assert_eq!(xfs_made(&xfs(3 * gib + 64, gib)), made(3, 3 * gib, gib));
    // At 1 KiB, 16 MiB is 16384 blocks.
    let kib = |n: u64| {
        crate::json::parse(&format!(
            r#"{{"block_size":1024,"blocks":{n},"ag_blocks":1048576}}"#
        ))
        .unwrap()
    };
    assert_eq!(xfs_made(&kib(1_064_959)), made(1, 1_048_576, 1_048_576));
    assert_eq!(xfs_made(&kib(1_064_960)), made(2, 1_064_960, 1_048_576));
    // One group past its filesystem: made the filesystem's size.
    let past =
        crate::json::parse(r#"{"block_size":4096,"blocks":4096,"ag_count":1,"ag_blocks":8192}"#)
            .unwrap();
    assert_eq!(xfs_made(&past), made(1, 4096, 4096));
    // Nothing known of what mkfs.xfs makes: no sizes, or a group past more
    // than one.
    for c in [
        r#"{"block_size":4096,"ag_count":1}"#,
        r#"{"block_size":4096,"blocks":4096}"#,
        r#"{"block_size":0,"blocks":4096,"ag_blocks":4096}"#,
        r#"{"block_size":4096,"blocks":4096,"ag_count":2,"ag_blocks":8192}"#,
    ] {
        assert_eq!(xfs_made(&crate::json::parse(c).unwrap()), None, "{c}");
    }
}

/// 300 MiB is mkfs.xfs's least for the size it makes, without the last group
/// that it leaves out (F3 of 904f1d11's review): 305 MiB in groups of 99 MiB
/// is 297 MiB, made behind fstests' variables, and 313 MiB, 303 of them
/// made, without.  One group left of 296 MiB is made behind them too, no
/// longer refused; one of 300 MiB is as before.
#[test]
fn an_xfs_that_falls_under_300_mib_gets_fstests_variables() {
    let mib = 256; // of 4 KiB blocks
    for (blocks, ag, made, env, refused) in [
        (305 * mib, 99 * mib, 297 * mib, true, false),
        (313 * mib, 101 * mib, 303 * mib, false, false),
        (310 * mib, 100 * mib, 300 * mib, false, false),
        (299 * mib, 75 * mib, 299 * mib, true, false),
        (304 * mib, 296 * mib, 296 * mib, true, false),
        (308 * mib, 300 * mib, 300 * mib, false, true),
    ] {
        let c = crate::json::parse(&format!(
            r#"{{"block_size":4096,"blocks":{blocks},"ag_count":{},"ag_blocks":{ag},"log_blocks":16384,"stripe_unit":0,"stripe_width":0}}"#,
            u64::div_ceil(blocks, ag)
        ))
        .unwrap();
        assert_eq!(xfs_made(&c).map(|m| m.blocks), Some(made), "{blocks}/{ag}");
        for logdev in [None, Some("/dev/y")] {
            let cmd = mkfs_xfs("/dev/x", &c, logdev);
            assert_eq!(cmd[..4] == XFS_TEST_ENV, env, "{blocks}/{ag}: {cmd:?}");
            // The dump's size: mkfs.xfs leaves the group out itself.
            assert!(
                cmd.join(" ")
                    .contains(&format!(" -d size={},agsize={}", blocks * 4096, ag * 4096)),
                "{cmd:?}"
            );
            assert_eq!(
                xfs_one_group_left(&c, logdev).is_some(),
                refused,
                "{blocks}/{ag}"
            );
        }
    }
}

/// The room mkfs.xfs leaves an internal log (`xfs_log_room`; F2 of the
/// review of a2d4dc7c5), against the figures mkfs.xfs 6.13.0 and 6.18.0
/// gave (dry runs, and real runs for the short last group): the most each
/// took, one more refused.
#[test]
fn xfs_log_room_is_mkfs_xfs_own() {
    let room = |b: u64, sect: u64, inode: u64, feats: &str, n: u64, ag: u64, su: u64| {
        let c = crate::json::parse(&format!(
            r#"{{"block_size":{b},"sector_size":{sect},"inode_size":{inode},"blocks":{n},"ag_blocks":{ag},"stripe_unit":{su},"stripe_width":{},"features":[{feats}]}}"#,
            2 * su
        ))
        .unwrap();
        xfs_log_room(&c).expect("a room")
    };
    let v5 = r#""crc","finobt","reflink","sparse""#;
    let rmap = r#""crc","finobt","rmapbt","reflink","sparse""#;
    // One group of 16 MiB at 4 KiB, its log in group 0: "internal log size
    // 4060 too large, must be less than 4053".
    let r = room(4096, 512, 512, v5, 4096, 4096, 0);
    assert_eq!((r.group, r.group_blocks, r.room), (0, 4096, 4053));
    assert_eq!(room(4096, 512, 512, rmap, 4096, 4096, 0).room, 4052);
    // A 1 MiB stripe unit: twice it for the root inode chunk ("must be less
    // than 3573"); 256 KiB, 128 blocks of a 64 MiB group.
    assert_eq!(room(4096, 512, 512, v5, 4096, 4096, 256).room, 3573);
    assert_eq!(room(4096, 512, 512, v5, 16384, 16384, 64).room, 16245);
    // 4 KiB sectors: 3 blocks more of headers ("max log size 4082" before
    // the root chunk's 32).
    assert_eq!(room(4096, 4096, 512, v5, 4096, 4096, 0).room, 4050);
    // Bigger inodes, a bigger root chunk: 1024 and 2048 bytes in 32 MiB.
    assert_eq!(room(4096, 512, 1024, v5, 8192, 8192, 0).room, 8117);
    assert_eq!(room(4096, 512, 2048, v5, 8192, 8192, 0).room, 8053);
    // In group 1 of 3 (64 MiB groups) or 2 of 4: no root chunk.
    let r = room(4096, 512, 512, v5, 3 * 16384, 16384, 0);
    assert_eq!(
        (r.group, r.group_blocks, r.room, r.fits),
        (1, 16384, 16373, 16378)
    );
    assert_eq!(room(4096, 512, 512, rmap, 4 * 16384, 16384, 0).room, 16372);
    // v4 (no crc): 256-byte inodes by default, and no btree roots more.
    let v4 = |b: u64, n: u64, ag: u64| {
        xfs_log_room(
            &crate::json::parse(&format!(
                r#"{{"block_size":{b},"blocks":{n},"ag_blocks":{ag}}}"#
            ))
            .unwrap(),
        )
        .expect("a room")
        .room
    };
    assert_eq!(v4(4096, 4096, 4096), 4071);
    assert_eq!(v4(4096, 2 * 16384, 16384), 16375);
    assert_eq!(v4(1024, 16384, 16384), 16310);
    // 64 KiB blocks: 64 inodes of 1024 bytes are a block.
    assert_eq!(room(65536, 512, 1024, r#""crc""#, 4096, 4096, 0).room, 4083);
    assert_eq!(
        room(65536, 512, 1024, r#""crc""#, 3 * 4096, 4096, 0).room,
        4087
    );
    // The short last group of two holds the log: past its headers, 6
    // blocks here (7 with rmapbt), mkfs.xfs fails writing it ("Metadata
    // corruption detected ... xfs_agf").
    let r = room(4096, 512, 512, v5, 16384 + 5120, 16384, 0);
    assert_eq!(
        (r.group, r.group_blocks, r.room, r.fits),
        (1, 5120, 16373, 5114)
    );
    assert_eq!(room(4096, 512, 512, rmap, 8192 + 4096, 8192, 0).fits, 4089);
    // A group mkfs.xfs rounds to the stripe unit isn't the one it makes.
    let c = crate::json::parse(r#"{"block_size":4096,"blocks":36000,"ag_blocks":12000,"stripe_unit":64,"stripe_width":128}"#).unwrap();
    assert_eq!(xfs_log_room(&c), None);
}

/// tests/fixtures/chimera-xfs-ag-past-fs.json's root XFS, vda3 (13 GiB,
/// 3407616 blocks), as one or two whole groups and a 10 MiB group after
/// them, as `xfs_growfs` leaves it (F3 of the review of a2d4dc7c5): the plan
/// says mkfs.xfs leaves that group out.  The one whole group left mkfs.xfs
/// makes only behind fstests' variables: where its log under 64 MiB sets
/// them, the plan says so; where nothing does, mkfs.xfs would refuse it
/// after the wipe, and the plan refuses it (`xfs_short_last_group`).
#[test]
fn an_xfs_last_group_under_16_mib_is_said_to_be_left_out_or_refused() {
    let past = include_str!("../../../../tests/fixtures/chimera-xfs-ag-past-fs.json");
    let with = |count: u64, ag: u64, log: u64| {
        past.replacen(r#""ag_count": 1"#, &format!(r#""ag_count": {count}"#), 1)
            .replacen(
                r#""ag_blocks": 3670016"#,
                &format!(r#""ag_blocks": {ag}"#),
                1,
            )
            .replacen(
                r#""log_blocks": 16384"#,
                &format!(r#""log_blocks": {log}"#),
                1,
            )
    };
    let stub = "vda3: its XFS ends in an allocation group of 10 MiB (2560 blocks), under the 16 MiB mkfs.xfs makes a group of (xfs_growfs leaves one, growing or shrinking a filesystem in place); mkfs.xfs leaves it out";
    for (count, ag, log, env, note) in [
        (
            2,
            3_405_056,
            2560,
            true,
            "so the restored XFS is 13 GiB (3405056 blocks) in one group, not the source's 13 GiB (3407616 blocks) in 2 groups",
        ),
        (
            3,
            1_702_528,
            16384,
            false,
            "so the restored XFS is 13 GiB (3405056 blocks) in 2 groups, not the source's 13 GiB (3407616 blocks) in 3 groups",
        ),
    ] {
        let json = with(count, ag, log);
        assert!(
            crate::load::sizes::problems(&crate::json::parse(&json).unwrap()).is_empty(),
            "{count}"
        );
        let b = built_from(&json, &[]);
        assert!(b.problems.is_empty(), "{count}: {:?}", b.problems);
        let note = format!("{stub}, {note}");
        assert_eq!(
            b.notes.iter().filter(|n| **n == note).count(),
            1,
            "{count}: {:?}",
            b.notes
        );
        let format = text(b.stage(Stage::Format));
        let mkfs: Vec<&str> = format.lines().filter(|l| l.contains("mkfs.xfs")).collect();
        assert_eq!(mkfs.len(), 1, "{format}");
        assert_eq!(
            mkfs[0].starts_with("env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs mkfs.xfs "),
            env,
            "{}",
            mkfs[0]
        );
        // The dump's size: mkfs.xfs leaves the group out itself.
        assert!(
            mkfs[0].contains(&format!(" -d size=13957595136,agsize={} ", ag * 4096)),
            "{}",
            mkfs[0]
        );
    }
    // One whole group left, and its 64 MiB log sets no variables.
    let b = built_from(&with(2, 3_405_056, 16384), &[]);
    let coded = b.coded_problems();
    let refused: Vec<_> = coded.iter().collect();
    assert_eq!(refused.len(), 1, "{:?}", b.problems);
    assert_eq!(
        (refused[0].code, refused[0].str_field("what")),
        (ProblemCode::Unsupported, Some("xfs_short_last_group"))
    );
    assert_eq!(
        refused[0].text,
        format!(
            "{stub}, and refuses the one group of 13 GiB (3405056 blocks) left (\"Filesystem must have at least 2 superblocks for redundancy!\") once the disk is wiped: bko-holt load can't make this XFS, so it can't restore this filesystem"
        )
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("mkfs.xfs leaves it out")),
        "{:?}",
        b.notes
    );
    // A last group of 16 MiB is made: no note.
    let b = built_from(&with(3, (3_407_616 - 4096) / 2, 16384), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        !b.notes.iter().any(|n| n.contains("mkfs.xfs leaves it out")),
        "{:?}",
        b.notes
    );
}

/// Every feature xfsprogs 6.18 knows is named, on or off: Rocky 10's XFS
/// has no exchange or parent, which 6.18 turns on by default; and the
/// source's imaxpct, as an inode option.
#[test]
fn mkfs_xfs_names_every_feature() {
    let rocky = r#"{"type":"xfs","uuid":"u1","block_size":4096,"inode_size":512,"dir_block_size":4096,"imax_pct":25,
            "features":["lazysbcount","attr2","projid32bit","crc","finobt","rmapbt","reflink","inobtcount","ftype","sparse","bigtime","nrext64"]}"#;
    let a = mkfs_xfs("/dev/sdq3", &crate::json::parse(rocky).unwrap(), None).join(" ");
    assert_eq!(
        a,
        "mkfs.xfs -f -m crc=1,finobt=1,rmapbt=1,reflink=1,inobtcount=1,bigtime=1,uuid=u1,metadir=0 -i sparse=1,nrext64=1,size=512,exchange=0,maxpct=25 -n ftype=1,size=4096,parent=0 -b size=4096 -l lazy-count=1 /dev/sdq3"
    );
    // Fedora 44's has both; a metadir one, and no imaxpct recorded.
    let fedora = r#"{"features":["crc","ftype","exchange","parent","metadir"]}"#;
    let a = mkfs_xfs("/dev/x", &crate::json::parse(fedora).unwrap(), None).join(" ");
    assert!(
        a.contains("bigtime=0,metadir=1 -i sparse=0,nrext64=0,exchange=1 -n ftype=1,parent=1 "),
        "{a}"
    );
    assert!(!a.contains("maxpct"), "{a}");
}

/// r2fields-7: a V4 XFS without projid32bit and an asciici (case-folding)
/// XFS are asked of mkfs.xfs, whose own choice is otherwise the opposite.
#[test]
fn audit_r2fields7_mkfs_xfs_names_projid16_and_asciici() {
    let cmd = |c: &str| mkfs_xfs("/dev/x", &crate::json::parse(c).unwrap(), None).join(" ");
    let mut wrong = Vec::new();
    // RHEL 6's mkfs.xfs made these: no crc, 16-bit project IDs.
    let v4 = cmd(
        r#"{"block_size":4096,"inode_size":256,"version_flags":["attr","nlink","align","logv2","extflg","dirv2","morebits"],"features":["lazysbcount","attr2","ftype"]}"#,
    );
    assert!(v4.contains("crc=0"), "{v4}");
    if !v4.contains("projid32bit=0") {
        wrong.push(format!("projid32bit off isn't asked for: {v4}"));
    }
    let ci = cmd(
        r#"{"block_size":4096,"inode_size":512,"version_flags":["attr","nlink","align","logv2","extflg","dirv2","asciici","morebits"],"features":["lazysbcount","attr2","projid32bit","crc","ftype"]}"#,
    );
    if !ci.contains("version=ci") {
        wrong.push(format!("asciici isn't asked for: {ci}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // A V5 one has projid32bit always (mkfs.xfs refuses it off with crc),
    // and a V4 one with it isn't asked anything new.
    assert!(!ci.contains("projid32bit"), "{ci}");
    let v4_32 = cmd(
        r#"{"block_size":4096,"version_flags":["attr","morebits"],"features":["lazysbcount","attr2","projid32bit"]}"#,
    );
    assert!(
        v4_32.contains("crc=0") && !v4_32.contains("projid32bit"),
        "{v4_32}"
    );
    assert!(!v4_32.contains("version=ci"), "{v4_32}");
}
