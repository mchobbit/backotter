//! What an older table was, a restore that worked before works still: a disk
//! or array that holds something itself has that in the dump, and not what is
//! left of an older table under it (crate::wholedisk), only where load does no
//! worse by that.  Over everything a probe knows, whether load makes it or
//! refuses it, and why ever it does.

use super::audit_probe::{ext4, planned, with_sda};
use super::wholedisk::{PV0, PV1, ROOT, pv};
use super::wholeitself::{
    SIZE, all_over, damaged, disk, gpt, lost, roomy, unmade, vdev, with_args,
};
use super::{refusals, run, warning_texts};
use crate::bytes::MemSource;
use crate::json::Value;
use crate::load::Stage;
use crate::probe::{
    bcachefs, bfs, btrfs, ext, f2fs, geli, hammer2, luks, md, misc, nilfs2, redoxfs, ufs, xfs,
};
use crate::sys::FakeRunner;
use crate::wholedisk::as_before;

/// A content of a disk or array itself: its name, the type it is mounted as
/// (none: "", nothing mounts it) and its bytes.
type On = (&'static str, &'static str, Vec<u8>);

/// What load makes, and what it refuses for one reason or another: its kind,
/// a feature, a size, or what isn't in the dump.
fn contents() -> Vec<On> {
    let ext = |incompat: u32, ro: u32| ext::sample::image(0x4, 0x2 | 0x40 | incompat, ro, "e");
    let mut multi = bcachefs::sample::image("c", 0);
    multi[4096 + 123] = 2;
    let mut b2 = btrfs::sample::image("b", 0);
    b2[0x10088] = 2;
    let mut too_big = ext4(0x33, "data");
    too_big[1024 + 4..1024 + 8].copy_from_slice(&0xffff_0000u32.to_le_bytes());
    let mut journal = ext4(0x33, "data");
    journal[1024 + 208..1024 + 224].fill(0xaa);
    journal[1024 + 228..1024 + 232].copy_from_slice(&0x0811u32.to_le_bytes());
    // XFS's superblock alone: 4 groups of 65536 blocks.
    let xfs = |at: usize, n: &[u8]| {
        let mut x = xfs::sample::image("data")[..512].to_vec();
        x[at..at + n.len()].copy_from_slice(n);
        x
    };
    let mut member = vec![0u8; SIZE];
    let sb = md::sample::v1(SIZE, 4096, "deb13:0", 1, 0, 0);
    member[4096..8192].copy_from_slice(&sb[4096..8192]);
    let mut provider = vec![0u8; SIZE];
    provider[SIZE - 512..].copy_from_slice(&geli::sample::guest(SIZE)[SIZE - 512..]);
    // Two signatures: an ext4's superblock and, past the GPT, a btrfs's.
    let mut both = ext4(0x33, "data")[..34 * 512].to_vec();
    both.resize(0x11000, 0);
    both[0x10000..].copy_from_slice(&btrfs::sample::image("b", 0)[0x10000..0x11000]);
    let luks = "4f3a0b1c-0000-4000-8000-000000000001";
    let mut all: Vec<On> = unmade().into_iter().map(|(k, b, t, _)| (k, t, b)).collect();
    all.extend([
        ("ext4", "ext4", ext4(0x33, "data")),
        ("ext4 bigalloc", "ext4", ext(0x200, 0x1 | 0x200)),
        ("ext4 odd feature", "ext4", ext(0x4000_0000, 0x1)),
        ("ext4 too big", "ext4", too_big),
        ("ext4 external journal", "ext4", journal),
        ("an ext4's journal", "", ext::sample::image(0, 0x8, 0, "j")),
        ("ext4 and btrfs", "ext4", both),
        ("f2fs", "f2fs", f2fs::sample::image("f", 0)),
        ("f2fs odd feature", "f2fs", f2fs::sample::image("f", 0xffff)),
        ("btrfs", "btrfs", btrfs::sample::image("b", 0)),
        ("btrfs, one of two", "btrfs", b2),
        ("bcachefs", "bcachefs", bcachefs::sample::image("c", 0)),
        ("bcachefs, one of two", "bcachefs", multi),
        ("xfs", "xfs", xfs(0, b"XFSB")),
        ("xfs external log", "xfs", xfs(48, &[0; 8])),
        ("an xfs's log", "", xfs::sample::log_record(0xa0)),
        // One group of 1 GiB and one of 10 MiB.
        ("xfs short group", "xfs", {
            let mut x = xfs(8, &(262_144u64 + 2560).to_be_bytes());
            x[84..88].copy_from_slice(&262_144u32.to_be_bytes());
            x[88..92].copy_from_slice(&2u32.to_be_bytes());
            x
        }),
        ("nilfs2", "nilfs2", nilfs2::sample::image("n", 0)),
        ("jfs", "jfs", misc::sample::jfs(1, "j")),
        ("swap", "swap", misc::sample::swap(2048, "")),
        ("luks2, closed", "", luks::sample::luks2(luks, "")),
        ("luks1, closed", "", super::luks1_header(luks).to_vec()),
        ("ufs", "ufs", ufs::sample::image("u")),
        ("befs", "befs", bfs::sample::image("b")),
        ("hammer2", "", hammer2::sample::image()),
        ("redoxfs", "", redoxfs::sample::image()),
        ("geli", "", provider),
        ("md member", "", member),
        ("pv, its lv active", "lv", pv(PV0, false)),
        ("pv, one of two", "", pv(PV0, true)),
        ("zfs, not imported", "", vdev(vec![0u8; SIZE])),
    ]);
    all
}

