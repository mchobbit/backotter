//! An md array on whole disks: what its members show besides it (the
//! array's own data with metadata 1.0, an old table with 1.2).

use super::audit_probe::{ext4, machine, planned};
use super::{run, warning_texts};
use crate::json::Value;
use crate::load::codes::ProblemCode;
use crate::load::layout::Layout;
use crate::load::target::{erase_gate, prepare, table_record, table_record_text};
use crate::load::unmakeable::NEWER;
use crate::load::{Options, Parsed, parse_args};
use crate::probe::md;
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;
use crate::wholedisk::as_before::unmarked;

const SIZE: usize = 8 << 20;

/// The member I of a RAID1, metadata 1.0 (its superblock near the end, the
/// array's DATA from the start) or 1.2.
fn member(i: u16, at_end: bool, data: &[u8]) -> Vec<u8> {
    let at = if at_end { SIZE - 8192 } else { 4096 };
    let mut m = md::sample::v1(SIZE, at, "deb13:0", 1, u32::from(i), i);
    if at_end {
        m[at + 128..at + 136].fill(0); // data_offset
    }
    m[..data.len()].copy_from_slice(data);
    m
}

/// The dump of the Debian machine with md0 on sdb and sdc, mounted at /srv.
fn dump(img: impl Fn(u16) -> Vec<u8>, version: &str) -> Value {
    let t = machine(
        "mdwhole",
        "/dev/md0 /srv ext4 defaults 0 2\n",
        "23 22 9:0 / /srv rw - ext4 /dev/md0 rw\n",
    );
    for (i, n) in ["sdb", "sdc"].into_iter().enumerate() {
        let i = u16::try_from(i).unwrap();
        t.disk(n, &format!("8:{}", 16 * (i + 1)), &img(i), 512)
            .file(&format!("/sys/block/{n}/holders/md0"), "")
            .file(&format!("/sys/block/md0/slaves/{n}"), "")
            .file(&format!("/sys/block/md0/md/dev-{n}/slot"), format!("{i}\n"));
    }
    t.disk("md0", "9:0", &ext4(0x44, "data"), 512)
        .file("/sys/block/md0/size", "131072\n")
        .file("/sys/block/md0/md/level", "raid1\n")
        .file("/sys/block/md0/md/raid_disks", "2\n")
        .file("/sys/block/md0/md/metadata_version", format!("{version}\n"))
        .file("/sys/block/md0/md/array_state", "clean\n");
    run(&t, true, FakeRunner::default())
}

/// The rescue system, its sdr and sds made by the restore of L: members of
/// the array md127 with DATA in it.  WROTE: in this session.  SERIAL: the
/// kernel knows the disks by one.
fn rescue(l: &Layout, data: &[u8], wrote: bool, serial: bool) -> Tree {
    let t = Tree::new("mdwhole-rescue");
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    t.disk("sdq", "65:0", &[0u8; 72 << 20], 512);
    for (i, n) in ["sdr", "sds"].into_iter().enumerate() {
        let i = u16::try_from(i).unwrap();
        t.disk(
            n,
            &format!("65:{}", 16 * (i + 1)),
            &member(i, true, data),
            512,
        )
        .file(&format!("/sys/block/{n}/holders/md127"), "")
        .file(&format!("/sys/block/md127/slaves/{n}"), "");
        if serial {
            t.file(&format!("/sys/block/{n}/serial"), format!("S{i}\n"));
        }
    }
    t.disk("md127", "9:127", &data[..4096], 512);
    if wrote {
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let p = prepare(l, &opts("close"), &sys);
        for (src, tgt) in [("sdb", "sdr"), ("sdc", "sds")] {
            let (d, tg) = (l.disk(src).unwrap(), p.system.disk(tgt).unwrap());
            t.file(&table_record(tgt), table_record_text(l, d, tg, &sys));
        }
    }
    t
}

fn opts(only: &str) -> Options {
    let a = "l.json --map sda=sdq --map sdb=sdr --map sdc=sds --commit --only";
    let mut a: Vec<String> = a.split(' ').map(String::from).collect();
    a.push(only.into());
    if only == "restore" {
        a.extend(["--repo".into(), "/srv/r".into()]);
    }
    let Ok(Parsed::Run(o)) = parse_args(&a) else {
        unreachable!()
    };
    o
}

