//! Tests of commands/partition.rs, and of zero.rs as the partition stage uses
//! it.

use super::{Dump, built, built_from, corpus, debian13_4kn_with, json, text};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::partition::{gpt_attrs, sfdisk_late_names, sfdisk_script};
use crate::load::commands::zero::zero_parts;
use crate::load::layout::{Disk, Part, Table, TableKind, sample};

#[test]
fn partition_script() {
    // autorewritten
    let partition = text(built(&[]).stage(Stage::Partition));
    assert_order!(
        partition,
        [
            "wipefs --all /dev/vdb\n",
            "label: dos\nlabel-id: 0x1f2e3d4c\n",
            "/dev/vdb1 : start=2048, size=1953792, type=83, bootable\n",
            "/dev/vdb3 : start=5861376, size=27693056, type=83\n",
        ]
    );
    assert!(partition.ends_with("udevadm settle\n"), "{partition}");
}

// What is zeroed.

/// The (seek, count) in sectors of each `dd` of CMDS, all to NODE: never to a
/// partition's node, which the kernel may still have from the old table.
#[track_caller]
fn dds(cmds: &[Cmd], node: &str) -> Vec<(u64, u64)> {
    // autorewritten
    let is_dd = |c: &&Cmd| c.argv.first().is_some_and(|a| a == "dd");
    let arg = |c: &Cmd, key: &str| {
        let mut args = c.argv.iter();
        args.find_map(|a| a.strip_prefix(key)).map(str::to_string)
    };
    let number = |text: String| text.parse::<u64>().unwrap();
    let range = |c: &Cmd| {
        assert_eq!(arg(c, "of=").as_deref(), Some(node));
        (
            arg(c, "seek=").map_or(0, number),
            arg(c, "count=").map(number).unwrap(),
        )
    };
    cmds.iter().filter(is_dd).map(range).collect()
}

/// The disk's first 4 MiB and last 1 MiB, then each new partition's,
/// all after wipefs (whose `O_EXCL` open refuses a busy disk) and before
/// sfdisk writes the table, so nothing old is on a partition when the
/// kernel first shows it, let alone when assemble or format writes to it.
#[test]
fn partition_zeroes_the_disk_then_each_new_partition() {
    // autorewritten
    let b = built(&[]);
    let partition = text(b.stage(Stage::Partition));
    assert_order!(
        partition,
        [
            "wipefs --all /dev/vdb\n",
            "dd if=/dev/zero of=/dev/vdb bs=1M count=4 conv=fsync\n",
            "sh -c 'n=$(blockdev --getsz /dev/vdb) && dd if=/dev/zero of=/dev/vdb bs=512 seek=$((n - 2048)) count=2048 conv=fsync'\n",
            "# vda1: its first 4 MiB and its last 1 MiB\n",
            "dd if=/dev/zero of=/dev/vdb bs=512 seek=2048 count=8192 conv=fsync\n",
            "dd if=/dev/zero of=/dev/vdb bs=512 seek=1953792 count=2048 conv=fsync\n",
            "dd if=/dev/zero of=/dev/vdb bs=512 seek=1955840 count=8192 conv=fsync\n",
            "dd if=/dev/zero of=/dev/vdb bs=512 seek=5859328 count=2048 conv=fsync\n",
            "dd if=/dev/zero of=/dev/vdb bs=512 seek=5861376 count=8192 conv=fsync\n",
            "dd if=/dev/zero of=/dev/vdb bs=512 seek=33552384 count=2048 conv=fsync\n",
            "udevadm settle\nsfdisk ",
        ]
    );
    // Each partition's ranges lie inside it.
    let ranges = dds(b.stage(Stage::Partition), "/dev/vdb");
    let parts = &json(&sample::bios_mbr()).layout().disks[0].parts;
    assert_eq!(ranges.len(), 1 + 2 * parts.len(), "{ranges:?}");
    for (part, ranges) in parts.iter().zip(ranges[1..].chunks(2)) {
        for (seek, count) in ranges {
            let end = part.start_lba + part.sectors;
            assert!(*seek >= part.start_lba && seek + count <= end, "{ranges:?}");
        }
    }
    // Nothing later zeroes: assemble and format write to what's clean.
    for stage in [Stage::Assemble, Stage::Format, Stage::Mount, Stage::Boot] {
        assert_lacks!(text(b.stage(stage)), "if=/dev/zero");
    }
}

