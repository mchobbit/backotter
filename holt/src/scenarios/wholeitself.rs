//! A disk that holds a filesystem, swap, a RAID member or a PV itself comes
//! back holding just that, and no table (crate::wholedisk).  What load says
//! of an older dump of one: wholedisk.rs.

use super::audit_probe::{ext4, machine, planned};
use super::wholedisk::{PV0, ROOT, pv};
use super::{refusals, run, warning_texts};
use crate::bytes::MemSource;
use crate::json::Value;
use crate::load::codes::ProblemCode;
use crate::load::commands::{Built, Cmd};
use crate::load::layout::Layout;
use crate::load::target::{Mapping, partition_done, prepare, table_record, table_record_text};
use crate::load::unmakeable::NEWER;
use crate::load::{Options, Parsed, Stage, parse_args};
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::parttable::{Table, read_table};
use crate::probe::{bcachefs, btrfs, f2fs, fat, luks, lvm, md, misc, ufs, xfs, zfs};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;
use crate::wholedisk::as_before;

pub(super) const SIZE: usize = 8 << 20;

pub(super) fn gpt(parts: usize) -> Vec<u8> {
    gpt_of(512, parts)
}

/// A GPT for sectors of SS bytes, with PARTS partitions, each the disk's
/// second MiB.
fn gpt_of(ss: usize, parts: usize) -> Vec<u8> {
    let mut img = vec![0u8; SIZE];
    let mib = (1u64 << 20) / ss as u64;
    let part = (
        "0fc63daf-8483-4772-8e79-3d69d8477de4",
        "cafe0000-0000-4000-8000-000000000001",
        mib,
        2 * mib - 1,
        0,
        "",
    );
    let spec = GptSpec {
        disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
        parts: vec![part; parts],
    };
    write_gpt(&mut img, ss, &spec);
    img
}

/// FS over the start of an older GPT with PARTS partitions, whose backup
/// copy stays unless LOST.
fn over(fs: &[u8], parts: usize) -> Vec<u8> {
    let mut img = gpt(parts);
    img[..34 * 512].fill(0);
    img[..fs.len()].copy_from_slice(fs);
    img
}

/// A disk with a protective MBR and no GPT, FS from its byte AT.
pub(super) fn lost(at: usize, fs: &[u8]) -> Vec<u8> {
    let mut img = vec![0u8; SIZE];
    if let Some(fs) = fs.get(at..) {
        img[at..at + fs.len()].copy_from_slice(fs);
    }
    mbr_entry(&mut img[..512], 0, 0, 0xee, 1, 16383);
    img
}

/// IMG with an older btrfs's superblock, at 64 KiB.
fn old_btrfs(mut img: Vec<u8>) -> Vec<u8> {
    let b = btrfs::sample::image("b", 0);
    img[65536..b.len()].copy_from_slice(&b[65536..]);
    img
}

/// IMG's btrfs as device ID of the two it is on.
fn of_two(mut img: Vec<u8>, id: u8) -> Vec<u8> {
    let sb = &mut img[0x10000..];
    (sb[0x88], sb[0xc9], sb[0x10b]) = (2, id, id);
    img
}

/// IMG with an older md 0.90 member's superblock, 64 KiB from its end.
fn old_md090(mut img: Vec<u8>) -> Vec<u8> {
    let sb = &mut img[SIZE - 65536..];
    sb[..4].copy_from_slice(&0xa92b_4efcu32.to_le_bytes());
    sb[8..12].copy_from_slice(&90u32.to_le_bytes());
    img
}

/// IMG, a GPT of 512-byte sectors, its primary header damaged.
pub(super) fn damaged(mut img: Vec<u8>) -> Vec<u8> {
    img[512..1024].fill(0);
    img
}

/// The Debian machine with sdb.
struct M<'a> {
    img: &'a [u8],
    part: Option<u64>,
    fstab: &'a str,
    mounts: &'a str,
    /// udev's record of sdb.
    udev: &'a str,
    swap: bool,
    /// The dm UUID of dm-0, which holds sdb (an LV, a LUKS container open).
    dm: Option<&'a str>,
    /// A byte of sdb whose block of 4 KiB can't be read.
    bad: Option<u64>,
}

/// Gives DISKS of T the size, 16 GiB, that the filesystems on their images,
/// superblocks alone most of them, say they have: load refuses one bigger
/// than its disk.
pub(super) fn roomy(t: &Tree, disks: &[&str]) {
    for d in disks {
        t.file(&format!("/sys/block/{d}/size"), format!("{}\n", 32 << 20));
    }
}

fn m(img: &[u8]) -> M<'_> {
    M {
        img,
        part: None,
        fstab: "",
        mounts: "",
        udev: "",
        swap: false,
        dm: None,
        bad: None,
    }
}

impl M<'_> {
    fn dump(&self) -> Value {
        let t = machine("wholeitself", self.fstab, self.mounts);
        t.disk("sdb", "8:16", self.img, 512)
            .file("/run/udev/data/b8:16", self.udev);
        // (A FAT's image is all of it, for tests that write it back.)
        let fat = |c: &crate::probe::Content| c.kind == "vfat";
        if !crate::probe::probe_all(&MemSource(self.img.to_vec()))
            .iter()
            .any(fat)
        {
            roomy(&t, &["sdb"]);
        }
        if let Some(at) = self.part {
            t.partition("sdb", "sdb1", "8:17", 1, at, 2048, self.img);
        }
        if let Some(uuid) = self.dm {
            let name = if uuid == ROOT { "vg0-root" } else { "data" };
            t.disk("dm-0", "253:0", &vec![0u8; 1 << 20], 512)
                .file("/sys/block/dm-0/dm/name", format!("{name}\n"))
                .file("/sys/block/dm-0/dm/uuid", format!("{uuid}\n"))
                .file("/sys/block/dm-0/slaves/sdb", "")
                .file("/sys/block/sdb/holders/dm-0", "");
        }
        if self.swap {
            t.file(
                "/proc/swaps",
                "Filename\tType\tSize\tUsed\tPriority\n/dev/sdb partition 8188 0 -2\n",
            );
        }
        if let Some(at) = self.bad {
            crate::bytes::fail_read(&t.p("/dev/sdb"), at);
        }
        run(&t, true, FakeRunner::default())
    }
    fn before(&self) -> Value {
        as_before::dumps(|| self.dump())
    }
}

pub(super) fn disk<'a>(v: &'a Value, name: &str) -> &'a Value {
    let d = v.at(&["storage", "disks"]).and_then(Value::as_array);
    d.unwrap()
        .iter()
        .find(|d| d.get_str("name") == Some(name))
        .unwrap()
}

fn sdb(v: &Value) -> &Value {
    disk(v, "sdb")
}

/// The words of B's steps on the target of sdb, by stage.
fn on(b: &Built, stage: Stage, dev: &str) -> Vec<String> {
    let all = b.stage(stage).iter().map(|c| c.shell());
    all.filter(|c| c.contains(dev)).collect()
}

