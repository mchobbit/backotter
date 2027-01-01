//! A filesystem, swap or an ISO image on a whole disk that has a partition
//! table too: what the restore can't make again is said by dump, and refused
//! by load before a disk is wiped.  All in dumps as they were made before
//! crate::wholedisk; what is made of such a disk since: wholeitself.rs.

use super::audit_probe::{ext4, machine, planned};
use super::{run, warning_texts};
use crate::bytes::MemSource;
use crate::json::{Value, parse};
use crate::load::Stage;
use crate::load::codes::ProblemCode;
use crate::load::commands::Built;
use crate::load::layout::Layout;
use crate::load::unmakeable::{NEWER, newer};
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::parttable::{Table, read_table};
use crate::sys::FakeRunner;
use crate::wholedisk::as_before;

const SIZE: usize = 8 << 20;
const FSTAB: &str = "/dev/sdb /srv ext4 defaults 0 2\n";
const MOUNT: &str = "23 22 8:16 / /srv rw - ext4 /dev/sdb rw\n";

fn gpt() -> Vec<u8> {
    let mut img = vec![0u8; SIZE];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
            parts: vec![(
                "0fc63daf-8483-4772-8e79-3d69d8477de4",
                "cafe0000-0000-4000-8000-000000000001",
                2048,
                4095,
                0,
                "",
            )],
        },
    );
    img
}

/// FS on the whole disk, over the start of an older GPT.
fn over(fs: &[u8]) -> Vec<u8> {
    let mut img = gpt();
    img[..34 * 512].fill(0);
    img[..fs.len()].copy_from_slice(fs);
    img
}

/// The dump of the Debian machine with sdb, IMG, whose partition from sector
/// START the kernel shows if any.
fn dump(img: &[u8], start: Option<u64>, fstab: &str, mounts: &str, swap: bool) -> Value {
    let t = machine("wholedisk", fstab, mounts);
    t.disk("sdb", "8:16", img, 512);
    if let Some(at) = start {
        t.partition("sdb", "sdb1", "8:17", 1, at, 2048, img);
    }
    if swap {
        t.file(
            "/proc/swaps",
            "Filename\tType\tSize\tUsed\tPriority\n/dev/sdb partition 8188 0 -2\n",
        );
    }
    as_before::dumps(|| run(&t, true, FakeRunner::default()))
}

fn said(v: &Value) -> Vec<String> {
    let mut w = warning_texts(v);
    w.retain(|w| w.starts_with("sdb: "));
    w
}

/// The plan's problems of sdb, by code.
fn refused(b: &Built, code: ProblemCode) -> Vec<String> {
    let p = b.coded_problems().0.into_iter();
    p.filter(|p| p.code == code && p.text.starts_with("sdb: "))
        .map(|p| p.text)
        .collect()
}

/// L's plan with `--accept-empty sdb`, sdb onto sdr.
fn with_accept_empty(l: &Layout) -> Built {
    use crate::load::{Parsed, commands, parse_args, target::Mapping};
    let Ok(Parsed::Run(o)) = parse_args(&["l.json", "--accept-empty", "sdb"].map(String::from))
    else {
        unreachable!()
    };
    let m = Mapping {
        pairs: vec![("sda".into(), "sdq".into()), ("sdb".into(), "sdr".into())],
        ..Mapping::default()
    };
    commands::build(l, &o, &m)
}

fn sdb(v: &Value) -> Value {
    let d = v.at(&["storage", "disks"]).and_then(Value::as_array);
    let d = d.unwrap().iter().find(|d| d.get_str("name") == Some("sdb"));
    d.unwrap().clone()
}

/// The GPT's backup copy is there still, so the dump has a GPT and nothing
/// of the filesystem.
#[test]
fn a_filesystem_over_an_old_gpt() {
    let img = over(&ext4(0x33, "data")[..34 * 512]);
    for (fstab, mounts, how) in [
        (FSTAB, MOUNT, "fstab mounts /srv (ext4) from it"),
        ("", MOUNT, "/srv (ext4) was mounted from it"),
        (FSTAB, "", "fstab mounts /srv (ext4) from it"),
        (
            "/dev/sdb /srv ext4 nofail 0 2\n",
            "",
            "fstab mounts /srv (ext4) from it",
        ),
    ] {
        let v = dump(&img, None, fstab, mounts, false);
        let d = sdb(&v);
        assert_eq!(
            d.at(&["partition_table", "type"]),
            Some(&Value::from("gpt"))
        );
        assert_eq!(d.get("content"), Some(&Value::Null));
        let w = said(&v);
        assert!(
            w.len() == 1
                && w[0].contains("it has a GPT, an older one's remains")
                && w[0].contains(how)
                && w[0].contains("refuses this layout unless given --accept-empty sdb"),
            "{w:?}"
        );
        let b = planned(&v);
        let p = refused(&b, ProblemCode::FsUnrecognised);
        assert!(
            p.len() == 1 && p[0].contains(how) && p[0].contains("give --accept-empty sdb"),
            "{:?}",
            b.problems
        );
    }
    // Nothing the restore would mount: said, not refused.
    for (fstab, how) in [
        ("", "(not mounted)"),
        ("/dev/sdb /srv ext4 noauto 0 2\n", "(not mounted)"),
    ] {
        let v = dump(&img, None, fstab, "", false);
        let w = said(&v);
        assert!(
            w.len() == 1
                && w[0].starts_with(&format!(
                    "sdb: ext4 is on the disk itself {how}, over a GPT"
                )),
            "{w:?}"
        );
        assert_eq!(planned(&v).problems, [""; 0], "{fstab}");
    }
    // Swap.
    let mut img = over(&[]);
    img[4096 - 10..4096].copy_from_slice(b"SWAPSPACE2");
    img[1024..1028].copy_from_slice(&1u32.to_le_bytes());
    img[1028..1032].copy_from_slice(&2047u32.to_le_bytes());
    let v = dump(&img, None, "/dev/sdb none swap sw 0 0\n", "", true);
    let w = said(&v);
    assert!(
        w.len() == 1 && w[0].contains("swap is on the disk itself (in use as swap)"),
        "{w:?}"
    );
    // Restored, it is none: the plan says so.
    let notes = |v: &Value| {
        let b = planned(v);
        assert_eq!(b.problems, [""; 0]);
        let mut n = b.notes;
        n.retain(|n| n.starts_with("sdb: it was swap on the disk itself"));
        n
    };
    // Made again with the table cleared first: mkswap keeps one it finds,
    // and the disk would be swap over a GPT again.
    let made = |n: &str, mkswap: &str| {
        n.contains(&format!(
            "(`wipefs -a DISK`, which clears the table that mkswap alone leaves, then `{mkswap}`)"
        ))
    };
    let n = notes(&v);
    assert!(
        n.len() == 1 && n[0].contains("names it (/dev/sdb)") && made(&n[0], "mkswap DISK"),
        "{n:?}"
    );
    let id = "cace72b7-e5ef-4464-a755-839d6924a81a";
    let u = format!("UUID={id}");
    let v = dump(&img, None, &format!("{u} none swap sw 0 0\n"), "", true);
    let n = notes(&v);
    assert!(
        n.len() == 1 && n[0].contains(&u) && made(&n[0], &format!("mkswap -U {id} DISK")),
        "{n:?}"
    );
    // On by hand, with no line of its own: a swap file's line, or a
    // partition's (by PARTUUID=, or udev's link of one), isn't named as the
    // disk's; a lone unresolved UUID=, LABEL= or /dev path is, and mkswap
    // gives the swap the name a tag or a by-uuid/by-label link has.
    let disk_id = "/dev/disk/by-id/ata-QEMU_HARDDISK_QM00002";
    let by_uuid = format!("/dev/disk/by-uuid/{id}");
    let by_label = "/dev/disk/by-label/my\\x20swap";
    let plain = "mkswap DISK".to_string();
    let quoted = format!("UUID=\"{id}\"");
    for (specs, named, mkswap) in [
        (vec!["/swapfile"], None, plain.clone()),
        (vec!["PARTUUID=0a0b0c0d-01"], None, plain.clone()),
        (
            vec!["/dev/disk/by-partuuid/0a0b0c0d-01"],
            None,
            plain.clone(),
        ),
        (vec!["/dev/disk/by-partlabel/swap"], None, plain.clone()),
        (
            vec!["/dev/disk/by-id/ata-QEMU_HARDDISK_QM00002-part1"],
            None,
            plain.clone(),
        ),
        (
            vec!["/dev/disk/by-path/pci-0000:00:05.0-part2"],
            None,
            plain.clone(),
        ),
        (
            vec!["/swapfile", u.as_str()],
            Some(u.as_str()),
            format!("mkswap -U {id} DISK"),
        ),
        (
            vec![quoted.as_str()],
            Some(quoted.as_str()),
            format!("mkswap -U {id} DISK"),
        ),
        (
            vec!["LABEL=my\\040swap"],
            Some("LABEL=my swap"),
            "mkswap -L 'my swap' DISK".into(),
        ),
        (
            vec![by_uuid.as_str()],
            Some(by_uuid.as_str()),
            format!("mkswap -U {id} DISK"),
        ),
        (
            vec![by_label],
            Some(by_label),
            "mkswap -L 'my swap' DISK".into(),
        ),
        (vec![disk_id], Some(disk_id), plain.clone()),
    ] {
        let fstab: String = specs
            .iter()
            .flat_map(|s| [*s, " none swap sw 0 0\n"])
            .collect();
        let v = dump(&img, None, &fstab, "", true);
        let n = notes(&v);
        assert_eq!(n.len(), 1, "{fstab}: {n:?}");
        for s in specs.iter().filter(|s| Some(**s) != named) {
            assert!(!n[0].contains(s), "{fstab}: {n:?}");
        }
        assert_eq!(
            n[0].contains("still names it"),
            named.is_some(),
            "{fstab}: {n:?}"
        );
        assert!(
            named.is_none_or(|x| n[0].contains(&format!("still names it ({x})"))),
            "{fstab}: {n:?}"
        );
        assert!(made(&n[0], &mkswap), "{fstab}: {n:?}");
    }
    let v = dump(&img, None, "", "", false);
    assert_eq!(notes(&v), [""; 0]);
    // An empty table, or a healthy one.
    let mut none = over(&[]);
    assert_eq!(said(&dump(&gpt(), Some(2048), "", "", false)), [""; 0]);
    none.fill(0);
    assert_eq!(said(&dump(&none, None, "", "", false)), [""; 0]);
}

