//! Tests of commands/xfs.rs: mkfs.xfs's command, and what it makes of it.

use super::{built_from, changed, every_step, json, problems_with, swapped, swapped_all, text};
use crate::json::Value;
use crate::load::Stage;
use crate::load::codes::ProblemCode;
use crate::load::commands::Built;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::xfs::{
    XFS_TEST_ENV, XfsLogRoom, XfsMade, mkfs_xfs, xfs_group_past_fs, xfs_log_room, xfs_made,
    xfs_one_group_left,
};

/// chimera's dump with its root XFS, vda3, one 14 GiB allocation group over
/// its 13 GiB, as a superblock whose dblocks was made smaller by hand has it.
const PAST_FS: &str = include_str!("../../../../tests/fixtures/chimera-xfs-ag-past-fs.json");

/// What fstests sets, without which mkfs.xfs refuses one group or a small
/// filesystem or log.
const BEHIND_VARIABLES: &str = "env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs mkfs.xfs ";

/// 1 GiB of 4 KiB blocks.
const GIB: u64 = 262_144;

/// The blocks of a 64 MiB log, the least mkfs.xfs makes by itself.
const LOG: u64 = 16_384;

/// An XFS of BLOCKS 4 KiB blocks in groups of `AG_BLOCKS`, the last of them
/// what is left, with an internal log of `LOG_BLOCKS`.
fn xfs(blocks: u64, ag_blocks: u64, log_blocks: u64) -> Value {
    json(&format!(
        r#"{{"block_size":4096,"blocks":{blocks},"ag_count":{},"ag_blocks":{ag_blocks},"log_blocks":{log_blocks},"stripe_unit":0,"stripe_width":0}}"#,
        blocks.div_ceil(ag_blocks)
    ))
}

/// `mkfs_xfs`'s command for the XFS C, its log on LOGDEV.
fn command(c: &Value, logdev: Option<&str>) -> String {
    mkfs_xfs("/dev/x", c, logdev).join(" ")
}

/// Checks that C is made with `-d DATA`, behind fstests' variables or not.
#[track_caller]
fn assert_made(c: &Value, logdev: Option<&str>, behind_variables: bool, data: &str) {
    // autorewritten
    let command = command(c, logdev);
    let start = if behind_variables {
        BEHIND_VARIABLES
    } else {
        "mkfs.xfs "
    };
    assert!(command.starts_with(start), "{command}");
    assert_eq!(command.contains("TEST_"), behind_variables, "{command}");
    assert_has!(command, format!(" -d {data} "));
    assert!(command.ends_with(" /dev/x"), "{command}");
}

// The options of mkfs.xfs.

/// rocky10-raid5's root: Anaconda's mkfs left it 3 MiB short of its LV.
#[test]
fn mkfs_xfs_keeps_the_size_the_groups_and_the_stripe() {
    // autorewritten
    let c = json(
        r#"{"block_size":4096,"blocks":7333888,"ag_blocks":458368,"ag_count":16,"stripe_unit":128,"stripe_width":256}"#,
    );
    let command = command(&c, None);
    assert_has!(
        command,
        "-d size=30039605248,agsize=1877475328,sunit=1024,swidth=2048"
    );
    assert_lacks!(command, "agcount");
}

/// The whole command of an old one (V4), with a label, names whose case doesn't
/// count, stripes, and its log on another device.
#[test]
fn mkfs_xfs_is_told_all_that_the_superblock_says() {
    // autorewritten
    let c = json(
        r#"{"uuid":"u1","label":"data","block_size":4096,"sector_size":512,"inode_size":256,"dir_block_size":8192,"imax_pct":25,
            "blocks":1048576,"ag_blocks":262144,"stripe_unit":16,"stripe_width":48,"log_blocks":16384,"log_version":2,"log_stripe_unit":65536,
            "version_flags":["asciici"],"features":["lazysbcount","ftype"]}"#,
    );
    let start = "mkfs.xfs -f -m crc=0,finobt=0,rmapbt=0,reflink=0,inobtcount=0,bigtime=0,uuid=u1,metadir=0 -i sparse=0,nrext64=0,size=256,exchange=0,projid32bit=0,maxpct=25 -n ftype=1,size=8192,parent=0,version=ci -b size=4096 -s size=512 -d size=4294967296,agsize=1073741824,sunit=128,swidth=384 -l lazy-count=1";
    let end = "version=2,su=65536 -L data /dev/x";
    assert_eq!(
        command(&c, Some("/dev/log")),
        format!("{start},logdev=/dev/log,{end}")
    );
    assert_eq!(command(&c, None), format!("{start},size=67108864,{end}"));
}