/// Of a volume group or a pool on two disks that nothing uses, each over what
/// is left of an older GPT, load makes nothing: both come back with the table,
/// and dump says what to do about each.  One disk alone is no better without
/// the other's.
#[test]
fn what_is_on_two_disks_in_no_use() {
    let pool = vdev(vec![0u8; SIZE]);
    for (kind, on, way) in [
        (
            "LVM2_member",
            [pv(PV0, true), pv(PV1, true)],
            "with the group's volumes active",
        ),
        ("zfs_member", [pool.clone(), pool], "import its pool"),
    ] {
        for parts in [0, 1] {
            let dump = || {
                let t = with_sda("kepttable-two", "", "", 2 << 20);
                t.disk("sdb", "8:16", &all_over(&on[0], parts), 512).disk(
                    "sdc",
                    "8:32",
                    &all_over(&on[1], parts),
                    512,
                );
                roomy(&t, &["sdb", "sdc"]);
                run(&t, true, FakeRunner::default())
            };
            let (v, old) = (dump(), as_before::dumps(dump));
            assert_eq!(with_args(&old, &[]), [""; 0], "{kind}, {parts}");
            assert_eq!(with_args(&v, &[]), [""; 0], "{kind}, {parts}");
            assert_eq!(refusals(&v), [], "{kind}, {parts}");
            for path in [&["storage", "disks"][..], &["storage", "lvm"]] {
                assert_eq!(v.at(path), old.at(path), "{kind}, {parts}");
            }
            let w = warning_texts(&v);
            for n in ["sdb", "sdc"] {
                let own = format!("{n}: ");
                let mut w = w.iter().filter(|w| w.starts_with(&own));
                let said = |w: &String| w.contains(kind) && w.contains(way);
                assert!(w.next().is_some_and(said), "{n}: {parts}: {w:?}");
            }
        }
    }
}

/// A pool in no use on a disk over an older table and on one without: load
/// refuses the dump for the pool with that table too, on the other disk alone
/// then, and that is no new reason.  The disk comes back with its table.
#[test]
fn a_pool_in_no_use_also_on_a_disk_without_a_table() {
    let pool = vdev(vec![0u8; SIZE]);
    let t = with_sda("kepttable-pool", "", "", 2 << 20);
    t.disk("sdb", "8:16", &all_over(&pool, 0), 512)
        .disk("sdc", "8:32", &pool, 512);
    roomy(&t, &["sdb", "sdc"]);
    let v = run(&t, true, FakeRunner::default());
    let on = |n: &str| disk(&v, n).at(&["content", "type"]).and_then(Value::as_str);
    assert_eq!((on("sdb"), on("sdc")), (None, Some("zfs_member")));
}