/// A partition inside the disk's first 4 MiB (a 1 MiB BIOS boot) is
/// zeroed by the disk's own; one smaller than 5 MiB is zeroed whole; on
/// 4096-byte sectors the counts are the disk's sectors.
#[test]
fn partition_zeroes_small_partitions_whole() {
    // autorewritten
    let v = corpus("rocky10-lvm");
    let ranges = dds(built_from(&v, &[]).stage(Stage::Partition), "/dev/vdb");
    // vda1 is sectors 2048-4095: no dd of its own.
    assert!(!ranges.iter().any(|(seek, _)| *seek == 2048), "{ranges:?}");
    assert!(ranges.contains(&(4096, 8192)), "{ranges:?}");

    let layout = v.layout();
    let mut disk = layout.disk("vda").unwrap().clone();
    disk.sector_size = 4096;
    let part = |start_lba, sectors| Part {
        start_lba,
        sectors,
        ..disk.parts[1].clone()
    };
    // The first is 4 MiB (from 1 MiB in): all of it.  The second is 5 MiB:
    // its first 4 and its last 1.
    disk.parts = vec![part(256, 1024), part(2048, 1280)];
    let ranges = dds(&zero_parts(&disk, "/dev/vdb"), "/dev/vdb");
    assert_eq!(ranges, [(256, 1024), (2048, 1024), (3072, 256)]);
}

/// Only the disks the plan maps are zeroed: a layout's other disk,
/// mapped nowhere, is touched by nothing.
#[test]
fn partition_zeroes_only_mapped_disks() {
    let b = built_from(&corpus("debian13-stack"), &[]);
    let partition = b.stage(Stage::Partition);
    assert!(!dds(partition, "/dev/vdb").is_empty());
    let partition = text(partition);
    let sized = partition.matches("blockdev --getsz").count();
    assert_eq!(sized, 1, "{partition}");
}

// sfdisk's script.

const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const DISK_ID: &str = "BC000000-0000-4000-8000-000000000001";
const PART_ID: &str = "5e5e5e5e-0000-4000-8000-000000000001";

/// Partition NUMBER of vdb, of 1 MiB, of the type PTYPE.
fn part(number: u32, ptype: &str) -> Part {
    // autorewritten
    Part {
        number,
        name: format!("vdb{number}"),
        start_lba: 2048 * u64::from(number),
        sectors: 2048,
        ptype: ptype.into(),
        uuid: None,
        label: None,
        attributes: 0,
        bootable: false,
        extended: false,
        logical: false,
        content: Value::Null,
    }
}

/// vdb, of 1 GiB, with PARTS.
fn disk(kind: TableKind, parts: Vec<Part>) -> Disk {
    // autorewritten
    Disk {
        name: "vdb".into(),
        size_bytes: 1 << 30,
        sector_size: 512,
        model: None,
        serial: None,
        wwid: None,
        table: Some(Table {
            kind,
            id: None,
            first_usable_lba: None,
            last_usable_lba: None,
            backup_lba: None,
            entry_count: None,
        }),
        parts,
        content: Value::Null,
        used: true,
    }
}

/// A GPT of the disk GUID ID with PART.
fn gpt(id: &str, part: Part) -> Disk {
    let mut disk = disk(TableKind::Gpt, vec![part]);
    disk.table.as_mut().unwrap().id = Some(id.into());
    disk
}

#[test]
fn sfdisks_script_of_a_gpt() {
    // autorewritten
    let mut linux = part(1, LINUX);
    linux.uuid = Some(PART_ID.into());
    linux.label = Some("root".into());
    linux.attributes = 1 << 2;
    let disk = gpt(DISK_ID, linux);
    assert_eq!(
        sfdisk_script(&disk, "vda", None).unwrap(),
        "label: gpt\nlabel-id: BC000000-0000-4000-8000-000000000001\nunit: sectors\nsector-size: 512\n\n\
         /dev/vda1 : start=2048, size=2048, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, \
         uuid=5E5E5E5E-0000-4000-8000-000000000001, name=\"root\", attrs=\"LegacyBIOSBootable\"\n"
    );
}

/// The dump's GPT GUIDs, MBR type bytes and partition names go into the
/// sfdisk script as they are: one that could add a line to it (or isn't
/// what sfdisk reads there) is an error, not a script (ext-audit 005).
#[test]
fn sfdisk_script_refuses_what_would_break_a_line() {
    // autorewritten
    let refused = |disk: &Disk| sfdisk_script(disk, "vda", None).unwrap_err();
    let two_lines = "0fc63daf-8483-4772-8e79-3d69d8477de4\nlabel: dos";
    let why = refused(&gpt(two_lines, part(1, LINUX)));
    assert_eq!(why, format!("the disk GUID {two_lines:?} isn't a GUID"));
    for ptype in [two_lines, "L"] {
        let why = refused(&gpt(DISK_ID, part(1, ptype)));
        assert_eq!(why, format!("partition 1's type {ptype:?} isn't a GUID"));
    }
    for guid in [two_lines, "5e5e5e5e-0000-4000-8000-00000000000", ""] {
        let mut with_guid = part(1, LINUX);
        with_guid.uuid = Some(guid.into());
        let why = refused(&gpt(DISK_ID, with_guid));
        assert_eq!(why, format!("partition 1's GUID {guid:?} isn't a GUID"));
    }
    for name in ["a\nb", "a\rb", "a\0b", "a\"\nb", "a\\\rb"] {
        let mut named = part(1, LINUX);
        named.label = Some(name.into());
        let disk = gpt(DISK_ID, named);
        assert_eq!(
            refused(&disk),
            format!(
                "partition 1's name {name:?} has a newline, carriage return or NUL, which an sfdisk script can't hold"
            )
        );
        assert!(sfdisk_late_names(&disk, "vda").is_empty(), "{name:?}");
    }
    let mut empty = part(1, LINUX);
    empty.sectors = 0;
    assert_starts!(
        [refused(&gpt(DISK_ID, empty))],
        "the layout gives partition 1 a size of 0, which none has"
    );
}