/// V, but for what this machine's own filesystem says, and for the features
/// that a dump `as_before` lacks.
fn text(v: &Value) -> String {
    let own = ["available_bytes", "used_bytes", "etc_origins_walk_started"];
    let v = as_before::unmarked(v.clone()).pretty();
    v.lines()
        .filter(|l| !own.iter().any(|k| l.contains(k)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` of V less its warnings.
fn silent(v: &Value) -> String {
    let mut v = v.clone();
    v.put("warnings", Vec::<Value>::new());
    text(&v)
}

/// V is sdb's content alone, of type KIND, with nothing to refuse and
/// nothing said of the disk; its plan's partition stage only wipes.
fn itself(v: &Value, kind: &str) -> Built {
    let d = sdb(v);
    assert_eq!(d.get("partition_table"), Some(&Value::Null), "{kind}");
    assert_eq!(d.at(&["content", "type"]), Some(&Value::from(kind)));
    let b = planned(v);
    assert_eq!(b.problems, [""; 0], "{kind}");
    let p = on(&b, Stage::Partition, "/dev/sdr");
    assert!(
        p.iter().any(|c| c.contains("wipefs --all"))
            && p.iter().filter(|c| c.contains("dd if=/dev/zero")).count() == 2
            && !p.iter().any(|c| c.contains("sfdisk")),
        "{kind}: {p:?}"
    );
    b
}

fn quiet(v: &Value) {
    let w = warning_texts(v);
    assert!(!w.iter().any(|w| w.starts_with("sdb")), "{w:?}");
}

/// V, whose disk or array NAME keeps a GPT that lists PARTS partitions, is
/// the dump BEFORE (`as_before`) but for what it says of NAME: that it has
/// neither those nor what is on NAME itself, KINDS.
fn has_neither(v: &Value, before: &Value, name: &str, parts: usize, kinds: &str) {
    assert_eq!(silent(v), silent(before), "{name}, {kinds}");
    let mut w = warning_texts(v);
    w.retain(|w| w.starts_with(&format!("{name}: ")));
    assert_eq!(w.len(), 1, "{kinds}: {w:?}");
    let s = if parts == 1 { "" } else { "s" };
    for x in [
        &format!(" {parts} partition{s}"),
        "this dump has none of its partitions, nothing on them is backed up, and a restore would",
        &format!("{kinds} is on {name} itself too, in use by nothing here, and isn't in this dump"),
    ] {
        assert!(w[0].contains(x), "{x}: {}", w[0]);
    }
    // Neither is called the older one, nor the table to be cleared.
    assert!(!w[0].contains("older") && !w[0].contains("wipefs"), "{w:?}");
}

const FSTAB: &str = "/dev/sdb /srv ext4 defaults 0 2\n";
const MOUNT: &str = "23 22 8:16 / /srv rw - ext4 /dev/sdb rw\n";
/// An automount that waits.
const AUTOFS: &str = "30 22 0:44 / /data rw,relatime shared:9 - autofs systemd-1 rw,fd=51,pgrp=1,timeout=0,minproto=5,maxproto=5,direct,pipe_ino=7166\n";

/// Case A: over an older GPT, whose backup copy is there still.
#[test]
fn over_an_old_gpt() {
    let e = ext4(0x33, "data");
    for parts in [0, 1] {
        let img = over(&e[..34 * 512], parts);
        let v = M {
            fstab: FSTAB,
            mounts: MOUNT,
            ..m(&img)
        }
        .dump();
        quiet(&v);
        let b = itself(&v, "ext4");
        let f = on(&b, Stage::Format, "/dev/sdr");
        assert!(
            f.iter().any(|c| c.contains("mke2fs ")
                && c.contains("-U 33333333-3333-3333-3333-333333333333")
                && c.contains("-L data")),
            "{f:?}"
        );
        assert_eq!(on(&b, Stage::Mount, "/dev/sdr").len(), 1);

        // In use by nothing: what the older table lists is said.
        let v = m(&img).dump();
        itself(&v, "ext4");
        let w = warning_texts(&v);
        let of: Vec<_> = w.iter().filter(|w| w.contains("older GPT lists")).collect();
        assert_eq!(of.len(), parts, "{w:?}");
    }
    // On an md array itself too, whose table load never makes.
    let img = over(&e[..34 * 512], 1);
    let of = || {
        let t = machine("wholeitself-md", "", "");
        t.disk("md0", "9:0", &img, 512);
        roomy(&t, &["md0"]);
        let v = run(&t, true, FakeRunner::default());
        let md = v.at(&["storage", "md_arrays"]).and_then(Value::as_array);
        md.unwrap()[0].clone()
    };
    let (new, old) = (of(), as_before::dumps(of));
    assert_eq!(new.at(&["content", "type"]), Some(&Value::from("ext4")));
    assert_eq!(new.get("partition_table"), Some(&Value::Null));
    assert_eq!(old.get("content"), Some(&Value::Null));
    let swap = misc::sample::swap(2048, "");
    let img = over(&swap[..4096], 1);
    let line = "UUID=c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf none swap sw 0 0\n";
    let v = M {
        fstab: line,
        swap: true,
        ..m(&img)
    }
    .dump();
    quiet(&v);
    let b = itself(&v, "swap");
    let f = on(&b, Stage::Format, "/dev/sdr");
    assert!(
        f[0].contains("mkswap ") && f[0].contains("c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf"),
        "{f:?}"
    );
    assert!(!b.notes.iter().any(|n| n.contains("comes back as no swap")));
}

/// Case B: a protective MBR that outlived its GPT.
#[test]
fn under_a_lost_gpts_mbr() {
    let e = ext4(0x33, "data");
    let mut btr = vec![0u8; SIZE];
    let b = btrfs::sample::image("b", 0);
    btr[..b.len()].copy_from_slice(&b);
    let mut md = md::sample::v1(SIZE, 4096, "deb13:0", 1, 0, 0);
    md[4096 + 92..4096 + 96].copy_from_slice(&1u32.to_le_bytes());
    for (kind, img) in [
        ("ext4", lost(512, &e)),
        ("btrfs", lost(512, &btr)),
        ("linux_raid_member", lost(512, &md)),
    ] {
        let machine = m(&img);
        let v = machine.dump();
        let d = sdb(&v);
        assert_eq!(d.get("partition_table"), Some(&Value::Null), "{kind}");
        assert_eq!(d.at(&["content", "type"]), Some(&Value::from(kind)));
        // As the dump was, but for the table and what was said of it.
        let old = machine.before();
        assert_eq!(sdb(&old).get("content"), d.get("content"));
        assert_eq!(
            planned(&old)
                .coded_problems()
                .0
                .iter()
                .filter(|p| p.code == ProblemCode::Unsupported)
                .count(),
            1
        );
        if kind != "linux_raid_member" {
            itself(&v, kind);
        }
    }
}

/// Case A in use through dm (an LV of a PV on the disk itself, a LUKS
/// container open), and with a LUKS header or an md 1.1 superblock, which
/// take the place of the MBR from byte 0 and so read as its code.
#[test]
fn held_or_headed_over_an_old_gpt() {
    let uuid = "4f3a0b1c-0000-4000-8000-0000000000aa";
    let luks2 = luks::sample::luks2(uuid, "");
    let mut md11 = md::sample::v1(SIZE, 0, "deb13:0", 1, 0, 0);
    md11[92..96].copy_from_slice(&1u32.to_le_bytes());
    let crypt = format!("CRYPT-LUKS2-{}-data", uuid.replace('-', ""));
    let refused = |b: &Built| {
        b.problems
            .iter()
            .any(|p| p.contains("doesn't hold a LUKS header"))
    };
    for (kind, img, dm) in [
        ("crypto_LUKS", over(&luks2, 1), Some(crypt.as_str())),
        ("LVM2_member", over(&pv(PV0, false), 1), Some(ROOT)),
        ("linux_raid_member", over(&md11[..4096], 1), None),
    ] {
        let mach = M { dm, ..m(&img) };
        let v = mach.dump();
        let d = sdb(&v);
        assert_eq!(d.get("partition_table"), Some(&Value::Null), "{kind}");
        assert_eq!(
            d.at(&["content", "type"]),
            Some(&Value::from(kind)),
            "{kind}"
        );
        let w = warning_texts(&v);
        let lists = w
            .iter()
            .filter(|w| w.contains("older GPT lists 1 partition"));
        assert_eq!(lists.count(), usize::from(dm.is_none()), "{kind} {w:?}");
        // As the dump was: the older table, and nothing on the disk.
        let old = mach.before();
        assert_eq!(sdb(&old).get("content"), Some(&Value::Null), "{kind}");
        if kind == "crypto_LUKS" {
            assert!(refused(&planned(&old)) && !refused(&planned(&v)));
        }
    }
    // An XFS's superblock is in sector 0 too, which mkfs.xfs writes whole:
    // mounted, or newer than the GPT; and with an MBR's 0x55AA there, code.
    let xfs = over(&xfs::sample::image("data")[..512], 2);
    let mounted = "23 22 8:16 / /srv rw - xfs /dev/sdb rw\n";
    for (mounts, older) in [(mounted, 0), ("", 1)] {
        let v = M {
            fstab: "/dev/sdb /srv xfs defaults 0 0\n",
            mounts,
            ..m(&xfs)
        }
        .dump();
        let d = sdb(&v);
        assert_eq!(d.get("partition_table"), Some(&Value::Null));
        assert_eq!(d.at(&["content", "type"]), Some(&Value::from("xfs")));
        let w = warning_texts(&v);
        let w: Vec<_> = w.iter().filter(|w| w.contains("GPT")).collect();
        assert_eq!(w.len(), older, "{w:?}");
        assert_eq!(planned(&v).problems, [""; 0]);
    }
    // At an md 0.90 member's start it is the array's: the disk is the member,
    // and with the array stopped, that is said.
    let half = old_md090(over(&xfs[..512], 0));
    let v = m(&half).dump();
    let d = sdb(&v);
    assert_eq!(d.get("partition_table"), Some(&Value::Null));
    assert_eq!(
        d.at(&["content", "type"]),
        Some(&Value::from("linux_raid_member"))
    );
    let w = warning_texts(&v);
    let w = of(&w, "sdb");
    assert!(
        w.len() == 1 && w[0].contains("its array isn't running"),
        "{w:?}"
    );
    let mut code = xfs;
    code[510..512].copy_from_slice(&[0x55, 0xaa]);
    let mach = M {
        mounts: mounted,
        ..m(&code)
    };
    assert_eq!(text(&mach.dump()), text(&mach.before()));
    // Code before an md 1.2 superblock, which leaves that sector alone, is
    // code: it keeps the table, one that lists nothing (and of the member,
    // `an_idle_md_member_is_always_said`).
    let mut md12 = over(&md::sample::v1(SIZE, 4096, "deb13:0", 1, 0, 0)[..8192], 0);
    let d = sdb(&m(&md12).dump()).clone();
    assert_eq!(d.get("partition_table"), Some(&Value::Null));
    assert_eq!(
        d.at(&["content", "type"]),
        Some(&Value::from("linux_raid_member"))
    );
    md12[..4].copy_from_slice(b"\x33\xc0\x8e\xd0");
    assert_eq!(silent(&m(&md12).dump()), silent(&m(&md12).before()));
    // A protective MBR written over an older LUKS header, the GPT's
    // primary copy then lost: that header is no newer than the table, which
    // stays.
    let mut under = over(&super::luks1_header(uuid), 1);
    mbr_entry(&mut under[..512], 0, 0, 0xee, 1, 16383);
    let found = crate::probe::probe_all(&MemSource(under.clone()));
    assert!(found.iter().any(|c| c.kind == "crypto_LUKS"), "{found:?}");
    let mach = m(&under);
    has_neither(&mach.dump(), &mach.before(), "sdb", 1, "crypto_LUKS");
}

/// Case A where only an fstab automount mounts the disk, which the dump
/// mounts after it has settled the disk: in use all the same, so what is
/// in use is what the disk holds, and nothing is said of the older GPT.
#[test]
fn an_automount_is_a_use() {
    let two = old_btrfs(over(&f2fs::sample::image("data", 0), 2));
    let one = over(&ext4(0x33, "data")[..34 * 512], 2);
    let f2fs = f2fs::probe(&MemSource(two.clone())).unwrap().uuid.unwrap();
    let ext4 = "33333333-3333-3333-3333-333333333333";
    let tag = |uuid: &str| format!("UUID={uuid}");
    let link = |uuid: &str| format!("/dev/disk/by-uuid/{uuid}");
    let line =
        |spec: &str, fstype: &str| format!("{spec} /data {fstype} x-systemd.automount 0 0\n");
    let udev = format!(
        "S:disk/by-id/ata-DATA\nS:disk/by-uuid/{f2fs}\nS:disk/by-uuid/{ext4}\nS:disk/by-label/data\n"
    );
    // `auto` is of the type of what the line names, or of the only thing there.
    for (img, spec, fstype, kind) in [
        (&two, tag(&f2fs), "f2fs", "f2fs"),
        (&two, tag(&f2fs), "auto", "f2fs"),
        (&two, link(&f2fs), "auto", "f2fs"),
        (&two, "/dev/sdb".into(), "f2fs", "f2fs"),
        (&two, "/dev/disk/by-id/ata-DATA".into(), "f2fs", "f2fs"),
        (&one, tag(ext4), "auto", "ext4"),
        (&one, link(ext4), "auto", "ext4"),
        (&one, "LABEL=data".into(), "auto", "ext4"),
        (&one, "/dev/disk/by-label/data".into(), "auto", "ext4"),
        (&one, "/dev/sdb".into(), "auto", "ext4"),
        (&one, "/dev/disk/by-id/ata-DATA".into(), "auto", "ext4"),
    ] {
        let what = format!("{spec} {fstype}");
        let v = M {
            fstab: &line(&spec, fstype),
            mounts: AUTOFS,
            udev: &udev,
            ..m(img)
        }
        .dump();
        let d = sdb(&v);
        assert_eq!(d.get("partition_table"), Some(&Value::Null), "{what}");
        assert_eq!(
            d.at(&["content", "type"]),
            Some(&Value::from(kind)),
            "{what}"
        );
        let w = warning_texts(&v);
        assert!(!w.iter().any(|w| w.contains("GPT")), "{what} {w:?}");
        // The dump then mounts it by that line.
        let on = format!("/data is an automount of {spec} (sdb)");
        assert!(w.iter().any(|w| w.starts_with(&on)), "{what} {w:?}");
        assert_eq!(planned(&v).problems, [""; 0], "{what}");
    }
    // Which of two `auto` is, mount can't tell either, nor is a type bko-holt
    // doesn't know that of what is there: the table stays, and load refuses
    // the disk.
    for (img, fstype) in [(&two, "auto"), (&one, "udf")] {
        let mach = M {
            fstab: &line("/dev/sdb", fstype),
            mounts: AUTOFS,
            ..m(img)
        };
        let v = mach.dump();
        assert_eq!(text(&v), text(&mach.before()), "{fstype}");
        let mut w = warning_texts(&v);
        w.retain(|w| w.starts_with("sdb"));
        assert!(
            w.len() == 1 && w[0].contains(&format!("though fstab mounts /data ({fstype}) from it")),
            "{w:?}"
        );
        let p = planned(&v).coded_problems().0;
        assert!(
            p.iter().any(|p| p.code == ProblemCode::FsUnrecognised),
            "{fstype}: {p:?}"
        );
    }
    // One that doesn't wait is no use: systemd has none there, or something
    // else is mounted over it.
    let over_it = format!("{AUTOFS}31 30 8:1 /data /data rw - ext4 /dev/sda1 rw\n");
    for mounts in ["", &over_it] {
        let v = M {
            fstab: &line("/dev/sdb", "ext4"),
            mounts,
            ..m(&one)
        }
        .dump();
        let w = warning_texts(&v);
        let of = w
            .iter()
            .filter(|w| w.contains("older GPT lists 2 partitions"));
        assert_eq!(of.count(), 1, "{mounts}: {w:?}");
    }
}

/// Of two disks with one UUID, an automount of it is a use of the one that
/// udev's link of it is, or, with no link, of the one known to have it; not of
/// the other, whose btrfs is a copy older than the GPT it was partitioned with.
/// Where the link is of that one, it keeps its table all the same: load makes
/// no two of one UUID.
#[test]
fn an_automount_of_a_uuid_two_disks_have() {
    let uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let copy = old_btrfs(damaged(gpt(3)));
    let live = old_btrfs(vec![0u8; SIZE]);
    let fstab = format!("UUID={uuid} /data btrfs x-systemd.automount 0 0\n");
    let dump = |link: &str| {
        let t = machine("wholeitself-copy", &fstab, AUTOFS);
        t.disk("sdb", "8:16", &copy, 512)
            .disk("sdc", "8:32", &live, 512);
        if !link.is_empty() {
            t.symlink(
                &format!("/dev/disk/by-uuid/{uuid}"),
                &format!("../../{link}"),
            );
        }
        run(&t, true, FakeRunner::default())
    };
    for link in ["", "sdc"] {
        let v = dump(link);
        has_neither(&v, &as_before::dumps(|| dump(link)), "sdb", 3, "btrfs");
        assert_eq!(planned(&v).problems, [""; 0], "{link}");
    }
    let v = dump("sdb");
    assert_eq!(silent(&v), silent(&as_before::dumps(|| dump("sdb"))));
    assert_eq!(planned(&v).problems, [""; 0]);
    let w = warning_texts(&v);
    let w = of(&w, "sdb");
    assert!(
        w.len() == 1 && w[0].starts_with("sdb: btrfs is on the disk itself (in use), over a GPT"),
        "{w:?}"
    );
}

/// An automount of a btrfs or bcachefs on more than one disk is a use of each
/// one, whichever of them its line names or udev's link of its UUID is.
#[test]
fn an_automount_of_a_filesystem_on_two_disks() {
    // The device ID of two, over a GPT that lists a partition.
    let btrfs = |id: u8| of_two(old_btrfs(damaged(gpt(1))), id);
    let bcachefs = |id: u8| {
        let mut img = over(&bcachefs::sample::image("c", 0), 1);
        (img[4096 + 123], img[4096 + 122]) = (2, id - 1);
        img
    };
    let uuid = [
        "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf",
        "80818283-8485-8687-8889-8a8b8c8d8e8f",
    ];
    let dump = |images: [&[u8]; 2], spec: &str, fstype: &str, link: &str| {
        let fstab = format!("{spec} /data {fstype} x-systemd.automount 0 0\n");
        let t = machine("wholeitself-two", &fstab, AUTOFS);
        t.disk("sdb", "8:16", images[0], 512)
            .disk("sdc", "8:32", images[1], 512);
        roomy(&t, &["sdb", "sdc"]);
        for u in uuid {
            t.symlink(&format!("/dev/disk/by-uuid/{u}"), &format!("../../{link}"));
        }
        run(&t, true, FakeRunner::default())
    };
    for (kind, uuid, images) in [
        ("btrfs", uuid[0], [btrfs(1), btrfs(2)]),
        ("bcachefs", uuid[1], [bcachefs(1), bcachefs(2)]),
    ] {
        let tag = format!("UUID={uuid}");
        for (spec, fstype, link) in [
            (tag.as_str(), kind, "sdb"),
            (tag.as_str(), kind, "sdc"),
            (tag.as_str(), "auto", "sdc"),
            ("/dev/sdb", kind, "sdc"),
            ("/dev/sdc", "auto", "sdc"),
        ] {
            let what = format!("{spec} {fstype}, {link}");
            let v = dump([&images[0], &images[1]], spec, fstype, link);
            // Load can't make a bcachefs on two devices.
            if kind == "bcachefs" {
                refused_but_for_accept_empty(&v, "/data", &what);
                continue;
            }
            for n in ["sdb", "sdc"] {
                let d = disk(&v, n);
                assert_eq!(d.get("partition_table"), Some(&Value::Null), "{n}: {what}");
                assert_eq!(d.at(&["content", "type"]), Some(&Value::from(kind)));
            }
            let w = warning_texts(&v);
            assert!(!w.iter().any(|w| w.contains("GPT")), "{what}: {w:?}");
        }
    }
    // Not of a copy of the one named (one device ID), nor of another btrfs,
    // nor of what is left of one that both had, where the one named has
    // another type since.
    let mut another = btrfs(2);
    another[0x10000 + 0x20] ^= 1;
    let since = old_btrfs(over(&ext4(0x33, "data")[..34 * 512], 1));
    for (img, named, kind) in [
        (btrfs(2), btrfs(2), "btrfs"),
        (btrfs(1), another, "btrfs"),
        (btrfs(1), since, "ext4"),
    ] {
        let v = dump([&img, &named], "/dev/sdc", kind, "sdc");
        let d = disk(&v, "sdc");
        assert_eq!(d.get("partition_table"), Some(&Value::Null), "{kind}");
        assert_eq!(d.at(&["content", "type"]), Some(&Value::from(kind)));
        let d = disk(&v, "sdb");
        assert!(d.at(&["partition_table", "type"]).is_some(), "{kind}");
    }
}

/// Each half of an md 0.90 mirror shows the array's ext4 at its start.  Over
/// GPTs older than both it is the member it is, whether the array runs or
/// not, whatever automount waits for that ext4, or for the disk that had the
/// name of one before: made as one each, they would be two of one UUID.
#[test]
fn an_arrays_filesystem_on_its_members() {
    let fs = ext4(0x33, "data");
    let half = old_md090(over(&fs[..34 * 512], 1));
    let uuid = "33333333-3333-3333-3333-333333333333";
    let auto = format!("UUID={uuid} /data ext4 x-systemd.automount 0 0\n");
    let old = "/dev/sdb /data ext4 x-systemd.automount 0 0\n";
    for (runs, fstab, mounts) in [
        (false, "", ""),
        (false, auto.as_str(), AUTOFS),
        (true, auto.as_str(), AUTOFS),
        (true, old, AUTOFS),
    ] {
        let what = format!("runs: {runs}, {fstab:?}");
        let t = machine("wholeitself-mirror", fstab, mounts);
        for (n, devno, slot) in [("sdb", "8:16", 0), ("sdc", "8:32", 1)] {
            t.disk(n, devno, &half, 512);
            if runs {
                t.file(&format!("/sys/block/{n}/holders/md0"), "")
                    .file(&format!("/sys/block/md0/slaves/{n}"), "")
                    .file(
                        &format!("/sys/block/md0/md/dev-{n}/slot"),
                        format!("{slot}\n"),
                    );
            }
        }
        if runs {
            t.disk("md0", "9:0", &fs, 512)
                .file("/sys/block/md0/size", "16256\n")
                .file("/sys/block/md0/md/level", "raid1\n")
                .file("/sys/block/md0/md/raid_disks", "2\n")
                .file("/sys/block/md0/md/metadata_version", "0.90\n")
                .file("/sys/block/md0/md/array_state", "clean\n");
        }
        let v = run(&t, true, FakeRunner::default());
        let w = warning_texts(&v);
        for n in ["sdb", "sdc"] {
            let d = disk(&v, n);
            assert_eq!(d.get("partition_table"), Some(&Value::Null), "{what}");
            assert_eq!(
                d.at(&["content", "type"]),
                Some(&Value::from("linux_raid_member")),
                "{what}"
            );
            // Not running, it isn't in the dump, and nor is what is on it.
            let mut w = w.iter().filter(|w| w.starts_with(&format!("{n}: ")));
            let said =
                "has linux_raid_member and not the table, nor the array, which isn't running";
            assert_eq!(w.next().is_some_and(|w| w.contains(said)), !runs, "{what}");
            assert_eq!(w.next(), None, "{what}");
        }
        let b = planned(&v);
        assert_eq!(b.problems, [""; 0], "{what}");
        // Made once, on the array.
        let made = b.stage(Stage::Format).iter().map(|c| c.shell());
        let made: Vec<_> = made.filter(|c| c.contains(uuid)).collect();
        assert_eq!(made.len(), usize::from(runs), "{what}: {made:?}");
        assert!(made.iter().all(|c| c.contains("/dev/md")), "{made:?}");
    }
}

/// IMG with a member's md 1.x superblock at AT, of an array of two.
fn md_at(mut img: Vec<u8>, at: usize) -> Vec<u8> {
    let sb = md::sample::v1(SIZE, at, "deb13:0", 1, 0, 0);
    img[at..at + 4096].copy_from_slice(&sb[at..at + 4096]);
    img
}

/// What the dump V says of NAME.
fn of<'a>(w: &'a [String], name: &str) -> Vec<&'a String> {
    let name = format!("{name}: ");
    w.iter().filter(|w| w.starts_with(&name)).collect()
}

/// A member of an array that doesn't run is in the dump alone, and a restore
/// makes nothing of it: that is said whatever an older GPT there lists, or
/// where only its protective MBR is left, or no table at all.
#[test]
fn an_idle_md_member_is_always_said() {
    let fs = ext4(0x33, "data");
    let blank = || vec![0u8; SIZE];
    let gone = |parts| over(&[], parts);
    let mut bare = over(&fs[..34 * 512], 0);
    bare[SIZE - 34 * 512..].fill(0);
    let mut code = md_at(gone(0), 4096);
    code[..4].copy_from_slice(b"\x33\xc0\x8e\xd0");
    let md = "linux_raid_member";
    let both = "linux_raid_member and ext4";
    // Whether its table stays, by the image.
    for (what, img, on, kept) in [
        ("1.2, no table", md_at(blank(), 4096), md, false),
        ("0.90 of an ext4, no table", old_md090(bare), both, false),
        (
            "1.2, a lost GPT's MBR",
            md_at(lost(512, &[]), 4096),
            md,
            false,
        ),
        ("1.2, a GPT of none", md_at(gone(0), 4096), md, false),
        ("1.1, a GPT of none", md_at(gone(0), 0), md, false),
        (
            "0.90 of an ext4, a GPT of none",
            old_md090(over(&fs[..34 * 512], 0)),
            both,
            false,
        ),
        // The GPT is good, or has a boot loader's code: it stays.
        ("0.90, a good GPT of none", old_md090(gpt(0)), md, true),
        ("1.2, code, a GPT of none", code, md, true),
    ] {
        let v = m(&img).dump();
        let d = sdb(&v);
        assert_eq!(
            d.get("partition_table").is_some_and(|t| !t.is_null()),
            kept,
            "{what}"
        );
        if !kept {
            assert_eq!(d.at(&["content", "type"]), Some(&Value::from(md)), "{what}");
        }
        let w = warning_texts(&v);
        let w = of(&w, "sdb");
        let said = format!(
            "sdb: {on} is on the disk itself, in use by nothing here: its array isn't running, so this dump has neither the array nor what is on it, and a restore makes neither; if that"
        );
        assert!(w.len() == 1 && w[0].starts_with(&said), "{what}: {w:?}");
        assert_eq!(planned(&v).problems, [""; 0], "{what}");
        // But for that, a table that stays is as before.
        if kept {
            assert_eq!(silent(&v), silent(&m(&img).before()), "{what}");
        }
    }
    // Over a GPT that lists partitions, with those (as before).
    let v = m(&md_at(gone(2), 4096)).dump();
    let w = warning_texts(&v);
    let w = of(&w, "sdb");
    assert!(
        w.len() == 1
            && w[0].contains("lists 2 partitions, which the kernel doesn't show")
            && w[0].contains("not the table, nor the array, which isn't running"),
        "{w:?}"
    );
    // On an md array too (a RAID 1+0 of two).
    let t = machine("wholeitself-nested", "", "");
    t.disk("md0", "9:0", &md_at(blank(), 4096), 512);
    let w = warning_texts(&run(&t, true, FakeRunner::default()));
    assert!(of(&w, "md0")[0].contains(": its array isn't running, so"));
}

/// Not of one whose array runs, of a disk in use as something else, or whose
/// partitions the kernel shows: what a member left there is older.
#[test]
fn an_md_member_in_use_or_long_gone_is_not_said() {
    let fs = ext4(0x33, "data");
    let mut whole = vec![0u8; SIZE];
    whole[..34 * 512].copy_from_slice(&fs[..34 * 512]);
    let (whole, parts) = (old_md090(whole), old_md090(gpt(1)));
    let swap = {
        let mut img = vec![0u8; SIZE];
        img[..4096].copy_from_slice(&misc::sample::swap(2048, "")[..4096]);
        old_md090(img)
    };
    for (what, machine) in [
        (
            "mounted",
            M {
                fstab: FSTAB,
                mounts: MOUNT,
                ..m(&whole)
            },
        ),
        (
            "swap",
            M {
                swap: true,
                ..m(&swap)
            },
        ),
        (
            "held by a volume",
            M {
                dm: Some("mpath-3600"),
                ..m(&whole)
            },
        ),
        (
            "partitions",
            M {
                part: Some(2048),
                ..m(&parts)
            },
        ),
    ] {
        let w = warning_texts(&machine.dump());
        assert!(!w.iter().any(|w| w.contains("its array")), "{what}: {w:?}");
    }
    for (img, version) in [
        (md_at(vec![0u8; SIZE], 4096), "1.2"),
        (md_at(lost(512, &[]), 4096), "1.2"),
        (old_md090(over(&fs[..34 * 512], 0)), "0.90"),
    ] {
        let t = machine("wholeitself-runs", "", "");
        t.disk("sdb", "8:16", &img, 512);
        array(&t, "md0", version, Some(&fs), &["sdb"]);
        let v = run(&t, true, FakeRunner::default());
        quiet(&v);
    }
}

/// T with the md array NAME, which has ON, if it runs, and is held by MEMBERS:
/// one that isn't started has no size.
fn array(t: &Tree, name: &str, version: &str, on: Option<&[u8]>, members: &[&str]) {
    t.disk(name, "9:0", on.unwrap_or(&[]), 512)
        .file(&format!("/sys/block/{name}/md/level"), "raid1\n")
        .file(&format!("/sys/block/{name}/md/raid_disks"), "2\n")
        .file(
            &format!("/sys/block/{name}/md/metadata_version"),
            format!("{version}\n"),
        )
        .file(
            &format!("/sys/block/{name}/md/array_state"),
            if on.is_some() {
                "clean\n"
            } else {
                "inactive\n"
            },
        );
    if on.is_some() {
        t.file(&format!("/sys/block/{name}/size"), "16256\n");
    }
    for (slot, n) in members.iter().enumerate() {
        let disk = n.trim_end_matches(char::is_numeric);
        let dir = if disk == *n {
            format!("/sys/block/{n}")
        } else {
            format!("/sys/block/{disk}/{n}")
        };
        t.file(&format!("{dir}/holders/{name}"), "")
            .file(&format!("/sys/block/{name}/slaves/{n}"), "")
            .file(
                &format!("/sys/block/{name}/md/dev-{n}/slot"),
                format!("{slot}\n"),
            );
    }
}

/// A member that was taken out of an array, or that failed: its array runs
/// without it, on the other disk.  It isn't said to be of one that doesn't
/// run, which starting would bring into the dump.
#[test]
fn a_stale_member_of_a_running_array() {
    let fs = ext4(0x33, "data");
    let blank = || vec![0u8; SIZE];
    let gone = |parts| over(&[], parts);
    let of_md0 = "it is of md0, which runs without this disk (a stale member, or a copy of one)";
    let idle = "sdc: linux_raid_member is on the disk itself, in use by nothing here";
    let short = format!("{idle}: {of_md0}, so a restore makes nothing of it; if");
    let long = format!("this dump has linux_raid_member and not the table; {of_md0}; if the part");
    let kept = format!("in use by nothing here, and isn't in this dump either: {of_md0}");
    let v12 = |img| md_at(img, 4096);
    for (version, live, stale, said) in [
        ("1.2", v12(blank()), v12(blank()), &short),
        ("1.2", v12(lost(512, &[])), v12(lost(512, &[])), &short),
        ("1.2", v12(blank()), v12(gone(0)), &short),
        ("1.2", v12(blank()), v12(gone(1)), &long),
        // (Its table stays.)
        ("0.90", old_md090(blank()), old_md090(gpt(0)), &short),
        (
            "0.90",
            old_md090(blank()),
            old_md090(damaged(gpt(1))),
            &kept,
        ),
    ] {
        for runs in [true, false] {
            let t = machine("wholeitself-stale", "", "");
            t.disk("sdb", "8:16", &live, 512)
                .disk("sdc", "8:32", &stale, 512);
            if runs {
                array(&t, "md0", version, Some(&fs), &["sdb"]);
            }
            let v = run(&t, true, FakeRunner::default());
            let w = warning_texts(&v);
            let c = of(&w, "sdc");
            assert!(c.len() == 1, "{c:?}");
            assert_eq!(c[0].contains(said.as_str()), runs, "{said}: {c:?}");
            assert_eq!(c[0].contains("start"), !runs, "{c:?}");
            assert_eq!(of(&w, "sdb").len(), usize::from(!runs), "{w:?}");
            assert_eq!(planned(&v).problems, [""; 0]);
        }
    }
    // Another array's, beside it, is of one that doesn't run.
    let mut other = v12(blank());
    other[4096 + 16] ^= 1;
    let t = machine("wholeitself-other", "", "");
    t.disk("sdb", "8:16", &v12(blank()), 512)
        .disk("sdc", "8:32", &other, 512);
    array(&t, "md0", "1.2", Some(&fs), &["sdb"]);
    let w = warning_texts(&run(&t, true, FakeRunner::default()));
    let c = of(&w, "sdc");
    assert!(
        c.len() == 1 && c[0].contains("its array isn't running"),
        "{c:?}"
    );
}

/// An array that is assembled but not started (a degraded mirror that wasn't
/// at boot) holds its members, and has no size: it isn't in the dump, and
/// that is said, of the array.
#[test]
fn an_array_that_isnt_started() {
    let fs = ext4(0x33, "data");
    let blank = || vec![0u8; SIZE];
    let gone = |parts| over(&[], parts);
    let half = old_md090(over(&fs[..34 * 512], 0));
    let said = |on: &str| {
        format!(
            "md127: an md array that is assembled but not started (on {on}): this dump has neither it nor what is on it, and a restore makes neither; if that is what is wanted, start it (`mdadm --run /dev/md127`) and dump again"
        )
    };
    for (what, version, img) in [
        ("no table", "1.2", md_at(blank(), 4096)),
        ("a GPT of none", "1.2", md_at(gone(0), 4096)),
        ("a GPT of one", "1.2", md_at(gone(1), 4096)),
        ("1.1", "1.1", md_at(gone(1), 0)),
        // Its filesystem shows at a member's start.
        ("0.90 of an ext4", "0.90", half.clone()),
    ] {
        for members in [&["sdb"][..], &["sdb", "sdc"]] {
            let dump = || {
                let t = machine("wholeitself-unstarted", "", "");
                for (n, devno) in [("sdb", "8:16"), ("sdc", "8:32")] {
                    if members.contains(&n) {
                        t.disk(n, devno, &img, 512);
                    }
                }
                array(&t, "md127", version, None, members);
                run(&t, true, FakeRunner::default())
            };
            let v = dump();
            let w = warning_texts(&v);
            assert_eq!(of(&w, "md127"), [&said(&members.join(", "))], "{what}");
            // Nothing else is said of its members, not to clear their table.
            assert!(of(&w, "sdb").is_empty(), "{what}: {w:?}");
            // But for that, the dump is as before.
            assert_eq!(silent(&v), silent(&as_before::dumps(dump)), "{what}");
        }
    }
    // On a partition too.
    let img = md_at(blank(), 4096);
    let mut disk = gpt(1);
    disk[1 << 20..(1 << 20) + 8192].copy_from_slice(&img[..8192]);
    let t = machine("wholeitself-unstarted-part", "", "");
    t.disk("sdb", "8:16", &disk, 512)
        .partition("sdb", "sdb1", "8:17", 1, 2048, 2048, &disk);
    array(&t, "md127", "1.2", None, &["sdb1"]);
    let w = warning_texts(&run(&t, true, FakeRunner::default()));
    assert_eq!(of(&w, "md127"), [&said("sdb1")]);
    // Firmware RAID's container is never started: it holds the disks of the
    // arrays in it.
    let t = machine("wholeitself-container", "", "");
    t.disk("sdb", "8:16", &blank(), 512);
    array(&t, "md127", "external:imsm", None, &["sdb"]);
    let w = warning_texts(&run(&t, true, FakeRunner::default()));
    assert!(of(&w, "md127").is_empty(), "{w:?}");
}

/// IMG with the labels of a vdev of the ZFS pool tank, which leaves a disk's
/// first 8 KiB as they are.
pub(super) fn vdev(mut img: Vec<u8>) -> Vec<u8> {
    let cfg = r#"{"version": 5000, "name": "tank", "state": 0, "txg": 4, "pool_guid": 777, "hostname": "deb13", "top_guid": 1, "guid": 1,
        "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 1, "path": "/dev/sdb", "whole_disk": 0, "ashift": 12}}"#;
    let labels = zfs::pack::vdev(SIZE, &crate::json::parse(cfg).unwrap());
    for at in zfs::label_offsets(SIZE as u64) {
        let nvlist = usize::try_from(at).unwrap() + (16 << 10);
        let to = nvlist + 8192;
        img[nvlist..to].copy_from_slice(&labels[nvlist..to]);
    }
    img
}

/// zpool and zfs where the pool tank (`vdev`) is imported, on DEV.
pub(super) fn tank(dev: &str) -> FakeRunner {
    tank_on(&[dev], &[])
}

/// `tank`, on DEVS, a mirror of them if they are several, with its CACHES.
pub(super) fn tank_on(devs: &[&str], caches: &[&str]) -> FakeRunner {
    let leaves = |devs: &[&str]| -> String {
        let leaf = |d: &&str| format!(r#""{d}": {{"name": "{d}", "vdev_type": "disk", "path": "{d}"}}"#);
        devs.iter().map(leaf).collect::<Vec<_>>().join(", ")
    };
    let lines = |indent: &str, devs: &[&str]| -> String {
        let line = |d: &&str| format!("\t{indent}{d}  ONLINE       0     0     0\n");
        devs.iter().map(line).collect()
    };
    let (mut text, mut tree) = (lines("  ", devs), leaves(devs));
    if devs.len() > 1 {
        text = lines("  ", &["mirror-0"]) + &lines("    ", devs);
        tree = format!(r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{tree}}}}}"#);
    }
    let mut more = String::new();
    if !caches.is_empty() {
        text += &format!("\tcache\n{}", lines("  ", caches));
        more = format!(r#", "l2cache": {{{}}}"#, leaves(caches));
    }
    FakeRunner::default()
        .with("zpool list -H -o name", "tank\n")
        .with("zpool list -H -o name,altroot", "tank\t-\n")
        .with(
            "zpool status -P",
            &format!("  pool: tank\n state: ONLINE\nconfig:\n\n\tNAME        STATE     READ WRITE CKSUM\n\ttank        ONLINE       0     0     0\n{text}\nerrors: No known data errors\n"),
        )
        .with(
            "zpool status -j --json-int -P tank",
            &format!(r#"{{"output_version": {{"command": "zpool status", "vers_major": 0, "vers_minor": 1}}, "pools": {{"tank": {{"name": "tank", "state": "ONLINE", "vdevs": {{"tank": {{"name": "tank", "vdev_type": "root", "vdevs": {{{tree}}}}}}}{more}}}}}}}"#),
        )
        .with(
            "zpool get -H -p -o property,value,source all tank",
            "guid\t777\t-\nashift\t12\tlocal\nfeature@async_destroy\tenabled\tlocal\n",
        )
        .with(
            "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies",
            "tank\tfilesystem\t1000\t2000\t96\tnone\ton\tno\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\n\
             tank/srv\tfilesystem\t900\t2000\t900\t/srv\ton\tyes\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\n",
        )
        .with_zfs_props("tank\tmountpoint\tnone\tlocal\ntank/srv\tmountpoint\t/srv\tlocal\n")
}

/// A ZFS pool on the disk itself: a mount names its dataset, and no device.
/// What the dump has of the disk is as it was, and it isn't said to be in use
/// by nothing, nor to have its table repaired over the pool.
#[test]
fn a_pool_in_use() {
    let dump = |img: &[u8], runner: FakeRunner| {
        let t = machine(
            "wholeitself-pool",
            "",
            "23 22 0:55 / /srv rw - zfs tank/srv rw\n",
        );
        t.disk("sdb", "8:16", img, 512)
            .file("/run/udev/data/b8:16", "S:disk/by-id/ata-DATA\n")
            .symlink("/dev/disk/by-id/ata-DATA", "../../sdb");
        run(&t, true, runner)
    };
    let grub = |mut img: Vec<u8>| {
        let code = crate::bootcode::samples::grub2_boot_img(1);
        img[..440].copy_from_slice(&code[..440]);
        img
    };
    let uuid = "4f3a0b1c-0000-4000-8000-0000000000aa";
    let mut luks = over(&[], 1);
    luks[..512].copy_from_slice(&super::luks1_header(uuid)[..512]);
    let by_none = "in use by nothing here";
    let older = |first: &str| {
        format!(
            "sdb: {first} and zfs_member is on the disk itself, in use by the ZFS pool tank, and this dump takes the disk for {first}"
        )
    };
    let over_gpt =
        "sdb: zfs_member is on the disk itself (in use by the ZFS pool tank), over a GPT";
    for (what, img, content, said) in [
        ("a GPT of one", vdev(damaged(gpt(1))), "zfs_member", None),
        ("wiped, of two", vdev(over(&[], 2)), "zfs_member", None),
        // The table stays, for the boot loader's code there.
        (
            "GRUB",
            vdev(damaged(grub(gpt(1)))),
            "",
            Some(over_gpt.into()),
        ),
        (
            "GRUB, md 0.90",
            vdev(old_md090(damaged(grub(gpt(1))))),
            "",
            Some(over_gpt.into()),
        ),
        // Another signature, looked for before the pool's.
        (
            "LUKS",
            vdev(luks),
            "crypto_LUKS",
            Some(older("crypto_LUKS")),
        ),
        (
            "md 0.90, no table",
            vdev(old_md090(vec![0u8; SIZE])),
            "linux_raid_member",
            Some(older("linux_raid_member")),
        ),
    ] {
        let mut dumps = Vec::new();
        for dev in ["/dev/sdb", "/dev/disk/by-id/ata-DATA"] {
            let v = dump(&img, tank(dev));
            let kind = sdb(&v).at(&["content", "type"]).and_then(Value::as_str);
            assert_eq!(kind.unwrap_or_default(), content, "{what}");
            let w = warning_texts(&v);
            let w = of(&w, "sdb");
            assert_eq!(w.len(), usize::from(said.is_some()), "{what}: {w:?}");
            for (w, said) in w.iter().zip(&said) {
                assert!(w.starts_with(said.as_str()), "{what}: {w}");
                assert!(!w.contains("repair the table"), "{what}: {w}");
            }
            // (All but the vdev's path, which is zpool's.)
            dumps.push(sdb(&v).clone());
        }
        // One replaced since, or tank not imported: load makes nothing of the
        // label, or refuses it, so the table stays, as before.
        for runner in [|| tank("/dev/sdc"), FakeRunner::default] {
            let v = dump(&img, runner());
            let old = as_before::dumps(|| dump(&img, runner()));
            let of_it = if content == "zfs_member" { &old } else { &v };
            assert_eq!(sdb(&v), sdb(of_it), "{what}");
            let w = warning_texts(&v);
            let w = of(&w, "sdb");
            let said = w
                .iter()
                .any(|w| w.contains(by_none) || w.contains("(not mounted)"));
            assert!(w.len() == 1 && said, "{what}: {w:?}");
            assert_eq!(planned(&v).problems, planned(&old).problems, "{what}");
        }
        assert_eq!(dumps[0], dumps[1], "{what}");
    }
}

/// A pool straight on an md array, over an older GPT that lists a partition
/// and has GRUB's code: the table stays, and the dump has that alone.  It is
/// said of the array too, once, that the pool isn't in the dump, whether zpool
/// tells of the pool or not, and never that nothing uses the array.
#[test]
fn a_pool_on_an_array_under_a_kept_table() {
    let tank = || tank("/dev/md0");
    let dump = |img: &[u8], runner: FakeRunner| {
        let t = machine("wholeitself-pool-md", "", "");
        t.file("/sys/module/zfs/version", "2.4.4\n");
        for (n, no) in [("sdb", "8:16"), ("sdc", "8:32")] {
            t.disk(n, no, &md_at(vec![0u8; SIZE], 4096), 512);
        }
        array(&t, "md0", "1.2", Some(img), &["sdb", "sdc"]);
        run(&t, true, runner)
    };
    let grub = |parts| {
        let mut img = damaged(gpt(parts));
        img[..440].copy_from_slice(&crate::bootcode::samples::grub2_boot_img(1)[..440]);
        img
    };
    let (known, unknown) = (
        "in use by the ZFS pool tank",
        "in use by a ZFS pool perhaps: `zpool list -H -o name,altroot` gives no answer",
    );
    for (runner, used) in [
        (&tank as &dyn Fn() -> FakeRunner, known),
        (&FakeRunner::default, unknown),
    ] {
        let v = dump(&vdev(grub(1)), runner());
        let md = v.at(&["storage", "md_arrays", "0"]).unwrap();
        assert_eq!(md.at(&["partition_table", "type"]), Some(&Value::from("gpt")));
        assert_eq!(md.get("content"), Some(&Value::Null));
        let w = warning_texts(&v);
        let md0 = of(&w, "md0");
        assert_eq!(md0.len(), 1, "{used}: {w:?}");
        let said = format!("md0: zfs_member is on the array itself ({used}), over a GPT");
        assert!(md0[0].starts_with(&said), "{used}: {w:?}");
        for n in ["sdb", "sdc"] {
            assert!(of(&w, n).is_empty(), "{used}: {w:?}");
        }
        // With no pool's label there, nothing is said of a pool.
        let none = dump(&grub(1), runner());
        assert!(!warning_texts(&none).iter().any(|w| w.contains("ZFS pool")));
    }
    // Where the dump has the pool's vdev, nothing is missing.
    let v = dump(&vdev(damaged(gpt(1))), tank());
    let md = v.at(&["storage", "md_arrays", "0"]).unwrap();
    assert_eq!(md.at(&["content", "type"]), Some(&Value::from("zfs_member")));
    let w = warning_texts(&v);
    assert!(of(&w, "md0").is_empty(), "{w:?}");
}

/// What dump and load say of `sdb`, or of the array that has the same on it:
/// the dump's warnings of it, which of them are refusals and what answers
/// those, and the plan's problems and notes that name it; in the words for a
/// disk.
fn said_of(v: &Value, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let marks = refusals(v);
    for w in warning_texts(v) {
        let mark = marks.iter().find(|m| m.0 == w).map(|m| m.1.as_deref());
        out.push(format!("dump, refused {mark:?}: {w}"));
    }
    let b = planned(v);
    out.extend(
        b.coded_problems()
            .0
            .iter()
            .map(|p| format!("{:?}: {}", p.code, p.text)),
    );
    out.extend(b.notes.iter().map(|n| format!("note: {n}")));
    // (Of the boot code in its MBR, load has a note for a disk alone.)
    let its = |w: &String| w.contains(name) && !w.starts_with("note: BIOS GRUB: ");
    let own = |w: &str| {
        w.replace(name, "sdb")
            .replace("the array md0", "the disk sdb")
            .replace("array", "disk")
            .replace("ARRAY", "DISK")
            .replace("on a disk's partition", "on a partition")
    };
    out.iter().filter(|w| its(w)).map(|w| own(w)).collect()
}

/// An md array that is in use as something itself (mounted, swap, a PV) under
/// a GPT that the dump keeps is warned of, marked and refused before the wipe,
/// as a plain disk with the same on it; and so is what is on it in no use.
#[test]
fn an_array_under_a_kept_gpt_is_as_a_disk() {
    let grub = |mut img: Vec<u8>| {
        img[..440].copy_from_slice(&crate::bootcode::samples::grub2_boot_img(1)[..440]);
        img[510..512].copy_from_slice(&[0x55, 0xaa]);
        img
    };
    let on = |fs: &[u8], parts| {
        let mut img = damaged(gpt(parts));
        for (to, from) in img.iter_mut().zip(fs).skip(1024) {
            *to |= from;
        }
        grub(img)
    };
    let ext = ext4(0x33, "data");
    let mounted = "23 22 NO / /srv rw - ext4 /dev/DEV rw\n";
    let fstab = "/dev/DEV /srv ext4 defaults 0 2\n";
    let swaps = "Filename\tType\tSize\tUsed\tPriority\n/dev/DEV partition 8188 0 -2\n";
    let refused = "it has a GPT, an older one's remains most likely, so the dump has that table and nothing of what is on the disk itself";
    let idle = "is on the disk itself (not mounted), over a GPT with no partition here";
    // What is on it, fstab, the mounts, the swaps, whether an LV is on it;
    // words that are said, and whether the plan is refused.
    let cases: Vec<(&str, Vec<u8>, &str, &str, &str, bool, &str, bool)> = vec![
        (
            "mounted, one listed",
            on(&ext, 1),
            fstab,
            mounted,
            "",
            false,
            refused,
            true,
        ),
        (
            "mounted, none listed",
            on(&ext, 0),
            fstab,
            mounted,
            "",
            false,
            refused,
            true,
        ),
        (
            "mounted, not in fstab",
            on(&ext, 1),
            "",
            mounted,
            "",
            false,
            refused,
            true,
        ),
        (
            "in fstab alone",
            on(&ext, 0),
            fstab,
            "",
            "",
            false,
            refused,
            true,
        ),
        (
            "nofail",
            on(&ext, 0),
            "/dev/DEV /srv ext4 nofail 0 2\n",
            "",
            "",
            false,
            refused,
            true,
        ),
        (
            "noauto",
            on(&ext, 0),
            "/dev/DEV /srv ext4 noauto 0 2\n",
            "",
            "",
            false,
            idle,
            false,
        ),
        (
            "swap",
            on(&misc::sample::swap(2048, ""), 0),
            "/dev/DEV none swap sw 0 0\n",
            "",
            swaps,
            false,
            "it comes back as no swap",
            false,
        ),
        ("in no use", on(&ext, 0), "", "", "", false, idle, false),
        (
            "in no use, a good GPT",
            old_btrfs(gpt(0)),
            "",
            "",
            "",
            false,
            idle,
            false,
        ),
        (
            "a volume group's",
            on(&lvm::sample::pv(512, 1 << 20), 0),
            "/dev/mapper/vg0-root /srv ext4 defaults 0 2\n",
            "23 22 253:0 / /srv rw - ext4 /dev/mapper/vg0-root rw\n",
            "",
            true,
            "volume group vg0 (dm-0) isn't in the dump, nor is the PV it is on",
            true,
        ),
    ];
    for (what, img, fstab, mounts, swaps, lv, said, refuses) in &cases {
        let dump = |dev: &str| {
            let no = if dev == "md0" { "9:0" } else { "8:16" };
            let own = |s: &str| s.replace("DEV", dev).replace("NO", no);
            let t = machine("wholeitself-asdisk", &own(fstab), &own(mounts));
            if dev == "md0" {
                for (n, no) in [("sdb", "8:16"), ("sdc", "8:32")] {
                    t.disk(n, no, &md_at(vec![0u8; SIZE], 4096), 512);
                }
                array(&t, "md0", "1.2", Some(img), &["sdb", "sdc"]);
                t.file("/sys/block/md0/size", "16384\n");
            } else {
                t.disk("sdb", "8:16", img, 512);
            }
            if !swaps.is_empty() {
                t.file("/proc/swaps", own(swaps));
            }
            if *lv {
                t.disk("dm-0", "253:0", &ext, 512)
                    .symlink("/dev/mapper/vg0-root", "../dm-0")
                    .file("/sys/block/dm-0/dm/name", "vg0-root\n")
                    .file(
                        "/sys/block/dm-0/dm/uuid",
                        format!("LVM-{}{}\n", "a".repeat(32), "b".repeat(32)),
                    )
                    .file(&format!("/sys/block/dm-0/slaves/{dev}"), "")
                    .file(&format!("/sys/block/{dev}/holders/dm-0"), "");
            }
            run(&t, true, FakeRunner::default())
        };
        let (disk, array) = (dump("sdb"), dump("md0"));
        let md = array.at(&["storage", "md_arrays", "0"]).unwrap();
        let table = md.at(&["partition_table", "type"]);
        assert_eq!(table, Some(&Value::from("gpt")), "{what}");
        assert_eq!(md.get("content"), Some(&Value::Null), "{what}");
        let of_array = said_of(&array, "md0");
        assert_eq!(of_array, said_of(&disk, "sdb"), "{what}");
        let has = of_array.iter().any(|w| w.contains(said));
        assert!(has, "{what}: {of_array:#?}");
        let b = planned(&array);
        assert_eq!(!b.problems.is_empty(), *refuses, "{what}: {:?}", b.problems);
        assert_eq!(!refusals(&array).is_empty(), *refuses, "{what}");
        // --accept-empty takes the array's name, and leaves out its mount.
        if *said == refused {
            let args = ["l.json", "--accept-empty", "md0"].map(String::from);
            let Ok(Parsed::Run(o)) = parse_args(&args) else {
                panic!()
            };
            let l = Layout::from_json(array.clone()).unwrap();
            let pairs = ["sda", "sdb", "sdc"].map(String::from);
            let to = ["sdq", "sdr", "sds"].map(String::from);
            let map = Mapping {
                pairs: pairs.into_iter().zip(to).collect(),
                ..Mapping::default()
            };
            let b = crate::load::commands::build(&l, &o, &map);
            assert_eq!(b.problems, [""; 0], "{what}");
            assert_eq!(on_md(&b), [""; 0], "{what}");
        }
    }
}

/// B's mounts of an md array.
fn on_md(b: &Built) -> Vec<String> {
    on(b, Stage::Mount, "/dev/md")
}

/// A healthy md array has nothing said of it that wasn't: a filesystem on it,
/// partitions in it that are in use, or a new GPT with nothing in it.
#[test]
fn a_healthy_array_is_as_before() {
    let mut parted = gpt(1);
    let fs = ext4(0x33, "data");
    parted[2048 * 512..2048 * 512 + fs.len()].copy_from_slice(&fs);
    let mut plain = vec![0u8; SIZE];
    plain[..fs.len()].copy_from_slice(&fs);
    for (what, img, part, fstab, mounts, said) in [
        (
            "a filesystem",
            &plain,
            false,
            "/dev/md0 /srv ext4 defaults 0 2\n",
            "23 22 9:0 / /srv rw - ext4 /dev/md0 rw\n",
            0,
        ),
        // (That its partitions don't come back was said before.)
        (
            "a partition",
            &parted,
            true,
            "/dev/md0p1 /srv ext4 defaults 0 2\n",
            "23 22 259:0 / /srv rw - ext4 /dev/md0p1 rw\n",
            1,
        ),
        ("a partition in no use", &parted, true, "", "", 0),
        ("a new GPT", &gpt(0), false, "", "", 0),
    ] {
        let t = machine("wholeitself-healthy", fstab, mounts);
        for (n, no) in [("sdb", "8:16"), ("sdc", "8:32")] {
            t.disk(n, no, &md_at(vec![0u8; SIZE], 4096), 512);
        }
        array(&t, "md0", "1.2", Some(img), &["sdb", "sdc"]);
        t.file("/sys/block/md0/size", "16384\n");
        if part {
            t.partition("md0", "md0p1", "259:0", 1, 2048, 2048, &fs);
        }
        let v = run(&t, true, FakeRunner::default());
        let w = warning_texts(&v);
        let w: Vec<&String> = w.iter().filter(|w| w.contains("md0")).collect();
        let was = w
            .iter()
            .filter(|w| w.contains("has a partition table, and its partitions"));
        assert_eq!(was.count(), said, "{what}: {w:?}");
        let other = w.iter().filter(|w| {
            w.contains("GPT") || w.contains("is on the array itself") || w.contains("the table")
        });
        assert_eq!(other.count(), 0, "{what}: {w:?}");
        assert_eq!(refusals(&v).len(), said, "{what}");
        assert_eq!(planned(&v).problems.len(), said, "{what}");
    }
}

/// What is said of an array calls it one, not a disk, in all of its words.
#[test]
fn an_array_is_not_called_a_disk() {
    let tank = || tank("/dev/md0");
    let dump = |img: &[u8], runner: FakeRunner| {
        let t = machine("wholeitself-words", "", "");
        t.file("/sys/module/zfs/version", "2.4.4\n");
        for (n, no) in [("sdb", "8:16"), ("sdc", "8:32")] {
            t.disk(n, no, &md_at(vec![0u8; SIZE], 4096), 512);
        }
        array(&t, "md0", "1.2", Some(img), &["sdb", "sdc"]);
        roomy(&t, &["md0"]);
        let v = run(&t, true, runner);
        let w = warning_texts(&v);
        let w = of(&w, "md0");
        assert_eq!(w.len(), 1, "{w:?}");
        w[0].to_string()
    };
    let grub = |parts| {
        let mut img = damaged(gpt(parts));
        img[..440].copy_from_slice(&crate::bootcode::samples::grub2_boot_img(1)[..440]);
        img
    };
    // The table kept, a pool on it; an older filesystem's signature taken for
    // what a pool has; and one in no use, taken over the table.
    let mut older = vdev(damaged(gpt(1)));
    older[1024..34 * 512].copy_from_slice(&ext4(0x33, "data")[1024..34 * 512]);
    let idle = over(&ext4(0x33, "data")[..34 * 512], 1);
    for (img, runner, said) in [
        (
            &vdev(grub(1)),
            tank(),
            "`wipefs /dev/md0` lists what is on the array;",
        ),
        (&older, tank(), "this dump takes the array for ext4"),
        (
            &idle,
            FakeRunner::default(),
            "(the backup copy is at the array's end)",
        ),
    ] {
        let w = dump(img, runner);
        assert!(
            w.contains("is on the array itself") && w.contains(said),
            "{w}"
        );
        assert!(!w.contains("the disk"), "{w}");
    }
}

/// ZFS is loaded and zpool gives no answer, so a pool may have the disk whose
/// labels say so: it isn't said that nothing uses it.  Load refuses a dump that
/// has the vdev (report/zfs.rs), so it has the table, as it had.
#[test]
fn a_pool_zpool_doesnt_tell_of() {
    let dump = |img: &[u8], loaded: bool| {
        let t = machine("wholeitself-no-zpool", "", "");
        t.disk("sdb", "8:16", img, 512);
        if loaded {
            t.file("/sys/module/zfs/version", "2.4.4\n");
        }
        run(&t, true, FakeRunner::default())
    };
    let mut grub = damaged(gpt(1));
    grub[..440].copy_from_slice(&crate::bootcode::samples::grub2_boot_img(1)[..440]);
    let perhaps = "a ZFS pool perhaps";
    for (what, img) in [
        ("a GPT of one", vdev(damaged(gpt(1)))),
        ("GRUB", vdev(grub)),
    ] {
        let v = dump(&img, true);
        let old = as_before::dumps(|| dump(&img, true));
        assert_eq!(sdb(&v), sdb(&dump(&img, false)), "{what}");
        assert_eq!(silent(&v), silent(&old), "{what}");
        let w = warning_texts(&v);
        let w = of(&w, "sdb");
        let said = "sdb: zfs_member is on the disk itself (in use by a ZFS pool perhaps: `zpool list -H -o name,altroot` gives no answer), over a GPT";
        assert!(w.len() == 1 && w[0].starts_with(said), "{what}: {w:?}");
        assert!(w[0].contains("make zpool work"), "{what}: {w:?}");
        // (Load knows of no pool where the dump has the table alone.)
        assert_eq!(refusals(&v), [], "{what}");
        assert_eq!(planned(&v).problems, [""; 0], "{what}");
        // Not loaded: no pool can have it.
        let w = warning_texts(&dump(&img, false));
        assert!(!of(&w, "sdb")[0].contains(perhaps), "{what}: {w:?}");
    }
}

/// A swap area made for 64 KiB pages on a disk partitioned since: the GPT
/// left its magic and took the place of its header, so it is no swap, of a
/// size, UUID and label that are the GPT's bytes.
#[test]
fn a_swap_whose_header_a_gpt_took() {
    let magic = |mut img: Vec<u8>| {
        img[(1 << 16) - 10..1 << 16].copy_from_slice(b"SWAPSPACE2");
        img
    };
    for img in [magic(damaged(gpt(2))), magic(over(&[], 2))] {
        let found = crate::probe::probe_all(&MemSource(img.clone()));
        assert!(
            matches!(found.as_slice(), [c] if c.kind == "swap"),
            "{found:?}"
        );
        let v = m(&img).dump();
        assert_eq!(text(&v), text(&m(&img).before()));
        let d = sdb(&v);
        assert_eq!(
            d.at(&["partition_table", "type"]),
            Some(&Value::from("gpt"))
        );
        assert_eq!(d.get("content"), Some(&Value::Null));
        let mut w = warning_texts(&v);
        w.retain(|w| w.starts_with("sdb"));
        assert!(
            w.len() == 1
                && w[0].contains("none of its 2 partitions")
                && w[0].ends_with("and dump again"),
            "{w:?}"
        );
        let f = on(&planned(&v), Stage::Format, "/dev/sdr");
        assert!(!f.iter().any(|c| c.contains("mkswap")), "{f:?}");
    }
}

/// Swap in use on the disk that a big-endian machine made: its size is read as
/// the kernel reads it, so load makes it anew and doesn't refuse the disk.
#[test]
fn a_big_endian_swap_in_use() {
    let mut swap = misc::sample::swap(2048, "s")[..4096].to_vec();
    let native = over(&swap, 1);
    for field in swap[1024..1036].chunks_exact_mut(4) {
        field.reverse();
    }
    let sizes: Vec<_> = [native, over(&swap, 1)]
        .iter()
        .map(|img| {
            let v = M {
                swap: true,
                ..m(img)
            }
            .dump();
            quiet(&v);
            let b = itself(&v, "swap");
            assert!(crate::load::sizes::problems(&v).is_empty());
            let f = on(&b, Stage::Format, "/dev/sdr");
            assert!(f[0].contains("mkswap "), "{f:?}");
            let size = sdb(&v).at(&["content", "size_bytes"]);
            (size.and_then(Value::as_u64), f)
        })
        .collect();
    assert_eq!(sizes[0].0, Some(SIZE as u64));
    assert_eq!(sizes[0], sizes[1]);
}

/// Nothing says which is the real one, or both are: as before, to the byte.
#[test]
fn a_table_that_may_be_in_use_stays() {
    let grub = {
        let mut img = over(&ext4(0x33, "data")[..34 * 512], 1);
        img[..440].copy_from_slice(&crate::bootcode::samples::grub2_boot_img(1)[..440]);
        img[510..512].copy_from_slice(&[0x55, 0xaa]);
        img
    };
    let old_fat = {
        let mut img = gpt(1);
        let f = fat::sample::fat32(16384, 7, "OLD");
        img[..440].copy_from_slice(&f[..440]);
        img[1024..34 * 512].fill(0);
        img
    };
    let foreign = {
        let mut img = lost(512, &ext4(0x33, "data"));
        mbr_entry(&mut img[..512], 0, 0, 0x83, 2048, 2048);
        img
    };
    let btr = "23 22 0:55 / /srv rw - btrfs /dev/sdb rw\n";
    let whole = old_btrfs(gpt(1));
    let none = old_btrfs(gpt(0));
    let zeros = gpt(1);
    let swapped = old_btrfs(over(&[], 1));
    // A GPT whose primary header is damaged and whose backup is good, over
    // a btrfs in use: GRUB's boot.img in its protective MBR, which would
    // be lost; or partitions the kernel shows all the same.
    let bad = old_btrfs(damaged(gpt(1)));
    let grub_pmbr = {
        let mut img = bad.clone();
        img[..440].copy_from_slice(&crate::bootcode::samples::grub2_boot_img(1)[..440]);
        img
    };
    // gdisk's hybrid MBR, an 0xee entry and a FAT's, its GPT lost.
    let hybrid = {
        let mut img = old_btrfs(lost(512, &[]));
        mbr_entry(&mut img[..512], 0, 0, 0xee, 1, 2047);
        mbr_entry(&mut img[..512], 1, 0, 0x0c, 2048, 2048);
        img
    };
    // A FAT itself whose code is a boot loader's (GRUB's on a stick made
    // with --force, which keeps the BPB): mkfs.fat would put its own there.
    let loader = |code: &[u8]| {
        let mut img = fat_disk(true);
        img[90..90 + code.len()].copy_from_slice(code);
        img
    };
    let grub_fat = loader(&crate::bootcode::samples::grub2_boot_img(1)[90..440]);
    let syslinux_fat = loader(b"\xfa\x31\xc0Missing operating system.\r\n");
    let isolinux_fat = loader(b"\xfa\x31\xc0isolinux.bin missing or corrupt.\r\n");
    // LILO's is known by its name at byte 6: in a FAT's first sector, its OEM
    // name.
    let mut lilo_fat = fat_disk(true);
    lilo_fat[6..10].copy_from_slice(b"LILO");
    for (what, machine) in [
        (
            "its partition is shown",
            M {
                part: Some(2048),
                ..m(&whole)
            },
        ),
        (
            "and the disk is mounted",
            M {
                part: Some(2048),
                mounts: btr,
                ..m(&whole)
            },
        ),
        (
            "not shown, listed, mounted",
            M {
                mounts: btr,
                ..m(&whole)
            },
        ),
        ("healthy, no partition, in no use", m(&none)),
        (
            "a healthy disk",
            M {
                part: Some(2048),
                ..m(&zeros)
            },
        ),
        (
            "a boot loader",
            M {
                mounts: MOUNT,
                ..m(&grub)
            },
        ),
        ("an old FAT's first sector", m(&old_fat)),
        ("an entry of another type", m(&foreign)),
        (
            "mounted as what isn't there",
            M {
                mounts: MOUNT,
                ..m(&swapped)
            },
        ),
        (
            "boot code over a damaged GPT",
            M {
                mounts: btr,
                ..m(&grub_pmbr)
            },
        ),
        (
            "a damaged GPT whose partition is shown",
            M {
                part: Some(2048),
                mounts: btr,
                ..m(&bad)
            },
        ),
        ("a hybrid MBR", m(&hybrid)),
        ("a FAT with GRUB", fat_with(&grub_fat)),
        ("a FAT with SYSLINUX", fat_with(&syslinux_fat)),
        ("a FAT with ISOLINUX", fat_with(&isolinux_fat)),
        ("a FAT with LILO", fat_with(&lilo_fat)),
    ] {
        assert_eq!(text(&machine.dump()), text(&machine.before()), "{what}");
    }
    // What brings each of those to the check that keeps its table, not to
    // an earlier one: the code that is named, the GPT read from its backup.
    let kind = |img: &[u8]| crate::bootcode::identify(&img[..512]).kind;
    assert_eq!(kind(&grub_pmbr), crate::bootcode::BootKind::Grub2);
    assert_eq!(kind(&syslinux_fat), crate::bootcode::BootKind::Syslinux);
    assert_eq!(kind(&isolinux_fat), crate::bootcode::BootKind::Isohybrid);
    assert_eq!(kind(&grub_fat), crate::bootcode::BootKind::Grub2);
    assert_eq!(kind(&lilo_fat), crate::bootcode::BootKind::Lilo);
    for img in [&grub_fat, &syslinux_fat, &isolinux_fat, &lilo_fat] {
        let found = crate::probe::probe_all(&MemSource(img.clone()));
        assert!(
            matches!(found.as_slice(), [c] if c.kind == "vfat"),
            "{found:?}"
        );
    }
    for img in [&bad, &grub_pmbr] {
        let t = read_table(&MemSource(img.clone()), 512);
        assert!(
            matches!(&t, Some(Table::Gpt { gpt, .. }) if !gpt.primary_ok && gpt.parts.len() == 1),
            "{t:?}"
        );
    }
    // Healthy, not shown, in no use: but for what is said.
    has_neither(&m(&whole).dump(), &m(&whole).before(), "sdb", 1, "btrfs");
    // Mounted, with a table that lists nothing: the filesystem's.
    let v = M {
        mounts: btr,
        ..m(&none)
    }
    .dump();
    itself(&v, "btrfs");
}

/// Contents that load can't make, each with a mount's type (none: nothing
/// mounts it) and the word load's problem has for it.
pub(super) fn unmade() -> Vec<(&'static str, Vec<u8>, &'static str, &'static str)> {
    let mut iso = vec![0u8; 40 << 10];
    iso[32768..32775].copy_from_slice(b"\x01CD001\x01");
    iso[34816..34823].copy_from_slice(b"\xffCD001\x01");
    let mut encrypted = bcachefs::sample::image("c", 0);
    encrypted[4096 + 153] |= 4;
    let mut log = misc::sample::jfs(1, "j");
    log[0x8000 + 36..0x8000 + 40].fill(0);
    log[0x8000 + 64] = 1;
    // An XFS (its superblock alone: 4 groups of 65536 blocks), with a log
    // that no group has room for, and with a realtime section.
    let xfs = |at: usize, n: &[u8]| {
        let mut x = xfs::sample::image("data")[..512].to_vec();
        x[at..at + n.len()].copy_from_slice(n);
        x
    };
    vec![
        (
            "erofs",
            misc::sample::erofs(2048, 12, "e"),
            "erofs",
            "erofs",
        ),
        ("iso9660", iso, "iso9660", "iso9660"),
        (
            "bcache",
            bcachefs::sample::bcache(1)[..8192].to_vec(),
            "",
            "bcache",
        ),
        (
            "DM_verity_hash",
            misc::sample::verity_hash(),
            "",
            "DM_verity_hash",
        ),
        ("bcachefs", encrypted, "bcachefs", "encrypted bcachefs"),
        ("jfs", log, "jfs", "JFS with an external log"),
        ("xfs", xfs(96, &65530u32.to_be_bytes()), "xfs", "log_blocks"),
        ("xfs", xfs(16, &4096u64.to_be_bytes()), "xfs", "realtime"),
    ]
}

/// FS over the start of an older GPT with PARTS partitions, and what FS has
/// further on where that GPT has nothing.
pub(super) fn all_over(fs: &[u8], parts: usize) -> Vec<u8> {
    let mut img = over(&fs[..fs.len().min(34 * 512)], parts);
    for (to, from) in img.iter_mut().zip(fs).skip(34 * 512) {
        *to |= from;
    }
    img
}

/// Why load refuses the dump V: its sizes, then its plan.
fn refused(v: &Value) -> Vec<String> {
    let sizes = crate::load::sizes::problems(v);
    let mut out: Vec<String> = sizes.into_iter().map(|p| p.text).collect();
    out.extend(planned(v).problems.iter().map(ToString::to_string));
    out
}

/// What load can't make isn't taken for a disk's content over what is left of
/// a table: load would refuse the whole layout for it, and leave out no disk
/// that has no table.  In no use, the disk comes back with an empty table and
/// dump warns, or, under a protective MBR alone, is refused, marked, and can
/// be left out; in use, it is refused, and marked.  All as before
/// `wholedisk`.
#[test]
fn what_load_cant_make_keeps_the_table() {
    for (kind, fs, fstype, problem) in unmade() {
        // Load's own test, on a disk with no table (here smaller than some of
        // these say they are: another problem).
        let bare = refused(
            &m(&{
                let mut img = vec![0u8; SIZE];
                img[..fs.len()].copy_from_slice(&fs);
                img
            })
            .dump(),
        );
        let why = bare.iter().filter(|p| p.contains(problem)).count();
        assert_eq!(why, 1, "{kind}: {bare:?}");
        for parts in [0, 1] {
            let img = all_over(&fs, parts);
            let mach = m(&img);
            let (v, before) = (mach.dump(), mach.before());
            assert_eq!(silent(&v), silent(&before), "{kind}, {parts}");
            assert!(v.get("restore_refused").is_none(), "{kind}, {parts}");
            assert_eq!(refused(&v), [""; 0], "{kind}, {parts}");
            let b = planned(&v);
            let p = on(&b, Stage::Partition, "/dev/sdr");
            assert!(p.iter().any(|c| c.contains("sfdisk")), "{kind}: {p:?}");
            assert_eq!(on(&b, Stage::Format, "/dev/sdr"), [""; 0], "{kind}");
            let w = warning_texts(&v);
            let w = of(&w, "sdb");
            assert_eq!(w.len(), 1, "{kind}, {parts}: {w:?}");
            let said = if parts == 0 {
                format!(
                    "sdb: {kind} is on the disk itself (not mounted), over a GPT with no partition here"
                )
            } else {
                format!(
                    "nothing on them is backed up, and a restore would make sdb without them; if anything on it is still wanted, repair the table, and dump again. {kind} is on sdb itself too"
                )
            };
            assert!(w[0].contains(&said), "{kind}, {parts}: {w:?}");
            // With the table gone, or the disk in use, load would refuse it.
            assert!(
                w[0].contains("bko-holt load can't make that again")
                    && !w[0].contains("wipefs")
                    && !w[0].contains("with it in use"),
                "{kind}, {parts}: {w:?}"
            );
        }
        // Under the protective MBR that a GPT left (verity's superblock, and
        // XFS's, is in that sector).
        let headed = ["DM_verity_hash", "xfs"].contains(&kind);
        if !headed {
            let v = m(&lost(512, &fs)).dump();
            assert_eq!(text(&v), text(&m(&lost(512, &fs)).before()), "{kind}");
            let table = "sdb: its table in the dump is an MBR with no partition";
            assert_eq!(refusals_of(&v, table), 1, "{kind}");
            let b = planned(&v);
            assert!(b.problems[0].starts_with(table), "{:?}", b.problems);
            let l = Layout::from_json(v).unwrap();
            let left = l.leave_out_disks(&["sdb".to_string()]);
            assert_eq!(left.problems, [""; 0], "{kind}");
            assert_eq!(planned(&left.layout.v).problems, [""; 0], "{kind}");
        }
        // Mounted: refused, and marked.
        if fstype.is_empty() {
            continue;
        }
        let mounts = format!("23 22 8:16 / /srv rw - {fstype} /dev/sdb rw\n");
        let mut imgs = vec![all_over(&fs, 0), all_over(&fs, 1)];
        if !headed {
            imgs.push(lost(512, &fs));
        }
        for img in imgs {
            let mach = M {
                mounts: &mounts,
                ..m(&img)
            };
            let v = mach.dump();
            assert_eq!(text(&v), text(&mach.before()), "{kind}");
            assert_eq!(refusals_of(&v, "sdb: "), 1, "{kind}");
            assert!(!refused(&v).is_empty(), "{kind}");
        }
    }
    // An older dump of such a disk isn't said to lack anything.
    let fs = misc::sample::erofs(2048, 12, "e");
    let old = m(&lost(512, &fs)).before();
    assert!(!planned(&old).problems[0].contains(NEWER));
    let old = m(&lost(512, &ext4(0x33, "data"))).before();
    assert!(planned(&old).problems[0].ends_with(NEWER));
}

/// A GPT's copy that can't be read isn't one that is absent: under a
/// protective MBR, over a disk in no use, the table stays, refused and
/// marked, as before `wholedisk`.  In use, what is in use is what is there,
/// as over a copy that can be read and lists partitions.
#[test]
fn a_gpt_copy_that_cant_be_read_may_be_there() {
    let btr = "23 22 0:55 / /srv rw - btrfs /dev/sdb rw\n";
    let ext = "23 22 8:16 / /srv rw - ext4 /dev/sdb rw\n";
    // The primary gone, the protective MBR there.
    let gone = |img: Vec<u8>| {
        let mut img = damaged(img);
        img[..512].copy_from_slice(&gpt(0)[..512]);
        img
    };
    let old = gone(old_btrfs(gpt(2)));
    let new = gone(all_over(&ext4(0x33, "data"), 2));
    let end = SIZE as u64;
    // The backup's header and its entries (in the block of 4 KiB before).
    for at in [end - 512, end - 33 * 512, end - 4096 - 512] {
        for (kind, img, mounts) in [("btrfs", &old, btr), ("ext4", &new, ext)] {
            let idle = M {
                bad: Some(at),
                ..m(img)
            };
            let v = idle.dump();
            assert_eq!(text(&v), text(&idle.before()), "{kind}, {at}");
            let d = sdb(&v);
            assert_eq!(
                d.at(&["partition_table", "type"]).and_then(Value::as_str),
                Some("dos"),
                "{kind}, {at}"
            );
            let table = "sdb: its table in the dump is an MBR with no partition";
            assert_eq!(refusals_of(&v, table), 1, "{kind}, {at}");
            let b = planned(&v);
            assert!(
                b.problems.iter().any(|p| p.starts_with(table)),
                "{kind}, {at}: {:?}",
                b.problems
            );
            itself(&M { mounts, ..idle }.dump(), kind);
        }
    }
    // Every sector read, and no copy there: what is on the disk is taken.
    itself(&m(&lost(512, &ext4(0x33, "data"))).dump(), "ext4");
}

/// A sector that can't be read of a disk whose content is taken, one that only
/// the look for other signatures on it reads (md 0.90's, 64 KiB from its end):
/// dump says so, though the disk is in use and nothing else is said of it.
#[test]
fn an_unread_sector_of_what_is_taken_is_said() {
    let img = damaged(all_over(&ext4(0x33, "data"), 0));
    let v = M {
        mounts: "23 22 8:16 / /srv rw - ext4 /dev/sdb rw\n",
        fstab: "/dev/sdb /srv ext4 defaults 0 2\n",
        bad: Some(SIZE as u64 - 65536),
        ..m(&img)
    }
    .dump();
    itself(&v, "ext4");
    let w = warning_texts(&v);
    let said = |w: &&String| w.starts_with("/dev/sdb: can't be read at byte");
    assert_eq!(w.iter().filter(said).count(), 1, "{w:?}");
}

/// A closed LUKS container over what is left of a table is the disk's
/// content, of which a restore makes nothing: dump says so, once, as it did
/// before `wholedisk` where the GPT lists nothing.  Open, it isn't said.
#[test]
fn a_closed_container_is_said() {
    let uuid = "4f3a0b1c-0000-4000-8000-000000000001";
    let open = format!("CRYPT-LUKS2-{}-data", uuid.replace('-', ""));
    for header in [luks::sample::luks2(uuid, ""), super::luks1_header(uuid)] {
        for (what, img) in [("none", over(&header, 0)), ("one", over(&header, 1))] {
            let said = |v: &Value| {
                let w = warning_texts(v);
                of(&w, "sdb")
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            };
            let v = m(&img).dump();
            assert_eq!(
                sdb(&v).at(&["content", "type"]),
                Some(&Value::from("crypto_LUKS")),
                "{what}"
            );
            let w = said(&v);
            assert_eq!(w.len(), 1, "{what}: {w:?}");
            assert!(
                w[0].starts_with("sdb: crypto_LUKS is on the disk itself, in use by nothing here")
                    && w[0].contains("which is closed") | w[0].contains("that is closed")
                    && w[0].contains("not even its header")
                    && w[0].contains("open it"),
                "{what}: {w:?}"
            );
            // The plan's own words for it.
            let b = planned(&v);
            assert_eq!(b.problems, [""; 0], "{what}");
            let n = b
                .notes
                .iter()
                .filter(|n| n.contains("not even the LUKS header"));
            assert_eq!(n.count(), 1, "{what}: {:?}", b.notes);
            let v = M {
                dm: Some(&open),
                ..m(&img)
            }
            .dump();
            assert_eq!(said(&v), [""; 0], "{what}");
        }
    }
}

/// Of a bcachefs on sdb and sdc over older GPTs, in use at AT, the dump V has
/// the tables, as it had; says so of each disk, with what is on it; and marks
/// the one that the mount or fstab's line names, which load refuses but for
/// --accept-empty.
fn refused_but_for_accept_empty(v: &Value, at: &str, what: &str) {
    for n in ["sdb", "sdc"] {
        let d = disk(v, n);
        assert!(d.at(&["partition_table", "type"]).is_some(), "{n}: {what}");
        assert_eq!(d.get("content"), Some(&Value::Null), "{n}: {what}");
    }
    let marks = refusals(v);
    let [(said, accept)] = &marks[..] else {
        panic!("{what}: {marks:?}");
    };
    let (n, other) = if said.starts_with("sdb: ") {
        ("sdb", "sdc")
    } else {
        ("sdc", "sdb")
    };
    assert!(
        said.starts_with(&format!("{n}: ")) && said.contains(at),
        "{what}: {said}"
    );
    assert_eq!(accept.as_deref(), Some("--accept-empty"), "{what}");
    let p = planned(v).problems;
    assert!(
        p.len() == 1 && p[0].starts_with(&format!("{n}: ")),
        "{what}: {p:?}"
    );
    assert_eq!(with_args(v, &["--accept-empty", n]), [""; 0], "{what}");
    let w = warning_texts(v);
    let w = of(&w, other);
    let said = format!(
        "{other}: bcachefs is on the disk itself (in use with other devices of its filesystem), over a GPT"
    );
    assert!(w.len() == 1 && w[0].starts_with(&said), "{what}: {w:?}");
}

/// What load refuses the dump V for, given ARGS.
pub(super) fn with_args(v: &Value, args: &[&str]) -> Vec<String> {
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = parse_args(&a) else {
        panic!("{args:?}");
    };
    let mut l = Layout::from_json(v.clone()).unwrap();
    let mut out = Vec::new();
    if !o.leave_out.is_empty() {
        let left = l.leave_out_disks(&o.leave_out);
        out.extend(left.problems);
        l = left.layout;
    }
    let sizes = crate::load::sizes::problems(&l.v);
    out.extend(sizes.into_iter().map(|p| p.text));
    let disks = l.disks.iter().filter(|d| d.used);
    let mapping = Mapping {
        pairs: disks
            .zip('q'..)
            .map(|(d, to)| (d.name.clone(), format!("sd{to}")))
            .collect(),
        ..Mapping::default()
    };
    out.extend(crate::load::commands::build(&l, &o, &mapping).problems);
    out
}

/// A mounted bcachefs on two whole disks, over older GPTs: the mount names
/// them both, and fstab its UUID.  Under a GPT's protective MBR alone, each
/// can be left out.
#[test]
fn a_mounted_bcachefs_on_two_disks_is_refused() {
    let uuid = "80818283-8485-8687-8889-8a8b8c8d8e8f";
    let dump = |disks: [&[u8]; 2], fstab: &str| {
        let mount = "23 22 0:55 / /srv rw - bcachefs /dev/sdb:/dev/sdc rw\n";
        let t = machine("wholeitself-bcachefs", fstab, mount);
        t.disk("sdb", "8:16", disks[0], 512)
            .disk("sdc", "8:32", disks[1], 512);
        roomy(&t, &["sdb", "sdc"]);
        for (n, d) in [("dev-0", "sdb"), ("dev-1", "sdc")] {
            t.symlink(
                &format!("/sys/fs/bcachefs/{uuid}/{n}/block"),
                &format!("../../../../block/{d}"),
            );
        }
        run(&t, true, FakeRunner::default())
    };
    let disk = |mut img: Vec<u8>, id: u8| {
        (img[4096 + 123], img[4096 + 122]) = (2, id);
        img
    };
    let fs = bcachefs::sample::image("c", 0);
    let line = format!("UUID={uuid} /srv bcachefs defaults 0 0\n");
    for fstab in [
        "",
        line.as_str(),
        "/dev/sdb:/dev/sdc /srv bcachefs defaults 0 0\n",
    ] {
        let on = [disk(over(&fs, 1), 0), disk(over(&fs, 1), 1)];
        refused_but_for_accept_empty(&dump([&on[0], &on[1]], fstab), "/srv", fstab);
        let on = [disk(lost(512, &fs), 0), disk(lost(512, &fs), 1)];
        let v = dump([&on[0], &on[1]], fstab);
        for n in ["sdb", "sdc"] {
            let table = format!("{n}: its table in the dump is an MBR with no partition");
            assert_eq!(refusals_of(&v, &table), 1, "{fstab}: {:?}", refusals(&v));
        }
        assert_eq!(
            with_args(&v, &["--leave-out-disk", "sdb", "--leave-out-disk", "sdc"]),
            [""; 0],
            "{fstab}"
        );
    }
}

/// How many of the dump V's marks of what load refuses start with SAID.
fn refusals_of(v: &Value, said: &str) -> usize {
    let r = refusals(v);
    r.iter().filter(|r| r.0.starts_with(said)).count()
}

/// On a disk in no use, the partitions that a GPT's backup copy lists give
/// way only to what writing the GPT would have destroyed.  What it spares may
/// be from before the disk was partitioned: the table stays, as before to the
/// byte (the user's decision P1, 2026-12-23), and that the dump has neither
/// is said.
#[test]
fn what_a_gpt_spares_may_be_older_than_it() {
    let put = |mut img: Vec<u8>, at: usize, what: &[u8]| {
        img[at..at + what.len()].copy_from_slice(what);
        img
    };
    let bad = || damaged(gpt(1));
    let ufs = ufs::sample::image("u");
    let jfs = misc::sample::jfs(1, "j");
    let mut iso = [0u8; 2048];
    iso[..6].copy_from_slice(b"\x01CD001");
    // An XFS V4's superblock fits in an MBR's boot code, which a GPT's writer
    // leaves, and has no checksum of its sector.
    let mut xfs4 = xfs::sample::image("old")[..440].to_vec();
    xfs4[100..102].copy_from_slice(&0xb4a4u16.to_be_bytes());
    for (kind, ss, img) in [
        ("btrfs", 512, old_btrfs(bad())),
        // The whole of the primary copy gone, and the protective MBR.
        ("btrfs", 512, old_btrfs(over(&[], 1))),
        // Past a GPT of 4 KiB sectors too, though in the disk's first 34.
        (
            "btrfs",
            4096,
            old_btrfs(put(gpt_of(4096, 1), 4096, &[0; 512])),
        ),
        ("ufs", 512, put(bad(), 1 << 16, &ufs[1 << 16..])),
        ("jfs", 512, put(bad(), 1 << 15, &jfs[1 << 15..])),
        ("iso9660", 512, put(bad(), 1 << 15, &iso)),
        ("linux_raid_member", 512, old_md090(bad())),
        ("xfs", 512, put(bad(), 0, &xfs4)),
    ] {
        let src = MemSource(img.clone());
        let found = crate::probe::probe_all(&src);
        assert!(found.iter().any(|c| c.kind == kind), "{kind}: {found:?}");
        let t = read_table(&src, ss);
        assert!(
            matches!(&t, Some(Table::Gpt { gpt, .. }) if !gpt.primary_ok && gpt.parts.len() == 1),
            "{kind}: {t:?}"
        );
        // (udev reads the same signature, where it runs.)
        let udev = format!("E:ID_FS_TYPE={kind}\n");
        for (disk, devno, udev) in [("sdb", "8:16", udev.as_str()), ("md0", "9:0", "")] {
            let dump = || {
                let t = machine("wholeitself-spared", "", "");
                t.disk(disk, devno, &img, u32::try_from(ss).unwrap())
                    .file(&format!("/run/udev/data/b{devno}"), udev);
                run(&t, true, FakeRunner::default())
            };
            has_neither(&dump(), &as_before::dumps(dump), disk, 1, kind);
        }
    }
    // A member of a firmware RAID, as udev alone knows: its partitions are the
    // array's.
    let img = old_btrfs(bad());
    let isw = M {
        udev: "E:ID_FS_TYPE=isw_raid_member\n",
        ..m(&img)
    };
    assert_eq!(text(&isw.dump()), text(&isw.before()));
    // In use, it is what is on the disk: by a mount, or as another device of
    // a mounted btrfs or bcachefs, which only sysfs names.  (A bcachefs is
    // newer than the GPT anyway: in use, nothing is said of that.)
    let bcachefs = over(&bcachefs::sample::image("c", 0), 1);
    for (kind, img, at) in [
        ("btrfs", &img, "sdb"),
        ("btrfs", &img, "sdc"),
        ("bcachefs", &bcachefs, "sdc"),
    ] {
        let mounts = format!("23 22 0:55 / /srv rw - {kind} /dev/{at} rw\n");
        let t = machine("wholeitself-used", "", &mounts);
        let two = kind == "btrfs" && at == "sdc";
        let of = |id| {
            if two {
                of_two(img.clone(), id)
            } else {
                img.clone()
            }
        };
        t.disk("sdb", "8:16", &of(1), 512);
        roomy(&t, &["sdb", "sdc"]);
        if at == "sdc" {
            t.disk("sdc", "8:32", &of(2), 512);
            let fs = format!("/sys/fs/{kind}/b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf");
            for (i, n) in ["sdb", "sdc"].into_iter().enumerate() {
                if kind == "btrfs" {
                    t.file(&format!("{fs}/devices/{n}"), "");
                } else {
                    t.symlink(
                        &format!("{fs}/dev-{i}/block"),
                        &format!("../../../../block/{n}"),
                    );
                }
            }
        }
        let v = run(&t, true, FakeRunner::default());
        let d = sdb(&v);
        assert_eq!(
            d.get("partition_table"),
            Some(&Value::Null),
            "{kind} at {at}"
        );
        assert_eq!(d.at(&["content", "type"]), Some(&Value::from(kind)));
        let w = warning_texts(&v);
        assert!(
            !w.iter().any(|w| w.contains("GPT")),
            "{kind} at {at}: {w:?}"
        );
        if kind == "btrfs" {
            quiet(&v);
        }
    }
    // With no partition listed, nothing is lost by taking it.
    let v = m(&old_btrfs(damaged(gpt(0)))).dump();
    itself(&v, "btrfs");
    // What the GPT would have destroyed is newer than it, and taken, not the
    // btrfs: an F2FS, and swap made for 64 KiB pages, whose magic is past the
    // GPT but whose header isn't.
    let mut swap = vec![0u8; 1 << 16];
    swap[1024..1052].copy_from_slice(&misc::sample::swap(2, "")[1024..1052]);
    swap[(1 << 16) - 10..].copy_from_slice(b"SWAPSPACE2");
    for (kind, fs) in [("f2fs", f2fs::sample::image("data", 0)), ("swap", swap)] {
        let v = m(&old_btrfs(over(&fs, 1))).dump();
        itself(&v, kind);
        assert_eq!(
            sdb(&v).at(&["content", "other_signatures"]),
            Some(&Value::from(vec!["btrfs"])),
            "{kind}"
        );
        let w = warning_texts(&v);
        let w: Vec<_> = w.iter().filter(|w| w.contains("older GPT lists")).collect();
        assert!(
            w.len() == 1 && w[0].contains(&format!("this dump has {kind} and not the table")),
            "{w:?}"
        );
    }
}

/// A FAT on the whole disk, with `mkfs.vfat -I`'s partition entry or none.
fn fat_disk(entry: bool) -> Vec<u8> {
    let mut img = fat::sample::fat32(16384, 0x5a3c_f017, "DATA");
    img.resize(SIZE, 0);
    img[90..100].copy_from_slice(b"\x0e\x1f\xbe\x77\x7c\xac\x22\xc0\x74\x0b");
    if entry {
        mbr_entry(&mut img[..512], 0, 0x80, 0x0c, 0, 16384);
        img[440..444].copy_from_slice(&0x5a3c_f017u32.to_le_bytes());
        img[447..450].copy_from_slice(&[0, 1, 0]);
        img[451..454].copy_from_slice(&[0xfe, 0xff, 0x01]);
    }
    img
}

/// The machine with IMG, a FAT itself, mounted from the partition from
/// sector 0 the kernel shows.
fn fat_with(img: &[u8]) -> M<'_> {
    M {
        part: Some(0),
        mounts: "23 22 8:17 / /srv rw - vfat /dev/sdb1 rw\n",
        ..m(img)
    }
}

/// The bytes the steps of B write on /dev/sdr with printf, on IMG.
fn written(b: &Built, img: &mut [u8]) -> usize {
    let mut n = 0;
    for c in b.stages.iter().flat_map(|(_, c)| c) {
        if printed(c, img) {
            n += 1;
        }
    }
    n
}

/// What the step C writes on /dev/sdr with printf, written on IMG: whether
/// it is such a step.
fn printed(c: &Cmd, img: &mut [u8]) -> bool {
    let [_, _, text, _, oct, dev, at, count] = c.argv.as_slice() else {
        return false;
    };
    if !text.starts_with("printf \"$1\" | dd of=\"$2\" ") || dev != "/dev/sdr" {
        return false;
    }
    let bytes: Vec<u8> = oct
        .split('\\')
        .skip(1)
        .map(|o| u8::from_str_radix(o, 8).unwrap())
        .collect();
    assert_eq!(*count, bytes.len().to_string());
    let at: usize = at.parse().unwrap();
    img[at..at + bytes.len()].copy_from_slice(&bytes);
    true
}

/// IMG, a disk used before, as the steps of B's STAGE leave it as sdr, in
/// their order: the head and end they zero (`zero_disk`), and what they
/// write with printf.
fn replay(b: &Built, stage: Stage, img: &mut [u8]) {
    for c in b.stage(stage) {
        let sh = c.shell();
        if !sh.contains("if=/dev/zero") || !sh.contains("of=/dev/sdr") {
            printed(c, img);
            continue;
        }
        let count = sh.split("count=").nth(1).unwrap();
        let count: usize = count.split(' ').next().unwrap().parse().unwrap();
        let len = img.len();
        if sh.contains("blockdev --getsz") && sh.contains("bs=512") {
            img[len - count * 512..].fill(0);
        } else {
            assert!(sh.contains("bs=1M"), "{sh}");
            img[..(count << 20).min(len)].fill(0);
        }
    }
}

/// `planned`, with sdb's target of BYTES (as `prepare` finds it).
fn planned_onto(v: &Value, bytes: u64) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let pairs = vec![
        ("sda".to_string(), "sdq".to_string()),
        ("sdb".to_string(), "sdr".to_string()),
    ];
    let Ok(Parsed::Run(o)) = parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let mapping = Mapping {
        pairs,
        target_bytes: vec![("sdb".to_string(), bytes)],
        ..Mapping::default()
    };
    crate::load::commands::build(&l, &o, &mapping)
}

/// FAT32's backup boot sector in `fat::sample::fat32`, as mkfs.fat has it.
const BACKUP: usize = 6 * 512;

/// Case C, and B's FAT, whose boot sector is what reads as a table.
#[test]
fn a_fat_on_the_disk_itself() {
    for (entry, at) in [(true, "sdb1"), (true, "sdb"), (false, "sdb")] {
        let img = fat_disk(entry);
        let devno = if at == "sdb" { "8:16" } else { "8:17" };
        let fstab = format!("/dev/{at} /srv vfat defaults 0 2\n");
        let mounts = format!("23 22 {devno} / /srv rw - vfat /dev/{at} rw\n");
        let mach = M {
            part: entry.then_some(0),
            fstab: &fstab,
            mounts: &mounts,
            ..m(&img)
        };
        let v = mach.dump();
        quiet(&v);
        // To a bko-holt from before, the dump it knows, and refuses.
        let (mut new, mut old) = (sdb(&v).clone(), sdb(&mach.before()).clone());
        if let Some(Value::Obj(t)) = new.get_mut("partition_table") {
            t.retain(|(k, _)| k != "whole_disk" && k != "entries");
        }
        assert_eq!(new.compact(), old.compact());
        assert!(!planned(&mach.before()).problems.is_empty());
        // As load takes it (`fat_layout`): that dump with no table and no
        // partition, the MBR's bytes kept with the content.
        let mut taken = v.clone();
        crate::wholedisk::fat_layout(&mut taken);
        let mut taken = sdb(&taken).clone();
        if let Some(Value::Obj(c)) = taken.get_mut("content") {
            c.retain(|(k, _)| k != "mbr");
        }
        old.put("partition_table", Value::Null);
        old.put("partitions", Vec::<Value>::new());
        assert_eq!(taken.compact(), old.compact(), "{at}");

        let b = planned(&v);
        assert_eq!(b.problems, [""; 0], "{at}");
        let p = on(&b, Stage::Partition, "/dev/sdr");
        assert!(!p.iter().any(|c| c.contains("sfdisk")), "{p:?}");
        let f = on(&b, Stage::Format, "/dev/sdr");
        assert!(
            f[0].contains("mkfs.fat -I ")
                && f[0].contains("-i 5A3CF017")
                && f[0].contains("-n DATA")
                && f[0].contains(" -b 6 ")
                && f[0].trim_end().ends_with("/dev/sdr 8192"),
            "{f:?}"
        );
        assert_eq!(on(&b, Stage::Mount, "/dev/sdr").len(), 1, "{at}");
        // mkfs.fat's own entry, another's, in the first sector and in its
        // copy, FAT32's backup boot sector (the source's sector 6).
        let mut made = fat_disk(true);
        made[440..460].fill(0x5a);
        made[BACKUP + 440..BACKUP + 460].fill(0x5a);
        assert_eq!(written(&b, &mut made), 2);
        assert_eq!(made[440..512], img[440..512], "{at}");
        assert_eq!(made[BACKUP + 440..BACKUP + 510], img[440..510], "{at}");

        // A stage run by itself after it: the disk is known, table or none.
        let l = Layout::from_json(v).unwrap();
        let t = Tree::new("wholeitself-rescue");
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "x\n");
        t.disk("sdq", "65:0", &[0u8; 72 << 20], 512)
            .disk("sdr", "65:16", &img, 512);
        if entry {
            t.partition("sdr", "sdr1", "65:17", 1, 0, 16384, &img);
        }
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let o = opts("close");
        for recorded in [false, true] {
            let p = prepare(&l, &o, &sys);
            let (d, tg) = (l.disk("sdb").unwrap(), p.system.disk("sdr").unwrap());
            assert!(tg.table.is_none() && tg.parts.is_empty() && !tg.blank());
            let said: Vec<_> = p.mapping.problems.iter().map(|p| &p.text).collect();
            assert!(
                !said.iter().any(|t| t.contains("sdr")),
                "{recorded} {said:?}"
            );
            t.file(&table_record("sdr"), table_record_text(&l, d, tg, &sys));
        }
    }
    // On a bigger disk the FAT and its entry are the source's size, as the
    // entry mkfs.fat 4.2 makes follows the FAT's (V3).
    let img = fat_disk(true);
    let v = M {
        part: Some(0),
        ..m(&img)
    }
    .dump();
    let w = warning_texts(&v);
    let w: Vec<_> = w.iter().filter(|w| w.starts_with("sdb")).collect();
    assert!(
        w.len() == 1 && w[0].starts_with("sdb holds vfat") && w[0].contains("makes it anew, empty"),
        "{w:?}"
    );
    let b = planned_onto(&v, 2 * SIZE as u64);
    assert_eq!(b.problems, [""; 0]);
    let f = on(&b, Stage::Format, "/dev/sdr");
    assert!(f[0].trim_end().ends_with("/dev/sdr 8192"), "{f:?}");
    let mut made = fat_disk(true);
    made.resize(2 * SIZE, 0);
    made[440..460].fill(0x5a);
    made[BACKUP + 440..BACKUP + 460].fill(0x5a);
    assert_eq!(written(&b, &mut made), 2);
    assert_eq!(made[440..512], img[440..512]);
    assert_eq!(made[BACKUP + 440..BACKUP + 510], img[440..510]);
    assert_eq!(made[458..462], 16384u32.to_le_bytes());
    let l = Layout::from_json(v).unwrap();
    // Of an odd count, its FAT no whole clusters (`-a`): on another odd disk
    // its own count, on an even one none, which is said before anything is
    // written (`fat_disk_kib`, of the target's size).
    let mut odd = fat::sample::fat32(16383, 0x5a3c_f017, "DATA");
    odd[13] = 8;
    odd[36..40].copy_from_slice(&129u32.to_le_bytes());
    odd.resize(16383 * 512, 0);
    let v = m(&odd).dump();
    for (sectors, kib) in [(16383, Some(8191)), (32767, Some(8191)), (32768, None)] {
        let b = planned_onto(&v, sectors * 512);
        let f = on(&b, Stage::Format, "/dev/sdr");
        let made = f.iter().find(|c| c.contains("mkfs.fat"));
        if let Some(kib) = kib {
            assert_eq!(b.problems, [""; 0], "{sectors}");
            let made = made.unwrap();
            assert!(
                made.contains(" -a ") && made.trim_end().ends_with(&format!("/dev/sdr {kib}")),
                "{made}"
            );
        } else {
            assert!(made.is_none(), "{f:?}");
            assert!(
                b.problems
                    .iter()
                    .any(|p| p.starts_with("sdb: its FAT has 16383 sectors")
                        && p.ends_with("restore it to a disk with an odd number of sectors")),
                "{:?}",
                b.problems
            );
        }
    }
    // On a smaller one it doesn't fit, which is said before anything is.
    let t = Tree::new("wholeitself-small");
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "x\n")
        .disk("sdr", "65:16", &[0u8; SIZE / 2], 512);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let p = prepare(&l, &opts("partition"), &sys);
    let small = |t: &str| t.contains("sdr") && t.contains("small");
    let said: Vec<_> = p.mapping.problems.iter().map(|p| &p.text).collect();
    assert!(said.iter().any(|t| small(t)), "{said:?}");
    // An ISO image's stick isn't one, whatever its entry says.
    let mut iso = vec![0u8; SIZE];
    iso[32769..32774].copy_from_slice(b"CD001");
    iso[32768] = 1;
    mbr_entry(&mut iso[..512], 0, 0x80, 0, 0, 16384);
    iso[450] = 0x17;
    let stick = M {
        part: Some(0),
        ..m(&iso)
    };
    assert_eq!(text(&stick.dump()), text(&stick.before()));
    // A boot message that runs into bytes 444 and 445, which load writes as
    // an MBR's zeros (`fat_mbr`): refused as before.
    let mut long = fat_disk(false);
    long[300..445].fill(b'M');
    let msg = M {
        fstab: "/dev/sdb /srv vfat defaults 0 2\n",
        mounts: "23 22 8:16 / /srv rw - vfat /dev/sdb rw\n",
        ..m(&long)
    };
    assert_eq!(text(&msg.dump()), text(&msg.before()));
}

/// FAT32's backup boot sector is told to mkfs.fat where the source has it,
/// or that it has none, and gets the first sector's bytes 440 to 509, at its
/// place in sectors of the FAT's own size.  One that mkfs.fat 4.2 refuses
/// (`-b`: the `FSInfo` sector, or past the reserved ones) is left to it.
#[test]
fn a_fat32s_backup_boot_sector() {
    for (sector, bps, told, at) in [
        (6, 512, true, Some(BACKUP)),
        (31, 512, true, Some(31 * 512)),
        (6, 4096, true, Some(6 * 4096)),
        (0, 512, true, None),
        (1, 512, false, None),
        (32, 512, false, None),
        (0xffff, 512, false, None),
    ] {
        let what = format!("sector {sector} of {bps}");
        let mut img = fat_disk(true);
        img[50..52].copy_from_slice(&u16::to_le_bytes(sector));
        if bps == 4096 {
            img[11..13].copy_from_slice(&4096u16.to_le_bytes());
            img[32..36].copy_from_slice(&2048u32.to_le_bytes());
            img[36..40].copy_from_slice(&2u32.to_le_bytes());
        }
        let b = planned(&fat_with(&img).dump());
        assert_eq!(b.problems, [""; 0], "{what}");
        let f = on(&b, Stage::Format, "/dev/sdr");
        let made = f.iter().find(|c| c.contains("mkfs.fat -I ")).unwrap();
        assert!(made.contains(&format!(" -S {bps} ")), "{what}: {made}");
        let as_told = made.contains(&format!(" -b {sector} "));
        assert!(
            as_told == told && (told || !made.contains(" -b ")),
            "{what}: {made}"
        );
        let mut disk = vec![0u8; SIZE];
        assert_eq!(written(&b, &mut disk), 1 + usize::from(at.is_some()));
        let mut want = vec![0u8; SIZE];
        for at in [Some(0), at].into_iter().flatten() {
            want[at + 440..at + 510].copy_from_slice(&img[440..510]);
        }
        assert!(disk == want, "{what}");
        // The source's copy, which the dump doesn't read, may differ (here it
        // is all zero): the step doesn't call it the source's.
        let why = b.stage(Stage::Format).iter().filter_map(|c| c.why.clone());
        let why: Vec<_> = why.filter(|w| w.contains("backup boot sector")).collect();
        let copy = format!("backup boot sector (sector {sector}), the first one's copy");
        assert!(
            why.len() == usize::from(at.is_some()) && why.iter().all(|w| w.ends_with(&copy)),
            "{what}: {why:?}"
        );
    }
}

/// A FAT made over a GPT whose backup copy still lists a partition: that is
/// said where nothing uses the disk, as of any other content, be it by the
/// disk or by its partition from sector 0.
#[test]
fn a_fat_over_an_old_gpt() {
    let auto = |x: &str| format!("{x} /data vfat x-systemd.automount 0 0\n");
    let on_disk = "23 22 8:16 / /srv rw - vfat /dev/sdb rw\n";
    let on_part = "23 22 8:17 / /srv rw - vfat /dev/sdb1 rw\n";
    for (entry, parts, fstab, mounts, said) in [
        (true, 1, String::new(), "", 1),
        (false, 1, String::new(), "", 1),
        (true, 2, "/dev/sdb1 /srv vfat noauto 0 0\n".into(), "", 1),
        (true, 0, String::new(), "", 0),
        (true, 1, String::new(), on_disk, 0),
        (true, 1, String::new(), on_part, 0),
        (false, 1, String::new(), on_disk, 0),
        (true, 1, auto("/dev/sdb"), AUTOFS, 0),
        (true, 1, auto("/dev/sdb1"), AUTOFS, 0),
        (true, 1, auto("UUID=5A3C-F017"), AUTOFS, 0),
        (false, 1, auto("LABEL=DATA"), AUTOFS, 0),
        (true, 1, auto("PARTUUID=5a3cf017-01"), AUTOFS, 0),
        // (Another's.)
        (true, 1, auto("LABEL=OTHER"), AUTOFS, 1),
        (true, 1, auto("PARTUUID=5a3cf017-02"), AUTOFS, 1),
    ] {
        let what = format!("{entry} {parts} {fstab} {mounts}");
        let img = over(&fat_disk(entry)[..34 * 512], parts);
        let v = M {
            part: entry.then_some(0),
            fstab: &fstab,
            mounts,
            ..m(&img)
        }
        .dump();
        let d = sdb(&v);
        assert_eq!(
            d.at(&["partition_table", "whole_disk"]),
            Some(&Value::Bool(true)),
            "{what}"
        );
        let w = warning_texts(&v);
        let w: Vec<_> = w.iter().filter(|w| w.contains("GPT")).collect();
        assert_eq!(w.len(), said, "{what}: {w:?}");
        let s = if parts == 1 { "" } else { "s" };
        for x in [
            "sdb: vfat is on the disk itself, in use by nothing here, and ",
            &format!("what is left of an older GPT lists {parts} partition{s}, which"),
            "this dump has vfat and not the table",
            "the backup copy is at the disk's end",
        ] {
            assert!(w.iter().all(|w| w.contains(x)), "{what}: {w:?}");
        }
        assert_eq!(planned(&v).problems, [""; 0], "{what}");
    }
}

fn opts(only: &str) -> Options {
    let a = [
        "l.json", "--map", "sda=sdq", "--map", "sdb=sdr", "--commit", "--only", only,
    ];
    let Ok(Parsed::Run(o)) = parse_args(&a.map(String::from)) else {
        unreachable!()
    };
    o
}

/// An MBR with boot code and no partition on a disk with nothing else.
#[test]
fn an_empty_disk_with_boot_code() {
    let mbr = |code: &[u8]| {
        let mut img = vec![0u8; SIZE];
        img[..code.len()].copy_from_slice(code);
        img[440..444].copy_from_slice(&0x1234_abcdu32.to_le_bytes());
        img[510..512].copy_from_slice(&[0x55, 0xaa]);
        img
    };
    let img = mbr(b"\x33\xc0\x8e\xd0\xbc\x00\x7c\xfb'\\%s");
    let v = m(&img).dump();
    quiet(&v);
    let b = planned(&v);
    assert_eq!(b.problems, [""; 0]);
    let p = on(&b, Stage::Partition, "/dev/sdr");
    assert!(!p.iter().any(|c| c.contains("sfdisk")), "{p:?}");
    let mut made = vec![0u8; SIZE];
    assert_eq!(written(&b, &mut made), 1);
    assert!(made == img);
    // On a disk used before (an older GPT, a filesystem at 1 MiB, the
    // GPT's backup at the end), its head and end zeroed first, then the
    // sector written: the source's disk, its rest all zero (`rest_zero`).
    let mut used = gpt(1);
    used[2048 * 512..2048 * 512 + 4096].copy_from_slice(&ext4(0x44, "old")[..4096]);
    replay(&b, Stage::Partition, &mut used);
    assert!(used == img);
    // An older dump of it is refused, with what a new one may do: for code
    // nothing names, and for SYSLINUX's, which the new dump keeps too.
    let syslinux = mbr(b"\xfa\x31\xc0\x8e\xd8\x8e\xd0Missing operating system.\r\n");
    for img in [&img, &syslinux] {
        let mach = m(img);
        let p = planned(&mach.before());
        let p = p.coded_problems().0;
        assert!(
            p.iter()
                .any(|p| p.code == ProblemCode::Unsupported && p.text.ends_with(NEWER)),
            "{p:?}"
        );
        assert_eq!(planned(&mach.dump()).problems, [""; 0]);
    }
    // And load's own check knows it.
    let l = Layout::from_json(v).unwrap();
    let t = Tree::new("wholeitself-code");
    t.disk("sdr", "65:16", &made, 512);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let p = prepare(&l, &opts("status"), &sys);
    assert!(partition_done(
        l.disk("sdb").unwrap(),
        p.system.disk("sdr").unwrap()
    ));
    assert!(matches!(
        read_table(&MemSource(made), 512),
        Some(Table::Mbr(_))
    ));

    // A loader that has more elsewhere, a filesystem no probe knows, a disk
    // something is on: refused as before.
    let grub = mbr(&crate::bootcode::samples::grub2_boot_img(1)[..440]);
    let ntfs = mbr(b"\xeb\x52\x90NTFS    ");
    let code = mbr(b"\x33\xc0\x8e");
    // Code no probe names with more of itself after the MBR (GRUB4DOS's
    // grldr.mbr, Plop), or the partitions of a table whose entries were
    // wiped, from sector 63 or 2048, or something at the disk's end: load
    // zeroes all of those and writes back the sector alone.
    let more = |at: usize, what: &[u8]| {
        let mut img = code.clone();
        img[at..at + what.len()].copy_from_slice(what);
        img
    };
    let stage2 = more(512, b"\xfa\xeb\x7cGRLDR");
    let at63 = more(63 * 512, &ext4(0x33, "data")[..4096]);
    let at2048 = more(2048 * 512, &ext4(0x33, "data")[..4096]);
    let end = more(SIZE - 512, b"\x01");
    for mach in [
        m(&stage2),
        m(&at63),
        m(&at2048),
        m(&end),
        m(&grub),
        m(&ntfs),
        M {
            mounts: "23 22 8:16 / /srv rw - fuseblk /dev/sdb rw\n",
            ..m(&code)
        },
        M {
            swap: true,
            ..m(&code)
        },
        m(&lost(512, &[])),
    ] {
        let v = mach.dump();
        assert_eq!(text(&v), text(&mach.before()));
        let p = planned(&v);
        let p = p.coded_problems().0;
        assert!(p.iter().any(|p| p.code == ProblemCode::Unsupported));
    }
}
