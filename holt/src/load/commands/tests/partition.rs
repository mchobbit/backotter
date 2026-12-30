//! Tests of commands/partition.rs.

use super::{built, built_from, debian13_4kn_with, text};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::partition::{gpt_attrs, sfdisk_late_names, sfdisk_script};
use crate::load::commands::zero::zero_parts;
use crate::load::layout::{Disk, Layout, Part, TableKind, sample};

#[test]
fn partition_script() {
    let b = built(&[]);
    let t = text(b.stage(Stage::Partition));
    assert!(t.contains("wipefs --all /dev/vdb\n"), "{t}");
    assert!(t.contains("label: dos\nlabel-id: 0x1f2e3d4c\n"), "{t}");
    assert!(
        t.contains("/dev/vdb1 : start=2048, size=1953792, type=83, bootable\n"),
        "{t}"
    );
    assert!(
        t.contains("/dev/vdb3 : start=5861376, size=27693056, type=83\n"),
        "{t}"
    );
    assert!(t.ends_with("udevadm settle\n"));
}

/// The (seek, count) in sectors of each dd of `dev` the commands make.
fn dds(cmds: &[Cmd], dev: &str) -> Vec<(u64, u64)> {
    let arg = |c: &Cmd, k: &str| {
        c.argv
            .iter()
            .find_map(|a| a.strip_prefix(k))
            .map(|v| v.parse::<u64>().unwrap())
    };
    cmds.iter()
        .filter(|c| {
            c.argv.first().map(String::as_str) == Some("dd")
                && c.argv.contains(&format!("of={dev}"))
        })
        .map(|c| (arg(c, "seek=").unwrap_or(0), arg(c, "count=").unwrap()))
        .collect()
}

/// The disk's first 4 MiB and last 1 MiB, then each new partition's,
/// all after wipefs (whose `O_EXCL` open refuses a busy disk) and before
/// sfdisk writes the table, so nothing old is on a partition when the
/// kernel first shows it, let alone when assemble or format writes to it.
#[test]
fn partition_zeroes_the_disk_then_each_new_partition() {
    let b = built(&[]);
    let cmds = b.stage(Stage::Partition);
    let t = text(cmds);
    let at = |needle: &str| {
        t.find(needle)
            .unwrap_or_else(|| panic!("{needle:?} not in:\n{t}"))
    };
    let order = [
        "wipefs --all /dev/vdb\n",
        "dd if=/dev/zero of=/dev/vdb bs=1M count=4 conv=fsync\n",
        "sh -c 'n=$(blockdev --getsz /dev/vdb) && dd if=/dev/zero of=/dev/vdb bs=512 seek=$((n - 2048)) count=2048 conv=fsync'\n",
        "# vda1: its first 4 MiB and its last 1 MiB\ndd if=/dev/zero of=/dev/vdb bs=512 seek=2048 count=8192 conv=fsync\n",
        "dd if=/dev/zero of=/dev/vdb bs=512 seek=1953792 count=2048 conv=fsync\n",
        "dd if=/dev/zero of=/dev/vdb bs=512 seek=1955840 count=8192 conv=fsync\n",
        "dd if=/dev/zero of=/dev/vdb bs=512 seek=5859328 count=2048 conv=fsync\n",
        "dd if=/dev/zero of=/dev/vdb bs=512 seek=5861376 count=8192 conv=fsync\n",
        "dd if=/dev/zero of=/dev/vdb bs=512 seek=33552384 count=2048 conv=fsync\n",
        "udevadm settle\nsfdisk ",
    ];
    for w in order.windows(2) {
        assert!(at(w[0]) < at(w[1]), "{:?} before {:?}:\n{t}", w[0], w[1]);
    }
    // Each partition's ranges lie inside it, on the disk's node (never
    // a partition's, which the kernel may still have from the old table).
    let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
    let parts = &l.disks[0].parts;
    let zs = dds(cmds, "/dev/vdb");
    assert_eq!(zs.len(), 1 + 2 * parts.len(), "{zs:?}");
    for &(seek, count) in &zs[1..] {
        assert!(
            parts
                .iter()
                .any(|p| seek >= p.start_lba && seek + count <= p.start_lba + p.sectors),
            "{seek}+{count} isn't inside a partition"
        );
    }
    assert!(
        !cmds.iter().any(|c| c
            .argv
            .iter()
            .any(|a| a.starts_with("of=/dev/vdb") && a != "of=/dev/vdb")),
        "{t}"
    );
    // Nothing later zeroes: assemble and format write to what's clean.
    for s in [Stage::Assemble, Stage::Format, Stage::Mount, Stage::Boot] {
        assert!(
            !text(b.stage(s)).contains("if=/dev/zero"),
            "{}",
            text(b.stage(s))
        );
    }
}