/// A hex byte, with or without its 0x.
#[test]
fn an_mbr_type_is_a_hex_byte() {
    // autorewritten
    let script = |ptype: &str| {
        let disk = disk(TableKind::Mbr, vec![part(1, ptype)]);
        sfdisk_script(&disk, "vda", None)
    };
    for (ptype, byte) in [("0x83", "83"), ("0x0c", "0c"), ("ee", "ee")] {
        assert_eq!(
            script(ptype).unwrap(),
            format!(
                "label: dos\nunit: sectors\nsector-size: 512\n\n/dev/vda1 : start=2048, size=2048, type={byte}\n"
            )
        );
    }
    for ptype in ["0x83\nlabel: gpt", "0x100", "0x", "+8", "0x-1", LINUX] {
        let why = format!("partition 1: MBR partition type {ptype:?} isn't a hex byte");
        assert_eq!(script(ptype), Err(why));
    }
}

/// A GPT's tail past its last usable LBA, on a bigger target: kept, so the
/// script gives last-lba where the tail is longer than sfdisk's own (the
/// backup entries and header), and leaves sfdisk's default where it isn't
/// (`writetable::gpt_last_kept`).  The same size: the source's, as before.
#[test]
fn sfdisk_script_keeps_a_gpts_tail_on_a_bigger_disk() {
    // autorewritten
    const TOTAL: u64 = 2 << 21; // 2 GiB of 512-byte sectors
    // The last-lba line for a partition from START, on a target of GROWN
    // sectors more (None: the same size).
    let last_lba = |last: Option<u64>, backup: Option<u64>, start: u64, grown: Option<u64>| {
        let mut moved = part(1, LINUX);
        moved.start_lba = start;
        let mut disk = disk(TableKind::Gpt, vec![moved]);
        disk.size_bytes = TOTAL * 512;
        let table = disk.table.as_mut().unwrap();
        table.first_usable_lba = Some(40);
        table.last_usable_lba = last;
        table.backup_lba = backup;
        table.entry_count = Some(128);
        let new_end = grown.map(|sectors| (TOTAL + sectors) * 512);
        let script = sfdisk_script(&disk, "vda", new_end).unwrap();
        let head = "unit: sectors\nsector-size: 512\ntable-length: 128\nfirst-lba: 40\n";
        assert_has!(script, head);
        let line = script.lines().find_map(|l| l.strip_prefix("last-lba: "));
        line.map(|n| n.parse::<u64>().unwrap())
    };
    let end = Some(TOTAL - 1);
    for (what, last, backup, start, grown, line) in [
        (
            "FreeBSD's 40, moved by the growth",
            Some(TOTAL - 41),
            end,
            2048,
            Some(4096),
            Some(TOTAL - 41 + 4096),
        ),
        (
            "the same size",
            Some(TOTAL - 41),
            end,
            2048,
            None,
            Some(TOTAL - 41),
        ),
        (
            "sfdisk's own 33",
            Some(TOTAL - 34),
            end,
            2048,
            Some(4096),
            None,
        ),
        ("none", None, None, 2048, Some(4096), None),
        (
            "one in the backup",
            Some(TOTAL - 10),
            end,
            2048,
            Some(4096),
            None,
        ),
        // Or sfdisk would refuse it.
        (
            "a partition run into the source's tail (out of spec), one sector more",
            Some(TOTAL - 41),
            end,
            TOTAL - 38 - 2047,
            Some(1),
            Some(TOTAL - 38),
        ),
        // The tail to it is 33.
        (
            "a backup header short of the disk's end (grown without moving the table)",
            Some(TOTAL / 2 - 34),
            Some(TOTAL / 2 - 1),
            2048,
            Some(4096),
            None,
        ),
    ] {
        assert_eq!(last_lba(last, backup, start, grown), line, "{what}");
    }
}