/// Of two copies of one btrfs, each over what is left of an older GPT, load
/// makes neither beside the other.  The one in no use comes back with its
/// table, and so the one that an automount waits for with the btrfs.
#[test]
fn a_copy_in_no_use_keeps_its_table() {
    let b = btrfs::sample::image("b", 0);
    for at in ["sdb", "sdc"] {
        let fstab = format!("/dev/{at} /srv btrfs x-systemd.automount 0 0\n");
        let mounts = "23 22 0:41 / /srv rw - autofs systemd-1 rw\n";
        let t = with_sda("kepttable-copy", &fstab, mounts, 2 << 20);
        for (n, no) in [("sdb", "8:16"), ("sdc", "8:32")] {
            t.disk(n, no, &all_over(&b, 0), 512);
        }
        roomy(&t, &["sdb", "sdc"]);
        let v = run(&t, true, FakeRunner::default());
        for n in ["sdb", "sdc"] {
            let d = disk(&v, n);
            let content = d.at(&["content", "type"]).and_then(Value::as_str);
            assert_eq!(content, (n == at).then_some("btrfs"), "{n}, {at} in use");
        }
        assert_eq!(with_args(&v, &[]), [""; 0], "{at}");
    }
}

/// A btrfs on two disks, one with GRUB in sector 0, which keeps its protective
/// MBR for that: without the disk, which takes --leave-out-disk, load can't make
/// the btrfs, so the other keeps its older table, and the option works.
#[test]
fn one_of_two_beside_a_disk_load_can_leave_out() {
    // autorewritten
    // In the superblock: the number of devices, then this one's ID and UUID.
    let mut one = btrfs::sample::image("b", 0);
    one[0x10088] = 2;
    let mut two = one.clone();
    (two[0x100c9], two[0x1010b]) = (2, 2);
    let mut grub = lost(512, &one);
    grub[..440].copy_from_slice(&crate::bootcode::samples::grub2_boot_img(1)[..440]);
    let over_table = all_over(&two, 0);
    let members = "/sys/fs/btrfs/b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf/devices";
    let used = "23 22 0:55 / /srv rw - btrfs /dev/sdb rw\n";
    for (fstab, mounts) in [("", ""), ("/dev/sdb /srv btrfs defaults 0 0\n", used)] {
        let dump = || {
            let t = with_sda("kepttable-beside", fstab, mounts, 2 << 20);
            for (name, devno, img) in [("sdb", "8:16", &grub), ("sdc", "8:32", &over_table)] {
                t.disk(name, devno, img, 512);
                if !mounts.is_empty() {
                    t.file(&format!("{members}/{name}"), "");
                }
            }
            roomy(&t, &["sdb", "sdc"]);
            run(&t, true, FakeRunner::default())
        };
        let (v, old) = (dump(), as_before::dumps(dump));
        let leave_out = ["--leave-out-disk", "sdb"];
        assert_eq!(with_args(&old, &leave_out), [""; 0], "{fstab}");
        assert_eq!(with_args(&v, &leave_out), [""; 0], "{fstab}");
        assert_eq!(with_args(&v, &[]).len(), 1, "{fstab}");
        let [table, was] = [&v, &old].map(|d| disk(d, "sdc").get("partition_table"));
        assert_eq!(table, was, "{fstab}");
        let w = warning_texts(&v);
        let said = |w: &String| w.starts_with("sdc: btrfs is on the disk itself");
        assert!(w.iter().any(said), "{fstab}: {w:?}");
    }
}

/// How a machine has the disk or array it holds on: not at all, or mounted or
/// waited for by an automount, by its path or its UUID.
const HOW: [&str; 4] = ["idle", "mounted", "automount", "automount by UUID"];