/// A partition inside the disk's first 4 MiB (a 1 MiB BIOS boot) is
/// zeroed by the disk's own; one smaller than 5 MiB is zeroed whole; on
/// 4096-byte sectors the counts are the disk's sectors.
#[test]
fn partition_zeroes_small_partitions_whole() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/rocky10-lvm/src.json"
    ))
    .unwrap();
    let b = built_from(&j, &[]);
    let zs = dds(b.stage(Stage::Partition), "/dev/vdb");
    // vda1 is sectors 2048-4095: no dd of its own.
    assert!(!zs.iter().any(|&(s, _)| s == 2048), "{zs:?}");
    assert!(zs.contains(&(4096, 8192)), "{zs:?}");
    let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
    let d = l.disk("vda").unwrap();
    let mut d4 = d.clone();
    d4.sector_size = 4096;
    d4.parts = vec![
        Part {
            start_lba: 256,
            sectors: 1024,
            ..d.parts[1].clone()
        },
        Part {
            start_lba: 2048,
            sectors: 1280,
            ..d.parts[1].clone()
        },
    ];
    let z4 = dds(&zero_parts(&d4, "/dev/vdb"), "/dev/vdb");
    // The first is 4 MiB (from 1 MiB in): all of it.  The second is 5 MiB:
    // its first 4 and its last 1.
    assert_eq!(z4, vec![(256, 1024), (2048, 1024), (3072, 256)]);
}

/// Only the disks the plan maps are zeroed: a layout's other disk,
/// mapped nowhere, is touched by nothing.
#[test]
fn partition_zeroes_only_mapped_disks() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-stack/src.json"
    ))
    .unwrap();
    let b = built_from(&j, &[]);
    let cmds = b.stage(Stage::Partition);
    let zeroed: Vec<&String> = cmds
        .iter()
        .filter(|c| c.argv.first().map(String::as_str) == Some("dd"))
        .flat_map(|c| c.argv.iter().filter(|a| a.starts_with("of=")))
        .collect();
    assert!(
        !zeroed.is_empty() && zeroed.iter().all(|a| *a == "of=/dev/vdb"),
        "{zeroed:?}"
    );
    let t = text(cmds);
    assert_eq!(t.matches("blockdev --getsz").count(), 1, "{t}");
}

/// The dump's GPT GUIDs, MBR type bytes and partition names go into the
/// sfdisk script as they are: one that could add a line to it (or isn't
/// what sfdisk reads there) is an error, not a script (ext-audit 005).
#[test]
fn sfdisk_script_refuses_what_would_break_a_line() {
    const G: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    let part = |ptype: &str| Part {
        number: 1,
        name: "vdb1".into(),
        start_lba: 2048,
        sectors: 2048,
        ptype: ptype.into(),
        uuid: Some("5e5e5e5e-0000-4000-8000-000000000001".into()),
        label: Some("a \"b\" \\ c\t".into()),
        attributes: 0,
        bootable: false,
        extended: false,
        logical: false,
        content: Value::Null,
    };
    let disk = |kind: TableKind, id: Option<&str>, p: Part| Disk {
        name: "vdb".into(),
        size_bytes: 1 << 30,
        sector_size: 512,
        model: None,
        serial: None,
        wwid: None,
        table: Some(crate::load::layout::Table {
            kind,
            id: id.map(str::to_string),
            first_usable_lba: None,
            last_usable_lba: None,
            backup_lba: None,
            entry_count: None,
        }),
        parts: vec![p],
        content: Value::Null,
        used: true,
    };
    let id = Some("BC000000-0000-4000-8000-000000000001");
    let ok = sfdisk_script(&disk(TableKind::Gpt, id, part(G)), "vda", None).unwrap();
    // Its name has a double quote and a backslash: set after the script
    // (sfdisk_late_names; sfdisk_names_set_from_argv).
    assert_eq!(
        ok,
        "label: gpt\nlabel-id: BC000000-0000-4000-8000-000000000001\nunit: sectors\nsector-size: 512\n\n\
             /dev/vda1 : start=2048, size=2048, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, \
             uuid=5E5E5E5E-0000-4000-8000-000000000001\n"
    );
    let bad = "0fc63daf-8483-4772-8e79-3d69d8477de4\nlabel: dos";
    assert!(sfdisk_script(&disk(TableKind::Gpt, Some(bad), part(G)), "vda", None).is_err());
    assert!(sfdisk_script(&disk(TableKind::Gpt, id, part(bad)), "vda", None).is_err());
    assert!(sfdisk_script(&disk(TableKind::Gpt, id, part("L")), "vda", None).is_err());
    for guid in [bad, "5e5e5e5e-0000-4000-8000-00000000000", ""] {
        let mut p = part(G);
        p.uuid = Some(guid.into());
        assert!(
            sfdisk_script(&disk(TableKind::Gpt, id, p), "vda", None).is_err(),
            "{guid:?}"
        );
    }
    for name in ["a\nb", "a\rb", "a\0b", "a\"\nb", "a\\\rb"] {
        let mut p = part(G);
        p.label = Some(name.into());
        let d = disk(TableKind::Gpt, id, p);
        let err = sfdisk_script(&d, "vda", None).unwrap_err();
        assert!(err.starts_with("partition 1's name "), "{err}");
        assert!(sfdisk_late_names(&d, "vda").is_empty(), "{name:?}");
    }
    // MBR: a type is a hex byte, with or without its 0x.
    for (ty, want) in [("0x83", "type=83"), ("0x0c", "type=0c"), ("ee", "type=ee")] {
        let script = sfdisk_script(&disk(TableKind::Mbr, None, part(ty)), "vda", None).unwrap();
        assert!(
            script.ends_with(&format!("/dev/vda1 : start=2048, size=2048, {want}\n")),
            "{script}"
        );
    }
    for ty in ["0x83\nlabel: gpt", "0x100", "0x", "+8", "0x-1", G] {
        assert!(
            sfdisk_script(&disk(TableKind::Mbr, None, part(ty)), "vda", None).is_err(),
            "{ty:?}"
        );
    }
}