/// As --reformat's XFS is, and the kernel check's scratch image.
#[test]
fn mkfs_xfs_keeps_the_number_of_groups_where_the_sizes_arent_known() {
    let groups = |n: u64| json(&format!(r#"{{"block_size":4096,"ag_count":{n}}}"#));
    assert_made(&groups(8), None, false, "agcount=8");
    // One group needs the variables, whatever its size.
    assert_made(&groups(1), None, true, "agcount=1");
}

/// Every feature xfsprogs 6.18 knows is named, on or off: Rocky 10's XFS has
/// no exchange or parent, which 6.18 turns on by default.
#[test]
fn mkfs_xfs_names_every_feature() {
    let rocky = r#"{"type":"xfs","uuid":"u1","block_size":4096,"inode_size":512,"dir_block_size":4096,"imax_pct":25,
        "features":["lazysbcount","attr2","projid32bit","crc","finobt","rmapbt","reflink","inobtcount","ftype","sparse","bigtime","nrext64"]}"#;
    assert_eq!(
        command(&json(rocky), None),
        "mkfs.xfs -f -m crc=1,finobt=1,rmapbt=1,reflink=1,inobtcount=1,bigtime=1,uuid=u1,metadir=0 -i sparse=1,nrext64=1,size=512,exchange=0,maxpct=25 -n ftype=1,size=4096,parent=0 -b size=4096 -l lazy-count=1 /dev/x"
    );
}

/// Fedora 44's has exchange and parent; this one metadir too, and no imaxpct
/// recorded.
#[test]
fn mkfs_xfs_names_the_newest_features_and_no_imaxpct_unknown() {
    let fedora = r#"{"features":["crc","ftype","exchange","parent","metadir"]}"#;
    let command = command(&json(fedora), None);
    assert_has!(
        command,
        "bigtime=0,metadir=1 -i sparse=0,nrext64=0,exchange=1 -n ftype=1,parent=1 "
    );
    assert_lacks!(command, "maxpct");
}

/// r2fields-7: RHEL 6's mkfs.xfs made these, with no crc and 16-bit project
/// IDs; mkfs.xfs's own choice is 32-bit ones.
#[test]
fn audit_r2fields7_a_v4_xfs_keeps_its_project_ids_size() {
    // autorewritten
    let v4 = |features: &str| {
        let c = format!(
            r#"{{"block_size":4096,"inode_size":256,"version_flags":["attr","nlink","align","logv2","extflg","dirv2","morebits"],"features":["lazysbcount","attr2","ftype"{features}]}}"#
        );
        command(&json(&c), None)
    };
    let of_16_bits = v4("");
    assert_has!(of_16_bits, "crc=0");
    assert_has!(of_16_bits, "projid32bit=0");
    let of_32_bits = v4(r#","projid32bit""#);
    assert_has!(of_32_bits, "crc=0");
    assert_lacks!(of_32_bits, "projid32bit");
    assert_lacks!(of_32_bits, "version=ci");
}

/// r2fields-7: an XFS whose names ignore case.  A V5 one always has
/// projid32bit, which mkfs.xfs refuses to have named with crc.
#[test]
fn audit_r2fields7_an_asciici_xfs_is_made_one() {
    let c = json(
        r#"{"block_size":4096,"inode_size":512,"version_flags":["attr","nlink","align","logv2","extflg","dirv2","asciici","morebits"],"features":["lazysbcount","attr2","projid32bit","crc","ftype"]}"#,
    );
    let command = command(&c, None);
    assert_has!(command, "version=ci");
    assert_lacks!(command, "projid32bit");
}

// A small XFS, which mkfs.xfs makes only behind fstests' variables
// (docs/design/tinyhat.md).

#[test]
fn a_small_xfs_or_log_is_made_behind_fstests_variables() {
    // autorewritten
    for (what, blocks, log, logdev, behind) in [
        ("Tiny Hat's TINYHAT, 716 MiB", 183_296, 1024, None, true),
        ("its THDATA, 7.3 GiB", 1_918_720, 4096, None, true),
        ("the least THDATA, 64 MiB", 16_384, 4096, None, true),
        ("200 MiB with a 64 MiB log", 51_200, LOG, None, true),
        ("16 KiB under 300 MiB", 76_796, LOG, None, true),
        ("300 MiB with a 64 MiB log", 76_800, LOG, None, false),
        ("a log a block under 64 MiB", 76_800, LOG - 1, None, true),
        ("rocky10's /", 3_407_616, LOG, None, false),
        // mkfs.xfs takes the size of a log elsewhere from its device, and
        // refuses a small one as it does an internal one (6.13.0).
        (
            "a 32 MiB log elsewhere",
            3_407_616,
            8192,
            Some("/dev/y"),
            true,
        ),
        (
            "a 64 MiB log elsewhere",
            3_407_616,
            LOG,
            Some("/dev/y"),
            false,
        ),
    ] {
        println!("{what}");
        let (size, group) = (blocks * 4096, blocks / 4 * 4096);
        let c = xfs(blocks, blocks / 4, log);
        assert_made(&c, logdev, behind, &format!("size={size},agsize={group}"));
    }
}

#[test]
fn the_program_behind_the_variables_is_mkfs_xfs() {
    let words = mkfs_xfs("/dev/x", &xfs(183_296, 45_824, 1024), None);
    assert_eq!(words[..4], XFS_TEST_ENV);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let program = crate::load::jsonout::program_of(&Cmd::new(&words));
    assert_eq!(program.as_deref(), Some("mkfs.xfs"));
}

// One group bigger than its filesystem (`xfs_group_past_fs`; the user's
// decision, 2026-12-23): it is made the filesystem's size.

/// chimera's 13 GiB root as one group of 14 GiB.
fn past_fs() -> Value {
    xfs(3_407_616, 3_670_016, LOG)
}

/// Of one group, so behind the variables: mkfs.xfs 6.13.0 refuses it without
/// them, wherever its log is ("Filesystem must have at least 2 superblocks
/// for redundancy!").
#[test]
fn one_group_bigger_than_its_filesystem_is_made_its_size() {
    // autorewritten
    let past = past_fs();
    assert_eq!(xfs_group_past_fs(&past), Some((3_670_016, 3_407_616, 4096)));
    let whole = "size=13957595136,agsize=13957595136";
    assert_made(&past, None, true, whole);
    assert_made(&past, Some("/dev/y"), true, whole);
    // The command of one group of the filesystem's own size.
    let own = xfs(3_407_616, 3_407_616, LOG);
    assert_eq!(xfs_group_past_fs(&own), None);
    assert_eq!(command(&own, None), command(&past, None));
}

#[test]
fn a_number_of_groups_spelled_as_text_is_the_same_number() {
    let as_text = changed(&past_fs(), &[("ag_count", r#""1""#)]);
    assert_eq!(command(&as_text, None), command(&past_fs(), None));
}

/// sizes.rs refuses these: not one group, so nothing says what they were.
#[test]
fn more_groups_than_one_or_an_unknown_number_keep_the_dumps_group_size() {
    for count in ["4", "null"] {
        let c = changed(&past_fs(), &[("ag_count", count)]);
        assert_eq!(xfs_group_past_fs(&c), None, "{count}");
        assert_has!(
            command(&c, None),
            " -d size=13957595136,agsize=15032385536 "
        );
    }
}

#[test]
fn groups_smaller_than_the_filesystem_are_made_as_they_are() {
    let c = xfs(3_407_616, 851_904, LOG);
    assert_made(&c, None, false, "size=13957595136,agsize=3489398784");
}

/// Only up to 1 TiB (`XFS_AG_MAX_BYTES`; F1 of the review of a2d4dc7c5): past
/// it the superblock is damaged (the kernel's check refuses it), and mkfs.xfs
/// would refuse the agsize, after the wipe, of a filesystem of 1 TiB or more.
#[test]
fn a_group_past_1_tib_isnt_made_its_filesystems_size() {
    // autorewritten
    let one_group = |block_size: u64, blocks: u64, ag_blocks: u64| {
        json(&format!(
            r#"{{"block_size":{block_size},"blocks":{blocks},"ag_count":1,"ag_blocks":{ag_blocks},"log_blocks":16384}}"#
        ))
    };
    for b in [1024, 4096, 65536] {
        let tib = (1 << 40) / b;
        // 1 TiB exactly, over a filesystem a block short of it.
        let c = one_group(b, tib - 1, tib);
        assert_eq!(xfs_group_past_fs(&c), Some((tib, tib - 1, b)));
        let made = XfsMade {
            groups: 1,
            blocks: tib - 1,
            ag: tib - 1,
        };
        assert_eq!(xfs_made(&c), Some(made));
        let size = (tib - 1) * b;
        assert_made(&c, None, true, &format!("size={size},agsize={size}"));

        let a_block_more = one_group(b, tib - 1, tib + 1);
        assert_eq!(xfs_group_past_fs(&a_block_more), None, "{b}");
        assert_eq!(xfs_made(&a_block_more), None, "{b}");
        let fs_of_1_tib = one_group(b, tib, tib + 256);
        assert_eq!(xfs_group_past_fs(&fs_of_1_tib), None, "{b}");
        let group_of_2_tib_over_32_mib = one_group(b, (32 << 20) / b, 2 * tib);
        assert_eq!(xfs_group_past_fs(&group_of_2_tib_over_32_mib), None, "{b}");
    }
    let the_most_a_superblock_holds = one_group(4096, 8192, u64::from(u32::MAX));
    assert_eq!(xfs_group_past_fs(&the_most_a_superblock_holds), None);
    let past_every_product = one_group(u64::MAX, 1, 2);
    assert_eq!(xfs_group_past_fs(&past_every_product), None);
}

/// The one mkfs.xfs command of B's format stage.
fn mkfs_of(b: &Built) -> String {
    let format = text(b.stage(Stage::Format));
    let made: Vec<&str> = format.lines().filter(|l| l.contains("mkfs.xfs")).collect();
    assert_eq!(made.len(), 1, "{format}");
    made[0].to_string()
}

#[test]
fn a_plan_with_a_group_bigger_than_its_filesystem_says_so() {
    // autorewritten
    assert_empty!(crate::load::sizes::problems(&json(PAST_FS)));
    let b = built_from(PAST_FS, &[]);
    assert_empty!(b.problems);
    let mkfs = mkfs_of(&b);
    assert!(mkfs.starts_with(BEHIND_VARIABLES), "{mkfs}");
    assert_has!(mkfs, " -d size=13957595136,agsize=13957595136 ");
    assert!(mkfs.ends_with(" /dev/vdb3"), "{mkfs}");
    let note = "vda3: its XFS is one allocation group of 14 GiB (3670016 blocks) in the dump, more than the filesystem itself, 13 GiB (3407616 blocks); mkfs.xfs makes no group bigger than its filesystem, so the group is made 13 GiB: the restored XFS's ag_blocks is 3407616, not the source's 3670016";
    assert_one_is!(b.notes, note);

    // Otherwise it is the plan of one group of the filesystem's own size.
    let own = swapped(
        PAST_FS,
        r#""ag_blocks": 3670016"#,
        r#""ag_blocks": 3407616"#,
    );
    let own = built_from(&own, &[]);
    assert_eq!(every_step(&own), every_step(&b));
    let others: Vec<&String> = b.notes.iter().filter(|n| *n != note).collect();
    assert_eq!(own.notes.iter().collect::<Vec<_>>(), others);
}

#[test]
fn several_groups_bigger_than_their_filesystem_are_refused() {
    // autorewritten
    // 4: chimera's own number.
    for count in ["4", "null"] {
        let dump = swapped(
            PAST_FS,
            r#""ag_count": 1"#,
            &format!(r#""ag_count": {count}"#),
        );
        let problems = crate::load::sizes::problems(&json(&dump));
        assert_eq!(problems.len(), 1, "{count}: {problems:?}");
        let start = "vda3: the dump's xfs has ag_blocks 3670016, more than its blocks 3407616: mkfs.xfs makes no such XFS";
        assert!(problems[0].starts_with(start), "{count}: {problems:?}");
    }
}

// A last group under 16 MiB, as `xfs_growfs` leaves: mkfs.xfs leaves it out,
// with its blocks (6.13.0 and 6.18.0, at 1, 4 and 64 KiB; F3 of the review of
// a2d4dc7c5).

fn made(groups: u64, blocks: u64, ag: u64) -> Option<XfsMade> {
    Some(XfsMade { groups, blocks, ag })
}

#[test]
fn mkfs_xfs_makes_no_last_group_under_16_mib() {
    // autorewritten
    for (blocks, want) in [
        // The least growfs leaves is 64 blocks.
        (3 * GIB + 64, made(3, 3 * GIB, GIB)),
        (4 * GIB, made(4, 4 * GIB, GIB)),
        (GIB + 4095, made(1, GIB, GIB)),
        (GIB + 4096, made(2, GIB + 4096, GIB)),
        (2 * GIB + 2560, made(2, 2 * GIB, GIB)),
    ] {
        assert_eq!(xfs_made(&xfs(blocks, GIB, LOG)), want, "{blocks}");
    }
    // At 1 KiB, 16 MiB is 16384 blocks.
    let of_1_kib = |blocks: u64| {
        json(&format!(
            r#"{{"block_size":1024,"blocks":{blocks},"ag_blocks":1048576}}"#
        ))
    };
    let (short, whole) = (of_1_kib(1_064_959), of_1_kib(1_064_960));
    assert_eq!(xfs_made(&short), made(1, 1_048_576, 1_048_576));
    assert_eq!(xfs_made(&whole), made(2, 1_064_960, 1_048_576));
}

#[test]
fn one_group_past_its_filesystem_makes_one_of_its_size() {
    assert_eq!(xfs_made(&xfs(4096, 8192, LOG)), made(1, 4096, 4096));
}

#[test]
fn what_mkfs_xfs_makes_isnt_known_without_sizes_that_agree() {
    for c in [
        r#"{"block_size":4096,"ag_count":1}"#,
        r#"{"block_size":4096,"blocks":4096}"#,
        r#"{"block_size":0,"blocks":4096,"ag_blocks":4096}"#,
        r#"{"block_size":4096,"blocks":4096,"ag_count":2,"ag_blocks":8192}"#,
    ] {
        assert_eq!(xfs_made(&json(c)), None, "{c}");
    }
}

/// One group and such a stub, 1034 MiB in 1 GiB groups: mkfs.xfs refuses the
/// one group after the wipe, unless the variables are set for its size or
/// its log.  `xfs_one_group_left` names those that the plan has to refuse.
#[test]
fn one_group_left_is_refused_where_nothing_sets_the_variables() {
    // autorewritten
    let data = |blocks: u64, ag: u64| format!("size={},agsize={}", blocks * 4096, ag * 4096);
    let one = xfs(GIB + 2560, GIB, LOG);
    for logdev in [None, Some("/dev/y")] {
        assert_made(&one, logdev, false, &data(GIB + 2560, GIB));
    }
    assert_eq!(xfs_one_group_left(&one), made(1, GIB, GIB));
    for (what, blocks, ag, log, behind) in [
        ("a small log", GIB + 2560, GIB, 2560, true),
        ("two groups", 2 * GIB + 2560, GIB, LOG, false),
        ("a last group of 16 MiB", GIB + 4096, GIB, LOG, false),
    ] {
        let c = xfs(blocks, ag, log);
        for logdev in [None, Some("/dev/y")] {
            assert_made(&c, logdev, behind, &data(blocks, ag));
        }
        assert_eq!(xfs_one_group_left(&c), None, "{what}");
    }
    let past_fs = xfs(GIB, 2 * GIB, LOG);
    assert_eq!(xfs_one_group_left(&past_fs), None);
}

/// 300 MiB is mkfs.xfs's least for the size it makes, without the group that
/// it leaves out (F3 of 904f1d11's review).  The size it is asked for is the
/// dump's all the same.
#[test]
fn an_xfs_that_falls_under_300_mib_is_made_behind_the_variables() {
    // autorewritten
    // In MiB.
    for (size, group, is_made, behind, refused) in [
        (305, 99, 297, true, false),
        (313, 101, 303, false, false),
        (310, 100, 300, false, false),
        (299, 75, 299, true, false),
        (304, 296, 296, true, false),
        (308, 300, 300, false, true),
    ] {
        let c = xfs(size * 256, group * 256, LOG);
        let blocks = xfs_made(&c).map(|m| m.blocks);
        assert_eq!(blocks, Some(is_made * 256), "{size}/{group}");
        let data = format!("size={},agsize={}", size << 20, group << 20);
        for logdev in [None, Some("/dev/y")] {
            assert_made(&c, logdev, behind, &data);
        }
        let left = xfs_one_group_left(&c).is_some();
        assert_eq!(left, refused, "{size}/{group}");
    }
}

/// chimera's root (13 GiB, 3407616 blocks) as COUNT groups of `AG_BLOCKS`, and
/// a log of `LOG_BLOCKS`.
fn chimera_in_groups(count: u64, ag_blocks: u64, log_blocks: u64) -> String {
    // autorewritten
    let field = |key: &str, n: u64| format!(r#""{key}": {n}"#);
    swapped_all(
        PAST_FS,
        &[
            (r#""ag_count": 1"#, &field("ag_count", count)),
            (r#""ag_blocks": 3670016"#, &field("ag_blocks", ag_blocks)),
            (r#""log_blocks": 16384"#, &field("log_blocks", log_blocks)),
        ],
    )
}

/// The start of what a plan says of a last group of 10 MiB there.
const LEFT_OUT: &str = "vda3: its XFS ends in an allocation group of 10 MiB (2560 blocks), under the 16 MiB mkfs.xfs makes a group of (xfs_growfs leaves one, growing or shrinking a filesystem in place); mkfs.xfs leaves it out";

#[test]
fn a_plan_says_that_a_last_group_under_16_mib_is_left_out() {
    // autorewritten
    for (count, ag, log, start, note) in [
        (
            2,
            3_405_056,
            2560,
            BEHIND_VARIABLES,
            "so the restored XFS is 13 GiB (3405056 blocks) in one group, not the source's 13 GiB (3407616 blocks) in 2 groups",
        ),
        (
            3,
            1_702_528,
            LOG,
            "mkfs.xfs ",
            "so the restored XFS is 13 GiB (3405056 blocks) in 2 groups, not the source's 13 GiB (3407616 blocks) in 3 groups",
        ),
    ] {
        let dump = chimera_in_groups(count, ag, log);
        assert_empty!(crate::load::sizes::problems(&json(&dump)), "{count}");
        let b = built_from(&dump, &[]);
        assert_empty!(b.problems, "{count}");
        assert_one_is!(b.notes, &format!("{LEFT_OUT}, {note}"));
        let mkfs = mkfs_of(&b);
        assert!(mkfs.starts_with(start), "{mkfs}");
        // The dump's size: mkfs.xfs leaves the group out itself.
        let data = format!(" -d size=13957595136,agsize={} ", ag * 4096);
        assert_has!(mkfs, data);
    }
}

#[test]
fn a_plan_refuses_an_xfs_that_mkfs_xfs_would_after_the_wipe() {
    // autorewritten
    let b = built_from(&chimera_in_groups(2, 3_405_056, LOG), &[]);
    let problems = problems_with(&b, ProblemCode::Unsupported);
    assert_eq!(
        (problems.len(), b.problems.len()),
        (1, 1),
        "{:?}",
        b.problems
    );
    assert_eq!(problems[0].str_field("what"), Some("xfs_short_last_group"));
    assert_eq!(
        problems[0].text,
        format!(
            "{LEFT_OUT}, and refuses the one group of 13 GiB (3405056 blocks) left (\"Filesystem must have at least 2 superblocks for redundancy!\") once the disk is wiped: bko-holt load can't make this XFS, so it can't restore this filesystem"
        )
    );
    assert_lacks!(b.notes, "mkfs.xfs leaves it out");
}

#[test]
fn a_plan_says_nothing_of_a_last_group_of_16_mib() {
    let b = built_from(&chimera_in_groups(3, (3_407_616 - 4096) / 2, LOG), &[]);
    assert_empty!(b.problems);
    assert_lacks!(b.notes, "mkfs.xfs leaves it out");
}

// The room mkfs.xfs leaves an internal log (`xfs_log_room`; F2 of the review
// of a2d4dc7c5), against what mkfs.xfs 6.13.0 and 6.18.0 took at the most, one
// block more refused (dry runs, and real ones for the short last group).

const V5: &str = r#""crc","finobt","reflink","sparse""#;
const V5_RMAP: &str = r#""crc","finobt","rmapbt","reflink","sparse""#;

/// The log room of an XFS of 4 KiB blocks and 512-byte sectors and inodes, but
/// for CHANGES.
fn log_room(features: &str, blocks: u64, ag_blocks: u64, changes: &[(&str, &str)]) -> XfsLogRoom {
    let c = json(&format!(
        r#"{{"block_size":4096,"sector_size":512,"inode_size":512,"blocks":{blocks},"ag_blocks":{ag_blocks},"stripe_unit":0,"stripe_width":0,"features":[{features}]}}"#
    ));
    xfs_log_room(&changed(&c, changes)).expect("a room")
}

/// "internal log size 4060 too large, must be less than 4053" of a group of
/// 16 MiB: past the headers and the root inode chunk.
#[test]
fn a_log_in_group_0_leaves_room_for_the_root_inodes() {
    // autorewritten
    let r = log_room(V5, 4096, 4096, &[]);
    assert_eq!((r.group, r.group_blocks, r.room), (0, 4096, 4053));
    let stripe = |blocks: &'static str, twice: &'static str| {
        [("stripe_unit", blocks), ("stripe_width", twice)]
    };
    for (what, features, blocks, changes, room) in [
        ("rmapbt", V5_RMAP, 4096, &[][..], 4052),
        // Twice the stripe unit for the root inode chunk ("must be less
        // than 3573").
        ("a 1 MiB stripe unit", V5, 4096, &stripe("256", "512"), 3573),
        ("256 KiB", V5, 16384, &stripe("64", "128"), 16245),
        // 3 blocks more of headers ("max log size 4082" before the root
        // chunk's 32).
        ("4 KiB sectors", V5, 4096, &[("sector_size", "4096")], 4050),
        ("1 KiB inodes", V5, 8192, &[("inode_size", "1024")], 8117),
        ("2 KiB inodes", V5, 8192, &[("inode_size", "2048")], 8053),
    ] {
        let r = log_room(features, blocks, blocks, changes);
        assert_eq!(r.room, room, "{what}");
    }
}

#[test]
fn a_log_in_a_middle_group_leaves_no_room_for_root_inodes() {
    let r = log_room(V5, 3 * 16384, 16384, &[]);
    assert_eq!((r.group, r.group_blocks), (1, 16384));
    assert_eq!((r.room, r.fits), (16373, 16378));
    let r = log_room(V5_RMAP, 4 * 16384, 16384, &[]);
    assert_eq!((r.group, r.room), (2, 16372));
}

/// Past its headers, 6 blocks here (7 with rmapbt), mkfs.xfs fails writing
/// the log ("Metadata corruption detected ... `xfs_agf`").
#[test]
fn a_log_in_a_short_last_group_fits_only_past_its_headers() {
    let r = log_room(V5, 16384 + 5120, 16384, &[]);
    assert_eq!((r.group, r.group_blocks), (1, 5120));
    assert_eq!((r.room, r.fits), (16373, 5114));
    assert_eq!(log_room(V5_RMAP, 8192 + 4096, 8192, &[]).fits, 4089);
}

/// No crc: 256-byte inodes by default, and no btree roots more.
#[test]
fn a_v4_xfs_has_more_room_for_its_log() {
    // autorewritten
    for (block_size, blocks, ag_blocks, room) in [
        (4096, 4096, 4096, 4071),
        (4096, 2 * 16384, 16384, 16375),
        (1024, 16384, 16384, 16310),
    ] {
        let c = json(&format!(
            r#"{{"block_size":{block_size},"blocks":{blocks},"ag_blocks":{ag_blocks}}}"#
        ));
        let r = xfs_log_room(&c).expect("a room");
        assert_eq!(r.room, room, "{block_size} {blocks}");
    }
}

/// 64 inodes of 1024 bytes are a block.
#[test]
fn an_xfs_of_64_kib_blocks_has_a_root_inode_chunk_of_one() {
    let changes = [("block_size", "65536"), ("inode_size", "1024")];
    let crc = r#""crc""#;
    assert_eq!(log_room(crc, 4096, 4096, &changes).room, 4083);
    assert_eq!(log_room(crc, 3 * 4096, 4096, &changes).room, 4087);
}

/// mkfs.xfs rounds it, so it isn't the group it makes.
#[test]
fn no_log_room_is_told_of_a_group_that_isnt_whole_stripe_units() {
    let c = json(
        r#"{"block_size":4096,"blocks":36000,"ag_blocks":12000,"stripe_unit":64,"stripe_width":128}"#,
    );
    assert_eq!(xfs_log_room(&c), None);
}