/// OG4 H-1 (debian13-hostile): sfdisk's script parser has no escapes, so a
/// GPT name with a double quote broke the partition stage ("unsupported
/// command") and one with a backslash came back with it doubled.  Such a
/// name is left out of the script and set after it with
/// `sfdisk --part-label -- DEV N NAME` (argv, the name's bytes as they are),
/// in partition order; every other name, single quotes, commas and tabs
/// included, is still the script's.
#[test]
fn sfdisk_names_set_from_argv() {
    // autorewritten
    let names = [
        (1, Some("plain")),
        (2, Some("data, \"x\"")),
        (3, Some("C:\\x41\\")),
        (4, Some("-rf \"z")),
        (5, Some("it's, a\tb; c")),
        (6, None),
        (7, Some("\"")),
    ];
    let named = names.iter().rev().map(|(number, name)| Part {
        label: name.map(str::to_string),
        ..part(*number, LINUX)
    });
    let mut disk = disk(TableKind::Gpt, named.collect());
    let script = sfdisk_script(&disk, "vda", None).unwrap();
    let parts = script.lines().filter(|l| l.starts_with("/dev/"));
    let in_script = parts.map(|l| l.split_once(", name=").map_or("", |(_, name)| name));
    assert_eq!(
        in_script.collect::<Vec<_>>(),
        ["\"plain\"", "", "", "", "\"it's, a\tb; c\"", "", ""]
    );
    let late = sfdisk_late_names(&disk, "vda");
    assert_eq!(
        late.iter().map(|c| &c.argv[..]).collect::<Vec<_>>(),
        [
            [
                "sfdisk",
                "--part-label",
                "--",
                "/dev/vda",
                "2",
                "data, \"x\""
            ],
            ["sfdisk", "--part-label", "--", "/dev/vda", "3", "C:\\x41\\"],
            ["sfdisk", "--part-label", "--", "/dev/vda", "4", "-rf \"z"],
            ["sfdisk", "--part-label", "--", "/dev/vda", "7", "\""],
        ]
    );
    // MBR has no names; a table-less disk no commands.
    disk.table.as_mut().unwrap().kind = TableKind::Mbr;
    assert!(sfdisk_late_names(&disk, "vda").is_empty());
    disk.table = None;
    assert!(sfdisk_late_names(&disk, "vda").is_empty());
}

/// OG4 H-1 in the partition stage: right after the script that leaves them
/// out, before anything else writes the disk.
#[test]
fn partition_stage_sets_hostile_gpt_names_from_argv() {
    // autorewritten
    let b = built_from(
        &debian13_4kn_with(&[
            (r#""partlabel": "swap""#, r#""partlabel": "sw\\ap""#),
            (r#""partlabel": "root""#, r#""partlabel": "data, \"x\"""#),
        ]),
        &[],
    );
    assert_empty!(b.problems);
    let cmds = b.stage(Stage::Partition);
    let is_script = |c: &Cmd| c.argv.first().is_some_and(|a| a == "sfdisk") && c.stdin.is_some();
    let at = cmds.iter().position(is_script).unwrap();
    let script = cmds[at].stdin.as_ref().unwrap();
    assert_has!(script, ", name=\"EFI system partition\"");
    assert_lacks!(script, "sw\\ap");
    assert_lacks!(script, "data, ");
    assert_eq!(
        text(&cmds[at + 1..at + 3]),
        "# partition 2's GPT name, as the source's: it has a double quote or a backslash, which sfdisk's script can't hold as it is\n\
         sfdisk --part-label -- /dev/vdb 2 'sw\\ap'\n\
         # partition 3's GPT name, as the source's: it has a double quote or a backslash, which sfdisk's script can't hold as it is\n\
         sfdisk --part-label -- /dev/vdb 3 'data, \"x\"'\n"
    );
}

/// Every GPT attribute bit of the source's entry is one sfdisk is told:
/// 0 to 2 by name and 48 to 63 by number (60 read-only, 62 hidden and 63
/// no-automount among them); any other is refused, not dropped.
#[test]
fn gpt_attrs_keeps_every_bit_sfdisk_can_set() {
    // autorewritten
    for bit in 0..64 {
        let name = match bit {
            0 => Ok("RequiredPartition".to_string()),
            1 => Ok("NoBlockIOProtocol".to_string()),
            2 => Ok("LegacyBIOSBootable".to_string()),
            3..48 => Err(bit),
            _ => Ok(format!("GUID:{bit}")),
        };
        assert_eq!(gpt_attrs(1 << bit), name, "bit {bit}");
    }
    assert_eq!(gpt_attrs(0), Ok(String::new()));
    let names = "RequiredPartition LegacyBIOSBootable GUID:60";
    assert_eq!(gpt_attrs(1 | 1 << 2 | 1 << 60), Ok(names.into()));
}