/// A GPT's tail past its last usable LBA, on a bigger target: kept, so the
/// script gives last-lba where the tail is longer than sfdisk's own (the
/// backup entries and header), and leaves sfdisk's default where it isn't
/// (writetable::gpt_last_kept).  The same size: the source's, as before.
#[test]
fn sfdisk_script_keeps_a_gpts_tail_on_a_bigger_disk() {
    let total: u64 = 2 << 21; // 2 GiB of 512-byte sectors
    let disk = |last: Option<u64>, backup: Option<u64>| Disk {
        name: "vdb".into(),
        size_bytes: total * 512,
        sector_size: 512,
        model: None,
        serial: None,
        wwid: None,
        table: Some(crate::load::layout::Table {
            kind: TableKind::Gpt,
            id: None,
            first_usable_lba: Some(40),
            last_usable_lba: last,
            backup_lba: backup,
            entry_count: Some(128),
        }),
        parts: vec![Part {
            number: 1,
            name: "vdb1".into(),
            start_lba: 2048,
            sectors: 2048,
            ptype: "0fc63daf-8483-4772-8e79-3d69d8477de4".into(),
            uuid: None,
            label: None,
            attributes: 0,
            bootable: false,
            extended: false,
            logical: false,
            content: Value::Null,
        }],
        content: Value::Null,
        used: true,
    };
    let last_lba = |s: &str| {
        s.lines()
            .find_map(|l| l.strip_prefix("last-lba: "))
            .map(|n| n.parse::<u64>().unwrap())
    };
    let big = (total + 4096) * 512;
    // FreeBSD's 40: moved by the growth.
    let s = sfdisk_script(&disk(Some(total - 41), Some(total - 1)), "vda", Some(big)).unwrap();
    assert_eq!(last_lba(&s), Some(total - 41 + 4096), "{s}");
    // The same size: the source's.
    let s = sfdisk_script(&disk(Some(total - 41), Some(total - 1)), "vda", None).unwrap();
    assert_eq!(last_lba(&s), Some(total - 41), "{s}");
    // sfdisk's own 33, none, or one in the backup: sfdisk's default.
    for (last, backup) in [
        (Some(total - 34), Some(total - 1)),
        (None, None),
        (Some(total - 10), Some(total - 1)),
    ] {
        let s = sfdisk_script(&disk(last, backup), "vda", Some(big)).unwrap();
        assert_eq!(last_lba(&s), None, "{last:?} {s}");
    }
    // A partition run into the source's tail (out of spec), one sector
    // more: last-lba reaches its end, or sfdisk would refuse it.
    let mut d = disk(Some(total - 41), Some(total - 1));
    d.parts[0].start_lba = total - 38 - 2047;
    let s = sfdisk_script(&d, "vda", Some((total + 1) * 512)).unwrap();
    assert_eq!(last_lba(&s), Some(total - 38), "{s}");
    // A backup header short of the disk's end (grown without moving the
    // table): the tail to it, 33, so sfdisk's default, as before.
    let s = sfdisk_script(
        &disk(Some(total / 2 - 34), Some(total / 2 - 1)),
        "vda",
        Some(big),
    )
    .unwrap();
    assert_eq!(last_lba(&s), None, "{s}");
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
    const G: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    let names: [Option<&str>; 7] = [
        Some("plain"),
        Some("data, \"x\""),
        Some("C:\\x41\\"),
        Some("-rf \"z"),
        Some("it's, a\tb; c"),
        None,
        Some("\""),
    ];
    let parts = names
        .iter()
        .enumerate()
        .rev()
        .map(|(i, l)| Part {
            number: u32::try_from(i).unwrap() + 1,
            name: format!("vdb{}", i + 1),
            start_lba: 2048 * (i as u64 + 1),
            sectors: 2048,
            ptype: G.into(),
            uuid: None,
            label: l.map(str::to_string),
            attributes: 0,
            bootable: false,
            extended: false,
            logical: false,
            content: Value::Null,
        })
        .collect();
    let disk = |kind: TableKind, parts: Vec<Part>| Disk {
        name: "vdb".into(),
        size_bytes: 1 << 30,
        sector_size: 512,
        model: None,
        serial: None,
        wwid: None,
        table: Some(crate::load::layout::Table {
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
    };
    let d = disk(TableKind::Gpt, parts);
    let script = sfdisk_script(&d, "vda", None).unwrap();
    let names_in: Vec<&str> = script
        .lines()
        .filter(|l| l.starts_with("/dev/"))
        .map(|l| l.split_once(", name=").map_or("", |(_, n)| n))
        .collect();
    assert_eq!(
        names_in,
        ["\"plain\"", "", "", "", "\"it's, a\tb; c\"", "", ""],
        "{script}"
    );
    let late: Vec<Vec<String>> = sfdisk_late_names(&d, "vda")
        .into_iter()
        .map(|c| c.argv)
        .collect();
    let want: Vec<Vec<String>> = [
        (2, "data, \"x\""),
        (3, "C:\\x41\\"),
        (4, "-rf \"z"),
        (7, "\""),
    ]
    .iter()
    .map(|(n, l)| {
        [
            "sfdisk",
            "--part-label",
            "--",
            "/dev/vda",
            &n.to_string(),
            l,
        ]
        .iter()
        .map(ToString::to_string)
        .collect()
    })
    .collect();
    assert_eq!(late, want);
    // MBR has no names; a table-less disk no commands.
    let mut mbr = disk(TableKind::Mbr, Vec::new());
    assert!(sfdisk_late_names(&mbr, "vda").is_empty());
    mbr.table = None;
    assert!(sfdisk_late_names(&mbr, "vda").is_empty());
}

/// OG4 H-1 in the partition stage: GPT names with a double quote or a
/// backslash are set by `sfdisk --part-label` right after the script that
/// leaves them out, before anything else writes the disk.
#[test]
fn partition_stage_sets_hostile_gpt_names_from_argv() {
    let j = debian13_4kn_with(&[
        (r#""partlabel": "swap""#, r#""partlabel": "sw\\ap""#),
        (r#""partlabel": "root""#, r#""partlabel": "data, \"x\"""#),
    ]);
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let cmds = b.stage(Stage::Partition);
    let script = cmds
        .iter()
        .position(|c| c.argv.first().is_some_and(|a| a == "sfdisk") && c.stdin.is_some())
        .unwrap();
    let s = cmds[script].stdin.as_deref().unwrap();
    assert!(s.contains(", name=\"EFI system partition\""), "{s}");
    assert!(!s.contains("sw\\ap") && !s.contains("data, "), "{s}");
    let late: Vec<Vec<&str>> = cmds[script + 1..script + 3]
        .iter()
        .map(|c| c.argv.iter().map(String::as_str).collect())
        .collect();
    assert_eq!(
        late,
        [
            ["sfdisk", "--part-label", "--", "/dev/vdb", "2", "sw\\ap"],
            [
                "sfdisk",
                "--part-label",
                "--",
                "/dev/vdb",
                "3",
                "data, \"x\""
            ]
        ]
    );
    let t = text(cmds);
    assert!(
        t.contains("sfdisk --part-label -- /dev/vdb 3 'data, \"x\"'\n"),
        "{t}"
    );
}

/// Every GPT attribute bit of the source's entry is one sfdisk is told:
/// 0 to 2 by name and 48 to 63 by number (60 read-only, 62 hidden and 63
/// no-automount among them); any other is refused, not dropped.
#[test]
fn gpt_attrs_keeps_every_bit_sfdisk_can_set() {
    for (bit, name) in [
        (0, "RequiredPartition"),
        (1, "NoBlockIOProtocol"),
        (2, "LegacyBIOSBootable"),
    ] {
        assert_eq!(gpt_attrs(1 << bit), Ok(name.to_string()), "bit {bit}");
    }
    for bit in 48..64 {
        assert_eq!(gpt_attrs(1 << bit), Ok(format!("GUID:{bit}")), "bit {bit}");
    }
    for bit in 3..48 {
        assert_eq!(gpt_attrs(1 << bit), Err(bit), "bit {bit}");
    }
}
