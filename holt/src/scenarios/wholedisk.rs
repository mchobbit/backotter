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
    use crate::probe::lvm::sample::{METADATA, pv_with};
    let one = "pv0 {\nid = \"Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"";
    let mut text = METADATA.replace("dev_size = 31455232", "dev_size = 16384");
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