/// The dump of the Debian machine with IMG on DEV, sdb or md0, of whose
/// content's type FSTYPE is; in use as HOW has it.
fn dump(img: &[u8], dev: &str, fstype: &str, how: &str) -> Value {
    let devno = if dev == "md0" { "9:0" } else { "8:16" };
    let (mut fstab, mut mounts) = (String::new(), String::new());
    let mounted = !matches!(fstype, "" | "lv" | "swap");
    match how {
        "mounted" if mounted => {
            fstab = format!("/dev/{dev} /srv {fstype} defaults 0 2\n");
            mounts = format!("23 22 {devno} / /srv rw - {fstype} /dev/{dev} rw\n");
        }
        "automount" | "automount by UUID" if mounted => {
            let on = crate::probe::probe_all(&MemSource(img.to_vec()));
            let uuid = on.iter().find_map(|c| c.uuid.clone());
            let spec = match uuid.filter(|_| how != "automount") {
                Some(u) => format!("UUID={u}"),
                None => format!("/dev/{dev}"),
            };
            fstab = format!("{spec} /srv {fstype} x-systemd.automount 0 2\n");
            mounts = "23 22 0:41 / /srv rw - autofs systemd-1 rw\n".into();
        }
        _ => {}
    }
    let t = with_sda("kepttable", &fstab, &mounts, 2 << 20);
    if dev == "md0" {
        for (slot, (n, no)) in [("sdb", "8:16"), ("sdc", "8:32")].iter().enumerate() {
            let mut member = vec![0u8; SIZE];
            let sb = md::sample::v1(SIZE, 4096, "deb13:0", 1, 0, 0);
            member[4096..8192].copy_from_slice(&sb[4096..8192]);
            t.disk(n, no, &member, 512)
                .file(&format!("/sys/block/{n}/holders/md0"), "")
                .file(&format!("/sys/block/md0/slaves/{n}"), "")
                .file(
                    &format!("/sys/block/md0/md/dev-{n}/slot"),
                    format!("{slot}\n"),
                );
        }
        t.file("/sys/block/md0/md/level", "raid1\n")
            .file("/sys/block/md0/md/raid_disks", "2\n")
            .file("/sys/block/md0/md/metadata_version", "1.2\n")
            .file("/sys/block/md0/md/array_state", "clean\n");
    }
    t.disk(dev, devno, img, 512);
    roomy(&t, &["sdb", "sdc", dev]);
    if how == "mounted" && fstype == "swap" {
        let head = "Filename\tType\tSize\tUsed\tPriority\n";
        t.file(
            "/proc/swaps",
            format!("{head}/dev/{dev} partition 8188 0 -2\n"),
        );
    }
    if how == "mounted" && fstype == "lv" {
        t.disk("dm-0", "253:0", &vec![0u8; 1 << 20], 512)
            .file("/sys/block/dm-0/dm/name", "vg0-root\n")
            .file("/sys/block/dm-0/dm/uuid", format!("{ROOT}\n"))
            .file(&format!("/sys/block/dm-0/slaves/{dev}"), "")
            .file(&format!("/sys/block/{dev}/holders/dm-0"), "");
    }
    run(&t, true, FakeRunner::default())
}

/// Whether load makes anything of what is on DEV itself, by the dump V.
fn made(v: &Value, dev: &str) -> bool {
    let to = if dev == "md0" { "/dev/md" } else { "/dev/sdr" };
    let b = planned(v);
    let steps = [Stage::Assemble, Stage::Format].into_iter();
    let mut steps = steps.flat_map(|s| b.stage(s));
    steps.any(|c| {
        let c = c.shell();
        c.contains(to) && !c.contains("mdadm --create")
    })
}