/// The mapping's problems of the array's disks on T, by code, with the
/// erase gate's when GATE.
fn refused(l: &Layout, t: &Tree, only: &str, gate: bool) -> Vec<(ProblemCode, String)> {
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let o = opts(only);
    let p = prepare(l, &o, &sys);
    let mut out = p.mapping.problems.iter().cloned().collect::<Vec<_>>();
    if gate {
        out.extend(erase_gate(l, &o, &p.system, &sys, &p.mapping));
    }
    out.into_iter()
        .filter(|p| !p.text.starts_with("sda "))
        .map(|p| (p.code, p.text))
        .collect()
}

/// A stage run by itself after the restore: the members begin with the
/// array's filesystem, whose UUID is the array's in the dump and not the
/// disk's.  It was "held", and the way on it gave wiped the restore.
#[test]
fn a_restored_member_with_its_superblock_at_the_end_is_known() {
    let data = ext4(0x44, "data");
    let v = dump(|i| member(i, true, &data), "1.0");
    assert_eq!(planned(&v).problems, [""; 0]);
    let l = Layout::from_json(v).unwrap();
    for only in ["format", "mount", "restore", "boot", "close"] {
        for (wrote, serial) in [(true, true), (true, false), (false, true)] {
            let t = rescue(&l, &data, wrote, serial);
            assert_eq!(refused(&l, &t, only, wrote), [], "{only} {wrote} {serial}");
        }
    }
}

/// What is there isn't the layout's: refused, but --erase is said only of a
/// disk this session's restore didn't write.
#[test]
fn erase_is_never_said_of_what_this_restore_wrote() {
    let v = dump(|i| member(i, true, &ext4(0x44, "data")), "1.0");
    let l = Layout::from_json(v).unwrap();
    let other = ext4(0x55, "other");
    for held in [true, false] {
        for wrote in [true, false] {
            let t = rescue(&l, &other, wrote, true);
            if !held {
                for n in ["sdr", "sds"] {
                    std::fs::remove_file(t.p(&format!("/sys/block/{n}/holders/md127"))).unwrap();
                }
            }
            let r = refused(&l, &t, "close", false);
            assert_eq!(r.len(), 2, "{r:?}");
            for (code, text) in r {
                assert_eq!(text.contains("--erase"), !wrote, "{text}");
                assert_eq!(text.contains("is held by md127"), held, "{text}");
                assert!(!wrote || !matches!(code, ProblemCode::Held | ProblemCode::NotBlank));
            }
        }
    }
}

/// An old MBR in front of a 1.2 member, which doesn't use that sector: the
/// table goes, the array needn't be made again.  The dump says that this
/// bko-holt made it, so load doesn't say to dump again with this one: it
/// would only of an older one's.
#[test]
fn an_empty_mbr_before_a_member_is_cleared_in_place() {
    let mbr = |i: u16, at_end: bool, loader: bool| {
        let mut m = member(i, at_end, &[]);
        if loader {
            m[..440].copy_from_slice(&crate::bootcode::samples::grub2_boot_img(1)[..440]);
        }
        m[400] = 1;
        m[510..512].copy_from_slice(&[0x55, 0xaa]);
        m
    };
    for (version, loader, light) in [
        ("1.2", false, true),
        ("1.0", false, false),
        ("1.2", true, false),
    ] {
        let v = dump(|i| mbr(i, version == "1.0", loader), version);
        let w = warning_texts(&v);
        let p = planned(&v).problems;
        assert_eq!(
            v.at(&["tool", "features"]),
            Some(&Value::from(vec!["whole_disk_content"]))
        );
        let old = planned(&unmarked(v)).problems;
        let newer = |x: &String| x.ends_with(NEWER);
        assert_eq!(p.iter().filter(|x| newer(x)).count(), 0, "{p:?}");
        // (Of a boot loader's MBR, an older dump lacks nothing.)
        let of = if loader { 0 } else { 2 };
        assert_eq!(old.iter().filter(|x| newer(x)).count(), of, "{old:?}");
        for n in ["sdb", "sdc"] {
            let what = format!("{n}: its table in the dump is an MBR with no partition");
            for list in [&w, &p] {
                let of: Vec<&String> = list.iter().filter(|x| x.starts_with(&what)).collect();
                assert_eq!(of.len(), 1, "{list:?}");
                assert_eq!(
                    of[0].contains(&format!("`wipefs -b -f -o 0x1fe /dev/{n}`")),
                    light,
                    "{}",
                    of[0]
                );
                assert!(!light || !of[0].contains("make that anew"), "{}", of[0]);
            }
        }
    }
}
