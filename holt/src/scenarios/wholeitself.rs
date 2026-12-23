//! A disk that holds a filesystem, swap, a RAID member or a PV itself comes
//! back holding just that, and no table (crate::wholedisk).  What load says
//! of an older dump of one: wholedisk.rs.

use super::audit_probe::{ext4, machine, planned};
use super::{run, warning_texts};
use crate::bytes::MemSource;
use crate::json::Value;
use crate::load::codes::ProblemCode;
use crate::load::commands::Built;
use crate::load::layout::Layout;
use crate::load::target::{partition_done, prepare, table_record, table_record_text};
use crate::load::{Options, Parsed, Stage, parse_args};
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::parttable::{Table, read_table};
use crate::probe::{btrfs, fat, md, misc};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;
use crate::wholedisk::as_before;

const SIZE: usize = 8 << 20;

fn gpt(parts: usize) -> Vec<u8> {
    let mut img = vec![0u8; SIZE];
    let part = (
        "0fc63daf-8483-4772-8e79-3d69d8477de4",
        "cafe0000-0000-4000-8000-000000000001",
        2048,
        4095,
        0,
        "",
    );
    let spec = GptSpec {
        disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
        parts: vec![part; parts],
    };
    write_gpt(&mut img, 512, &spec);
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
fn lost(at: usize, fs: &[u8]) -> Vec<u8> {
    let mut img = vec![0u8; SIZE];
    if let Some(fs) = fs.get(at..) {
        img[at..at + fs.len()].copy_from_slice(fs);
    }
    mbr_entry(&mut img[..512], 0, 0, 0xee, 1, 16383);
    img
}

/// The Debian machine with sdb.
struct M<'a> {
    img: &'a [u8],
    part: Option<u64>,
    fstab: &'a str,
    mounts: &'a str,
    swap: bool,
}

fn m(img: &[u8]) -> M<'_> {
    M {
        img,
        part: None,
        fstab: "",
        mounts: "",
        swap: false,
    }
}

impl M<'_> {
    fn dump(&self) -> Value {
        let t = machine("wholeitself", self.fstab, self.mounts);
        t.disk("sdb", "8:16", self.img, 512);
        if let Some(at) = self.part {
            t.partition("sdb", "sdb1", "8:17", 1, at, 2048, self.img);
        }
        if self.swap {
            t.file(
                "/proc/swaps",
                "Filename\tType\tSize\tUsed\tPriority\n/dev/sdb partition 8188 0 -2\n",
            );
        }
        run(&t, true, FakeRunner::default())
    }
    fn before(&self) -> Value {
        as_before::dumps(|| self.dump())
    }
}

fn sdb(v: &Value) -> &Value {
    let d = v.at(&["storage", "disks"]).and_then(Value::as_array);
    d.unwrap()
        .iter()
        .find(|d| d.get_str("name") == Some("sdb"))
        .unwrap()
}

/// The words of B's steps on the target of sdb, by stage.
fn on(b: &Built, stage: Stage, dev: &str) -> Vec<String> {
    let all = b.stage(stage).iter().map(|c| c.shell());
    all.filter(|c| c.contains(dev)).collect()
}

/// V, but for what this machine's own filesystem says.
fn text(v: &Value) -> String {
    let own = ["available_bytes", "used_bytes", "etc_origins_walk_started"];
    let v = v.pretty();
    v.lines()
        .filter(|l| !own.iter().any(|k| l.contains(k)))
        .collect::<Vec<_>>()
        .join("\n")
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

const FSTAB: &str = "/dev/sdb /srv ext4 defaults 0 2\n";
const MOUNT: &str = "23 22 8:16 / /srv rw - ext4 /dev/sdb rw\n";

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

/// Nothing says which is the real one, or both are: as before, to the byte.
#[test]
fn a_table_that_may_be_in_use_stays() {
    let old_btrfs = |mut img: Vec<u8>| {
        let b = btrfs::sample::image("b", 0);
        img[65536..b.len()].copy_from_slice(&b[65536..]);
        img
    };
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
        ("healthy, not shown, in no use", m(&whole)),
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
    ] {
        assert_eq!(text(&machine.dump()), text(&machine.before()), "{what}");
    }
    // Mounted, with a table that lists nothing: the filesystem's.
    let v = M {
        mounts: btr,
        ..m(&none)
    }
    .dump();
    itself(&v, "btrfs");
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

/// The bytes the steps of B write on /dev/sdr with printf, on IMG.
fn written(b: &Built, img: &mut [u8]) -> usize {
    let mut n = 0;
    for c in b.stages.iter().flat_map(|(_, c)| c) {
        let Some(sh) = c.argv.get(2).filter(|s| s.contains("dd of=/dev/sdr ")) else {
            continue;
        };
        let oct = sh.split('\'').nth(1).unwrap();
        let bytes: Vec<u8> = oct
            .split('\\')
            .skip(1)
            .map(|o| u8::from_str_radix(o, 8).unwrap())
            .collect();
        let at = sh.split("seek=").nth(1).unwrap();
        let at: usize = at.split(' ').next().unwrap().parse().unwrap();
        img[at..at + bytes.len()].copy_from_slice(&bytes);
        n += 1;
    }
    n
}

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
        old.put("partition_table", Value::Null);

        let b = planned(&v);
        assert_eq!(b.problems, [""; 0], "{at}");
        let p = on(&b, Stage::Partition, "/dev/sdr");
        assert!(!p.iter().any(|c| c.contains("sfdisk")), "{p:?}");
        let f = on(&b, Stage::Format, "/dev/sdr");
        assert!(
            f[0].contains("mkfs.fat -I ")
                && f[0].contains("-i 5A3CF017")
                && f[0].contains("-n DATA")
                && f[0].trim_end().ends_with("/dev/sdr 8192"),
            "{f:?}"
        );
        assert_eq!(on(&b, Stage::Mount, "/dev/sdr").len(), 1, "{at}");
        // mkfs.fat's own entry, another's.
        let mut made = fat_disk(true);
        made[440..460].fill(0x5a);
        assert_eq!(written(&b, &mut made), 1);
        assert_eq!(made[440..512], img[440..512], "{at}");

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
    // On a bigger disk the entry is the source's, as the FAT keeps the
    // source's size there.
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
    let l = Layout::from_json(
        M {
            part: Some(0),
            ..m(&img)
        }
        .dump(),
    )
    .unwrap();
    let c = &l.disk("sdb").unwrap().content;
    let b = crate::wholedisk::fat_mbr(c, SIZE as u64, 512).unwrap();
    assert_eq!(b[..], img[440..510]);
    assert_eq!(b[18..22], 16384u32.to_le_bytes());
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