/// A btrfs leaves the primary copy alone, and the kernel its partition.
#[test]
fn a_filesystem_beside_a_whole_gpt() {
    let img = gpt();
    let v = dump(&img, Some(2048), FSTAB, MOUNT, false);
    assert_eq!(refused(&planned(&v), ProblemCode::FsUnrecognised).len(), 1);
    assert_eq!(said(&v).len(), 1);
}

/// A healthy disk with partitions that a line of fstab names whole, which
/// nofail lets boot go on without: refused, but not for an older table.
#[test]
fn a_line_that_names_a_partitioned_disk() {
    let line = "/dev/sdb /srv ext4 nofail 0 2\n";
    let v = dump(&gpt(), Some(2048), line, "", false);
    let b = planned(&v);
    for (w, flag) in [
        (said(&v), "unless given --accept-empty sdb"),
        (
            refused(&b, ProblemCode::FsUnrecognised),
            "or give --accept-empty sdb to restore without that mount",
        ),
    ] {
        assert!(
            w.len() == 1
                && w[0].contains("fstab mounts /srv (ext4) from it")
                && w[0].contains("it has a GPT with partitions")
                && w[0].contains("name the partition in that line")
                && w[0].contains(flag),
            "{w:?}"
        );
        assert!(!w[0].contains("older") && !w[0].contains("wipefs"), "{w:?}");
    }
    // One mounted whole has an older one's.
    for fstab in [line, ""] {
        let v = dump(&gpt(), Some(2048), fstab, MOUNT, false);
        let p = refused(&planned(&v), ProblemCode::FsUnrecognised);
        assert!(p[0].contains("an older one's remains"), "{p:?}");
        assert!(said(&v)[0].contains("an older one's remains"));
    }
    // --accept-empty takes the mount away, not the partition.
    let l = Layout::from_json(v).unwrap();
    let b = with_accept_empty(&l);
    assert_eq!(b.problems, [""; 0]);
    let has = |stage, what: &str| b.stage(stage).iter().any(|c| c.shell().contains(what));
    assert!(has(Stage::Partition, "sdr") && !has(Stage::Mount, "sdr"));
}

/// --accept-empty restores with the disk left empty and unmounted.
#[test]
fn accept_empty_leaves_it_out_of_the_mounts() {
    let img = over(&ext4(0x33, "data")[..34 * 512]);
    let v = dump(&img, None, FSTAB, MOUNT, false);
    let b = with_accept_empty(&Layout::from_json(v).unwrap());
    assert_eq!(b.problems, [""; 0]);
    assert!(
        !b.stage(Stage::Mount)
            .iter()
            .any(|c| c.shell().contains("sdr"))
    );
}

fn fat(entry: Option<(u8, u32)>) -> Vec<u8> {
    let mut img = crate::probe::fat::sample::fat32(16384, 7, "DATA");
    img.resize(SIZE, 0);
    if let Some((ptype, start)) = entry {
        mbr_entry(&mut img[..512], 0, 0, ptype, start, 16384);
    }
    img
}

/// An MBR with no partition, and one whose partition is the whole disk: the
/// restore stopped at either once the disks were wiped.
#[test]
fn tables_load_cant_make() {
    let lost = {
        let mut img = gpt();
        img[512..34 * 512].fill(0);
        img[SIZE - 512..].fill(0);
        img
    };
    let empty = "sdb: its table in the dump is an MBR with no partition";
    let at_0 = "sdb: its partition sdb1 starts at sector 0";
    let line = "/dev/sdb /srv vfat defaults 0 2\n";
    let mount = "23 22 8:16 / /srv rw - vfat /dev/sdb rw\n";
    for (img, start, fstab, mounts, what) in [
        (fat(None), None, line, mount, empty),
        (fat(None), None, "", "", empty),
        (lost, None, "", "", empty),
        (fat(Some((0x0c, 0))), Some(0), line, mount, at_0),
        // An ISO image's stick, in the machine when it was dumped.
        (fat(Some((0, 0))), Some(0), "", "", at_0),
    ] {
        let v = dump(&img, start, fstab, mounts, false);
        let w = said(&v);
        let w: Vec<&String> = w.iter().filter(|w| w.starts_with(what)).collect();
        assert!(
            w.len() == 1
                && w[0].contains("--leave-out-disk sdb")
                && w[0].contains("--exclude-disk"),
            "{w:?}"
        );
        let b = planned(&v);
        let p = refused(&b, ProblemCode::Unsupported);
        assert!(
            p.len() == 1
                && p[0].starts_with(what)
                && p[0].contains("give load --leave-out-disk sdb to restore without that disk")
                // bko-rescue and the stick have no question for it.
                && p[0].contains("in a shell"),
            "{:?}",
            b.problems
        );
        assert_eq!(p[0].contains("/srv is then restored"), !mounts.is_empty());

        // Left out: said, and the other disk's commands are as they were.
        let l = Layout::from_json(v.clone()).unwrap();
        let left = l.leave_out_disks(&["sdb".to_string()]);
        assert_eq!(left.problems, [""; 0]);
        assert_eq!(left.notes.len(), 1);
        assert_eq!(
            left.notes[0].contains("it was mounted at /srv"),
            !mounts.is_empty(),
            "{:?}",
            left.notes
        );
        let without = planned(&left.layout.v);
        assert_eq!(without.problems, [""; 0]);
        // (/srv's files go where the notes say.)
        let restore = without.stage(Stage::Restore).iter();
        assert!(!restore.into_iter().any(|c| c.shell().contains("/srv")));
        for stage in [Stage::Partition, Stage::Format, Stage::Mount, Stage::Boot] {
            let of = |b: &Built| -> Vec<String> {
                let c = b.stage(stage).iter().map(crate::load::commands::Cmd::shell);
                c.filter(|c| !["sdr", "sdb", "/srv"].iter().any(|x| c.contains(x)))
                    .collect()
            };
            assert_eq!(of(&without), of(&b), "{stage:?}");
            assert!(
                without
                    .stage(stage)
                    .iter()
                    .all(|c| !c.shell().contains("sdr"))
            );
        }
    }
    // A disk with a table load makes stays in.
    let v = dump(&gpt(), Some(2048), "", "", false);
    let l = Layout::from_json(v).unwrap();
    for d in ["sda", "sdb"] {
        let left = l.leave_out_disks(&[d.to_string()]);
        assert!(left.problems[0].contains("dump this system again with --only-disk"));
    }
}