/// What is wrong with the dump of a machine that has what ON is over what is
/// left of each older table, against the one with that table; and how many of
/// them load makes it from.
fn compared((name, fstype, fs): &On) -> (Vec<String>, usize) {
    let table = |parts| {
        let mut img = all_over(fs, parts);
        // (GELI's, at a disk's end, where the GPT's copy isn't.)
        if fs.len() == SIZE && fs.ends_with(&[0; 4]) != img.ends_with(&[0; 4]) {
            img[SIZE - 512..].copy_from_slice(&fs[SIZE - 512..]);
        }
        img
    };
    // What isn't where the GPT's first copy is.
    let good = |parts| {
        let mut img = gpt(parts);
        for (to, from) in img.iter_mut().zip(fs).skip(34 * 512) {
            *to |= from;
        }
        img
    };
    let (mut wrong, mut makes) = (Vec::new(), 0);
    for (state, img, hows) in [
        ("a GPT of none", table(0), &HOW[..2]),
        ("a GPT of one", table(1), &HOW[..]),
        ("a protective MBR", lost(512, fs), &HOW[..2]),
        ("a good GPT of none", good(0), &HOW[1..2]),
        ("a good GPT of one", good(1), &HOW[1..2]),
        ("a GPT that spared it", damaged(good(1)), &HOW[..1]),
    ] {
        for dev in ["sdb", "md0"] {
            // (An array is as a disk, but for the MBR, which load makes on
            // none: enough of them.)
            if dev == "md0" && !state.starts_with("a GPT of") {
                continue;
            }
            for how in hows {
                if *how != "idle" && fstype.is_empty() {
                    continue;
                }
                let what = format!("{name} on {dev} over {state}, {how}");
                let v = dump(&img, dev, fstype, how);
                let old = as_before::dumps(|| dump(&img, dev, fstype, how));
                let (p, was) = (with_args(&v, &[]), with_args(&old, &[]));
                // (Of a filesystem on several disks, which the line names no one
                // of, load refuses the automount: what it waits for isn't made.)
                let several = *name == "bcachefs, one of two"
                    && how.ends_with("UUID")
                    && with_args(&v, &["--accept-empty", dev]).is_empty();
                if !p.is_empty() && was.is_empty() && !several {
                    wrong.push(format!("{what}: now refused: {p:?}"));
                }
                if !p.is_empty() && refusals(&v).is_empty() && !refusals(&old).is_empty() {
                    wrong.push(format!("{what}: no mark for {p:?}"));
                }
                for option in ["--leave-out-disk", "--accept-empty"] {
                    let args = [option, dev];
                    let p = if p.is_empty() {
                        Vec::new()
                    } else {
                        with_args(&v, &args)
                    };
                    if !p.is_empty() && with_args(&old, &args).is_empty() {
                        wrong.push(format!("{what}: {args:?} worked: {p:?}"));
                    }
                }
                let says = |v: &Value| {
                    let own = format!("{dev}: ");
                    warning_texts(v).iter().any(|w| w.starts_with(&own))
                };
                let made = made(&v, dev);
                makes += usize::from(made);
                if says(&old) && !says(&v) && !made {
                    wrong.push(format!("{what}: not said"));
                }
            }
        }
    }
    (wrong, makes)
}

/// Over what is left of an older table, whatever is on the disk or array, idle
/// or in use: load refuses the dump only where it refused the one with the
/// table, and takes every option that it took then; and what the dump said of
/// the disk then, it says of it still, unless a restore now makes what is on
/// it.
#[test]
fn nothing_is_refused_that_the_table_restored() {
    let all = contents();
    let (wrong, makes): (Vec<_>, Vec<_>) = std::thread::scope(|s| {
        let each: Vec<_> = all.chunks(all.len().div_ceil(4)).collect();
        let run = |c: &'_ [On]| c.iter().map(compared).collect::<Vec<_>>();
        let threads: Vec<_> = each.into_iter().map(|c| s.spawn(move || run(c))).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap()).unzip()
    });
    let wrong = wrong.concat();
    assert!(wrong.is_empty(), "{}: {}", wrong.len(), wrong.join("\n"));
    // (The other way about: what load makes is taken, not all of it kept.)
    let makes: usize = makes.iter().sum();
    assert!(makes > 50, "{makes}");
}