/// The dumps of the other systems, one of each and FreeBSD's kinds.
const OTHERS: [&str; 12] = [
    "freebsd15",
    "freebsd15-geli",
    "freebsd15-geli-ufs",
    "freebsd15-mirror",
    "ghostbsd26",
    "netbsd11",
    "openbsd8",
    "dragonfly6",
    "omnios60",
    "haiku6",
    "redox",
    "sculpt2610",
];

/// V, the disk N's table an MBR whose partition 2 is an extended one with a
/// FAT in logical partition 5.
fn extended_on(v: &mut Value, n: &str) {
    let part = |i: u32, start: u64, sectors: u64, rest: &str| {
        parse(&format!(
            r#"{{"name": "{n}x{i}", "number": {i}, "start_lba": {start}, "sectors": {sectors}, "size_bytes": {}, {rest}}}"#,
            sectors * 512
        ))
        .unwrap()
    };
    let disks = v.at_mut(&["storage", "disks"]);
    let d = disks
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .find(|d| d.get_str("name") == Some(n))
        .unwrap();
    d.at_mut(&["partition_table"]).unwrap().put("type", "dos");
    let parts = d.at_mut(&["partitions"]).and_then(Value::as_array_mut);
    parts.unwrap().extend([
        part(2, 63_000, 60_000, r#""type": "0x05", "extended": true"#),
        part(5, 64_000, 32_768, r#""type": "0x0c", "logical": true, "content": {"type": "vfat", "uuid": "1A2B-3C4D", "label": "DATA", "sector_size": 512, "sectors_per_cluster": 4, "fat_type": "FAT16"}"#),
    ]);
}

/// The dump NAME, a disk "extra" added to it: an MBR with a logical
/// partition, mounted at /extra (a place that none of the dumps has: one mounted over
/// another is a case of its own, other/geom.rs).
fn with_extra(name: &str) -> Value {
    let mut v = super::corpus_dump(name);
    let extra = r#"{"name": "extra", "kind": "disk", "size_bytes": 67108864, "logical_sector_size": 512, "partition_table": {"type": "dos", "sector_size": 512, "disk_signature": "1234abcd"}, "boot_code": {"kind": "none"}, "content": null, "partitions": []}"#;
    let mount = r#"{"target": "/extra", "source": "/dev/extrax5", "device": "extrax5", "fstype": "msdosfs", "options": "local"}"#;
    let line = r#"{"spec": "/dev/extrax5", "file": "/extra", "type": "msdosfs", "options": "rw", "freq": 0, "passno": 0, "resolves_to": "extrax5"}"#;
    for (list, x) in [("disks", extra), ("mounts", mount), ("fstab", line)] {
        let l = v.at_mut(&["storage", list]).and_then(Value::as_array_mut);
        l.unwrap().push(parse(x).unwrap());
    }
    extended_on(&mut v, "extra");
    v
}

/// The plan for V, each disk onto a blank one of its size, or onto one that
/// holds ON, and with ARGS: its refusals of a table, and its commands.
fn checked(v: &Value, on: &[u8], args: &[&str]) -> (Vec<String>, Vec<String>) {
    use crate::load::{Parsed, parse_args, plan};
    use crate::sys::Sys;
    let t = crate::testutil::Tree::new("extended");
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    for (i, d) in l.disks.iter().enumerate() {
        let tgt = format!("sd{}", char::from(b"qrstuvwxyz"[i]));
        t.disk(&tgt, &format!("8:{}", 16 * i), on, 512).file(
            &format!("/sys/block/{tgt}/size"),
            format!("{}\n", d.size_bytes / 512),
        );
        a.extend(["--map".into(), format!("{}={tgt}", d.name)]);
    }
    a.extend(args.iter().map(|x| (*x).to_string()));
    let Ok(Parsed::Run(o)) = parse_args(&a) else {
        panic!("{a:?}")
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let p = plan::check(&l, &o, &sys);
    let refused = p
        .problems
        .iter()
        .filter(|p| p.code == ProblemCode::Unsupported);
    let refused = refused.map(|p| format!("{}: {p}", p.str_field("disk").unwrap_or("?")));
    let cmds = p
        .built
        .stages
        .iter()
        .flat_map(|(_, c)| c.iter().map(|c| c.shell()));
    (refused.collect(), cmds.collect())
}

/// The Linux dump NAME, a disk "extra" added to it that load can't make the
/// table of, mounted at AT, by a line of fstab with OPTIONS.
fn with_empty_mbr_at(name: &str, at: &str, options: &str) -> Value {
    let mut v = super::corpus_dump(name);
    let extra = r#"{"name": "extra", "kind": "disk", "size_bytes": 68719476736, "logical_sector_size": 512, "partition_table": {"type": "dos", "sector_size": 512, "disk_signature": "1234abcd"}, "boot_code": {"kind": "none"}, "content": null, "partitions": []}"#;
    let mount = format!(
        r#"{{"target": "{at}", "path": "{at}", "source": "/dev/extra", "device": "extra", "fstype": "ext4", "options": "rw", "root": "/"}}"#
    );
    let line = format!(
        r#"{{"spec": "/dev/extra", "file": "{at}", "type": "ext4", "options": "{options}", "freq": 0, "passno": 2, "resolves_to": "extra"}}"#
    );
    for (list, x) in [
        ("disks", extra),
        ("mounts", &mount),
        ("backup_sources", &mount),
        ("fstab", &line),
    ] {
        // (An older dump has no backup_sources.)
        if let Some(l) = v.at_mut(&["storage", list]).and_then(Value::as_array_mut) {
            l.push(parse(x).unwrap());
        }
    }
    v
}

/// A disk that the initrd of NixOS or Guix System mounts by what was built
/// into it can be left out, and its files come back like any other's; dump's
/// warning, load's refusal and the note all say what the system needs before
/// it starts without that disk.  Elsewhere they say what they did.
#[test]
fn a_disk_that_a_store_systems_initrd_mounts() {
    const NIXOS: &str = "; without that disk the restored NixOS won't start by itself until its configuration is changed (with the old disk still attached it may), as its initrd mounts AT by what was built into it: start a NixOS installer with a network, mount the restored root on /mnt and its /boot (and ESP) below it, take the disk out of its configuration inside `nixos-enter`, and run `nixos-rebuild boot` there (with a flake: `--flake DIR#NAME`); editing /etc/fstab doesn't help, as NixOS makes it anew";
    const GUIX: &str = "; without that disk the restored Guix System won't start by itself until its configuration is changed (with the old disk still attached it may), as its initrd mounts AT by what was built into it: start a Guix System installer with a network, mount the restored root on /mnt and its /boot (and ESP) below it, go into it with `chroot` (its manual's \"Chrooting into an existing system\"), take the disk out of its configuration, and run `guix system reconfigure` on that there; editing /etc/fstab doesn't help, as Guix System makes it anew";
    const BY_FSTAB: &str = "; the restored fstab's lines for it stay, if it has any: take them out, or give them nofail, before booting without that disk";
    let (plain, early) = ("defaults", "x-initrd.mount,noatime");
    for (name, at, options, start) in [
        ("nixos2605", "/nix/store", early, Some(NIXOS)),
        // The store without fstab saying it.
        ("nixos2605", "/nix/store", plain, Some(NIXOS)),
        ("nixos2605", "/var/lib", early, Some(NIXOS)),
        ("nixos2605", "/var/lib/nixos", early, Some(NIXOS)),
        ("nixos2605", "/var/log", early, Some(NIXOS)),
        ("nixos2605", "/srv", plain, None),
        ("nixos2605", "/gnu/store", plain, None),
        ("guix15", "/gnu/store", plain, Some(GUIX)),
        ("guix15", "/var/lib", plain, None),
        // Nix as another system's package manager.
        ("debian13", "/nix/store", plain, None),
        ("debian13", "/data", early, None),
        ("debian13", "/var/lib", plain, None),
        ("arch", "/var/lib/pacman", plain, None),
        ("gentoo", "/var/db/pkg", plain, None),
    ] {
        let v = with_empty_mbr_at(name, at, options);
        let start = start.map(|s| s.replace("AT", at));
        let start = start.as_deref();
        let l = Layout::from_json(v.clone()).unwrap();
        let left = l.leave_out_disks(&["extra".to_string()]);
        assert_eq!(left.problems, [""; 0], "{name} {at}");
        let above = format!(
            "; it was mounted at {at}, or is by fstab: what the backup has under {at} is restored into the filesystem above, which needs the room for it{}",
            start.unwrap_or(BY_FSTAB)
        );
        assert_eq!(left.notes.len(), 1, "{name} {at}");
        assert!(
            left.notes[0].ends_with(&format!(" gets no target and isn't made{above}")),
            "{name} {at}: {:?}",
            left.notes
        );

        // The plan without the option.
        let (p, _) = checked(&v, &[], &[]);
        let way = format!(
            "give load --leave-out-disk extra to restore without that disk (what the backup has under {at} is then restored into the filesystem above){}; bko-rescue and",
            start.unwrap_or_default()
        );
        assert!(p.len() == 1 && p[0].contains(&way), "{name} {at}: {p:?}");

        let w = crate::load::unrecognised::dump_warnings(&v);
        let said = w.iter().map(|(w, _)| w);
        let said = said.filter(|w| w.starts_with("extra: its table")).last();
        let said = said.unwrap();
        let end = format!(
            "(--exclude-disk extra leaves it out){}",
            start.unwrap_or_default()
        );
        // (An older dump's has more after it.)
        assert!(
            said.contains(&end) && said.contains("won't start") == start.is_some(),
            "{name} {at}: {said}"
        );

        // Allowed: no problem, and no command is another for it.
        let without = super::corpus_dump(name);
        assert_eq!(planned(&left.layout.v).problems, [""; 0], "{name} {at}");
        let (_, cmds) = checked(&left.layout.v, &[], &[]);
        let without = checked(&without, &[], &[]).1;
        let more: Vec<&String> = cmds.iter().filter(|c| !without.contains(c)).collect();
        let less: Vec<&String> = without.iter().filter(|c| !cmds.contains(c)).collect();
        assert!(
            more.is_empty() && less.is_empty(),
            "{name} {at}: {more:#?} {less:#?}"
        );
        assert_eq!(
            crate::load::unmakeable::leave_out(&l, "extra"),
            Some(Ok(above))
        );
    }
}

/// An extended partition on another system's disk, which `write-table`
/// refuses once the disks before it are wiped (found with QA 28): the dump
/// warns, the plan refuses, and a disk the system doesn't need can be left
/// out.
#[test]
fn other_systems_extended_partitions() {
    let is = "extra: its partition extrax2 is an extended one";
    for name in OTHERS {
        let v = with_extra(name);
        let (p, _) = checked(&v, &[], &[]);
        assert!(
            p.len() == 1
                && p[0].starts_with(&format!("extra: {is}"))
                && p[0].contains("give load --leave-out-disk extra to restore without that disk (what the backup has under /extra")
                && p[0].contains("in a shell"),
            "{name}: {p:?}"
        );
        let w = crate::load::unrecognised::dump_warnings(&v);
        let w: Vec<&String> = w.iter().map(|(w, _)| w).filter(|w| w.starts_with("extra: ")).collect();
        assert!(
            w.len() == 1 && w[0].starts_with(is) && w[0].contains("--leave-out-disk extra"),
            "{name}: {w:?}"
        );
        // Left out: said, and the rest is as without that disk.
        let l = Layout::from_json(v.clone()).unwrap();
        let left = l.leave_out_disks(&["extra".to_string()]);
        assert_eq!(left.problems, [""; 0], "{name}");
        assert!(
            left.notes.len() == 1 && left.notes[0].contains("it was mounted at /extra"),
            "{name}: {:?}",
            left.notes
        );
        let without = checked(&super::corpus_dump(name), &[], &[]);
        assert_eq!(without.0, [""; 0], "{name}");
        assert_eq!(checked(&left.layout.v, &[], &[]), without, "{name}");

        // The system's own disks (each of a mirror's) aren't left out.
        let disks = super::corpus_dump(name);
        for d in disks.arr_at(&["storage", "disks"]) {
            let n = d.get_str("name").unwrap();
            let mut v = super::corpus_dump(name);
            extended_on(&mut v, n);
            let l = Layout::from_json(v.clone()).unwrap();
            let left = l.leave_out_disks(&[n.to_string()]);
            assert!(
                left.disks.is_empty() && left.problems.len() == 1,
                "{name} {n}: {:?}",
                left.problems
            );
            let (p, _) = checked(&v, &[], &[]);
            assert!(
                p.len() == 1
                    && p[0]
                        .starts_with(&format!("{n}: {n}: its partition {n}x2 is an extended one"))
                    && p[0]
                        .contains("so it can't be left out: move what its logical partitions hold"),
                "{name}: {p:?}"
            );
        }
    }
}

/// Only the partition stage writes the table: one with an extended partition
/// that is on the target already stays, and the plan is as before.
#[test]
fn an_extended_partition_already_there_is_not_refused() {
    let mut v = super::corpus_dump("openbsd8");
    extended_on(&mut v, "sd0");
    let table = v.at_mut(&["storage", "disks", "0", "partition_table"]);
    table.unwrap().put("disk_signature", "5eed0001");
    let mut img = vec![0u8; 64_000 * 512];
    img[440..444].copy_from_slice(&0x5eed_0001u32.to_le_bytes());
    let parts = v.at(&["storage", "disks", "0", "partitions"]).unwrap();
    for p in parts.as_array().unwrap() {
        let n = |k: &str| p.get_u64(k).unwrap() as u32;
        let ty = p.get_str("type").unwrap().trim_start_matches("0x");
        let ty = u8::from_str_radix(ty, 16).unwrap();
        let (at, slot, start) = match n("number") {
            5 => (63_000 * 512, 0, n("start_lba") - 63_000),
            i => (0, i as usize - 1, n("start_lba")),
        };
        mbr_entry(&mut img[at..at + 512], slot, 0, ty, start, n("sectors"));
        img[at + 510..at + 512].copy_from_slice(&[0x55, 0xaa]);
    }
    for (on, args, refused) in [
        (&[][..], &[][..], 1),
        (&[], &["--only", "plan"], 1),
        (&[], &["--only", "partition"], 1),
        (&[], &["--only", "format"], 0),
        (&img, &[], 0),
        (&img, &["--only", "plan"], 0),
        (&img, &["--only", "partition"], 1),
        (&img, &["--erase", "sdq"], 1),
    ] {
        let (p, _) = checked(&v, on, args);
        assert_eq!(p.len(), refused, "{} bytes, {args:?}: {p:?}", on.len());
    }
}

/// Whatever else `write-table` refuses of another system's table, the plan
/// refuses before the wipe, and the dump warns (QA 28; an entry past the
/// disk's end: other/haiku.rs).  But for an imaged ESP's bytes, which a bug
/// report's copy lacks: its plan is the dump's.
#[test]
fn what_write_table_refuses_the_plan_refuses() {
    let mbr = r#"{"type": "dos", "sector_size": 512, "disk_signature": "1234abcd"}"#;
    let gpt = r#"{"type": "gpt", "sector_size": 512, "disk_guid": "0a1b2c3d-4e5f-4061-8293-a4b5c6d7e8f9"}"#;
    // (extra has 131072 sectors.)
    let data = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
    for (table, ty, spans, why, way) in [
        (
            mbr,
            "0x0c",
            [(2048, 4096), (4096, 4096)],
            "MBR partitions 1 and 2 overlap",
            "correct that table on the source, then dump",
        ),
        (
            mbr,
            "0x0c",
            [(126_976, 8192), (139_264, 2048)],
            "its partitions go past the end of a disk of 64 MiB (extrax1, extrax2)",
            "use a disk of at least 69 MiB (72351744 bytes), or correct that table on the source",
        ),
        (
            gpt,
            data,
            [(2048, 4096), (8192, 122_870)],
            "partition 2 (8192..=131061) overlaps GPT metadata or exceeds device",
            "use a disk of at least 65 MiB (68152320 bytes), or correct that table on the source",
        ),
    ] {
        for name in OTHERS {
            let mut v = with_extra(name);
            let disks = v.at_mut(&["storage", "disks"]);
            let d = disks.and_then(Value::as_array_mut).unwrap().last_mut();
            let parts: Vec<String> = (1..)
                .zip(spans)
                .map(|(i, (start, sectors))| format!(r#"{{"name": "extrax{i}", "number": {i}, "start_lba": {start}, "sectors": {sectors}, "size_bytes": {}, "type": "{ty}", "uuid": "0a1b2c3d-4e5f-4061-8293-a4b5c6d7e8f{i}"}}"#, sectors * 512))
                .collect();
            let d = d.unwrap();
            d.put("partition_table", parse(table).unwrap());
            d.put(
                "partitions",
                parse(&format!("[{}]", parts.join(", "))).unwrap(),
            );
            let (p, _) = checked(&v, &[], &[]);
            assert!(
                p.len() == 1
                    && p[0].starts_with("extra: extra -> /dev/sd")
                    && p[0].contains(&format!(": {why}: "))
                    && p[0].contains(&format!("; {way}")),
                "{name}: {p:?}"
            );
            let w = crate::load::unrecognised::dump_warnings(&v);
            let w: Vec<&String> = w.iter().map(|(w, _)| w).filter(|w| w.starts_with("extra: ")).collect();
            assert!(
                w.len() == 1
                    && w[0].starts_with(&format!("extra: {why}: "))
                    && w[0].contains(&format!("; {way}")),
                "{name}: {w:?}"
            );
        }
    }

    let mut v = super::corpus_dump("omnios60");
    let warned = crate::load::unrecognised::dump_warnings(&v);
    let disks = v.at_mut(&["storage", "disks"]);
    let d = &mut disks.and_then(Value::as_array_mut).unwrap()[0];
    let parts = d.at_mut(&["partitions"]).and_then(Value::as_array_mut);
    let mut parts = parts.unwrap().iter_mut();
    let esp = parts.find(|p| p.get("esp_image").is_some()).unwrap();
    let bare = r#"[{"offset": 0, "b64_omitted": 1024}]"#;
    esp.put("esp_image", parse(bare).unwrap());
    let e = crate::load::writetable::plan(d, d.get_u64("size_bytes").unwrap()).unwrap_err();
    assert!(e.contains("bytes were left out"), "{e}");
    assert_eq!(checked(&v, &[], &[]).0, [""; 0]);
    assert_eq!(crate::load::unrecognised::dump_warnings(&v), warned);
}

/// What the system needs isn't left out.
#[test]
fn a_disk_the_system_needs_is_not_left_out() {
    let with = |at: &str, img: &[u8]| {
        let mounts = format!("23 22 8:16 / {at} rw - vfat /dev/sdb rw\n");
        dump(img, None, "", &mounts, false)
    };
    let mut cases: Vec<(Value, &str)> = ["/boot", "/boot/efi", "/usr", "/var", "/etc/x"]
        .map(|at| (with(at, &fat(None)), "the system's /"))
        .to_vec();
    for (list, x, why) in [
        (
            "md_arrays",
            r#"{"name": "md0", "md": {"members": [{"device": "sdb"}]}, "slaves": ["sdb"]}"#,
            "the md array md0 is on it",
        ),
        (
            "dm_devices",
            r#"{"name": "dm-0", "dm": {"name": "c"}, "slaves": ["sdb"]}"#,
            "the volume dm-0 is on it",
        ),
        (
            "xfs_external_logs",
            r#"{"log_device": "sdb"}"#,
            "another filesystem's log is on it",
        ),
    ] {
        let mut v = dump(&fat(None), None, "", "", false);
        let l = v.at_mut(&["storage", list]).and_then(Value::as_array_mut);
        l.unwrap().push(parse(x).unwrap());
        cases.push((v, why));
    }
    let mut v = dump(&fat(None), None, "", "", false);
    let d = v
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut);
    let d = d.unwrap().iter_mut();
    for d in d.filter(|d| d.get_str("name") == Some("sdb")) {
        d.put("content", parse(r#"{"type": "zfs_member"}"#).unwrap());
    }
    cases.push((v, "a ZFS pool's vdev is on it"));
    for (v, why) in cases {
        let l = Layout::from_json(v.clone()).unwrap();
        let left = l.leave_out_disks(&["sdb".to_string()]);
        assert!(
            left.problems.iter().any(|p| p.contains(why)),
            "{why}: {:?}",
            left.problems
        );
        assert!(left.disks.is_empty());
        let p = refused(&planned(&v), ProblemCode::Unsupported);
        assert!(
            p[0].contains(why) && p[0].contains("can't be left out"),
            "{p:?}"
        );
    }
}

/// Nor what another system needs.
#[test]
fn a_disk_another_system_needs_is_not_left_out() {
    const ST: &[&str] = &["storage"];
    const DISK: &[&str] = &["storage", "disks", "0"];
    const EXTRA: &[&str] = &["storage", "disks", "1"];
    // (dump, changes (where, key, value), why)
    for (name, changes, why) in [
        (
            "openbsd8",
            vec![(
                ST,
                "softraid_volumes",
                r#"[{"name": "sd1", "softraid": {"chunks": ["extrax5"]}}]"#,
            )],
            "the softraid volume sd1 is on it",
        ),
        (
            "openbsd8",
            vec![(
                ST,
                "softraid_volumes",
                r#"[{"name": "sd1", "softraid": {"chunks": ["sd0d"], "key_disk": "extrax5"}}]"#,
            )],
            "the softraid volume sd1 is on it",
        ),
        (
            "freebsd15",
            vec![(
                &["storage", "disks", "1", "partitions", "1"],
                "geli",
                r#"{"content": {"type": "zfs_member", "pool_name": "tank"}}"#,
            )],
            "a ZFS pool's vdev is on it",
        ),
        // By a partition of its disklabel.
        (
            "openbsd8",
            vec![
                (EXTRA, "label_partitions", r#"[{"name": "extrai"}]"#),
                (&["storage", "mounts", "1"], "device", r#""extrai""#),
                (&["storage", "mounts", "1"], "target", r#""/usr/local""#),
            ],
            "the system's /usr/local is on it",
        ),
        // By a partition of a slice's bsdlabel, or of its VTOC, which the
        // dump doesn't have.
        (
            "freebsd15",
            vec![
                (&["storage", "mounts", "1"], "device", "null"),
                (&["storage", "mounts", "1"], "source", r#""/dev/extras1a""#),
                (&["storage", "mounts", "1"], "target", r#""/usr""#),
            ],
            "the system's /usr is on it",
        ),
        (
            "freebsd15",
            vec![
                (&["storage", "fstab", "1"], "resolves_to", "null"),
                (&["storage", "fstab", "1"], "spec", r#""/dev/extras1d.eli""#),
                (&["storage", "fstab", "1"], "file", r#""/var""#),
            ],
            "the system's /var is on it",
        ),
        (
            "omnios60",
            vec![
                (&["storage", "mounts", "1"], "device", r#""extras6""#),
                (&["storage", "mounts", "1"], "target", r#""/usr""#),
            ],
            "the system's /usr is on it",
        ),
        // By a label, an id or a volume that the dump has on no disk.
        (
            "freebsd15",
            vec![
                (&["storage", "mounts", "1"], "device", "null"),
                (&["storage", "mounts", "1"], "source", r#""/dev/ufs/usr""#),
                (&["storage", "mounts", "1"], "target", r#""/usr""#),
            ],
            "the system's /usr may be on it (/dev/ufs/usr, which the dump has on no disk)",
        ),
        (
            "freebsd15",
            vec![
                (&["storage", "fstab", "1"], "resolves_to", "null"),
                (
                    &["storage", "fstab", "1"],
                    "spec",
                    r#""/dev/ufsid/5f1e28d9a7c3b604""#,
                ),
                (&["storage", "fstab", "1"], "file", r#""/var""#),
            ],
            "the system's /var may be on it (/dev/ufsid/5f1e28d9a7c3b604, which the dump has on no disk)",
        ),
        (
            "freebsd15-geli-ufs",
            vec![
                (&["storage", "fstab", "3"], "resolves_to", "null"),
                (
                    &["storage", "fstab", "3"],
                    "spec",
                    r#""/dev/label/usr.eli""#,
                ),
                (&["storage", "fstab", "3"], "file", r#""/usr""#),
            ],
            "the system's /usr may be on it (/dev/label/usr.eli, which the dump has on no disk)",
        ),
        (
            "ghostbsd26",
            vec![(
                ST,
                "backup_sources",
                r#"[{"path": "/usr/home", "source": "/dev/mirror/gm0s1e", "device": null}]"#,
            )],
            "the system's /usr/home may be on it (/dev/mirror/gm0s1e, which the dump has on no disk)",
        ),
        (
            "netbsd11",
            vec![
                (&["storage", "fstab", "1"], "resolves_to", "null"),
                (&["storage", "fstab", "1"], "spec", r#""NAME=usr""#),
                (&["storage", "fstab", "1"], "file", r#""/usr""#),
            ],
            "the system's /usr may be on it (NAME=usr, which the dump has on no disk)",
        ),
        (
            "openbsd8",
            vec![
                (&["storage", "fstab", "0"], "resolves_to", "null"),
                (
                    &["storage", "fstab", "0"],
                    "spec",
                    r#""bc000000000000ff.d""#,
                ),
                (&["storage", "fstab", "0"], "file", r#""/usr/local""#),
            ],
            "the system's /usr/local may be on it (bc000000000000ff.d, which the dump has on no disk)",
        ),
        (
            "dragonfly6",
            vec![
                (&["storage", "mounts", "1"], "device", "null"),
                (
                    &["storage", "mounts", "1"],
                    "source",
                    r#""serno/S1.s1d@USR""#,
                ),
                (&["storage", "mounts", "1"], "target", r#""/usr""#),
                (&["storage", "mounts", "1"], "fstype", r#""hammer2""#),
            ],
            "the system's /usr may be on it (serno/S1.s1d@USR, which the dump has on no disk)",
        ),
        (
            "omnios60",
            vec![
                (&["storage", "mounts", "1"], "device", "null"),
                (
                    &["storage", "mounts", "1"],
                    "source",
                    r#""/dev/md/dsk/d10""#,
                ),
                (&["storage", "mounts", "1"], "target", r#""/usr""#),
            ],
            "the system's /usr may be on it (/dev/md/dsk/d10, which the dump has on no disk)",
        ),
        (
            "netbsd11",
            vec![(
                EXTRA,
                "label_partitions",
                r#"[{"name": "extrae", "content": {"type": "zfs_member", "pool_name": "tank"}}]"#,
            )],
            "a ZFS pool's vdev is on it",
        ),
        (
            "netbsd11",
            vec![
                (DISK, "boot_code", r#"{"kind": "none"}"#),
                (EXTRA, "boot_code", r#"{"kind": "unknown"}"#),
            ],
            "the boot loader's first sector is on no other disk",
        ),
    ] {
        let mut v = with_extra(name);
        for (at, k, x) in changes {
            v.at_mut(at).unwrap().put(k, parse(x).unwrap());
        }
        let l = Layout::from_json(v.clone()).unwrap();
        let left = l.leave_out_disks(&["extra".to_string()]);
        assert_eq!(
            left.problems,
            [format!("--leave-out-disk extra: {why}")],
            "{name}"
        );
        let (p, _) = checked(&v, &[], &[]);
        let not = format!("{why}, so it can't be left out: move what");
        assert!(p.iter().any(|p| p.contains(&not)), "{name}: {p:?}");
    }
}

/// The dump NAME with the extra disk, and with /usr/obj in LIST, mounted or
/// by fstab, on X.  As the dump has it: only illumos' /dev/dsk names give a
/// device that isn't there.
fn with_obj_on(name: &str, list: &str, x: &str) -> Value {
    let mut v = with_extra(name);
    let fs = if x.contains('@') { "hammer2" } else { "ufs" };
    let dev = x.strip_prefix("/dev/dsk/");
    let dev = dev.map_or("null".to_string(), |d| format!("\"{d}\""));
    let e = format!(
        r#"{{"source": "{x}", "device": {dev}, "target": "/usr/obj", "fstype": "{fs}", "spec": "{x}", "resolves_to": {dev}, "file": "/usr/obj", "type": "{fs}", "options": "rw"}}"#
    );
    let l = v.at_mut(&["storage", list]).and_then(Value::as_array_mut);
    l.unwrap().push(parse(&e).unwrap());
    v
}

/// What is on none of the dump's disks keeps none in: a FUSE filesystem, a CD
/// drive, a disk that wasn't attached, by its plain name, a memory disk, and
/// a ZFS volume, whose pool's disks are looked at (QA 28).
#[test]
fn a_disk_isnt_needed_for_what_is_on_none_of_the_dump() {
    let mut wrong = Vec::new();
    for (name, devices) in [
        (
            "freebsd15",
            "/dev/fuse /dev/cd0 /dev/da5 /dev/da5p1 /dev/ada7s1a /dev/nvd3p2.eli /dev/md0 /dev/md12s1a /dev/zvol/zroot/obj",
        ),
        (
            "dragonfly6",
            "/dev/fuse /dev/cd0 /dev/acd0 /dev/da5s1a /dev/ad4s1d@OBJ da5s1d@OBJ /dev/md0",
        ),
        (
            "netbsd11",
            "/dev/puffs /dev/cd0a /dev/wd5e /dev/sd5a /dev/md0a",
        ),
        ("openbsd8", "/dev/cd0a /dev/sd5d /dev/wd5d /dev/rd0a"),
        (
            "omnios60",
            "/dev/fuse /dev/dsk/c9t0d0s2 /dev/dsk/c9t1d0s6 /dev/ramdisk/obj /dev/zvol/dsk/rpool/obj",
        ),
    ] {
        for x in devices.split(' ') {
            for list in ["mounts", "fstab"] {
                let v = with_obj_on(name, list, x);
                let l = Layout::from_json(v.clone()).unwrap();
                let left = l.leave_out_disks(&["extra".to_string()]);
                let (p, _) = checked(&v, &[], &[]);
                let way = "give load --leave-out-disk extra to restore without that disk";
                if !left.problems.is_empty() || !p.iter().any(|p| p.contains(way)) {
                    wrong.push(format!("{name}, {list}, {x}: {:?}", left.problems));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An image file's device keeps every disk in, for the file may be on any,
/// which the refusal says; and so does a volume, a link or an id whose name
/// begins as a drive's does (QA 28).
#[test]
fn a_disk_may_hold_the_image_file_that_the_system_is_on() {
    const FILE: &str = " is an image file's device, and that file may be there";
    const NONE: &str = ", which the dump has on no disk";
    for (name, x, how) in [
        ("netbsd11", "/dev/vnd0a", FILE),
        ("openbsd8", "/dev/vnd0a", FILE),
        ("dragonfly6", "/dev/vn0s0a", FILE),
        ("omnios60", "/dev/lofi/1", FILE),
        ("netbsd11", "/dev/raid0e", NONE),
        ("netbsd11", "/dev/cgd0a", NONE),
        ("netbsd11", "/dev/dk7", NONE),
        ("netbsd11", "NAME=cd0", NONE),
        ("openbsd8", "cd00000000000001.d", NONE),
        ("dragonfly6", "/dev/mapper/da5", NONE),
        ("dragonfly6", "serno/S1.s1d@OBJ", NONE),
        ("freebsd15", "/dev/ufs/cd0", NONE),
        ("freebsd15", "/dev/obj1", NONE),
        ("omnios60", "/dev/md/dsk/d10", NONE),
    ] {
        for list in ["mounts", "fstab"] {
            let v = with_obj_on(name, list, x);
            let l = Layout::from_json(v.clone()).unwrap();
            let left = l.leave_out_disks(&["extra".to_string()]);
            let why = format!("the system's /usr/obj may be on it ({x}{how})");
            assert_eq!(left.problems, [format!("--leave-out-disk extra: {why}")]);
            let (p, _) = checked(&v, &[], &[]);
            let not = format!("{why}, so it can't be left out: move what");
            assert!(p.iter().any(|p| p.contains(&not)), "{name}, {x}: {p:?}");
        }
    }
}

/// A name the dump doesn't have, of a disk that it has by another name or on
/// a partition it doesn't know, is on that disk: FreeBSD's nda0 is nvd0 too,
/// and sdda0 mmcsd0, and HAMMER2's comes without /dev/ (QA 28).
#[test]
fn a_disk_is_known_by_its_other_name() {
    for (name, disk, x) in [
        ("freebsd15", "nda1", "/dev/nvd1s2a"),
        ("freebsd15", "sdda1", "/dev/mmcsd1s2a.eli"),
        ("dragonfly6", "da1", "da1s5d@OBJ"),
        ("dragonfly6", "da1", "/dev/da1s5d@OBJ"),
    ] {
        for list in ["mounts", "fstab"] {
            let of = |root: &str, extra: &str| {
                let v = with_obj_on(name, list, x).compact();
                let v = v.replace("extra", extra).replace("vtbd0", root);
                let l = Layout::from_json(parse(&v.replace("vbd0", root)).unwrap()).unwrap();
                l.leave_out_disks(&[extra.to_string()]).problems
            };
            let why = format!("--leave-out-disk {disk}: the system's /usr/obj is on it");
            assert_eq!(of("root0", disk), [why], "{x} in {list}");
            // Another disk can go.
            assert_eq!(of(disk, "extra"), [""; 0], "{x} in {list}");
        }
    }
}

/// What the system doesn't need there is said, on a bsdlabel's partition too
/// (found with QA 28).
#[test]
fn a_disk_left_out_says_what_its_bsdlabel_had() {
    let mut v = with_extra("freebsd15");
    for (list, dev, name) in [
        ("mounts", "device", "source"),
        ("fstab", "resolves_to", "spec"),
    ] {
        let l = v.at_mut(&["storage", list]).and_then(Value::as_array_mut);
        let e = l.unwrap().last_mut().unwrap();
        e.put(dev, Value::Null);
        e.put(name, "/dev/extras1d");
    }
    let swap = r#"{"file": "/dev/extras1b", "size_bytes": 1048576, "device": null}"#;
    let l = v
        .at_mut(&["storage", "swaps"])
        .and_then(Value::as_array_mut);
    l.unwrap().push(parse(swap).unwrap());
    let l = Layout::from_json(v).unwrap();
    let left = l.leave_out_disks(&["extra".to_string()]);
    assert_eq!(left.problems, [""; 0]);
    let said = |x: &str| left.notes.len() == 1 && left.notes[0].contains(x);
    assert!(
        said("it was mounted at /extra") && said("it was swap"),
        "{:?}",
        left.notes
    );
}

/// The other systems' writer: it refuses a partition from sector 0, and
/// writes an MBR's boot code with the table, so one with no partition reads
/// back there and isn't refused.
#[test]
fn write_tables_own_limits() {
    let disk = |parts: &str, code: &str| {
        parse(&format!(
            r#"{{"name": "da1", "size_bytes": {SIZE}, "partition_table": {{"type": "dos", "sector_size": 512, "disk_signature": "1234abcd"}}, "boot_code": {{"kind": "unknown"{code}}}, "partitions": [{parts}]}}"#
        ))
        .unwrap()
    };
    let at_0 = disk(
        r#"{"number": 1, "start_lba": 0, "sectors": 16384, "type": "0x0c"}"#,
        "",
    );
    let e = crate::load::writetable::plan(&at_0, SIZE as u64).unwrap_err();
    assert!(e.contains("overlaps MBR"), "{e}");
    let back = |d: &Value| {
        let mut img = vec![0u8; SIZE];
        for (at, b) in crate::load::writetable::plan(d, SIZE as u64).unwrap() {
            img[at as usize..][..b.len()].copy_from_slice(&b);
        }
        read_table(&MemSource(img), 512)
    };
    assert_eq!(back(&disk("", "")).is_some(), false);
    let code = disk("", r#", "code_b64": "6zyQ""#);
    assert!(matches!(back(&code), Some(Table::Mbr(_))));
    let v = |family: &str| {
        parse(&format!(
            r#"{{"os": {{"family": "{family}"}}, "storage": {{}}}}"#
        ))
        .unwrap()
    };
    let why = |v: &Value, d: &Value| crate::load::unmakeable::why(v, d).is_some();
    assert!(why(&v("debian"), &code) && !why(&v("freebsd"), &code));
    assert!(why(&v("debian"), &at_0) && why(&v("freebsd"), &at_0));
}

pub(super) const PV0: &str = "Hc7n2maaaabbbbccccddddeeeeffffff";
pub(super) const PV1: &str = "Jd8p3nggggbbbbccccddddeeeeffffff";

/// The dm UUID of vg0's LV root (`pv`).
pub(super) const ROOT: &str =
    "LVM-Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUvr00t00aaaabbbbccccddddeeeeffffff";

/// A PV of vg0 with label ID, whose metadata has PV0 and, if TWO, PV1.
pub(super) fn pv(id: &str, two: bool) -> Vec<u8> {
    use crate::probe::lvm::sample::{METADATA, fitted, pv_with};
    let one = "pv0 {\nid = \"Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"";
    let mut text = fitted(METADATA, 16384).replace("dev_size = 31455232", "dev_size = 16384");
    assert!(text.contains(one));
    // (Not swap_1: these machines have no device for it.)
    let from = text.find("swap_1 {").unwrap();
    let to = text.find("}\n\n}\n# Generated").unwrap();
    text.replace_range(from..to, "");
    if two {
        text = text.replace(one, &format!("pv1 {{\nid = \"Jd8p3n-gggg-bbbb-cccc-dddd-eeee-ffffff\"\ndevice = \"/dev/sdc\"\nstatus = [\"ALLOCATABLE\"]\nflags = []\ndev_size = 8192\npe_start = 2048\npe_count = 0\n}}\n{one}"));
    }
    let mut img = pv_with(512, 1 << 20, &text);
    img[512 + 32..512 + 64].copy_from_slice(id.as_bytes());
    img
}

/// The dump of the Debian machine with vg0 on the whole disks PVS, its LV
/// root (on the first) mounted at /srv.
fn dump_vg(pvs: &[(&str, &[u8])]) -> Value {
    let line = "/dev/mapper/vg0-root /srv ext4 defaults 0 2\n";
    let mount = "23 22 253:0 / /srv rw - ext4 /dev/mapper/vg0-root rw\n";
    let t = machine("wholedisk-vg", line, mount);
    for (i, (name, img)) in pvs.iter().enumerate() {
        t.disk(name, &format!("8:{}", 16 * (i + 1)), img, 512);
    }
    let on = pvs[0].0;
    t.disk("dm-0", "253:0", &ext4(0x33, "data"), 512)
        .file("/sys/block/dm-0/dm/name", "vg0-root\n")
        .file("/sys/block/dm-0/dm/uuid", format!("{ROOT}\n"))
        .file(&format!("/sys/block/dm-0/slaves/{on}"), "")
        .file(&format!("/sys/block/{on}/holders/dm-0"), "")
        .symlink("/dev/mapper/vg0-root", "../dm-0");
    as_before::dumps(|| run(&t, true, FakeRunner::default()))
}

/// What `wipefs` is told: the lines of the table alone.
fn says_the_way(w: &str) -> bool {
    w.contains("`wipefs /dev/sdb` lists")
        && w.contains("`wipefs -b -f -o OFFSET /dev/sdb`")
        && w.contains("only the gpt lines")
}

/// A PV over an older GPT: the dump has the table, and not that the disk is
/// the PV.  The restore wiped the disks, and stopped at pvcreate.
#[test]
fn a_volume_group_with_a_pv_the_dump_lacks() {
    let vgs = |v: &Value| {
        let g = v.at(&["storage", "lvm", "volume_groups"]);
        g.and_then(Value::as_array).unwrap().len()
    };
    let plain = |img: &[u8]| {
        let mut whole = vec![0u8; SIZE];
        whole[..img.len()].copy_from_slice(img);
        whole
    };
    let vg0 = |v: &Value| {
        let mut p = planned(v).coded_problems().0;
        p.retain(|p| p.text.contains("volume group vg0"));
        p
    };
    let warned = |v: &Value| {
        let mut w = warning_texts(v);
        w.retain(|w| w.contains("vg0") || w.starts_with("sdb: "));
        w
    };
    // As it should be.
    let (a, b) = (pv(PV0, true), pv(PV1, true));
    let v = dump_vg(&[("sdb", &plain(&a)), ("sdc", &b)]);
    assert_eq!(planned(&v).problems, [""; 0]);
    assert_eq!(warned(&v), [""; 0]);

    // One of two is over an older GPT.
    let v = dump_vg(&[("sdb", &over(&a)), ("sdc", &b)]);
    assert_eq!(vgs(&v), 1);
    let p = vg0(&v);
    assert_eq!(p.len(), 1, "{:?}", planned(&v).problems);
    assert_eq!(p[0].code, ProblemCode::Unsupported);
    assert!(
        p[0].text.contains("its PV pv0") && says_the_way(&p[0].text),
        "{}",
        p[0].text
    );
    let w = warned(&v);
    assert!(
        w.len() == 1 && w[0].contains("its PV pv0") && says_the_way(&w[0]),
        "{w:?}"
    );

    // The only one is: the dump has no group.
    let v = dump_vg(&[("sdb", &over(&pv(PV0, false)))]);
    assert_eq!(vgs(&v), 0);
    let p = vg0(&v);
    assert!(
        p.len() == 1 && p[0].text.contains("dm-0") && says_the_way(&p[0].text),
        "{:?}",
        planned(&v).problems
    );
    assert_eq!(planned(&v).problems.len(), 1);
    let w = warned(&v);
    assert!(w.len() == 1 && says_the_way(&w[0]), "{w:?}");

    // One that is gone: no disk is named for it, and no table.
    let mut v = dump_vg(&[("sdb", &plain(&a)), ("sdc", &b)]);
    let pvs = v.at_mut(&["storage", "lvm", "volume_groups", "0", "physical_volumes"]);
    for pv in pvs.and_then(Value::as_array_mut).unwrap() {
        if pv.get_str("name") == Some("pv1") {
            pv.put("device", Value::Null);
        }
    }
    let p = vg0(&v);
    assert!(
        p.len() == 1
            && p[0].text.contains("its PV pv1")
            && p[0].text.contains("vgreduce --removemissing vg0")
            && !p[0].text.contains("wipefs"),
        "{p:?}"
    );
}

/// Wherever load refuses a disk for what an older bko-holt's dump lacks of
/// it, it says that dumping again with this one may be all it takes; never of
/// a dump that has what this one adds (`tool.features`), nor of a disk's made
/// from outside its system or of another system's, which get nothing from
/// this one either.
#[test]
fn dumping_again_is_said_of_an_older_dump_alone() {
    // An ext4 behind an MBR with no partition.
    let mut mbr = vec![0u8; SIZE];
    mbr[..4096].copy_from_slice(&ext4(0x33, "data")[..4096]);
    mbr[400] = 1;
    mbr[510..512].copy_from_slice(&[0x55, 0xaa]);
    let fs = over(&ext4(0x33, "data")[..34 * 512]);
    for (what, v) in [
        ("a filesystem", dump(&fs, None, FSTAB, MOUNT, false)),
        ("an empty MBR", dump(&mbr, None, "", "", false)),
        ("a PV", dump_vg(&[("sdb", &over(&pv(PV0, false)))])),
        (
            "one of two PVs",
            dump_vg(&[("sdb", &over(&pv(PV0, true))), ("sdc", &pv(PV1, true))]),
        ),
    ] {
        let with = |section: &str, key: &str, x: Value| {
            let mut v = v.clone();
            v.at_mut(&[section]).unwrap().put(key, x);
            planned(&v).problems
        };
        assert_eq!(v.at(&["tool", "features"]), None, "{what}");
        let old = planned(&v).problems;
        assert_eq!(old.len(), 1, "{what}: {old:?}");
        let but = old[0].strip_suffix(NEWER);
        let but = but.unwrap_or_else(|| panic!("{what}: {}", old[0]));
        assert!(!but.contains("bko-holt made this dump"), "{what}: {but}");
        let has = |f: &[&str]| with("tool", "features", Value::from(f.to_vec()));
        assert_eq!(has(&["whole_disk_content"]), [but], "{what}");
        assert_eq!(has(&["x", "whole_disk_content"]), [but], "{what}");
        assert_eq!(has(&["x"]), old, "{what}");
        assert_eq!(with("os", "read_offline", true.into()), [but], "{what}");
        // (load takes another system's dump another way: the words alone.)
        assert_eq!(newer(&v), NEWER, "{what}");
        for family in ["freebsd", "openbsd", "illumos", "haiku"] {
            let mut v = v.clone();
            v.at_mut(&["os"]).unwrap().put("family", family);
            assert_eq!(newer(&v), "", "{what}, {family}");
        }
    }
}

/// No step names a device as `<...>`, what a source device that gets none
/// here is called in one: the plan is refused, whatever made it so.
#[test]
fn no_step_without_a_device() {
    let mut v = dump(&gpt(), Some(2048), "", "", false);
    let fs = r#"{"uuid": "u", "devices": ["sdb1", "sdx9"]}"#;
    let a = v.at_mut(&["storage", "btrfs"]);
    a.and_then(Value::as_array_mut)
        .unwrap()
        .push(parse(fs).unwrap());
    let part = v.at_mut(&["storage", "disks", "1", "partitions", "0"]);
    let content = parse(r#"{"type": "btrfs", "uuid": "u", "devid": 1}"#).unwrap();
    part.unwrap().put("content", content);
    let b = planned(&v);
    assert!(
        b.problems.iter().any(|p| p.contains("sdx9")),
        "{:?}",
        b.problems
    );
}
