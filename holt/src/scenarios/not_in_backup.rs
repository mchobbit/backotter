// ---- files that are in no backup, and what says so ----
//
// The dump sees the filesystem or the pool, no backup of files has what is
// in it, and a restore makes it anew empty or refuses the dump (the user,
// 2026-12-23): a mounted filesystem on an LV that isn't part of an own tree
// (load/unbacked.rs), a ZFS pool that isn't imported (report/zfs.rs), a
// filesystem that another mount hid (covered.rs, load/covered.rs).  A test
// for each such warning and for each case that must stay quiet.  A warning
// only adds words: the plan's problems and commands and the exit status are
// what they were.  What the user had refused (2026-12-24) has its tests
// beside the warning's: a data disk of an own-tree system, though the backup
// has a raw volume's image of it (load/unbacked.rs `outside`); and, where the
// restore would erase the only copy, on the source's own disk, a hidden
// filesystem (load/covered.rs `only_copy_of`) and a partition of the user's
// own beside an own tree's (load/unbacked.rs `extra_partition`).

use super::audit_probe::{SECTORS, START, ext4, machine, mbr_disk, planned, planned_with, uuid};
use super::audit_r2bugreport::planned_on;
use super::ostree::{kinoite_ostree, kinoite_runner};
use super::{
    MIB, easyos, kdelinux, puppy, put, run, set_in, steamos, tinyhat, ubuntu_core, warning_texts,
    zimaos,
};
use crate::fatfs::testimg::{Node, fat16, file};
use crate::json::Value;
use crate::load::codes::{Note, NoteCode, Problem, ProblemCode};
use crate::load::commands::{Built, Cmd};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{Parsed, Stage, parse_args, reformat};
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::probe::{bcachefs, btrfs, f2fs, fat, lvm, ufs, xfs, zfs};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;
use std::fmt::Write as _;

mod apart;
mod beside_raw;
mod boot;
mod both_disks;
mod by_name;
mod every_kind;
mod in_place;
mod layers;
mod lost_halves;
mod net;
mod on_lvm;
mod partly;
mod pools;
mod zfs_sets;

/// The plan's notes that a filesystem comes back with nothing in it
/// (`not_restored`).
fn not_restored(b: &Built) -> Vec<Note> {
    let mut n = b.coded_notes().0;
    n.retain(|n| n.code == NoteCode::NotRestored);
    n
}

/// Every command of every stage of a plan.
fn commands(b: &Built) -> Vec<String> {
    let of = |(s, c): &(Stage, Vec<Cmd>)| {
        c.iter()
            .map(|c| format!("{s:?}: {}", c.shell()))
            .collect::<Vec<_>>()
    };
    b.stages.iter().flat_map(of).collect()
}

/// A line more in T's mount table.
fn mounted(t: &Tree, line: &str) {
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file("/proc/self/mountinfo", format!("{mi}{line}\n"));
}

/// A rescue system: a blank disk of 200 MiB for each of DISKS, and the
/// tools a plan asks for.
fn rescue(disks: &[&str]) -> Tree {
    let t = Tree::new("not-in-backup-rescue");
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    for (i, d) in disks.iter().enumerate() {
        t.disk(d, &format!("253:{}", i * 16), &vec![0u8; 200 * MIB], 512);
    }
    for p in "bash blkid blockdev btrfs btrfstune cat chroot cp cryptsetup dd dmsetup e2fsck efibootmgr fatlabel install ln lsblk lvchange lvcreate lvm lvs mdadm mkdir mke2fs mkfs.btrfs mkfs.fat mkfs.vfat mkfs.xfs mkswap mlabel modprobe mount mv partprobe pvcreate pvs restic restic-bko rm rustic rustic-bko setfattr sfdisk sgdisk sh swapoff swapon sync touch tune2fs udevadm umount unsquashfs vgcfgrestore vgchange vgcreate vgs wipefs xfs_admin xfs_db xfs_io zfs zgenhostid zpool".split(' ') {
        t.file(&format!("/usr/sbin/{p}"), "");
    }
    t.bko_holt();
    t
}

/// The rescue system on the machine of T itself: each of its DISKS (as T has
/// it, by which name here) with what is on it now.
fn itself(t: &Tree, disks: &[(&str, &str)]) -> Tree {
    let r = rescue(&[]);
    for (i, (from, to)) in disks.iter().enumerate() {
        let img = std::fs::read(t.p(&format!("/dev/{from}"))).unwrap();
        r.disk(to, &format!("253:{}", i * 32), &img, 512);
        let p = if from.ends_with(|c: char| c.is_ascii_digit()) {
            "p"
        } else {
            ""
        };
        for n in 1..16 {
            let sectors = |f: &str| -> Option<u64> {
                let at = t.p(&format!("/sys/block/{from}/{from}{p}{n}/{f}"));
                std::fs::read_to_string(at).ok()?.trim().parse().ok()
            };
            if let (Some(start), Some(size)) = (sectors("start"), sectors("size")) {
                let nr = format!("253:{}", i * 32 + n);
                let n32 = u32::try_from(n).unwrap();
                r.partition(to, &format!("{to}{n}"), &nr, n32, start, size, &img);
            }
        }
    }
    r
}

/// The type of a partition with a Linux filesystem.
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
/// And of one with swap.
const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";

/// And of one with LVM.
const LVM: &str = "e6d6d379-f507-44c2-a23c-238f2a3df928";

/// T's disk DISK with one more partition after its last, by the disk's own
/// table: the ext4 "mine".  Its name; mounted at AT, where one is given.
fn extra(t: &Tree, disk: &str, at: Option<&str>) -> String {
    extra_of(t, disk, at, [LINUX, "ext4"], &ext4(0x66, "mine"))
}

/// The same with FS on it: the partition's TYPE, and that of its mount.
fn extra_of(t: &Tree, disk: &str, at: Option<&str>, [ty, fstype]: [&str; 2], fs: &[u8]) -> String {
    const MINE: &str = "5a5a5a5a-1111-4222-8333-444455556666";
    let dev = t.p(&format!("/dev/{disk}"));
    let mut img = std::fs::read(&dev).unwrap();
    let was = img.len();
    let start = (was as u64 / 512).next_multiple_of(2048);
    let size = start + SECTORS + 2048;
    img.resize(usize::try_from(size).unwrap() * 512, 0);
    let old = crate::bytes::MemSource(img[..was].to_vec());
    let n = if let Some(g) = crate::parttable::read_gpt(&old, 512) {
        let own = g.parts.iter().map(|p| {
            let (ty, id) = (p.type_guid.as_str(), p.uuid.as_str());
            let (first, last) = (p.first_lba, p.last_lba);
            (ty, id, first, last, p.attributes, p.name.as_str())
        });
        let mut parts: Vec<_> = own.collect();
        let second = parts.iter().any(|p| p.1.eq_ignore_ascii_case(MINE));
        let (id, name) = if second {
            ("6b6b6b6b-1111-4222-8333-444455556666", "mine2")
        } else {
            (MINE, "mine")
        };
        parts.push((ty, id, start, start + SECTORS - 1, 0, name));
        let n = parts.len();
        // The backup table at the old end goes; the MBR's code stays.
        img[was - 33 * 512..was].fill(0);
        let code = img[..440].to_vec();
        let disk_guid = &g.disk_guid;
        write_gpt(&mut img, 512, &GptSpec { disk_guid, parts });
        img[..440].copy_from_slice(&code);
        n
    } else {
        let n = (0..4).find(|i| img[446 + i * 16 + 4] == 0).unwrap();
        let (first, sectors) = (u32::try_from(start).unwrap(), 131_072);
        let id = match ty {
            LINUX => 0x83,
            SWAP => 0x82,
            LVM => 0x8e,
            _ => 0xef,
        };
        mbr_entry(&mut img[..512], n, 0, id, first, sectors);
        n + 1
    };
    put(&mut img, usize::try_from(start).unwrap(), fs);
    std::fs::write(&dev, &img).unwrap();
    t.file(&format!("/sys/block/{disk}/size"), format!("{size}\n"));
    let nr = std::fs::read_to_string(t.p(&format!("/sys/block/{disk}/dev"))).unwrap();
    let nr = format!("{}:{n}", nr.split(':').next().unwrap());
    let p = if disk.starts_with("nvme") { "p" } else { "" };
    let part = format!("{disk}{p}{n}");
    t.partition(
        disk,
        &part,
        &nr,
        u32::try_from(n).unwrap(),
        start,
        SECTORS,
        &img,
    );
    if let Some(at) = at {
        mounted(
            t,
            &format!("980 1 {nr} / {at} rw - {fstype} /dev/{part} rw"),
        );
    }
    part
}

/// The arguments that restore each of DISKS (`itself`'s) where it is.
fn in_place(disks: &[(&str, &str)]) -> Vec<String> {
    let of = |(from, to): &(&str, &str)| {
        let map = format!("{from}={to}");
        ["--map".into(), map, "--erase".into(), format!("/dev/{to}")]
    };
    disks.iter().flat_map(of).collect()
}

/// The problems of load's plan of V on rescue system T.
fn problems(v: &Value, t: &Tree, args: &[String], more: &[&str]) -> Vec<Problem> {
    let mut all = vec!["l.json".to_string()];
    all.extend(args.iter().cloned());
    all.extend(more.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = parse_args(&all) else {
        panic!("{all:?}")
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let layout = Layout::from_json(v.clone()).unwrap();
    crate::load::plan::check(&layout, &o, &sys).problems.0
}

/// Those of them that are `only_copy`.
fn only_copies(v: &Value, t: &Tree, args: &[String], more: &[&str]) -> Vec<Problem> {
    let mut p = problems(v, t, args, more);
    p.retain(|p| p.code == ProblemCode::OnlyCopy);
    p
}

/// What P, one of those, has for a reader: why no backup has the files, and
/// what to do for the next one to have them (null: nothing simple).
fn why_and_way(p: &Problem) -> (&str, Option<&str>) {
    let way = p.field("way").unwrap();
    assert!(way.is_null() || way.as_str().is_some(), "{way:?}");
    (p.str_field("why").unwrap(), way.as_str())
}

/// `bko-holt load` of V, the whole command, on rescue system T: its exit
/// status and what it prints.
fn load(v: &Value, t: &Tree, args: &[&str]) -> (u8, String) {
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = parse_args(&a) else {
        panic!("{a:?}")
    };
    let version = "/usr/sbin/rustic-bko --version";
    let runner = FakeRunner::default().with(version, "rustic 0.12.0+backotter.14\n");
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let (code, out, err) = crate::load::run(&o, &v.pretty(), &sys);
    (code, out + &err)
}

// ---- a mounted filesystem on an LV, left out of an own tree ----

/// `lvm_disks` of sdk alone.
fn lvm_disk(t: &Tree, lvs: &[(&str, u64, Vec<u8>)]) {
    let lvs: Vec<_> = lvs
        .iter()
        .map(|(n, x, on)| (*n, *x, 0, on.clone()))
        .collect();
    lvm_disks(t, 1, &lvs);
}

/// The first N of the data disks sdk and sdl, with LVM on the one partition
/// of each, all in the volume group nas: the LV `blob` (dm-20) on sdk, in
/// use, with nothing on it that is recognised, so an image in every backup;
/// and LVS, dm-21 on: (name, extents of 4 MiB, on which of the disks, what is
/// on it).
fn lvm_disks(t: &Tree, n: usize, lvs: &[(&str, u64, usize, Vec<u8>)]) {
    let disks = &[("sdk", 160), ("sdl", 176)][..n];
    let parts: Vec<_> = disks.iter().map(|(d, _)| (*d, format!("{d}1"))).collect();
    let lvs = with_blob(lvs);
    let text = nas(&vec![143_360; n], &lvs);
    for (i, (d, minor)) in disks.iter().enumerate() {
        let mut img = vec![0u8; 72 * MIB];
        mbr_entry(&mut img[..512], 0, 0, 0x8e, 2048, 143_360);
        put(&mut img, 2048, &nas_pv(i, &text));
        let (part, nr) = (format!("{d}1"), format!("8:{}", minor + 1));
        t.disk(d, &format!("8:{minor}"), &img, 512)
            .partition(d, &part, &nr, 1, 2048, 143_360, &img)
            .file(&format!("/sys/block/{d}/device/model"), "");
    }
    nas_devices(t, &parts, &lvs);
}

/// The volume group nas on both sdk1 (`lvm_disk`'s, with the LV `blob`) and a new
/// partition of T's disk DISK, the system's: LVS, as `lvm_disks` has them, each on
/// sdk (0) or on that one (1).
fn on_both(t: &Tree, disk: &str, lvs: &[(&str, u64, usize, Vec<u8>)]) {
    let lvs = with_blob(lvs);
    let text = nas(&[143_360, SECTORS], &lvs);
    let mut img = vec![0u8; 72 * MIB];
    mbr_entry(&mut img[..512], 0, 0, 0x8e, 2048, 143_360);
    put(&mut img, 2048, &nas_pv(0, &text));
    t.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, 2048, 143_360, &img)
        .file("/sys/block/sdk/device/model", "");
    let part = extra_of(t, disk, None, [LVM, ""], &nas_pv(1, &text));
    nas_devices(t, &[("sdk", "sdk1".to_string()), (disk, part)], &lvs);
}

/// `lvm_disks`' LVs: `blob`, and LVS.
fn with_blob(lvs: &[(&str, u64, usize, Vec<u8>)]) -> Vec<(String, u64, usize, Vec<u8>)> {
    let mut blob = vec![0u8; 4 * MIB];
    blob[100_000..100_010].copy_from_slice(b"some bytes");
    let own = lvs
        .iter()
        .cloned()
        .map(|(n, x, on, b)| (n.to_string(), x, on, b));
    std::iter::once(("blob".to_string(), 1, 0, blob))
        .chain(own)
        .collect()
}

/// An LV's id, as LVM writes it, but for its end.
fn lv_id(name: &str) -> String {
    format!("{name:x<6}")
}

/// The metadata of the volume group nas on PVs of SIZES sectors, with LVS.
fn nas(sizes: &[u64], lvs: &[(String, u64, usize, Vec<u8>)]) -> String {
    let mut text = "nas {\nid = \"Nasvgg-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nseqno = 3\nformat = \"lvm2\"\nstatus = [\"RESIZEABLE\", \"READ\", \"WRITE\"]\nflags = []\nextent_size = 8192\nmax_lv = 0\nmax_pv = 0\nmetadata_copies = 0\n\nphysical_volumes {\n".to_string();
    for (i, size) in sizes.iter().enumerate() {
        let d = ["sdk", "sdl"][i];
        let _ = write!(
            text,
            "\npv{i} {{\nid = \"{}-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\ndevice = \"/dev/{d}1\"\n\nstatus = [\"ALLOCATABLE\"]\nflags = []\ndev_size = {size}\npe_start = 2048\npe_count = {}\n}}\n",
            &PVS[i][..6],
            (size - 2048) / 8192
        );
    }
    text += "}\n\nlogical_volumes {\n";
    let mut first = [0; 2];
    for (n, extents, pv, _) in lvs {
        let _ = write!(
            text,
            "\n{n} {{\nid = \"{}-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\nflags = []\ncreation_time = 1762300000\ncreation_host = \"nas\"\nsegment_count = 1\n\nsegment1 {{\nstart_extent = 0\nextent_count = {extents}\n\ntype = \"striped\"\nstripe_count = 1\n\nstripes = [\n\"pv{pv}\", {}\n]\n}}\n}}\n",
            lv_id(n),
            first[*pv]
        );
        first[*pv] += extents;
    }
    text + "}\n}\n# Generated by LVM2 version 2.03.23(2) (2023-11-21)\n\ncontents = \"Text Format Volume Group\"\nversion = 1\n\ndescription = \"\"\n\ncreation_host = \"nas\"\ncreation_time = 1794670300\n"
}

/// The start of that group's PV number I, TEXT its metadata.
fn nas_pv(i: usize, text: &str) -> Vec<u8> {
    let mut pv = lvm::sample::pv_with(512, 1 << 20, text);
    pv[544..576].copy_from_slice(PVS[i].as_bytes());
    pv
}

/// The devices of its LVS in T, dm-20 on, on PARTS: each PV's disk and partition.
fn nas_devices(t: &Tree, parts: &[(&str, String)], lvs: &[(String, u64, usize, Vec<u8>)]) {
    for (i, (n, extents, pv, on)) in lvs.iter().enumerate() {
        let dm = format!("dm-{}", 20 + i);
        let mut b = vec![0u8; usize::try_from(*extents).unwrap() * 4 * MIB];
        put(&mut b, 0, on);
        t.disk(&dm, &format!("251:{}", 20 + i), &b, 512)
            .file(&format!("/sys/block/{dm}/dm/name"), format!("nas-{n}\n"))
            .file(
                &format!("/sys/block/{dm}/dm/uuid"),
                format!(
                    "LVM-Nasvggaaaabbbbccccddddeeeeffffff{}aaaabbbbccccddddeeeeffffff\n",
                    lv_id(n)
                ),
            )
            .symlink(&format!("/dev/mapper/nas-{n}"), &format!("../{dm}"));
        let (d, part) = &parts[*pv];
        t.file(&format!("/sys/block/{dm}/slaves/{part}"), "")
            .file(&format!("/sys/block/{d}/{part}/holders/{dm}"), "");
    }
}

/// `lvm_disk` with an ext4 on nas/share, mounted at /media/share or not.
fn share_disk(t: &Tree, at_media: bool) {
    lvm_disk(t, &[("share", 16, ext4(0x44, "share"))]);
    if at_media {
        mounted(
            t,
            "91 1 251:21 / /media/share rw,relatime shared:91 - ext4 /dev/mapper/nas-share rw",
        );
    }
}

/// The dump of each system of load/unbacked.rs's `own_tree` with what ADD
/// puts on it: its name, its disk and the dump.
fn own_trees(add: &dyn Fn(&Tree)) -> Vec<(&'static str, &'static str, Value)> {
    let with = |t: Tree| {
        add(&t);
        t
    };
    let kde = with(kdelinux::kdelinux_tree(true));
    let th = with(tinyhat::live_tree(&tinyhat::Th::default()));
    let uc = with(ubuntu_core::snapcore_tree(false));
    vec![
        (
            "KDE Linux",
            "nvme0n1",
            run(&kde, true, kdelinux::kdelinux_runner()),
        ),
        (
            "Tiny Hat",
            "vda",
            run(&th, true, tinyhat::runner("/dev/vda2", "/dev/vda3")),
        ),
        (
            "Puppy",
            "vda",
            puppy::live_run(&with(puppy::live_tree(12, false))).0,
        ),
        (
            "EasyOS",
            "vda",
            easyos::live_run(&with(easyos::live_tree(false, Some("0")))).0,
        ),
        (
            "Ubuntu Core",
            "vda",
            ubuntu_core::snapcore_run(&ubuntu_core::snapcore_sys(&uc, "")),
        ),
        (
            "ZimaOS",
            "vda",
            zimaos::live_run(&with(zimaos::live_tree(false))).0,
        ),
    ]
}

/// The plan's problems of disks that aren't in the backup.
fn refused_disks(b: &Built) -> Vec<Problem> {
    let mut p = b.coded_problems().0;
    p.retain(|p| p.code == ProblemCode::DiskNotInBackup);
    p
}

/// The disks in field K of P, one of those.
fn disks_in(p: &Problem, k: &str) -> Vec<String> {
    let all = p.field(k).and_then(Value::as_array).unwrap();
    all.iter()
        .filter_map(|d| d.as_str().map(str::to_string))
        .collect()
}

/// What P, one of those, says that the backup has images of: each one's name,
/// and the disks that it is on.
fn images_in(p: &Problem) -> Vec<(String, Vec<String>)> {
    let all = p.field("images").and_then(Value::as_array).unwrap();
    all.iter()
        .map(|i| {
            let on = i.arr_at(&["disks"]).iter().filter_map(Value::as_str);
            let on = on.map(str::to_string).collect();
            (i.get_str("name").unwrap().to_string(), on)
        })
        .collect()
}

/// `images_in`'s for one image, NAME, on DISK.
fn one_image(name: &str, disk: &str) -> Vec<(String, Vec<String>)> {
    vec![(name.to_string(), vec![disk.to_string()])]
}

/// The plan of layout L, the disks it has a target for as PAIRS says.
fn plan_on(l: &Layout, pairs: &[(&str, &str)]) -> Built {
    let Ok(Parsed::Run(o)) = parse_args(&["/run/x/l.json".to_string()]) else {
        unreachable!()
    };
    let pairs = pairs.iter().map(|(s, t)| (s.to_string(), t.to_string()));
    let mapping = Mapping {
        pairs: pairs.collect(),
        ..Mapping::default()
    };
    crate::load::commands::build(l, &o, &mapping)
}

/// Beside an LV that is backed up as an image, a mounted ext4 on another LV
/// of a data disk comes back empty on every own-tree system: one
/// `not_restored` note says so, naming it as LVM does, and that disk is
/// refused as a data disk without such an image is.  Left out, it gets
/// nothing, that image neither.  Mounted nowhere, the ext4 keeps the note it
/// had (rawvol.rs `unmounted_lv_note`), and on another disk that alone (`ZimaOS`
/// refuses any second disk).  Commands are the same either way.
#[test]
fn a_mounted_lv_outside_an_own_tree_is_said_to_come_back_empty() {
    let was = own_trees(&|t| share_disk(t, false));
    for ((os, disk, v), (_, _, idle)) in own_trees(&|t| share_disk(t, true)).iter().zip(&was) {
        let (b, i) = (planned_on(v, disk), planned_on(idle, disk));
        let n = not_restored(&b);
        assert_eq!(n.len(), 1, "{os}: {:?}", b.notes);
        assert_eq!(
            (n[0].str_field("device"), n[0].str_field("what")),
            (Some("dm-21"), Some("not_in_tree")),
            "{os}: {:?}",
            n[0]
        );
        let says = format!(
            "nas/share: WARNING: its ext4 \"share\" is made anew, EMPTY: it was mounted at /media/share when the dump was made, but the backup of {os} is its own tree, "
        );
        assert!(n[0].text.starts_with(&says), "{os}: {}", n[0].text);
        // It was mounted, so mounting it wouldn't have it in the next one.
        let way = "; if it holds data, back it up another way before restoring onto that disk";
        assert!(n[0].text.ends_with(way), "{os}: {}", n[0].text);
        let named = |b: &Built, what: &str| -> Vec<String> {
            b.notes
                .iter()
                .filter(|n| n.contains(what))
                .cloned()
                .collect()
        };
        assert_eq!(named(&b, "nas/share"), [n[0].text.clone()], "{os}");
        // The LV with the image: nothing of it is lost.
        assert!(named(&b, "nas/blob").iter().all(|n| !n.contains("WARNING")));
        assert!(not_restored(&i).is_empty(), "{os}: {:?}", i.notes);
        let own = named(&i, "nas/share");
        assert!(
            own.len() == 1
                && own[0].contains("stays empty: it was mounted nowhere when the dump was made"),
            "{os}: {own:?}"
        );
        let (refused, was) = (refused_disks(&b), refused_disks(&i));
        assert_eq!(was.len(), usize::from(*os == "ZimaOS"), "{os}: {was:?}");
        assert_eq!(refused.len(), 1, "{os}: {:?}", b.problems);
        let (_, tree) = crate::load::unbacked::own_tree(v).unwrap();
        assert_eq!(
            refused[0].text,
            format!(
                "{os}: the dump has sdk (72 MiB) too, of which the backup has only the image of the raw volume nas/blob: its files aren't in the backup ({tree}), so a restore would erase its target and write nothing back but that image, and the ext4 \"share\" on nas/share, which was mounted at /media/share, would come back EMPTY; to leave the disk out (no target, nothing erased or written there, so not that image either), give load --leave-out-disk sdk"
            )
        );
        assert_eq!(disks_in(&refused[0], "disks"), ["sdk"], "{os}");
        assert_eq!(disks_in(&refused[0], "system"), [*disk], "{os}");
        assert_eq!(refused[0].str_field("os"), Some(*os));
        assert_eq!(images_in(&refused[0]), one_image("nas/blob", "sdk"));
        let rest = |b: &Built| {
            let mut all = b.coded_problems().0;
            all.retain(|p| p.code != ProblemCode::DiskNotInBackup);
            all
        };
        assert_eq!(rest(&b), rest(&i), "{os}");
        assert_eq!(commands(&b), commands(&i), "{os}");
        let left = Layout::from_json(v.clone()).unwrap();
        let left = left.leave_out_disks(&["sdk".to_string()]);
        assert!(left.problems.is_empty(), "{os}: {:?}", left.problems);
        assert_eq!(
            left.notes,
            [
                "--leave-out-disk: source disk sdk (72 MiB) gets no target and isn't made; the image of the raw volume nas/blob isn't written, and stays in the backup; its files aren't in the backup, and lines of the restored fstab that mount it stay"
            ],
            "{os}"
        );
        let alone = plan_on(&left.layout, &[(disk, "vdb")]);
        assert_eq!(alone.coded_problems().0, rest(&b), "{os}");
        assert!(not_restored(&alone).is_empty(), "{os}: {:?}", alone.notes);
        let run = commands(&alone);
        let of_it = |c: &String| ["sdk", "vdc", "nas"].iter().any(|x| c.contains(x));
        assert!(!run.iter().any(of_it), "{os}: {run:?}");
        // Idle, it is looked for on the target (beside_raw.rs).
        let asked: Vec<&str> = i.unbacked.iter().map(|x| x.dev.as_str()).collect();
        let want = &["dm-21"][usize::from(*os == "ZimaOS")..];
        assert!(b.unbacked.is_empty() && asked == want, "{os}: {asked:?}");
    }
}

/// One that was mounted nowhere is to be mounted, but on a system whose backup
/// is its own tree: that would have none of its files either.
#[test]
fn an_unmounted_filesystem_is_to_be_mounted() {
    let kde = kdelinux::kdelinux_tree(true);
    let deb = machine("not-in-backup-unmounted", "", "");
    let tree =
        ", and the backup of KDE Linux is its own tree, the btrfs top level and the ESP only";
    for (t, r, disk, and, way) in [
        (
            kde,
            kdelinux::kdelinux_runner(),
            "nvme0n1",
            tree,
            "back it up another way",
        ),
        (
            deb,
            FakeRunner::default(),
            "sda",
            "",
            "mount it and back up again (or back it up another way)",
        ),
    ] {
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "old")));
        let b = planned_on(&run(&t, true, r), disk);
        let n = not_restored(&b);
        assert_eq!(n.len(), 1, "{disk}: {:?}", b.notes);
        assert_eq!(n[0].str_field("what"), Some("unmounted_fs"), "{disk}");
        let says = format!(
            ": it was mounted nowhere when the dump was made{and}, so no backup of files has what was on it, and whatever the target holds there is erased; if it holds data, {way} before restoring onto that disk"
        );
        assert!(n[0].text.ends_with(&says), "{disk}: {}", n[0].text);
    }
}

/// The whole command line: KDE Linux and that disk are refused, until it is
/// left out; then the plan has nothing of it, nor of its image in the
/// repository.  With nothing mounted on it, it is restored as before, and
/// can't be left out.
#[test]
fn a_mounted_lv_outside_an_own_tree_is_refused_until_its_disk_is_left_out() {
    use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
    let r = rescue(&["vdc", "vdd"]);
    let maps = ["--map", "nvme0n1=vdc", "--map", "sdk=vdd"];
    for at_media in [true, false] {
        let t = kdelinux::kdelinux_tree(true);
        share_disk(&t, at_media);
        let v = run(&t, true, kdelinux::kdelinux_runner());
        let with = |more: &[&str]| load(&v, &r, &[&maps, more].concat());
        let (code, text) = with(&[]);
        let refusal = "give load --leave-out-disk sdk";
        let said = [
            "nas/share: WARNING: its ext4 \"share\" is made anew, EMPTY",
            refusal,
        ];
        assert!(said.iter().all(|s| text.contains(s) == at_media), "{text}");
        assert_eq!(code == EXIT_PLAN_PROBLEMS, at_media, "{text}");
        assert_eq!(code == EXIT_OK, !at_media, "{text}");
        // Nor does the dump leave a disk out whose volume group is in use, so
        // the refusal doesn't name that way; and there is nothing to accept,
        // but where it was idle, which a restore in place asks about.
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let no = crate::report::choose_disks(&sys, &["nvme0n1".into()], &[]).unwrap_err();
        assert!(no.contains("sdk1 is a PV of volume group nas"), "{no}");
        assert!(!text.contains("--only-disk"), "{text}");
        let (code, text) = with(&["--accept-empty", "dm-21"]);
        assert_eq!(code == EXIT_PLAN_PROBLEMS, at_media, "{text}");
        assert_eq!(text.contains(refusal), at_media, "{text}");
        let repo = ["--repo", "/r", "--password-file", "/pw"];
        for repo in [&[][..], &repo] {
            let out = ["--map", "nvme0n1=vdc", "--leave-out-disk", "sdk"];
            let (code, text) = load(&v, &r, &[&out, repo].concat());
            // (Mounted nowhere, it may be left out too: the user, 2026-12-28.)
            assert_eq!(code, EXIT_OK, "{text}");
            let of_it = ["vdd", "sdk1", "dm-2", "blob.img", "raw-write"];
            assert!(!of_it.iter().any(|x| text.contains(x)), "{text}");
            assert_eq!(text.contains("!/.bko-holt/**"), !repo.is_empty(), "{text}");
        }
    }
}

/// A volume group on two data disks: both are named, whichever has the image
/// and whichever the mounted filesystem, as neither can be left out alone.
/// So are two that have nothing to do with each other.
#[test]
fn data_disks_that_go_together_are_refused_together() {
    use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
    let share = "91 1 251:21 / /media/share rw - ext4 /dev/mapper/nas-share rw";
    let r = rescue(&["vdc", "vdd", "vde"]);
    let maps = [
        "--map",
        "nvme0n1=vdc",
        "--map",
        "sdk=vdd",
        "--map",
        "sdl=vde",
    ];
    for on in [0, 1] {
        let t = kdelinux::kdelinux_tree(true);
        lvm_disks(&t, 2, &[("share", 16, on, ext4(0x44, "share"))]);
        mounted(&t, share);
        let v = run(&t, true, kdelinux::kdelinux_runner());
        let pairs = [("nvme0n1", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
        let p = refused_disks(&plan_on(&Layout::from_json(v.clone()).unwrap(), &pairs));
        assert_eq!(p.len(), 1, "{on}: {p:?}");
        assert_eq!(disks_in(&p[0], "disks"), ["sdk", "sdl"], "{on}");
        assert_eq!(disks_in(&p[0], "system"), ["nvme0n1"], "{on}");
        // (Of the two, the one that it is on.)
        assert_eq!(images_in(&p[0]), one_image("nas/blob", "sdk"), "{on}");
        assert_eq!(
            p[0].text,
            "KDE Linux: the dump has sdk (72 MiB); sdl (72 MiB) too, of which the backup has only the image of the raw volume nas/blob: their files aren't in the backup (the btrfs top level and the ESP only), so a restore would erase their targets and write nothing back but that image, and the ext4 \"share\" on nas/share, which was mounted at /media/share, would come back EMPTY; to leave the disks out (no target, nothing erased or written there, so not that image either), give load --leave-out-disk sdk --leave-out-disk sdl",
            "{on}"
        );
        assert_eq!(load(&v, &r, &maps).0, EXIT_PLAN_PROBLEMS, "{on}");
        let (sdk, sdl) = (["--leave-out-disk", "sdk"], ["--leave-out-disk", "sdl"]);
        let (code, text) = load(&v, &r, &[&maps[..2], &sdk, &sdl].concat());
        assert_eq!(code, EXIT_OK, "{on}: {text}");
        for one in [sdk, sdl] {
            let (code, text) = load(&v, &r, &[&maps[..], &one].concat());
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{on}: {text}");
            let half = "volume group nas spans kept and left-out disks";
            assert!(text.contains(half), "{on}: {text}");
        }
    }
}

/// What is on the data disk with the raw volume, or beside it, and which
/// disks of that machine (KDE Linux) are refused for it.
#[test]
#[allow(clippy::too_many_lines)]
fn a_data_disk_with_a_raw_volume_is_refused_for_what_was_mounted() {
    // What it is, what adds it, the disks refused, and the words for it.
    type Case<'a> = (&'a str, &'a dyn Fn(&Tree), &'a [&'a str], &'a str);
    // Sdk's second partition, 64 MiB, of type TY, with FS on it.
    let beside = |t: &Tree, ty: u8, fs: &[u8]| {
        let mut img = std::fs::read(t.p("/dev/sdk")).unwrap();
        img.resize(144 * MIB, 0);
        mbr_entry(&mut img[..512], 1, 0, ty, 147_456, 131_072);
        put(&mut img, 147_456, fs);
        t.disk("sdk", "8:160", &img, 512)
            .partition("sdk", "sdk1", "8:161", 1, 2048, 143_360, &img)
            .partition("sdk", "sdk2", "8:162", 2, 147_456, 131_072, &img);
    };
    let at = |t: &Tree, nr: &str, ty: &str, dev: &str| {
        mounted(t, &format!("91 1 {nr} / /mnt/x rw - {ty} /dev/{dev} rw"));
    };
    let plain = |t: &Tree| data_disk(t, "sdl", (8, 176), &mbr_disk(&ext4(0x33, "plain")));
    let (none, sdk) = (&[][..], &["sdk"][..]);
    let cases: [Case<'_>; 8] = [
        ("the raw volume alone", &|_| (), none, ""),
        (
            "a mounted partition",
            &|t| {
                beside(t, 0x83, &ext4(0x33, "data"));
                at(t, "8:162", "ext4", "sdk2");
            },
            sdk,
            ", and the ext4 \"data\" on sdk2, which was mounted at /mnt/x, would come back EMPTY; ",
        ),
        (
            "one that wasn't mounted",
            &|t| beside(t, 0x83, &ext4(0x33, "data")),
            none,
            "",
        ),
        (
            "a Windows partition, which is left empty",
            &|t| {
                beside(t, 7, &ntfs());
                at(t, "8:162", "ntfs3", "sdk2");
            },
            sdk,
            ", and the ntfs on sdk2, which was mounted at /mnt/x, would come back EMPTY; ",
        ),
        (
            "an ESP, which no such warning is about",
            &|t| {
                beside(t, 0xef, &fat::sample::fat32(131_072, 7, "OTHER"));
                at(t, "8:162", "vfat", "sdk2");
            },
            none,
            "",
        ),
        // As before: that disk alone, and the words that were there.
        (
            "a data disk beside it",
            &|t| {
                plain(t);
                at(t, "8:177", "ext4", "sdl1");
            },
            &["sdl"],
            "the dump has sdl (72 MiB) too, which holds nothing of the backup's tree: its files aren't in the backup (the btrfs top level and the ESP only), so a restore would erase its target and leave it empty; to leave it out (no target, nothing erased or written there), give load --leave-out-disk sdl; or dump again with --only-disk nvme0n1 --only-disk sdk",
        ),
        (
            "a disk like it, and one without an image",
            &|t| {
                plain(t);
                beside(t, 0x83, &ext4(0x55, "data"));
                at(t, "8:162", "ext4", "sdk2");
            },
            &["sdk", "sdl"],
            "the dump has sdk (144 MiB); sdl (72 MiB) too, of which the backup has only the image of the raw volume nas/blob: their files aren't in the backup (the btrfs top level and the ESP only), so a restore would erase their targets and write nothing back but that image, and the ext4 \"data\" on sdk2, which was mounted at /mnt/x, would come back EMPTY; to leave the disks out",
        ),
        (
            "two raw volumes and two filesystems",
            &|t| {
                let (a, b) = (ext4(0x33, "a"), ext4(0x44, "b"));
                lvm_disk(t, &[("more", 1, vec![0u8; 512]), ("a", 7, a), ("b", 7, b)]);
                for (nr, lv) in [(22, "a"), (23, "b")] {
                    mounted(
                        t,
                        &format!("9{nr} 1 251:{nr} / /mnt/{lv} rw - ext4 /dev/mapper/nas-{lv} rw"),
                    );
                }
            },
            sdk,
            "of which the backup has only the images of the raw volumes nas/blob, nas/more: its files aren't in the backup (the btrfs top level and the ESP only), so a restore would erase its target and write nothing back but those images, and the ext4 \"a\" on nas/a, which was mounted at /mnt/a, and the ext4 \"b\" on nas/b, which was mounted at /mnt/b, would come back EMPTY; to leave the disk out (no target, nothing erased or written there, so not those images either), give load --leave-out-disk sdk",
        ),
    ];
    for (what, add, disks, says) in cases {
        let t = kdelinux::kdelinux_tree(true);
        lvm_disk(&t, &[]);
        add(&t);
        let v = run(&t, true, kdelinux::kdelinux_runner());
        let p = refused_disks(&planned_on(&v, "nvme0n1"));
        assert_eq!(p.len(), usize::from(!disks.is_empty()), "{what}: {p:?}");
        if let [p] = &p[..] {
            assert_eq!(disks_in(p, "disks"), disks, "{what}");
            assert!(p.text.contains(says), "{what}: {}", p.text);
            let images: Vec<String> = images_in(p).into_iter().map(|(n, _)| n).collect();
            let has = |n: &str, end: &str| p.text.contains(&format!("{n}{end}"));
            let named = |n: &&str| has(n, ": ") || has(n, ", ");
            let of_text: Vec<&str> = ["nas/blob", "nas/more"].into_iter().filter(named).collect();
            assert_eq!(images, of_text, "{what}");
        }
    }
}

/// `SteamOS` refuses any second disk, and names the images that the backup has
/// of what is on it as the others do: a raw volume's, and a raw partition's
/// (another system's /usr).
#[test]
fn steamos_names_the_images_of_a_disk_to_leave_out() {
    const USR: &str = "8484680c-9521-48c6-9c11-b0720656f69e";
    const ID: &str = "7a7a7a7a-1111-4222-8333-444455556666";
    let st = steamos::Steam::default();
    let t = steamos::steamos_tree(st);
    lvm_disk(&t, &[]);
    let mut img = vec![0u8; 8 * MIB];
    let parts = vec![(USR, ID, 2048, 4095, 0, "usr")];
    let disk_guid = "7b7b7b7b-1111-4222-8333-444455556666";
    write_gpt(&mut img, 512, &GptSpec { disk_guid, parts });
    img[MIB..MIB + 10].copy_from_slice(b"some bytes");
    t.disk("sdl", "8:176", &img, 512)
        .partition("sdl", "sdl1", "8:177", 1, 2048, 2048, &img);
    let v = run(&t, true, steamos::steamos_runner(st));
    let p = refused_disks(&planned(&v));
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(disks_in(&p[0], "disks"), ["sdk", "sdl"]);
    let both = [one_image("nas/blob", "sdk"), one_image("sdl1", "sdl")].concat();
    assert_eq!(images_in(&p[0]), both);
    assert_eq!(
        p[0].text,
        "SteamOS: the dump has sdk (72 MiB); sdl (8 MiB) too, of which the backup has only the images of the raw volume nas/blob and the raw partition sdl1: their files aren't in the backup (the eight SteamOS partitions only), so a restore would erase their targets and write nothing back but those images; to leave the disks out (no target, nothing erased or written there, so not those images either), give load --leave-out-disk sdk --leave-out-disk sdl"
    );
}

/// A raw volume that is a virtual machine's disk, with a partition that kpartx
/// mapped and that was mounted: its files are in the image that the backup
/// has, however many devices are between, so its disk isn't refused for them.
/// They aren't where one of the devices under it is something else.
#[test]
fn a_filesystem_inside_a_raw_volume_is_in_its_image() {
    type Case<'a> = (&'a str, &'a dyn Fn(&Tree), Option<&'a str>);
    let guest = ext4(0x71, "guest");
    let dm = |t: &Tree, n: u32, on: &str| {
        let (name, uuid) = (format!("nas-blob{n}"), format!("part{n}-LVM-nas-blob"));
        mapped(t, n, [&name, &uuid, on], &guest);
    };
    let at = |t: &Tree, n: u32| {
        let line = format!("91 1 251:{n} / /mnt/guest rw - ext4 /dev/mapper/nas-blob{n} rw");
        mounted(t, &line);
    };
    let says = ", and the ext4 \"guest\" on dm-30, which was mounted at /mnt/guest, would come back EMPTY; ";
    let cases: [Case<'_>; 4] = [
        (
            "its partition",
            &|t| {
                dm(t, 30, "dm-20");
                at(t, 30);
            },
            None,
        ),
        (
            "a device on that",
            &|t| {
                dm(t, 30, "dm-20");
                dm(t, 31, "dm-30");
                at(t, 31);
            },
            None,
        ),
        (
            "one that is half of it",
            &|t| {
                dm(t, 30, "dm-20");
                stacked(t, "sdk1", "dm-30");
                at(t, 30);
            },
            Some(says),
        ),
        (
            "one beside it",
            &|t| {
                dm(t, 30, "sdk1");
                at(t, 30);
            },
            Some(says),
        ),
    ];
    for (what, add, refused) in cases {
        let t = kdelinux::kdelinux_tree(true);
        lvm_disk(&t, &[]);
        add(&t);
        let v = run(&t, true, kdelinux::kdelinux_runner());
        let p = refused_disks(&planned_on(&v, "nvme0n1"));
        assert_eq!(p.len(), usize::from(refused.is_some()), "{what}: {p:?}");
        let (p, says) = (p.first(), refused.unwrap_or_default());
        assert!(p.is_none_or(|p| p.text.contains(says)), "{what}: {p:?}");
    }
}

/// An imported ZFS pool on a raw volume of a data disk, which load refuses:
/// where that disk is refused until it is left out, the dump says that alone,
/// and with the disk left out load has nothing against the pool.  Else it says
/// to export the pool, as no backup of an own tree has its files but in the
/// volume's image.
#[test]
fn a_pool_on_a_raw_volume_beside_an_own_tree_is_said_once() {
    let json = |t: &str| crate::json::parse(t).unwrap();
    for at_media in [true, false] {
        let t = kdelinux::kdelinux_tree(true);
        share_disk(&t, at_media);
        let mut v = run(&t, true, kdelinux::kdelinux_runner());
        let dms = v.at_mut(&["storage", "dm_devices"]).and_then(Value::as_array_mut);
        let blob = dms.unwrap().iter_mut().find(|d| d.get_str("name") == Some("dm-20"));
        set_in(blob.unwrap(), &["raw_volume", "why"], Value::from("the origin of thin snapshots"));
        let labels = r#"[{"name": "tank", "pool_guid": "777", "member_devices": ["dm-20"]}]"#;
        let tank = r#"[{"name": "tank", "properties": {"guid": "777"}, "vdevs": {"vdevs": {"tank": {"name": "tank", "vdev_type": "root", "vdevs": {"/dev/mapper/nas-blob": {"name": "/dev/mapper/nas-blob", "vdev_type": "disk", "path": "/dev/mapper/nas-blob"}}}}}}]"#;
        let zfs = format!(r#"{{"pools_from_labels": {labels}, "tools": {{"imported_pools": {tank}, "datasets": []}}}}"#);
        v.at_mut(&["storage"]).unwrap().put("zfs", json(&zfs));
        let on_raw = |b: &Built| b.problems.iter().filter(|p| p.contains("load makes ZFS pool tank on it")).count();
        let b = planned_on(&v, "nvme0n1");
        assert_eq!((on_raw(&b), refused_disks(&b).len()), (1, usize::from(at_media)));
        let said = crate::load::rawvol::dump_warnings(&v);
        if at_media {
            assert_eq!(said, Vec::<String>::new());
            let (text, accept) = crate::load::unbacked::dump_warning(&v).unwrap();
            assert_eq!(accept, Some("--leave-out-disk"), "{text}");
            let left = Layout::from_json(v).unwrap().leave_out_disks(&["sdk".to_string()]);
            assert!(left.problems.is_empty(), "{:?}", left.problems);
            assert_eq!(on_raw(&plan_on(&left.layout, &[("nvme0n1", "vdb")])), 0);
        } else {
            let says = "bko-holt load refuses this layout; if the system can do without the pool, export it (`zpool export tank`) until the backup is made, which then has it in the volume's image (the backup of KDE Linux is its own tree, the btrfs top level and the ESP only, and has none of the pool's files), or, if it can't, remove the thin snapshots of nas/blob (lvremove), if nothing needs them; then dump and back up again";
            assert!(said.len() == 1 && said[0].ends_with(says), "{said:?}");
        }
    }
}

/// Where no way out of a refusal would be left, or nothing is lost, there is
/// none: a volume group that is on the system's own disk too, a dump that
/// refused and so has no tree, and a filesystem that was read in the place of
/// one of the tree's.
#[test]
fn a_data_disk_that_cant_be_left_out_or_was_read_is_not_refused_for_that() {
    let t = kdelinux::kdelinux_tree(true);
    share_disk(&t, true);
    let v = run(&t, true, kdelinux::kdelinux_runner());
    // V with its list at K changed by F.
    let edited = |k: &[&str], f: &dyn Fn(&mut Vec<Value>)| {
        let mut v = v.clone();
        let Some(Value::Arr(list)) = v.at_mut(k) else {
            panic!("{k:?}")
        };
        f(list);
        v
    };
    let refused = |what: &str, v: &Value, n: usize| {
        let plan = planned_on(v, "nvme0n1");
        assert_eq!(refused_disks(&plan).len(), n, "{what}: {:?}", plan.problems);
        plan
    };
    refused("as it is", &v, 1);
    let pvs = ["storage", "lvm", "volume_groups", "0", "physical_volumes"];
    let pv = crate::json::parse(r#"{"name": "pv1", "device": "nvme0n1p1"}"#).unwrap();
    let both = edited(&pvs, &|all| all.push(pv.clone()));
    let plan = refused("on the system's disk too", &both, 0);
    assert_eq!(whats(&not_restored(&plan)), [("not_in_tree", "dm-21")]);
    let layout = Layout::from_json(both).unwrap();
    let no = |d: &str| layout.leave_out_disks(&[d.to_string()]).problems.remove(0);
    let why = "--leave-out-disk nvme0n1: it holds KDE Linux's backup tree (";
    assert!(no("nvme0n1").starts_with(why));
    let spans = no("sdk");
    assert!(spans.contains("nas spans kept and left-out disks"), "{spans}");
    let bare = edited(&["storage", "backup_sources"], &|all| {
        all.retain(|b| b.get_str("fstype") == Some("raw"));
    });
    // (As before: the system's own disk is refused, for having no tree.)
    let plan = refused("without a tree", &bare, 1);
    assert_eq!(disks_in(&refused_disks(&plan)[0], "disks"), ["nvme0n1"]);
    let over = edited(&["storage", "mounts"], &|all| {
        let by = r#"{"target": "/system", "source": "/dev/mapper/nas-share", "fstype": "ext4", "device": "dm-21", "root": "/"}"#;
        for m in all {
            match m.get_str("target") {
                Some("/system") => m.put("covered_by", crate::json::parse(by).unwrap()),
                Some("/media/share") => set_in(m, &["target"], "/system".into()),
                _ => (),
            }
        }
    });
    let plan = refused("read as the tree's", &over, 0);
    assert!(whats(&not_restored(&plan)).contains(&("covering", "dm-21")));
}

/// A volume group that LVM can't make, on a data disk: the refusal names the
/// other ways, to leave out that disk or the group alone; or why not the
/// group, where the system's own boot stage leaves a line of fstab as it is.
#[test]
fn a_group_that_lvm_wont_make_on_a_data_disk_can_be_left_out() {
    let t = kdelinux::kdelinux_tree(true);
    share_disk(&t, true);
    let mut v = run(&t, true, kdelinux::kdelinux_runner());
    let group = v.at_mut(&["storage", "lvm", "volume_groups", "0"]).unwrap();
    group.put("status", vec!["EXPORTED", "RESIZEABLE", "READ", "WRITE"]);
    let refusal = |v: &Value| -> String {
        let all = planned_on(v, "nvme0n1").problems.into_iter();
        let mut all = all.filter(|p| p.starts_with("volume group nas was exported"));
        all.next().unwrap()
    };
    let text = refusal(&v);
    let both = "then dump and back up again; or give load --leave-out-disk sdk to restore without sdk; or, if the source is gone, give load --leave-out-vg nas to restore everything but that group (";
    assert!(text.contains(both), "{text}");
    // The dump says it with the option that bko-rescue and the stick offer.
    let warned = |v: &Value| {
        let all = crate::load::unrecognised::dump_warnings(v).into_iter();
        let mut all = all.filter(|(t, _)| t.starts_with("volume group nas was exported"));
        (all.next().unwrap(), all.next())
    };
    let ((said, option), None) = warned(&v) else {
        panic!("twice")
    };
    assert!(said.contains(both), "{said}");
    assert_eq!(option, Some("--leave-out-disk"));

    let line = r#"{"spec": "/dev/nas/share", "file": "/media/share", "type": "ext4", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "dm-21"}"#;
    let fstab = crate::json::parse(&format!("[{line}]")).unwrap();
    v.at_mut(&["storage"]).unwrap().put("fstab", fstab);
    let text = refusal(&v);
    let why = "; or give load --leave-out-disk sdk to restore without sdk; the group can't be left out, as kde-linux would wait for /media/share at each start, and load can't change that in its /etc";
    assert!(text.ends_with(why), "{text}");
}

/// Device DEVID of a btrfs on two of 32 MiB.
fn btrfs_of_two(devid: u8) -> Vec<u8> {
    let mut img = btrfs::sample::image("pool", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    let s = &mut img[0x10000..0x11000];
    for (b, i) in s[0x20..0x30].iter_mut().zip(0xe0u8..) {
        *b = i;
    }
    s[0x70..0x78].copy_from_slice(&(64 * MIB as u64).to_le_bytes());
    s[0x88..0x90].copy_from_slice(&2u64.to_le_bytes());
    s[0xc9..0xd1].copy_from_slice(&u64::from(devid).to_le_bytes());
    s[0xd1..0xd9].copy_from_slice(&(32 * MIB as u64).to_le_bytes());
    s[0x10b] = 0xd0 + devid;
    img
}

/// A btrfs on the LVs nas/a and nas/b, devids 1 and 2.
fn btrfs_on_two(t: &Tree) {
    lvm_disk(t, &[("a", 8, btrfs_of_two(1)), ("b", 8, btrfs_of_two(2))]);
    let fs = "/sys/fs/btrfs/e0e1e2e3-e4e5-e6e7-e8e9-eaebecedeeef";
    for k in ["data", "metadata", "system"] {
        t.dir(&format!("{fs}/allocation/{k}/raid1"));
    }
    t.file(&format!("{fs}/devices/dm-21"), "")
        .file(&format!("{fs}/devices/dm-22"), "");
}

/// A btrfs on two LVs is one filesystem, and has one note, that names both
/// and where it was mounted, whichever of them the mount table has.
#[test]
fn a_mounted_btrfs_on_two_lvs_is_said_once() {
    for source in ["a", "b"] {
        let t = kdelinux::kdelinux_tree(true);
        btrfs_on_two(&t);
        mounted(
            &t,
            &format!(
                "91 1 0:77 / /media/pool rw,relatime shared:91 - btrfs /dev/mapper/nas-{source} rw,subvolid=5,subvol=/"
            ),
        );
        let v = run(&t, true, kdelinux::kdelinux_runner());
        let b = planned_on(&v, "nvme0n1");
        let n = not_restored(&b);
        assert_eq!(n.len(), 1, "{source}: {:?}", b.notes);
        assert!(
            n[0].text.starts_with(
                "nas/a: WARNING: its btrfs \"pool\" (on nas/b too) is made anew, EMPTY: it was mounted at /media/pool when the dump was made, but the backup of KDE Linux is its own tree, "
            ),
            "{source}: {}",
            n[0].text
        );
        assert!(
            !b.notes.iter().any(|n| n.contains("mounted nowhere")),
            "{source}: {:?}",
            b.notes
        );
    }
}

/// Where the mounts are the backup, a mounted LV is in it: nothing is said.
#[test]
fn a_mounted_lv_that_is_backed_up_is_not_said() {
    let t = machine("not-in-backup-lv", "", "");
    share_disk(&t, true);
    let v = run(&t, true, FakeRunner::default());
    let b = planned_on(&v, "sda");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(not_restored(&b).is_empty(), "{:?}", b.notes);
    assert!(
        !b.notes.iter().any(|n| n.contains("nas/share")),
        "{:?}",
        b.notes
    );
}

// ---- a ZFS pool that isn't imported (report/zfs.rs) ----

/// How to have the pool with GUID 888 in the next backup: imported without
/// mounting it, as a dataset of it may hide a directory of this system's.
const IMPORT: &str = "if it holds data, import it without mounting it (`zpool import -N 888`) and see where its datasets go (`zfs list -o name,mountpoint,canmount,keystatus`): if one would hide files of this system, export the pool again and back it up another way; else load the keys it needs, mount everything in it, then dump and back up again";
/// What comes before that where another system may still be using the pool:
/// the labels of `pool` name oldnas.
const OLDNAS: &str = "if another system, such as a virtual machine, still uses it (its labels name oldnas), don't import it here, as two systems using one pool destroy it: back it up there; otherwise, ";
const WITHOUT_SDK: &str = "to leave it out, dump again without that disk (--exclude-disk sdk), which leaves out everything on it";
/// The last way, where the disk can't be left out: DEV's labels cleared.
fn cleared(dev: &str) -> String {
    format!(
        "once the pool isn't needed any more (it is backed up another way, or nothing in it is wanted), clear its labels (`zpool labelclear -f {dev}`), which destroys it, and dump again"
    )
}

/// The config in the labels of pool NAME, GUID, on DEV alone: STATE 0 in
/// use when it was last written, 1 exported, 2 destroyed.
fn pool(name: &str, guid: u64, state: u64, dev: &str) -> Value {
    crate::json::parse(&format!(
        r#"{{"version": 5000, "name": "{name}", "state": {state}, "txg": 4711, "pool_guid": {guid}, "hostid": 2216001353, "hostname": "oldnas",
            "top_guid": 5, "guid": 5, "vdev_children": 1,
            "vdev_tree": {{"type": "disk", "id": 0, "guid": 5, "path": "/dev/{dev}", "whole_disk": 0, "ashift": 12}},
            "features_for_read": {{"com.delphix:hole_birth": true}}}}"#
    ))
    .unwrap()
}

/// Disk NAME (its major and minor NR) in T, partition 1 a device of a pool
/// with this CFG.
fn pool_disk(t: &Tree, name: &str, nr: (u32, u32), cfg: &Value) {
    let img = mbr_disk(&zfs::pack::vdev(64 * MIB, cfg));
    data_disk(t, name, nr, &img);
}

/// Disk NAME, IMG, in T: partition 1 where `mbr_disk` has it.
fn data_disk(t: &Tree, name: &str, (major, minor): (u32, u32), img: &[u8]) {
    let part = format!("{name}1");
    t.disk(name, &format!("{major}:{minor}"), img, 512)
        .partition(
            name,
            &part,
            &format!("{major}:{}", minor + 1),
            1,
            START,
            SECTORS,
            img,
        );
}

/// Disk sdk in T with two partitions of 64 MiB: the pool tank (888,
/// exported) on sdk1, and SECOND.
fn pool_beside(t: &Tree, second: &[u8]) {
    let mut img = mbr_disk(&zfs::pack::vdev(64 * MIB, &pool("tank", 888, 1, "sdk1")));
    img.resize(144 * MIB, 0);
    mbr_entry(&mut img[..512], 1, 0, 0x83, 147_456, 131_072);
    put(&mut img, 147_456, second);
    data_disk(t, "sdk", (8, 160), &img);
    t.partition("sdk", "sdk2", "8:162", 2, 147_456, 131_072, &img);
}

/// The device of a pool with this CFG, and FS made over it since: that
/// leaves the pool's other labels.
fn made_over(cfg: &Value, fs: &[u8]) -> Vec<u8> {
    let mut b = zfs::pack::vdev(64 * MIB, cfg);
    b[..4096].copy_from_slice(&fs[..4096]);
    b
}

/// md0 in T, a RAID1 of MEMBERS with metadata VERSION, ON on it.
fn array(t: &Tree, version: &str, members: &[&str], on: &[u8]) {
    t.disk("md0", "9:0", on, 512)
        .file("/sys/block/md0/md/level", "raid1\n")
        .file("/sys/block/md0/md/raid_disks", "2\n")
        .file("/sys/block/md0/md/metadata_version", format!("{version}\n"))
        .file("/sys/block/md0/md/array_state", "clean\n");
    for (i, m) in members.iter().enumerate() {
        t.file(&format!("/sys/block/md0/md/dev-{m}/slot"), format!("{i}\n"));
        stacked(t, m, "md0");
    }
}

/// Device UPPER of T is on device LOWER.
fn stacked(t: &Tree, lower: &str, upper: &str) {
    let part = lower.starts_with("sd") && lower.ends_with(|c: char| c.is_ascii_digit());
    let of = if part {
        format!("/sys/block/{}/{lower}", &lower[..3])
    } else {
        format!("/sys/block/{lower}")
    };
    t.file(&format!("{of}/holders/{upper}"), "")
        .file(&format!("/sys/block/{upper}/slaves/{lower}"), "");
}

/// R, where it lists a btrfs's subvolumes, with what else the dump asks of that,
/// if it has no answer: none of them is read-only, the default one or has a
/// compression property.  It is asked at a mount point that is a directory, so T
/// gets those: the ones that it hadn't.
fn plain_btrfs(t: &Tree, mut r: FakeRunner) -> (FakeRunner, Vec<String>) {
    let mounts = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap_or_default();
    let mounts = mounts.lines().filter(|l| l.contains(" - btrfs "));
    let mounts: Vec<(String, String)> = mounts
        .map(|l| {
            let mut of = l.split(' ').skip(3).map(|p| p.replace("\\040", " "));
            (of.next().unwrap(), of.next().unwrap())
        })
        .collect();
    let lists: Vec<(String, String)> = r
        .answers
        .iter()
        .filter_map(|(k, v)| {
            Some((
                k.strip_prefix("btrfs subvolume list -a -p -u -q ")?.into(),
                v.clone(),
            ))
        })
        .collect();
    let mut add = |k: String, v: &str| {
        r.answers.entry(k).or_insert_with(|| v.to_string());
    };
    let mut paths = std::collections::BTreeSet::from([String::new()]);
    for (at, list) in &lists {
        add(format!("btrfs subvolume list -a -r {at}"), "");
        add(
            format!("btrfs subvolume get-default {at}"),
            "ID 5 (FS_TREE)\n",
        );
        let of = list.lines().filter_map(|l| l.split_once(" path "));
        paths.extend(of.map(|(_, p)| format!("/{}", p.trim_start_matches("<FS_TREE>/"))));
    }
    let mut made = Vec::new();
    for (root, at) in &mounts {
        let mut dirs: Vec<&std::path::Path> = std::path::Path::new(at).ancestors().collect();
        dirs.reverse();
        for dir in dirs.iter().filter_map(|d| d.to_str()) {
            if !t.p(dir).exists() {
                t.dir(dir);
                made.push(dir.to_string());
            }
        }
        for p in &paths {
            let rest = p.strip_prefix(root.trim_end_matches('/'));
            if let Some(rest) = rest.filter(|r| r.is_empty() || r.starts_with('/')) {
                let at = format!("{}{rest}", at.trim_end_matches('/'));
                let at = if at.is_empty() { "/" } else { &at };
                add(format!("btrfs property get -t s {at}"), "ro=false\n");
                add(format!("btrfs property get -t i {at}"), "");
            }
        }
    }
    (r, made)
}

/// `bko-holt dump` of T, its commands answered by R, of the disks ONLY
/// (--only-disk; every one for none) without the disks OUT
/// (--exclude-disk).
fn dump_of(t: &Tree, r: FakeRunner, only: &[&str], out: &[&str]) -> Value {
    let (r, made) = plain_btrfs(t, r);
    let sys = Sys::new(t.root(), Box::new(r), true);
    let list = |l: &[&str]| -> Vec<String> { l.iter().map(ToString::to_string).collect() };
    let (only, exclude) = crate::report::choose_disks(&sys, &list(only), &list(out)).unwrap();
    let os = crate::osrel::read(&sys);
    let luks = crate::luksheader::Options::default();
    let v = crate::report::build_with(
        &sys,
        os.as_ref(),
        "2026-11-04T00:00:00Z",
        &only,
        &exclude,
        &luks,
    );
    let mut v = v.unwrap();
    // (Those have the size of what the test runs on, which load would take for
    // that of something else mounted there: load/elsewhere.rs, `in_doubt`.)
    if let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) {
        let is_made = |m: &Value| made.iter().any(|at| m.get_str("target") == Some(at));
        for m in mounts.iter_mut().filter(|m| is_made(m)) {
            if let Value::Obj(o) = m {
                o.retain(|(k, _)| !k.ends_with("_bytes"));
            }
        }
    }
    for at in made.iter().rev() {
        std::fs::remove_dir(t.p(at)).unwrap();
    }
    v
}

/// That dump without the disks OUT.
fn dump(t: &Tree, r: FakeRunner, out: &[&str]) -> Value {
    dump_of(t, r, &[], out)
}

/// Dump V's warnings of ZFS.
fn zfs_warnings(v: &Value) -> Vec<String> {
    let mut w = warning_texts(v);
    w.retain(|w| w.starts_with("ZFS"));
    w
}

/// Its only one.
fn zfs_warning(v: &Value) -> String {
    let mut w = zfs_warnings(v);
    assert_eq!(w.len(), 1, "{w:?}");
    w.remove(0)
}

/// The pools load refuses dump V for, as they weren't imported.
fn refused_pools(b: &Built) -> Vec<String> {
    let of = |p: &String| {
        let (_, p) = p.split_once("ZFS pool ")?;
        let (n, _) =
            p.split_once(" has labels on disk but wasn't imported when the dump was made")?;
        Some(n.to_string())
    };
    b.problems.iter().filter_map(of).collect()
}

/// The disks that warning W offers to dump without.
fn offered(w: &str) -> Vec<&str> {
    w.split("--exclude-disk ")
        .skip(1)
        .filter_map(|r| r.split([' ', ')']).next())
        .collect()
}

/// Does what warning W offers, T dumped again without those disks: that
/// dump has nothing to say of ZFS, and load nothing against it.
fn leave_out(t: &Tree, runner: FakeRunner, w: &str) {
    let out = offered(w);
    assert!(!out.is_empty(), "{w}");
    let v = dump(t, runner, &out);
    assert_eq!(zfs_warnings(&v), Vec::<String>::new(), "{out:?}");
    let b = planned(&v);
    assert_eq!(b.problems, Vec::<String>::new(), "{out:?}");
}

/// What the dump says of the pool on sdk1, up to the ways out.
fn idle(state: u64) -> &'static str {
    match state {
        1 => {
            "ZFS: the exported ZFS pool tank (GUID 888) on sdk1 of disk sdk isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump as it stands; "
        }
        2 => {
            "ZFS: the ZFS pool tank (GUID 888) on sdk1 of disk sdk was destroyed, but its labels are still there: nothing that was in it is in the backup, and bko-holt load refuses this dump as it stands; "
        }
        _ => {
            "ZFS: the ZFS pool tank (GUID 888) on sdk1 of disk sdk isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump as it stands; "
        }
    }
}

/// A data disk with a pool nothing imported, in use when its machine died,
/// exported or destroyed: load refuses the dump, and the dump says so, with
/// the ways out, which are ways out.  The warning is all that is new: the
/// plan is the same without it.
#[test]
fn a_pool_that_isnt_imported_is_said_by_the_dump() {
    let rescue = rescue(&["vdb", "vdc"]);
    let maps = ["--map", "sda=vdb", "--map", "sdk=vdc"];
    for state in [0, 1, 2] {
        let t = machine("not-in-backup-idle", "", "");
        pool_disk(&t, "sdk", (8, 160), &pool("tank", 888, state, "sdk1"));
        let v = run(&t, true, FakeRunner::default());
        let import = match state {
            0 => format!("{OLDNAS}{IMPORT}"),
            1 => IMPORT.to_string(),
            _ => IMPORT
                .replace("if it holds data", "to have it back")
                .replace("zpool import -N", "zpool import -D -N"),
        };
        let w = zfs_warning(&v);
        assert_eq!(w, format!("{}{import}; {WITHOUT_SDK}", idle(state)));
        let b = planned_on(&v, "sda");
        assert_eq!(refused_pools(&b), ["tank"], "{state}: {:?}", b.problems);
        let (code, text) = load(&v, &rescue, &maps);
        assert_eq!(code, crate::load::EXIT_PLAN_PROBLEMS, "{state}: {text}");
        let mut quiet = v.clone();
        set_in(&mut quiet, &["warnings"], Value::Arr(Vec::new()));
        let without = planned_on(&quiet, "sda");
        assert_eq!(
            (&b.problems, commands(&b)),
            (&without.problems, commands(&without)),
            "{state}"
        );
        // Without that disk there is nothing to say, and load takes the dump.
        leave_out(&t, FakeRunner::default(), &w);
        let v = dump(&t, FakeRunner::default(), &["sdk"]);
        let (code, text) = load(&v, &rescue, &maps[..2]);
        assert_eq!(code, crate::load::EXIT_OK, "{state}: {text}");
    }
}

/// Which devices and disks it names: a pool on two disks, one on a whole
/// disk, one that `zpool create tank /dev/sdk` gave a table of its own.
#[test]
fn the_pools_devices_and_disks_are_named() {
    let said = |add: &dyn Fn(&Tree)| {
        let t = machine("not-in-backup-idle-devs", "", "");
        add(&t);
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(refused_pools(&planned_on(&v, "sda")), ["tank"]);
        let w = zfs_warning(&v);
        leave_out(&t, FakeRunner::default(), &w);
        w
    };
    let cfg = pool("tank", 888, 0, "sdk1");
    let w = said(&|t| {
        pool_disk(t, "sdk", (8, 160), &cfg);
        pool_disk(t, "sdl", (8, 176), &cfg);
    });
    assert!(
        w.contains(" on sdk1, sdl1 of disks sdk, sdl isn't imported: ")
            && w.ends_with("; to leave it out, dump again without those disks (--exclude-disk sdk --exclude-disk sdl), which leaves out everything on them"),
        "{w}"
    );
    let w = said(&|t| {
        t.disk("sdk", "8:160", &zfs::pack::vdev(72 * MIB, &cfg), 512);
    });
    assert!(
        w.contains(" on sdk isn't imported: ") && w.ends_with(WITHOUT_SDK),
        "{w}"
    );
    let w = said(&|t| {
        let mut img = vec![0u8; 80 * MIB];
        let vdev = (
            "6a898cc3-1dd2-11b2-99a6-080020736631",
            "1b0a1b0a-0000-4000-8000-000000000001",
            START,
            START + SECTORS - 1,
            0,
            "zfs-0f3c9d3be1b1d1a4",
        );
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "1b0a1b0a-0000-4000-8000-00000000d15c",
                parts: vec![vdev],
            },
        );
        put(&mut img, 2048, &zfs::pack::vdev(64 * MIB, &cfg));
        data_disk(t, "sdk", (8, 160), &img);
    });
    assert!(w.starts_with(idle(0)) && w.ends_with(WITHOUT_SDK), "{w}");
}

/// A pool on a disk the system needs (a dual boot): --exclude-disk isn't
/// offered, as dump wouldn't take it, but clearing the labels.
#[test]
fn a_pool_on_the_systems_disk_is_to_be_imported_or_cleared() {
    let t = machine("not-in-backup-idle-dual", "", "");
    let mut img = std::fs::read(t.p("/dev/sda")).unwrap();
    img.resize(144 * MIB, 0);
    mbr_entry(&mut img[..512], 1, 0, 0xa5, 147_456, 131_072);
    put(
        &mut img,
        147_456,
        &zfs::pack::vdev(64 * MIB, &pool("tank", 888, 0, "ada0p4")),
    );
    t.disk("sda", "8:0", &img, 512)
        .partition("sda", "sda1", "8:1", 1, START, SECTORS, &img)
        .partition("sda", "sda2", "8:2", 2, 147_456, 131_072, &img);
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(
        zfs_warning(&v),
        format!(
            "{}{OLDNAS}{IMPORT}; {} (sda can't be left out: / is mounted from sda1)",
            idle(0).replace("sdk1 of disk sdk", "sda2 of disk sda"),
            cleared("/dev/sda2")
        )
    );
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    assert!(crate::report::choose_disks(&sys, &[], &["sda".to_string()]).is_err());
    // Nor is the last disk there is.
    let t = machine("not-in-backup-idle-net", "", "");
    t.file(
        "/proc/self/mountinfo",
        "22 1 0:30 / / rw,relatime shared:1 - nfs4 nas:/srv/root rw\n",
    );
    pool_disk(&t, "sda", (8, 0), &pool("tank", 888, 0, "sda1"));
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert!(w.ends_with(&format!("; {}", cleared("/dev/sda1"))), "{w}");
}

/// Two systems using one pool destroy it: that is said before the import,
/// of a pool that wasn't exported, unless its labels name this system.
#[test]
fn a_pool_another_system_may_use_is_not_to_be_imported() {
    // What is said before the import, with the labels' host name and hostid,
    // this system's /etc/hostid, and the kernel module's.
    let said = |state: u64, host: &str, id: u64, own: Option<u32>, spl: u32| {
        let mut cfg = pool("tank", 888, state, "sdk1");
        set_in(&mut cfg, &["hostname"], Value::from(host));
        set_in(&mut cfg, &["hostid"], Value::UInt(id));
        let t = machine("not-in-backup-idle-host", "", "");
        pool_disk(&t, "sdk", (8, 160), &cfg);
        if let Some(own) = own {
            t.file("/etc/hostid", own.to_ne_bytes());
        }
        t.file("/sys/module/spl/parameters/spl_hostid", format!("{spl}\n"));
        let w = zfs_warning(&run(&t, true, FakeRunner::default()));
        let ways = w.strip_prefix(idle(state)).unwrap_or_else(|| panic!("{w}"));
        ways.split_once(IMPORT).unwrap().0.to_string()
    };
    let other = |why: &str| OLDNAS.replace(" (its labels name oldnas)", why);
    // This machine's, which died with the pool imported.
    assert_eq!(said(0, "deb13", 7, Some(7), 0), "");
    assert_eq!(said(0, "deb13", 7, None, 7), "");
    assert_eq!(said(0, "deb13", 7, Some(8), 7), "");
    assert_eq!(said(0, "deb13", 0, None, 0), "");
    // Another's: by its name, by its hostid alone, or by neither.
    assert_eq!(said(0, "oldnas", 7, Some(7), 0), OLDNAS);
    let id = other(" (its labels have another hostid)");
    assert_eq!(said(0, "deb13", 7, Some(8), 0), id);
    assert_eq!(said(0, "deb13", 7, None, 0), id);
    assert_eq!(said(0, "(none)", 7, Some(8), 0), id);
    assert_eq!(said(0, "", 0, Some(8), 0), other(""));
    // Exported, no system has it.
    assert_eq!(said(1, "oldnas", 9, Some(8), 0), "");
}

/// What lvs says of the volume group nas: its LV guest has this ATTR
/// (`lv_attr`) and LAYOUT (`lv_layout`).
fn nas_lvs(attr: &str, layout: &str) -> FakeRunner {
    FakeRunner::default().with(
        crate::qubes::sample::LVS,
        &format!(
            "  nas|blob|-wi-ao----|linear|||wz--n-||\n  nas|guest|{attr}|{layout}|||wz--n-||\n"
        ),
    )
}

/// An LV with a pool on it is a virtual machine's disk as like as not: not
/// to import that comes first.  The next dump has an image of the LV once
/// nothing has it active, if it is a thin, linear or striped one that may be
/// activated here; only then is that said.
#[test]
fn a_pool_on_an_lv_may_be_a_virtual_machines() {
    let image = ", or stop it and deactivate the volume (`lvchange -an nas/guest`), so that the next dump has an image of it";
    let on_lv = || {
        let t = machine("not-in-backup-idle-lv", "", "");
        let vdev = zfs::pack::vdev(64 * MIB, &pool("tank", 888, 0, "vda"));
        lvm_disk(&t, &[("guest", 16, vdev)]);
        t
    };
    let thin = |origin: &str| {
        FakeRunner::default().with(
            crate::qubes::sample::LVS,
            &format!("  nas|pool|twi-aotz--|thin,pool|||wz--n-||\n  nas|guest|Vwi-aotz--|thin,sparse|pool|{origin}|wz--n-||\n"),
        )
    };
    let shared = nas_lvs("-wi-ao----", "linear");
    let shared = shared.answers[crate::qubes::sample::LVS].replace("wz--n-||", "wz--ns|sanlock|");
    for (lvs, image) in [
        (nas_lvs("-wi-ao----", "linear"), image),
        (nas_lvs("-wi-ao----", "striped"), image),
        (thin(""), image),
        // A mirror, one with a snapshot, a thin one on an external origin,
        // one that another machine may have active, and no lvs.
        (nas_lvs("rwi-aor---", "raid,raid1"), ""),
        (nas_lvs("owi-aos---", "linear"), ""),
        (thin("golden"), ""),
        (
            FakeRunner::default().with(crate::qubes::sample::LVS, &shared),
            "",
        ),
        (FakeRunner::default(), ""),
    ] {
        let v = run(&on_lv(), true, lvs);
        assert_eq!(
            zfs_warning(&v),
            format!(
                "{}if a virtual machine uses nas/guest, don't import the pool here, as two systems using one pool destroy it: back it up from inside that machine{image}; otherwise, {IMPORT}; {} (sdk can't be left out: sdk1 is a PV of volume group nas, which has active LVs)",
                idle(0).replace("sdk1 of", "dm-21 (nas-guest) of"),
                cleared("/dev/mapper/nas-guest")
            )
        );
        assert_eq!(refused_pools(&planned_on(&v, "sda")), ["tank"]);
    }
    // Stopped and deactivated, it is in the backup as an image.
    let cfg = "activation { read_only_volume_list = [ \"nas/guest\" ] }";
    let off = nas_lvs("-wi-------", "linear")
        .with(
            &format!("lvchange --activate y --config {cfg} nas/guest"),
            "",
        )
        .with("lvchange --activate n nas/guest", "")
        .with(
            "pvs --noheadings --separator | -o vg_name,pv_name",
            "  nas|/dev/sdk1\n",
        );
    let v = run(&on_lv(), true, off);
    assert_eq!(zfs_warnings(&v), Vec::<String>::new());
    let raw = |s: &&Value| {
        s.get_str("fstype") == Some("raw") && s.get_str("source") == Some("/dev/nas/guest")
    };
    let sources = v.arr_at(&["storage", "backup_sources"]);
    assert_eq!(sources.iter().filter(raw).count(), 1, "{sources:?}");
    let b = planned_on(&v, "sda");
    assert_eq!(b.problems, Vec::<String>::new());
}

/// A pool on a ZFS volume's partition is a virtual machine's: load couldn't
/// make it again if it were imported here.
#[test]
fn a_pool_on_a_zfs_volume_is_a_virtual_machines() {
    let r = || {
        let r = imported("media", 555, "sdl1");
        let vol = "media/vm-100-disk-0\tvolume\t900\t2000\t900\t-\t-\t-\toff\t-\tnone\tnone\t-\t-\tlz4\t-\t75497472\t16384\t-\t-\t-\t-\t-\t-\t-\t-\t1\n";
        r.with(ZFS_LIST, vol)
    };
    let t = machine("not-in-backup-idle-zvol", "", "");
    pool_disk(&t, "sdl", (8, 176), &pool("media", 555, 0, "sdl1"));
    pool_disk(&t, "zd0", (230, 0), &pool("bpool", 888, 0, "vda1"));
    std::fs::rename(t.p("/sys/block/zd0/zd01"), t.p("/sys/block/zd0/zd0p1")).unwrap();
    std::fs::rename(t.p("/dev/zd01"), t.p("/dev/zd0p1")).unwrap();
    t.file("/run/udev/data/b230:0", "S:zvol/media/vm-100-disk-0\n");
    let v = run(&t, true, r());
    let w = zfs_warning(&v);
    assert_eq!(
        w,
        "ZFS: the ZFS pool bpool (GUID 888) on zd0p1 of disk zd0 (media/vm-100-disk-0) isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump as it stands; a ZFS volume is most likely a virtual machine's disk: don't import the pool here, as two systems using one pool destroy it; back it up from inside that machine (a restore makes the volume anew, but empty); to leave it out, dump again without that disk (--exclude-disk zd0), which leaves out everything on it"
    );
    leave_out(&t, r(), &w);
}

/// A pool in a file: that file is what the backup has of it.  The dump of a
/// pool imported from a loop device is refused too: it is to be detached.
#[test]
fn a_pool_in_a_file_is_to_be_detached() {
    let t = machine("not-in-backup-idle-loop", "", "");
    let vdev = zfs::pack::vdev(64 * MIB, &pool("tank", 888, 1, "loop0"));
    t.disk("loop0", "7:0", &vdev, 512)
        .file("/sys/block/loop0/loop/backing_file", "/srv/old pool.img\n");
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(
        zfs_warning(&v),
        "ZFS: the exported ZFS pool tank (GUID 888) on loop0 (\"/srv/old pool.img\") isn't imported: the backup has no more of it than that file, and bko-holt load refuses this dump as it stands; detach it (`losetup -d /dev/loop0`), then dump and back up again"
    );
    assert_eq!(refused_pools(&planned(&v)), ["tank"]);
    let v = run(&t, true, imported("tank", 888, "loop0"));
    assert_ne!(planned(&v).problems, Vec::<String>::new());
}

/// A pool on an md array whose metadata is at the end of its members, on a
/// mirrored LV, on one with a snapshot: what is under the pool's device
/// shows the same labels.  That is no other use of it, and not the pool's
/// device: only what is on top is named.
#[test]
fn what_a_pools_own_device_is_on_is_not_in_use_for_something_else() {
    let cfg = pool("tank", 888, 1, "md0");
    let vdev = zfs::pack::vdev(64 * MIB, &cfg);
    let member = |i: u16| {
        let total = 65 * MIB;
        let at = (total / 512 - 16) / 8 * 8 * 512;
        let mut m = crate::probe::md::sample::v1(total, at, "deb13:0", 1, u32::from(i), i);
        m[..64 * MIB].copy_from_slice(&vdev);
        m
    };
    let members = |v: &Value| {
        v.arr_at(&["storage", "zfs", "pools_from_labels", "0", "member_devices"])
            .len()
    };
    let t = machine("not-in-backup-idle-md", "", "");
    t.disk("sdk", "8:160", &member(0), 512)
        .disk("sdl", "8:176", &member(1), 512);
    array(&t, "1.0", &["sdk", "sdl"], &vdev);
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(members(&v), 3);
    assert_eq!(
        zfs_warning(&v),
        format!(
            "{}{IMPORT}; {} (sdk can't be left out: md0 is on it)",
            idle(1).replace("sdk1 of disk sdk", "md0 of disks sdk, sdl"),
            cleared("/dev/md0")
        )
    );
    // The LV nas/guest on these layers of its own, the top one first.
    for layers in [
        &[("guest_rimage_0", "")][..],
        &[("guest-real", "-real")],
        &[("guest-real", "-real"), ("guest_rimage_0", "")],
    ] {
        let t = machine("not-in-backup-idle-legs", "", "");
        lvm_disk(&t, &[("guest", 16, vdev.clone())]);
        let mut upper = "dm-21".to_string();
        for (i, (name, layer)) in layers.iter().enumerate() {
            let dm = format!("dm-{}", 30 + i);
            t.disk(&dm, &format!("251:{}", 30 + i), &vdev, 512)
                .file(&format!("/sys/block/{dm}/dm/name"), format!("nas-{name}\n"))
                .file(
                    &format!("/sys/block/{dm}/dm/uuid"),
                    format!("LVM-Nasvggaaaabbbbccccddddeeeeffffffguest{i}aaaabbbbccccddddeeeeffffff{layer}\n"),
                );
            stacked(&t, "sdk1", &dm);
            stacked(&t, &dm, &upper);
            upper = dm;
        }
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(members(&v), 1 + layers.len(), "{layers:?}");
        let w = zfs_warning(&v);
        assert!(
            w.starts_with(&idle(1).replace("sdk1 of", "dm-21 (nas-guest) of")),
            "{layers:?}: {w}"
        );
    }
}

/// What was made over an older pool's device leaves that one's labels, and
/// load refuses the dump for them, its files backed up or not: said, but
/// never to import that pool or to clear the labels, which would destroy
/// what is there now: a filesystem, swap, a volume group, partitions.
#[test]
fn an_old_pools_labels_under_what_is_in_use_are_not_to_be_cleared() {
    let cfg = pool("tank", 888, 0, "sdk1");
    let srv = xfs::sample::image("srv");
    let mount = "24 22 8:161 / /srv rw,relatime shared:3 - xfs /dev/sdk1 rw\n";
    let fstab = "/dev/sdk1 /srv xfs defaults 0 2\n";
    // What is said of sdk1 in use as NOW.
    let said = |now: &str, or: &str| {
        format!(
            "ZFS: sdk1 is in use ({now}), but still has the labels of an older ZFS pool, tank (GUID 888), that isn't imported: bko-holt load refuses this dump as it stands; don't import that pool or clear its labels on sdk1 yet, which would destroy what sdk1 holds now: save that first, then clear them (`zpool labelclear -f /dev/sdk1`; a new filesystem alone leaves them there), make sdk1 anew, then dump and back up again{or}"
        )
    };
    let without =
        "; or dump again without that disk (--exclude-disk sdk), which leaves out everything on it";
    // Destroyed or not.
    for state in [0, 2] {
        let t = machine("not-in-backup-idle-xfs", fstab, mount);
        let cfg = pool("tank", 888, state, "sdk1");
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&made_over(&cfg, &srv)));
        let v = run(&t, true, FakeRunner::default());
        let w = zfs_warning(&v);
        assert_eq!(w, said("xfs mounted at /srv", without));
        assert_eq!(refused_pools(&planned_on(&v, "sda")), ["tank"]);
        leave_out(&t, FakeRunner::default(), &w);
    }
    // Active swap, which --exclude-disk doesn't take away.
    let t = machine(
        "not-in-backup-idle-swap",
        "/dev/sdk1 none swap sw 0 0\n",
        "",
    );
    let swap = crate::probe::misc::sample::swap(16384, "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&made_over(&cfg, &swap)));
    t.file(
        "/proc/swaps",
        "Filename\tType\tSize\tUsed\tPriority\n/dev/sdk1 partition 65532 0 -2\n",
    );
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert_eq!(w, said("active swap", ""));
    // Label 1 of a pool that once had the whole of sda, below partition 1.
    let t = machine("not-in-backup-idle-whole", "", "");
    let mut img = std::fs::read(t.p("/dev/sda")).unwrap();
    put(
        &mut img,
        (256 + 16) * 2,
        &zfs::pack::packed(&pool("tank", 888, 0, "sda")),
    );
    data_disk(&t, "sda", (8, 0), &img);
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert_eq!(
        w,
        said("it has partitions", "").replace("sdk1", "sda")
    );
    // The same label in a PV with an active LV.
    let t = machine("not-in-backup-idle-pv", "", "");
    share_disk(&t, false);
    let mut img = std::fs::read(t.p("/dev/sdk")).unwrap();
    put(&mut img, 2048 + (256 + 16) * 2, &zfs::pack::packed(&cfg));
    data_disk(&t, "sdk", (8, 160), &img);
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert_eq!(
        w,
        said("LVM2_member, with dm-20, dm-21 on it", "")
    );
}

/// The same filesystem mounted nowhere: which of the two is there isn't
/// known, and to import the pool or to clear its labels writes to both.
#[test]
fn a_filesystem_over_a_pools_labels_may_be_what_is_wanted() {
    let t = machine("not-in-backup-idle-which", "", "");
    let xfs = xfs::sample::image("srv");
    let cfg = pool("tank", 888, 1, "sdk1");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&made_over(&cfg, &xfs)));
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert_eq!(
        w,
        format!(
            "{}sdk1 has the signature of xfs too: make sure first which of the two it holds; if it isn't the pool, don't import that or clear its labels yet, which both write there: save what sdk1 holds first, then clear them (`zpool labelclear -f /dev/sdk1`; a new filesystem alone leaves them there), make sdk1 anew, then dump and back up again; otherwise, {IMPORT}; {WITHOUT_SDK}",
            idle(1)
        )
    );
    leave_out(&t, FakeRunner::default(), &w);
}

/// Load's way through for a pool that wasn't imported, `--accept-empty`, is for
/// one whose devices hold nothing else: what was made over an old pool's labels
/// would go with it.  An xfs or swap there, in use or not, or what only udev
/// knows, is a plain refusal, which no answer takes, also where another disk
/// of the pool is bare.
#[test]
fn an_old_pools_labels_under_something_else_are_nobodys_to_give_up() {
    let plan = |v: &Value, accept: &str| {
        let mut args = vec!["l.json"];
        if !accept.is_empty() {
            args.extend(["--accept-empty", accept]);
        }
        let args: Vec<String> = args.into_iter().map(String::from).collect();
        let Ok(Parsed::Run(o)) = parse_args(&args) else {
            unreachable!()
        };
        let of = |a: &str, b: &str| (a.to_string(), b.to_string());
        let mapping = Mapping {
            pairs: vec![of("sda", "vdb"), of("sdk", "vdc"), of("sdl", "vdd")],
            ..Mapping::default()
        };
        let l = Layout::from_json(v.clone()).unwrap();
        let b = crate::load::commands::build(&l, &o, &mapping);
        let of_it = |p: &Problem| {
            p.text.contains("tank") || p.text.contains("--accept-empty sd")
        };
        let found: Vec<_> = b.coded_problems().0.into_iter().filter(of_it).collect();
        (found, b)
    };
    let why = "ZFS pool tank has labels on disk but wasn't imported when the dump was made, so its properties and datasets weren't recorded";
    let cfg = pool("tank", 888, 1, "sdk1");

    // Nothing else is there: the way through, and it is taken.
    let t = machine("not-in-backup-load-bare", "", "");
    pool_disk(&t, "sdk", (8, 160), &cfg);
    let v = run(&t, true, FakeRunner::default());
    let (found, _) = plan(&v, "");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, ProblemCode::ZfsNotImported);
    assert_eq!(
        found[0].text,
        format!(
            "{why}: no backup has what is in it, and load would make nothing on sdk1; import it, then dump and back up again, or give --accept-empty sdk1 to restore without it, sdk1 left empty"
        )
    );
    let (found, b) = plan(&v, "sdk1");
    assert!(found.is_empty() && b.zfs_set_aside == ["sdk1"], "{found:?}");

    let refused = |v: &Value, devs: &[&str], what: &str| {
        for accept in [&[""], devs].concat() {
            let (found, b) = plan(v, accept);
            let says = format!("{why}; {}, which has its labels, ", devs[0]);
            let plain = found.iter().filter(|p| {
                p.text.starts_with(&says) && p.text.contains("clear those labels") && p.text.ends_with(", then dump and back up again")
            });
            let plain: Vec<_> = plain.map(|p| p.code).collect();
            assert_eq!(plain, [ProblemCode::Other], "{what} {accept:?}: {found:?}");
            assert!(b.zfs_set_aside.is_empty(), "{what} {accept:?}");
            // (An --accept-empty that answers nothing is said.)
            let no_answer = found.iter().any(|p| p.text.starts_with("--accept-empty "));
            assert_eq!(no_answer, !accept.is_empty(), "{what} {accept:?}: {found:?}");
        }
    };
    let xfs = xfs::sample::image("srv");
    let swap = crate::probe::misc::sample::swap(16384, "");
    let mount = "24 22 8:161 / /srv rw,relatime shared:3 - xfs /dev/sdk1 rw\n";
    let on = "Filename\tType\tSize\tUsed\tPriority\n/dev/sdk1 partition 65532 0 -2\n";
    for (what, over, fstab, mount, swaps) in [
        ("xfs mounted", &xfs, "/dev/sdk1 /srv xfs defaults 0 2\n", mount, ""),
        ("xfs mounted, no fstab", &xfs, "", mount, ""),
        ("xfs", &xfs, "", "", ""),
        ("swap on", &swap, "/dev/sdk1 none swap sw 0 0\n", "", on),
        ("swap off", &swap, "", "", ""),
    ] {
        for mirror in [false, true] {
            let t = machine("not-in-backup-load-under", fstab, mount);
            data_disk(&t, "sdk", (8, 160), &mbr_disk(&made_over(&cfg, over)));
            if mirror {
                pool_disk(&t, "sdl", (8, 176), &cfg);
            }
            if !swaps.is_empty() {
                t.file("/proc/swaps", swaps);
            }
            let v = run(&t, true, FakeRunner::default());
            // The dump takes the device for the pool's.
            let c = device_content(&v, "sdk1");
            assert_eq!(c.get_str("type"), Some("zfs_member"), "{what}");
            assert!(!c.arr_at(&["other_signatures"]).is_empty(), "{what}");
            let devs = &["sdk1", "sdl1"][..if mirror { 2 } else { 1 }];
            refused(&v, devs, what);
        }
    }

    // What only udev knows, over the label at the front: the dump has its name.
    for ty in ["BitLocker", "ReiserFS", "ceph_bluestore"] {
        let t = machine("not-in-backup-load-udev", "", "");
        let mut b = zfs::pack::vdev(64 * MIB, &cfg);
        b[..4096].fill(0x5a);
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&b));
        t.file("/run/udev/data/b8:161", format!("E:ID_FS_TYPE={ty}\n"));
        let v = run(&t, true, FakeRunner::default());
        let c = device_content(&v, "sdk1");
        assert_eq!(c.get_str("type"), Some("zfs_member"), "{ty}");
        assert_eq!(c.arr_at(&["other_signatures"]), [Value::from(ty)]);
        refused(&v, &["sdk1"], ty);
    }

    // On an array whose superblock is at its end, the members show the label
    // too: nothing else is there, and the way through stays.
    let t = machine("not-in-backup-load-md", "", "");
    let on = zfs::pack::vdev(60 * MIB, &pool("tank", 888, 1, "md0"));
    let mut member = crate::probe::md::sample::disk("1.0", 64 * MIB / 512, 1, 60 * 2048);
    member[..on.len()].copy_from_slice(&on);
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&member));
    array(&t, "1.0", &["sdk1"], &on);
    let v = run(&t, true, FakeRunner::default());
    let (found, _) = plan(&v, "");
    let codes: Vec<_> = found.iter().map(|p| p.code).collect();
    assert_eq!(codes, [ProblemCode::ZfsNotImported], "{found:?}");
    // While that array doesn't run, what is on it isn't known.
    let t = machine("not-in-backup-load-md-off", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&member));
    let v = run(&t, true, FakeRunner::default());
    let (found, _) = plan(&v, "");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, ProblemCode::Other);
    assert_eq!(
        found[0].text,
        format!("{why}; sdk1, which has its labels, has the signature of linux_raid_member too: start the array that sdk1 is a member of, then dump and back up again")
    );

    // A device that the dump doesn't describe: what is on it isn't known.
    let t = machine("not-in-backup-load-gone", "", "");
    pool_disk(&t, "sdk", (8, 160), &cfg);
    let mut v = run(&t, true, FakeRunner::default());
    let on = &["storage", "zfs", "pools_from_labels", "0", "member_devices"];
    *v.at_mut(on).unwrap() = Value::from(vec![Value::from("sdz1")]);
    let (found, _) = plan(&v, "");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, ProblemCode::Other);
    assert_eq!(
        found[0].text,
        format!("{why}; sdz1, which has its labels, isn't among the dump's devices: find out what sdz1 is, then dump and back up again")
    );

    // Label 1 of a pool that once had the whole of sda, below partition 1.
    let t = machine("not-in-backup-load-parts", "", "");
    let mut img = std::fs::read(t.p("/dev/sda")).unwrap();
    let old = zfs::pack::packed(&pool("tank", 888, 0, "sda"));
    put(&mut img, (256 + 16) * 2, &old);
    data_disk(&t, "sda", (8, 0), &img);
    let v = run(&t, true, FakeRunner::default());
    refused(&v, &["sda"], "partitions");
}

/// The old label of a spare or a cache device names no pool: load made nothing
/// on such a device, and an xfs over it was only in a note.
#[test]
fn an_old_spare_or_cache_label_under_something_else_is_refused() {
    let mount = "24 22 8:161 / /srv rw,relatime shared:3 - xfs /dev/sdk1 rw\n";
    let xfs = xfs::sample::image("srv");
    for state in [3, 4] {
        for (fstab, mount, holds) in [
            ("/dev/sdk1 /srv xfs defaults 0 2\n", mount, "is in use (xfs mounted at /srv)"),
            ("", "", "has the signature of xfs too"),
        ] {
            let t = machine("not-in-backup-load-aux", fstab, mount);
            let cfg = format!(r#"{{"version": 5000, "state": {state}, "guid": 77, "vdev_children": 1}}"#);
            let cfg = crate::json::parse(&cfg).unwrap();
            data_disk(&t, "sdk", (8, 160), &mbr_disk(&made_over(&cfg, &xfs)));
            let v = run(&t, true, FakeRunner::default());
            let why = format!(
                "sdk1 has the label of a ZFS pool's spare or cache device, but is none of an imported pool, and {holds}"
            );
            let todo = "save what sdk1 holds, clear those labels (`zpool labelclear -f /dev/sdk1`) and make sdk1 anew";
            let warned = format!("ZFS: {why}, and bko-holt load refuses this dump as it stands; {todo}");
            let said = super::warning_texts(&v);
            assert!(said.contains(&warned), "{said:?}");
            let l = Layout::from_json(v).unwrap();
            for accept in [&[][..], &["--accept-empty", "sdk1"]] {
                let args = [&["l.json"], accept].concat();
                let args: Vec<String> = args.into_iter().map(String::from).collect();
                let Ok(Parsed::Run(o)) = parse_args(&args) else {
                    unreachable!()
                };
                let of = |a: &str, b: &str| (a.to_string(), b.to_string());
                let mapping = Mapping {
                    pairs: vec![of("sda", "vdb"), of("sdk", "vdc")],
                    ..Mapping::default()
                };
                let b = crate::load::commands::build(&l, &o, &mapping);
                let p = b.coded_problems().0;
                let refusal = format!("{why}: {todo}, then dump and back up again");
                assert!(p.iter().any(|p| p.code == ProblemCode::Other && p.text == refusal), "{p:?}");
            }
        }
    }
}

/// What dump V found on device N.
fn device_content<'v>(v: &'v Value, n: &str) -> &'v Value {
    let l = crate::load::layout::device_in(v, n).and_then(|d| d.get("content"));
    l.unwrap_or_else(|| panic!("{n}"))
}

/// One disk of a mirror was put to another use: the other may still have
/// the whole pool, and nothing of that is in the backup.  Each device is
/// named with what became of it.
#[test]
fn a_pool_that_lost_a_device_to_another_use_may_still_be_there() {
    let cfg = pool("tank", 888, 1, "sdl1");
    let fs = mbr_disk(&made_over(&cfg, &xfs::sample::image("srv")));
    let mount = "24 22 8:161 / /srv rw,relatime shared:3 - xfs /dev/sdk1 rw\n";
    let t = machine("not-in-backup-idle-half", "", mount);
    data_disk(&t, "sdk", (8, 160), &fs);
    pool_disk(&t, "sdl", (8, 176), &cfg);
    let both = "; or dump again without those disks (--exclude-disk sdk --exclude-disk sdl), which leaves out everything on them";
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert_eq!(
        w,
        format!(
            "ZFS: sdk1 is in use (xfs mounted at /srv), but still has the labels of the ZFS pool tank (GUID 888), which isn't imported and may still be on sdl1: nothing in it is in the backup, and bko-holt load refuses this dump as it stands; don't import that pool or clear its labels on sdk1 yet, which would destroy what sdk1 holds now: save that first, then clear them (`zpool labelclear -f /dev/sdk1`; a new filesystem alone leaves them there), make sdk1 anew, then dump again, which says what to do about sdl1{both}"
        )
    );
    leave_out(&t, FakeRunner::default(), &w);
    // And with sdk1 wiped it does.
    pool_disk(&t, "sdk", (8, 160), &cfg);
    std::fs::write(t.p("/dev/sdk1"), vec![0u8; 64 * MIB]).unwrap();
    let img = mbr_disk(&vec![0u8; 64 * MIB]);
    data_disk(&t, "sdk", (8, 160), &img);
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert!(
        w.starts_with(&idle(1).replace("sdk", "sdl")) && w.contains(IMPORT),
        "{w}"
    );
    // Both put to another use: that pool is gone.
    let t = machine("not-in-backup-idle-both", "", mount);
    data_disk(&t, "sdk", (8, 160), &fs);
    let ext = mbr_disk(&made_over(&cfg, &ext4(0x44, "old")));
    data_disk(&t, "sdl", (8, 176), &ext);
    mounted(
        &t,
        "25 22 8:177 / /old rw,relatime shared:4 - ext4 /dev/sdl1 rw",
    );
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert_eq!(
        w,
        format!(
            "ZFS: sdk1 (xfs mounted at /srv), sdl1 (ext4 mounted at /old) are in use, but still have the labels of an older ZFS pool, tank (GUID 888), that isn't imported: bko-holt load refuses this dump as it stands; don't import that pool or clear its labels on sdk1, sdl1 yet, which would destroy what sdk1, sdl1 hold now: save that first, then clear them (`zpool labelclear -f DEVICE` for each of /dev/sdk1, /dev/sdl1; a new filesystem alone leaves them there), make sdk1, sdl1 anew, then dump and back up again{both}"
        )
    );
}

/// The config in the labels of sdk1 (I 0) or sdl1 (1): the pool tank of one
/// vdev on the two, a KIND.
fn of_two(kind: &str, i: u64) -> Value {
    let on = |i: u64, dev: &str| {
        format!(r#"{{"type": "disk", "id": {i}, "guid": 1{i}, "path": "/dev/{dev}"}}"#)
    };
    let tree = format!(
        r#"{{"type": "{kind}", "id": 0, "guid": 5, "ashift": 12, "children": [{}, {}]}}"#,
        on(0, "sdk1"),
        on(1, "sdl1")
    );
    let mut cfg = pool("tank", 888, 1, "sdk1");
    set_in(&mut cfg, &["vdev_tree"], crate::json::parse(&tree).unwrap());
    set_in(&mut cfg, &["guid"], Value::UInt(10 + i));
    cfg
}

/// Imported, a mirror whose other half was put to another use still names
/// that, by the path where something else is now: load would make both on it,
/// or knows no such device.  So it is to be detached before the dump, and
/// replaced where the vdev is no mirror.
#[test]
fn what_a_pool_has_lost_is_to_be_detached_before_the_dump() {
    let said = |kind: &str, whole: bool, out: &[&str]| {
        let t = machine("not-in-backup-idle-lost", "", "");
        if whole {
            pool_disk(&t, "sdk", (8, 160), &of_two(kind, 0));
        } else {
            data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "new")));
            mounted(&t, "24 22 8:161 / /srv rw - ext4 /dev/sdk1 rw");
        }
        pool_disk(&t, "sdl", (8, 176), &of_two(kind, 1));
        zfs_warning(&dump(&t, FakeRunner::default(), out))
    };
    let then = |mend: &str| IMPORT.replace("then dump", &format!("{mend}then dump"));
    let sdl = |ways: &str| format!("{}{ways}; {WITHOUT_SDK}", idle(1)).replace("sdk", "sdl");
    let detach =
        "detach what it has lost, which `zpool status` shows as UNAVAIL (`zpool detach tank 10`), ";
    assert_eq!(said("mirror", false, &[]), sdl(&then(detach)));
    let replace = "replace what it has lost, which `zpool status` shows as UNAVAIL (`zpool replace tank 10 NEWDISK`), ";
    assert_eq!(said("raidz", false, &[]), sdl(&then(replace)));
    // It has both; and where this run leaves one out, that isn't lost.
    let w = said("mirror", true, &[]);
    assert!(w.contains(IMPORT), "{w}");
    let w = said("mirror", true, &["sdl"]);
    let all = IMPORT.replace("then dump", "then dump with all of its disks");
    assert!(w.contains(&all), "{w}");
    // Done, load takes the next dump.
    let t = machine("not-in-backup-idle-mended", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "new")));
    mounted(&t, "24 22 8:161 / /srv rw - ext4 /dev/sdk1 rw");
    pool_disk(&t, "sdl", (8, 176), &pool("tank", 888, 0, "sdl1"));
    let v = run(&t, true, imported("tank", 888, "sdl1"));
    assert_eq!(zfs_warnings(&v), Vec::<String>::new());
    assert_eq!(planned(&v).problems, Vec::<String>::new());
}

/// A mapped device of T, dm-N named NAME, with this UUID, on the device ON.
fn mapped(t: &Tree, n: u32, [name, uuid, on]: [&str; 3], img: &[u8]) {
    let dev = format!("dm-{n}");
    t.disk(&dev, &format!("251:{n}"), img, 512)
        .file(&format!("/sys/block/{dev}/dm/name"), format!("{name}\n"))
        .file(&format!("/sys/block/{dev}/dm/uuid"), format!("{uuid}\n"))
        .symlink(&format!("/dev/mapper/{name}"), &format!("../{dev}"));
    stacked(t, on, &dev);
}

/// What makes the device that a pool is on, that as its labels have it, what
/// clears those by, and what a warning calls it (empty: load makes it).
type IdleOn<'a> = (&'a dyn Fn(&Tree), &'a str, &'a str, &'a str);

/// A pool on a device that load doesn't make again, a partition of an md
/// array, a multipath disk, plain dm-crypt: imported it is refused too.  So
/// the way isn't to import it.  In a LUKS container it is.
#[test]
fn a_pool_where_load_makes_none_is_to_be_backed_up_another_way() {
    let vdev = zfs::pack::vdev(64 * MIB, &pool("tank", 888, 1, "x"));
    let on = |add: &dyn Fn(&Tree)| {
        let t = machine("not-in-backup-idle-unmade", "", "");
        add(&t);
        t
    };
    let array_of = |t: &Tree, img: &[u8]| {
        data_disk(t, "sdk", (8, 160), &mbr_disk(&[0u8; 512]));
        data_disk(t, "sdl", (8, 176), &mbr_disk(&[0u8; 512]));
        array(t, "1.2", &["sdk1", "sdl1"], img);
    };
    let part = |t: &Tree| {
        let img = mbr_disk(&vdev);
        array_of(t, &img);
        t.partition("md0", "md0p1", "259:0", 1, START, SECTORS, &img);
    };
    let disk = |t: &Tree, img: &[u8]| {
        t.disk("sdk", "8:160", img, 512);
    };
    let paths = |t: &Tree| {
        disk(t, &vdev);
        mapped(t, 30, ["mpatha", "mpath-3600", "sdk"], &vdev);
    };
    let plain = |t: &Tree| {
        disk(t, &[7u8; 512]);
        mapped(t, 30, ["secret", "CRYPT-PLAIN-secret", "sdk"], &vdev);
    };
    let luks = |t: &Tree| {
        let id = uuid(0x4c);
        array_of(t, &crate::probe::luks::sample::luks2(&id, ""));
        let dm = format!("CRYPT-LUKS2-{}-secret", id.replace('-', ""));
        mapped(t, 30, ["secret", &dm, "md0"], &vdev);
    };
    let another = |on: &str| {
        format!(
            "if it holds data, back it up another way, as bko-holt load can't make a pool on {on} again; "
        )
    };
    let cases: [IdleOn<'_>; 4] = [
        (&part, "md0p1", "/dev/md0p1", "md0p1"),
        (
            &paths,
            "mapper/mpatha",
            "/dev/mapper/mpatha",
            "dm-30 (mpatha)",
        ),
        (
            &plain,
            "mapper/secret",
            "/dev/mapper/secret",
            "dm-30 (secret)",
        ),
        (&luks, "mapper/secret", "/dev/mapper/secret", ""),
    ];
    for (add, dev, node, named) in cases {
        let w = zfs_warning(&run(&on(add), true, FakeRunner::default()));
        let made = named.is_empty();
        let way = if made {
            format!("{IMPORT}; ")
        } else {
            another(named)
        };
        let (_, ways) = w.split_once("as it stands; ").unwrap();
        assert!(
            ways.starts_with(&format!("{way}{} (", cleared(node))),
            "{w}"
        );
        // Followed, the import leaves load as it was, or helps.
        let v = run(&on(add), true, imported("tank", 888, dev));
        assert_eq!(zfs_warnings(&v), Vec::<String>::new());
        let p = planned(&v).problems;
        assert_eq!(p.is_empty(), made, "{dev}: {p:?}");
    }
    // Its labels cleared, load takes the dump.
    let cleared = |t: &Tree| {
        let img = mbr_disk(&[0u8; 512]);
        array_of(t, &img);
        t.partition("md0", "md0p1", "259:0", 1, START, SECTORS, &img);
    };
    let v = run(&on(&cleared), true, FakeRunner::default());
    assert_eq!(zfs_warnings(&v), Vec::<String>::new());
    assert_eq!(planned(&v).problems, Vec::<String>::new());
}

/// The plan of LEFT, a layout that disks were left out of, is that of the dump
/// WITHOUT them: nothing is written to those, or said of what was on them.
fn as_without(what: &str, left: &Layout, without: &Value, system: &str) {
    let to = [(system, "vdb")];
    let b = plan_on(left, &to);
    let alone = plan_on(&Layout::from_json(without.clone()).unwrap(), &to);
    let of = |b: &Built| (b.problems.clone(), b.notes.clone(), commands(b));
    assert_eq!(of(&b), of(&alone), "{what}");
}

/// A data disk with a pool's label, imported or not (exported, or in use when
/// it was last written), and nothing else of the backup: refused until it is
/// left out, which load takes on every system whose backup is its own tree,
/// its pool with it.  Both say so, and name the disk for bko-rescue and
/// bko-stick-restore to offer.
#[test]
fn a_disk_with_a_pool_is_one_to_leave_out() {
    for (os, _) in OWN_DATA {
        let system = if os == "KDE Linux" { "nvme0n1" } else { "vda" };
        for (state, live) in [(1, false), (0, false), (0, true)] {
            let what = format!("{os} {state} {live}");
            let t = own_machine(os);
            pool_disk(&t, "sdk", (8, 160), &pool("tank", 888, state, "sdk1"));
            let more = || {
                if live {
                    imported("tank", 888, "sdk1")
                } else {
                    FakeRunner::default()
                }
            };
            let v = own_dump_with(os, &t, &[], more()).unwrap();
            let p = refused_disks(&planned(&v));
            assert_eq!(p.len(), 1, "{what}: {p:?}");
            assert_eq!(disks_in(&p[0], "disks"), ["sdk"], "{what}");
            assert_eq!(disks_in(&p[0], "system"), [system], "{what}");
            let way = format!(
                "give load --leave-out-disk sdk; or dump again with --only-disk {system}"
            );
            assert!(p[0].text.ends_with(&way), "{what}: {}", p[0].text);
            // (Of one that isn't imported the dump has two, with one answer.)
            let marks = super::refusals(&v);
            let of_it: Vec<_> = marks.iter().filter(|(w, _)| w.contains("sdk")).collect();
            assert_eq!(of_it.len(), if live { 1 } else { 2 }, "{what}: {marks:?}");
            for (w, accept) in of_it {
                assert_eq!(accept.as_deref(), Some("--leave-out-disk"), "{what}: {w}");
                assert!(w.contains("--leave-out-disk sdk"), "{what}: {w}");
            }
            let l = Layout::from_json(v).unwrap();
            let left = l.leave_out_disks(&["sdk".to_string()]);
            assert_eq!(left.problems, Vec::<String>::new(), "{what}");
            let tank = "the ZFS pool tank (on sdk1) isn't made either";
            let said = left.notes.iter().filter(|n| n.contains(tank));
            assert_eq!(said.count(), 1, "{what}: {:?}", left.notes);
            let without = own_dump(os, &t, &["sdk"]).unwrap();
            as_without(&what, &left.layout, &without, system);
        }
    }
    // Beside a disk that the backup has a raw volume's image of: both are
    // offered.
    for (os, system) in [("KDE Linux", "nvme0n1"), ("SteamOS", "vda")] {
        let t = own_machine(os);
        share_disk(&t, true);
        pool_disk(&t, "sdl", (8, 176), &pool("tank", 888, 1, "sdl1"));
        let v = own_dump(os, &t, &[]).unwrap();
        let p = refused_disks(&planned(&v));
        assert_eq!(p.len(), 1, "{os}: {p:?}");
        assert_eq!(disks_in(&p[0], "disks"), ["sdk", "sdl"], "{os}");
        assert_eq!(images_in(&p[0]), one_image("nas/blob", "sdk"), "{os}");
        let left = Layout::from_json(v)
            .unwrap()
            .leave_out_disks(&["sdk".to_string(), "sdl".to_string()]);
        assert_eq!(left.problems, Vec::<String>::new(), "{os}");
        let without = own_dump(os, &own_machine(os), &[]).unwrap();
        as_without(os, &left.layout, &without, system);
    }
}

/// A system whose backup is its own tree never has a pool's files in it, and
/// GNOME OS's load takes no more than that system's own filesystems: a pool
/// is to be backed up another way there, and its disk to be left out of the
/// dump, or on an own tree's of the restore.  Not what is said elsewhere: to
/// import it, or to restore with --pools.
#[test]
fn an_idle_pool_beside_an_own_tree_is_to_be_left_out() {
    let cfg = pool("tank", 888, 1, "sdk1");
    let img = mbr_disk(&zfs::pack::vdev(64 * MIB, &cfg));
    let xfs = mbr_disk(&made_over(&cfg, &xfs::sample::image("srv")));
    let gnome = |img: &[u8]| {
        let t = super::gnomeos::gnomeos_tree(false);
        data_disk(&t, "sdk", (8, 160), img);
        t
    };
    let own = OWN_DATA.map(|(os, _)| {
        let v = own_dump(os, &own_machine(os), &[]).unwrap();
        let (name, tree) = crate::covered::tree_of(&v).unwrap();
        assert_eq!(name, os);
        (os, format!("the backup of {os} is its own tree, {tree}"))
    });
    for (os, why) in &own {
        let t = own_machine(os);
        data_disk(&t, "sdk", (8, 160), &img);
        let w = zfs_warning(&own_dump(os, &t, &[]).unwrap());
        let or = "as it stands (--leave-out-disk sdk leaves that disk out of the restore instead)";
        assert_eq!(
            w,
            format!(
                "{}if it holds data, back it up another way, as {why}; {WITHOUT_SDK}",
                idle(1).replace("as it stands", or)
            )
        );
        let v = own_dump(os, &t, &offered(&w)).unwrap();
        assert_eq!(zfs_warnings(&v), Vec::<String>::new(), "{os}");
        assert_eq!(refused_pools(&planned(&v)), Vec::<String>::new(), "{os}");
        // One that something was made over.
        let t = own_machine(os);
        data_disk(&t, "sdk", (8, 160), &xfs);
        mounted(&t, "970 1 8:161 / /media/srv rw - xfs /dev/sdk1 rw");
        let w = zfs_warning(&own_dump(os, &t, &[]).unwrap());
        assert_eq!(
            w,
            format!(
                "ZFS: sdk1 is in use (xfs mounted at /media/srv), but still has the labels of an older ZFS pool, tank (GUID 888), that isn't imported: bko-holt load refuses this dump {or}; don't import that pool or clear its labels on sdk1 yet, which would destroy what sdk1 holds now: dump again without that disk (--exclude-disk sdk), which leaves out everything on it ({why})"
            )
        );
    }
    let t = gnome(&img);
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    let another = "if it holds data, back it up another way, as a restore of GNOME OS mounts its root and its ESP only";
    assert_eq!(w, format!("{}{another}; {WITHOUT_SDK}", idle(1)));
    leave_out(&t, FakeRunner::default(), &w);
    // On KDE Linux's own disk, which can't be left out.  Cleared as it says,
    // there is nothing more to say.
    let on = |fs: &[u8]| {
        let t = own_machine("KDE Linux");
        let dev = extra_of(&t, "nvme0n1", None, [LINUX, ""], fs);
        (dev, own_dump("KDE Linux", &t, &[]).unwrap())
    };
    let (dev, v) = on(&zfs::pack::vdev(64 * MIB, &pool("tank", 888, 2, "x")));
    let w = zfs_warning(&v);
    let (_, ways) = w.split_once("as it stands; ").unwrap();
    assert_eq!(
        ways,
        format!(
            "if what was in it is wanted, back it up another way, as {}; {} (nvme0n1 can't be left out: / is mounted from nvme0n1p2)",
            own[0].1,
            cleared(&format!("/dev/{dev}"))
        )
    );
    let (_, v) = on(&[0u8; 512]);
    assert_eq!(zfs_warnings(&v), Vec::<String>::new());
    assert_eq!(planned(&v).problems, Vec::<String>::new());
    // Beside an imported pool.
    let t = own_machine("KDE Linux");
    data_disk(&t, "sdk", (8, 160), &img);
    pool_disk(&t, "sdl", (8, 176), &pool("media", 555, 0, "sdl1"));
    let mut r = kdelinux::kdelinux_runner();
    r.answers.extend(imported("media", 555, "sdl1").answers);
    let w = zfs_warning(&run(&t, true, r));
    assert!(!w.contains("--pools"), "{w}");
}

/// Where there is no zpool, the labels are cleared without it: a wipefs may
/// leave those that the dump looks for, so what is at the front is zeroed.
#[test]
fn labels_can_be_cleared_without_zpool() {
    let t = machine("not-in-backup-idle-nozfs", "", "");
    let cfg = pool("tank", 888, 1, "sdk1");
    let fs = made_over(&cfg, &xfs::sample::image("srv"));
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&fs));
    mounted(&t, "24 22 8:161 / /srv rw - xfs /dev/sdk1 rw");
    let w = zfs_warning(&run(&t, true, FakeRunner::default().without("zpool")));
    assert!(
        w.contains(" save that first, then clear them (`wipefs -a /dev/sdk1 && dd if=/dev/zero of=/dev/sdk1 bs=1M count=1`; a new filesystem alone leaves them there), make sdk1 anew, "),
        "{w}"
    );
    let mut dd = fs;
    dd[..MIB].fill(0);
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&dd));
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(zfs_warnings(&v), Vec::<String>::new());
}

/// The UUID of the PV that `lvm::sample::pv_with` writes, and another.
const PVS: [&str; 2] = [
    "Hc7n2maaaabbbbccccddddeeeeffffff",
    "Hc7n2naaaabbbbccccddddeeeeffffff",
];

/// The PVs, 32 MiB of them, of the volume group nas on sdk2 and sdl1, or on
/// sdk2 alone: nothing has its one LV active.
fn nas_pvs(both: bool) -> Vec<Vec<u8>> {
    let dash = |u: &str| format!("{}-aaaa-bbbb-cccc-dddd-eeee-ffffff", &u[..6]);
    let mut text = "nas {\nid = \"Nasvgg-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nseqno = 3\nformat = \"lvm2\"\nstatus = [\"RESIZEABLE\", \"READ\", \"WRITE\"]\nflags = []\nextent_size = 8192\nmax_lv = 0\nmax_pv = 0\nmetadata_copies = 0\n\nphysical_volumes {\n".to_string();
    let devs = if both {
        &["sdk2", "sdl1"][..]
    } else {
        &["sdk2"]
    };
    for (i, d) in devs.iter().enumerate() {
        let _ = write!(
            text,
            "\npv{i} {{\nid = \"{}\"\ndevice = \"/dev/{d}\"\n\nstatus = [\"ALLOCATABLE\"]\nflags = []\ndev_size = 131072\npe_start = 2048\npe_count = 15\n}}\n",
            dash(PVS[i])
        );
    }
    text += "}\n\nlogical_volumes {\n\nold {\nid = \"oldxxx-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\nflags = []\ncreation_time = 1762300000\ncreation_host = \"nas\"\nsegment_count = 1\n\nsegment1 {\nstart_extent = 0\nextent_count = 1\n\ntype = \"striped\"\nstripe_count = 1\n\nstripes = [\n\"pv0\", 0\n]\n}\n}\n}\n}\n# Generated by LVM2 version 2.03.23(2) (2023-11-21)\n\ncontents = \"Text Format Volume Group\"\nversion = 1\n\ndescription = \"\"\n\ncreation_host = \"nas\"\ncreation_time = 1794670300\n";
    let pv = |id: &&str| {
        let mut pv = lvm::sample::pv_with(512, 1 << 20, &text);
        pv[544..576].copy_from_slice(id.as_bytes());
        pv
    };
    PVS[..devs.len()].iter().map(pv).collect()
}

/// The first 48 MiB of an ext4.
fn ext4_of_48(id: u8, name: &str) -> Vec<u8> {
    let mut b = vec![0u8; 48 * MIB];
    put(&mut b, 0, &ext4(id, name));
    b
}

/// What puts something in the second partition of the pool tank's disk, and
/// why that disk (sdk) can't be left out then.
type SharedDisk = (fn(&Tree), &'static str);

/// What else can be on that disk: something with /data on it, or a volume
/// group, most with a part of it on the disk sdl.
fn shared_disks() -> [SharedDisk; 7] {
    let on_md = |t: &Tree| {
        let member =
            |i: u16| crate::probe::md::sample::v1(64 * MIB, 4096, "deb13:0", 1, u32::from(i), i);
        pool_beside(t, &member(0));
        data_disk(t, "sdl", (8, 176), &mbr_disk(&member(1)));
        array(t, "1.2", &["sdk2", "sdl1"], &ext4_of_48(0x44, "data"));
        mounted(t, "24 22 9:0 / /data rw - ext4 /dev/md0 rw");
    };
    let on_luks = |t: &Tree| {
        let id = uuid(0x4c);
        let dm = format!("CRYPT-LUKS2-{}-data\n", id.replace('-', ""));
        pool_beside(t, &crate::probe::luks::sample::luks2(&id, ""));
        t.disk("dm-5", "251:5", &ext4_of_48(0x45, "usb"), 512)
            .file("/sys/block/dm-5/dm/name", "data\n")
            .file("/sys/block/dm-5/dm/uuid", dm)
            .symlink("/dev/mapper/data", "../dm-5");
        stacked(t, "sdk2", "dm-5");
        mounted(t, "24 22 251:5 / /data rw - ext4 /dev/mapper/data rw");
    };
    let on_btrfs = |t: &Tree| {
        pool_beside(t, &btrfs_of_two(1));
        data_disk(t, "sdl", (8, 176), &mbr_disk(&btrfs_of_two(2)));
        let fs = "/sys/fs/btrfs/e0e1e2e3-e4e5-e6e7-e8e9-eaebecedeeef";
        t.file(&format!("{fs}/devices/sdk2"), "")
            .file(&format!("{fs}/devices/sdl1"), "");
        mounted(
            t,
            "24 22 0:77 / /data rw - btrfs /dev/sdk2 rw,subvolid=5,subvol=/",
        );
    };
    let on_vg = |t: &Tree| {
        let pvs = nas_pvs(true);
        pool_beside(t, &pvs[0]);
        data_disk(t, "sdl", (8, 176), &mbr_disk(&pvs[1]));
    };
    let on_pool = |t: &Tree| {
        let media = pool("media", 555, 0, "sdk2");
        pool_beside(t, &zfs::pack::vdev(64 * MIB, &media));
        pool_disk(t, "sdl", (8, 176), &media);
        mounted(t, "24 22 0:41 / /data rw - zfs media rw,xattr,noacl");
    };
    let on_xfs = |t: &Tree| {
        let mut log = vec![0u8; 4 * MIB];
        log[..65536].copy_from_slice(&xfs::sample::log_record(0xa0));
        pool_beside(t, &log);
        let mut fs = xfs::sample::image("data");
        fs[48..56].fill(0);
        data_disk(t, "sdl", (8, 176), &mbr_disk(&fs));
        mounted(
            t,
            "24 22 8:177 / /data rw - xfs /dev/sdl1 rw,logdev=/dev/sdk2",
        );
        let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
        let line = "/dev/sdl1 /data xfs logdev=/dev/sdk2 0 2\n";
        t.file("/etc/fstab", fstab + line);
    };
    let on_bcachefs = |t: &Tree| {
        pool_beside(t, &[0u8; 512]);
        data_disk(t, "sdl", (8, 176), &mbr_disk(&[0u8; 512]));
        let fs = "/sys/fs/bcachefs/0b0b0b0b-0000-4000-8000-000000000001";
        t.symlink(&format!("{fs}/dev-0/block"), "../../../../block/sdk/sdk2")
            .symlink(&format!("{fs}/dev-1/block"), "../../../../block/sdl/sdl1");
        mounted(t, "24 22 0:78 / /data rw - bcachefs /dev/sdl1 rw");
    };
    [
        (on_md, "md0 is on it"),
        (on_luks, "dm-5 (data) is on it"),
        (on_btrfs, "a btrfs is on sdk2, sdl1, not on that disk alone"),
        (
            on_vg,
            "volume group nas is on sdk2, sdl1, not on that disk alone",
        ),
        (on_pool, "sdk2 is a device of the imported pool media"),
        (
            on_xfs,
            "an xfs with its log is on sdl1, sdk2, not on that disk alone",
        ),
        (
            on_bcachefs,
            "a bcachefs is on sdl1, sdk2, not on that disk alone",
        ),
    ]
}

/// --exclude-disk leaves out a disk and its partitions, no more.  What is
/// stacked on one, an imported pool that has a device there, and what is on
/// another disk too stay in the dump by half: load refuses that, or files
/// leave the backup unsaid.  Then it isn't offered, but why not is said.
#[test]
fn a_disk_with_half_of_something_else_is_not_to_be_left_out() {
    // A dump without sdk: load refuses it, or the backup has less than it
    // would, or the plan names what the dump lacks.
    let half_is_worse = |v: &Value, half: &Value| {
        let has_data = |v: &Value| {
            let s = v.arr_at(&["storage", "backup_sources"]);
            s.iter().any(|s| s.get_str("path") == Some("/data"))
        };
        let b = planned(half);
        !b.problems.is_empty()
            || has_data(v) && !has_data(half)
            || commands(&b).iter().any(|c| c.contains("/dev/sdk2"))
    };
    for (add, why) in shared_disks() {
        let t = machine("not-in-backup-idle-shared", "", "");
        add(&t);
        let r = || {
            if why.contains("the imported pool") {
                imported("media", 555, "sdk2")
            } else {
                FakeRunner::default()
            }
        };
        let v = run(&t, true, r());
        let w = zfs_warning(&v);
        assert_eq!(
            w,
            format!(
                "{}{IMPORT}; {} (sdk can't be left out: {why})",
                idle(1),
                cleared("/dev/sdk1")
            )
        );
        assert_eq!(offered(&w), Vec::<&str>::new(), "{w}");
        assert!(half_is_worse(&v, &dump(&t, r(), &["sdk"])), "{why}");
    }
    // A volume group on that disk alone goes with it.
    let t = machine("not-in-backup-idle-vg", "", "");
    pool_beside(&t, &nas_pvs(false)[0]);
    let w = zfs_warning(&run(&t, true, FakeRunner::default()));
    assert_eq!(w, format!("{}{IMPORT}; {WITHOUT_SDK}", idle(1)));
    leave_out(&t, FakeRunner::default(), &w);
}

/// What this run was told to leave out stays left out in what it offers:
/// else the next dump has the pool's other device, and the same warning.
#[test]
fn the_disks_this_run_leaves_out_stay_left_out() {
    let t = machine("not-in-backup-idle-left", "", "");
    let cfg = pool("tank", 888, 1, "sdk1");
    pool_disk(&t, "sdk", (8, 160), &cfg);
    pool_disk(&t, "sdl", (8, 176), &cfg);
    let import = IMPORT.replace("then dump and", "then dump with all of its disks and");
    let said = |how: &str| {
        format!(
            "{}{import}; to leave it out, dump again without that disk too ({how}), which leaves out everything on it",
            idle(1)
        )
    };
    let w = zfs_warning(&dump(&t, FakeRunner::default(), &["sdl"]));
    assert_eq!(w, said("--exclude-disk sdl --exclude-disk sdk"));
    leave_out(&t, FakeRunner::default(), &w);
    let w = zfs_warning(&dump_of(&t, FakeRunner::default(), &["sda", "sdk"], &[]));
    assert_eq!(w, said("--exclude-disk sdl --exclude-disk sdk"));
    // Swap is active on the one left out: --only-disk takes that.
    t.file(
        "/proc/swaps",
        "Filename\tType\tSize\tUsed\tPriority\n/dev/sdl1 partition 65532 0 -2\n",
    );
    let w = zfs_warning(&dump_of(&t, FakeRunner::default(), &["sda", "sdk"], &[]));
    assert_eq!(w, said("--only-disk sda"));
    let v = dump_of(&t, FakeRunner::default(), &["sda"], &[]);
    assert_eq!(zfs_warnings(&v), Vec::<String>::new());
    assert_eq!(planned(&v).problems, Vec::<String>::new());
}

/// Beside an imported pool there is a way out at the restore too: --pools
/// leaves alone the disks of every other pool, with all that is on them.
#[test]
fn a_restore_can_leave_the_pools_disk_alone() {
    let r = || imported("media", 555, "sdl1");
    let media = pool("media", 555, 0, "sdl1");
    let t = machine("not-in-backup-idle-pools", "", "");
    pool_disk(&t, "sdk", (8, 160), &pool("tank", 888, 1, "sdk1"));
    pool_disk(&t, "sdl", (8, 176), &media);
    let v = run(&t, true, r());
    let too = |also: &str| {
        idle(1).replace(
            "as it stands",
            &format!(
                "as it stands (--pools media leaves all of sdk out of the restore instead{also})"
            ),
        )
    };
    let w = zfs_warning(&v);
    assert_eq!(w, format!("{}{IMPORT}; {WITHOUT_SDK}", too("")));
    leave_out(&t, r(), &w);
    let rescue = rescue(&["vdb", "vdc", "vdd"]);
    let maps = ["--map", "sda=vdb", "--map", "sdl=vdd", "--map", "sdk=vdc"];
    let (code, text) = load(&v, &rescue, &maps);
    assert_eq!(code, crate::load::EXIT_PLAN_PROBLEMS, "{text}");
    let mut args = maps[..4].to_vec();
    args.extend(["--pools", "media"]);
    let (code, text) = load(&v, &rescue, &args);
    assert_eq!(code, crate::load::EXIT_OK, "{text}");
    assert!(
        text.contains("pool tank on sdk left untouched") && !text.contains("/dev/vdc"),
        "{text}"
    );
    // With what else the backup has on that disk, if it isn't the system.
    let t = machine("not-in-backup-idle-pools2", "", "");
    pool_beside(&t, &ext4(0x44, "data"));
    pool_disk(&t, "sdl", (8, 176), &media);
    let quiet = idle(1);
    for (at, says) in [("/data", too(", /data too")), ("/usr", quiet.to_string())] {
        t.file(
            "/proc/self/mountinfo",
            format!("22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n24 22 8:162 / {at} rw,relatime shared:3 - ext4 /dev/sdk2 rw\n"),
        );
        let w = zfs_warning(&run(&t, true, r()));
        assert!(w.starts_with(&says), "{at}: {w}");
    }
    // Not where load doesn't take it: the imported pool has a device there.
    let t = machine("not-in-backup-idle-pools3", "", "");
    pool_beside(&t, &zfs::pack::vdev(64 * MIB, &media));
    let v = run(&t, true, imported("media", 555, "sdk2"));
    let w = zfs_warning(&v);
    assert!(w.starts_with(quiet), "{w}");
}

/// Names off a disk are quoted: as they are in the shell where they are in
/// a command, and nothing of them reaches the terminal as an escape.
#[test]
fn names_off_a_disk_are_quoted() {
    let said = |name: &str, host: &str| {
        let mut cfg = pool("tank", 888, 0, "sdk1");
        set_in(&mut cfg, &["name"], Value::from(name));
        set_in(&mut cfg, &["hostname"], Value::from(host));
        let Value::Obj(mut o) = cfg else {
            unreachable!()
        };
        // zpool import takes a pool without a GUID by its name.
        o.retain(|(k, _)| k != "pool_guid");
        let t = machine("not-in-backup-idle-names", "", "");
        pool_disk(&t, "sdk", (8, 160), &Value::Obj(o));
        let w = zfs_warning(&run(&t, true, FakeRunner::default()));
        assert!(!w.contains(char::is_control), "{w:?}");
        w
    };
    let w = said("tank", "oldnas");
    assert!(
        w.contains(" ZFS pool tank on sdk1 of disk sdk isn't imported: ")
            && w.contains("(its labels name oldnas)")
            && w.contains("(`zpool import -N tank`)"),
        "{w}"
    );
    let w = said("my tank", "oldnas");
    assert!(
        w.contains(" ZFS pool \"my tank\" on sdk1 of disk sdk isn't imported: ")
            && w.contains("(`zpool import -N 'my tank'`)"),
        "{w}"
    );
    // No pool's name: nothing to give to a command.
    let w = said("x`touch /tmp/p`; rm -rf ~ #\u{1b}[2J\n", "old\u{1b}[2Jnas");
    assert!(
        w.contains(" ZFS pool \"x`touch /tmp/p`; rm -rf ~ #\\u{1b}[2J\\n\" on sdk1 of disk sdk ")
            && w.contains("(its labels name \"old\\u{1b}[2Jnas\")")
            && w.contains("(`zpool import -N POOL`)"),
        "{w}"
    );
}

/// A bug report has none of the names in it: the other system's, the
/// pool's GUID, the user in a loop device's path.
#[test]
fn what_names_a_machine_is_redacted_there_too() {
    let guid = 13_117_684_672_948_996_951;
    let t = machine("not-in-backup-idle-redact", "", "");
    pool_disk(&t, "sdk", (8, 160), &pool("tank", guid, 0, "sdk1"));
    let vdev = zfs::pack::vdev(64 * MIB, &pool("vault", 999, 1, "loop0"));
    t.disk("loop0", "7:0", &vdev, 512).file(
        "/sys/block/loop0/loop/backing_file",
        "/home/amalia/pool.img\n",
    );
    let v = run(&t, true, FakeRunner::default());
    let said = zfs_warnings(&v).join("\n");
    let r = zfs_warnings(&crate::redact::redact(&v).0).join("\n");
    for name in ["oldnas", "amalia", &guid.to_string()] {
        assert!(said.contains(name), "{name}: {said}");
        assert!(!r.contains(name), "{name}: {r}");
    }
    assert!(
        r.contains("tank (GUID ") && r.contains("/pool.img) isn't imported"),
        "{r}"
    );
}

/// `zfs list` as the dump asks for it.
const ZFS_LIST: &str = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies";

/// What zpool answers of an imported pool NAME with this GUID on DEV.
fn imported(name: &str, guid: u64, dev: &str) -> FakeRunner {
    imported_with(name, guid, dev, "")
}

/// The same of one that has MORE than that.
fn imported_with(name: &str, guid: u64, dev: &str, more: &str) -> FakeRunner {
    FakeRunner::default()
        .with("zpool list -H -o name", &format!("{name}\n"))
        .with(
            &format!("zpool get -H -p -o property,value,source all {name}"),
            &format!("size\t1000\t-\nguid\t{guid}\t-\nashift\t12\tlocal\n"),
        )
        .with(
            &format!("zpool status -j --json-int -P {name}"),
            &format!(
                r#"{{"pools": {{"{name}": {{"name": "{name}", "state": "ONLINE", "vdevs": {{"{name}": {{"name": "{name}", "vdev_type": "root", "vdevs": {{"/dev/{dev}": {{"name": "/dev/{dev}", "vdev_type": "disk", "path": "/dev/{dev}"}}}}}}}}{more}}}}}}}"#
            ),
        )
        .with(ZFS_LIST, "")
        .with_zfs_props("")
}

/// The dump keeps quiet where load does: a pool that is imported (by its
/// GUID: it may have been renamed), a spare's or a cache device's label,
/// which has no pool's name, and a pool on an LV the backup has an image of.
/// One with an imported pool's name keeps the warning it had, and where
/// zpool failed with ZFS mounted that failure is said, and of each pool that
/// it isn't known whether it is imported.
#[test]
fn a_pool_load_takes_is_not_said() {
    let quiet = |what: &str, add: &dyn Fn(&Tree), r: FakeRunner| {
        let t = machine("not-in-backup-idle-quiet", "", "");
        add(&t);
        let v = run(&t, true, r);
        assert_eq!(zfs_warnings(&v), Vec::<String>::new(), "{what}");
        let b = planned_on(&v, "sda");
        assert!(refused_pools(&b).is_empty(), "{what}: {:?}", b.problems);
    };
    let tank = |t: &Tree| pool_disk(t, "sdk", (8, 160), &pool("tank", 888, 0, "sdk1"));
    quiet("imported", &tank, imported("tank", 888, "sdk1"));
    quiet("renamed", &tank, imported("vault", 888, "sdk1"));
    for (state, what) in [(3, "a spare"), (4, "a cache device")] {
        let aux = crate::json::parse(&format!(
            r#"{{"version": 5000, "state": {state}, "guid": 5}}"#
        ))
        .unwrap();
        quiet(
            what,
            &|t| pool_disk(t, "sdk", (8, 160), &aux),
            FakeRunner::default(),
        );
    }
    // (An LV with a partition table is a guest's disk: an image.)
    let image = |t: &Tree| {
        let mut lv = zfs::pack::vdev(64 * MIB, &pool("tank", 888, 0, "vda"));
        mbr_entry(&mut lv[..512], 0, 0, 0x83, 2048, 2048);
        lvm_disk(t, &[("guest", 16, lv)]);
    };
    quiet("in an image", &image, FakeRunner::default());

    let t = machine("not-in-backup-idle-twin", "", "");
    pool_disk(&t, "sdk", (8, 160), &pool("tank", 888, 0, "sdk1"));
    pool_disk(&t, "sdl", (8, 176), &pool("tank", 999, 1, "sdl1"));
    let w = zfs_warning(&run(&t, true, imported("tank", 888, "sdk1")));
    assert!(
        w.starts_with("ZFS: an exported ZFS pool tank (GUID 999, on sdl1) has the imported tank's name but isn't it"),
        "{w}"
    );

    let t = machine("not-in-backup-idle-error", "", "");
    tank(&t);
    mounted(
        &t,
        "24 22 0:41 / /tank rw,relatime shared:3 - zfs tank rw,xattr,noacl",
    );
    let w = zfs_warnings(&run(&t, true, FakeRunner::default()));
    assert!(
        w.len() == 2
            && w[0].starts_with("ZFS file systems are mounted, but ")
            && w[1].starts_with(
                "ZFS: the labels on sdk1 have the pool tank in use, but `zpool list` failed, "
            )
            && !w[1].contains("import it"),
        "{w:?}"
    );
    // Not where they only say that there is none: it isn't imported.
    let none = FakeRunner::default().with("zpool list -H -o name", "");
    let t = machine("not-in-backup-idle-none", "", "");
    tank(&t);
    let w = zfs_warning(&run(&t, true, none));
    assert!(w.starts_with(idle(0)), "{w}");
}

/// A machine on ZFS with a second pool that isn't imported: only that one is
/// said.
#[test]
fn an_idle_pool_beside_an_imported_one_is_said() {
    let (t, r) = super::zfs_root_tree();
    pool_disk(&t, "vdk", (254, 160), &pool("tank", 888, 1, "vdk1"));
    let stands = "as it stands (--pools rpool leaves all of vdk out of the restore instead)";
    assert_eq!(
        zfs_warning(&run(&t, true, r)),
        format!("{}{IMPORT}; {WITHOUT_SDK}", idle(1))
            .replace("sdk", "vdk")
            .replace("as it stands", stands)
    );
}

const BSD_UFS: &str = "516e7cb6-6ecf-11d6-8ff8-00022d09712b";
const BSD_ZFS: &str = "516e7cba-6ecf-11d6-8ff8-00022d09712b";

/// A GPT disk of 8 MiB with these partitions, 3 MiB each: the type, and
/// what is on it.
fn bsd_gpt(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut img = vec![0u8; 8 * MIB];
    let ids = [
        "bc000000-0000-4000-8000-000000000002",
        "bc000000-0000-4000-8000-000000000003",
    ];
    let at = |i: usize| 2048 + 6144 * i as u64;
    let spec = parts
        .iter()
        .enumerate()
        .map(|(i, (ty, _))| (*ty, ids[i], at(i), at(i) + 6143, 0, "p"))
        .collect();
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "bc000000-0000-4000-8000-000000000001",
            parts: spec,
        },
    );
    for (i, (_, on)) in parts.iter().enumerate() {
        put(&mut img, usize::try_from(at(i)).unwrap(), on);
    }
    img
}

/// `bko-holt dump` of a `FreeBSD` with a UFS / on ada0p1 and these two
/// disks: its commands answered by R too, without the disks OUT.
fn freebsd_dump(t: &Tree, r: FakeRunner, out: &[&str]) -> Value {
    use crate::other::{Family, freebsd};
    let disk = |n: &str| {
        format!("{n}\n\t512         \t# sectorsize\n\t8388608     \t# mediasize in bytes (8.0M)\n")
    };
    let mounts = r.answers.get("mount -p").cloned().unwrap_or_default();
    let swaps = r.answers.get("swapctl -l").cloned().unwrap_or_default();
    let r = r
        .with("swapctl -l", &swaps)
        .with("uname -s", "FreeBSD\n")
        .with("uname -r", "15.0-RELEASE\n")
        .with("sysctl -n kern.disks", "ada1 ada0")
        .with("sysctl -n kern.hostname", "fbsd\n")
        .with("sysctl -n machdep.bootmethod", "BIOS")
        .with("sysctl -n kern.geom.conftxt", "")
        .with("diskinfo -v ada0", &disk("ada0"))
        .with("diskinfo -v ada1", &disk("ada1"))
        .with(
            "mount -p",
            &format!("/dev/ada0p1\t/\tufs\trw\t1 1\n{mounts}"),
        );
    let sys = Sys::new(t.root(), Box::new(r), true);
    let out: Vec<String> = out.iter().map(ToString::to_string).collect();
    let (kept, _) = freebsd::choose_disks(&sys, &[], &out).unwrap();
    let os = crate::other::os_release(&sys);
    freebsd::report_only(
        &sys,
        Family::FreeBsd,
        os.as_ref(),
        "2026-11-04T00:00:00Z",
        &kept,
    )
}

/// The two disks of that machine.
fn freebsd_disks(ada0: &[(&str, &[u8])], ada1: &[(&str, &[u8])]) -> Tree {
    let t = Tree::new("not-in-backup-idle-freebsd");
    t.file("/dev/ada0", bsd_gpt(ada0))
        .file("/dev/ada1", bsd_gpt(ada1))
        .file("/etc/fstab", "/dev/ada0p1\t/\tufs\trw\t1\t1\n");
    t
}

/// `FreeBSD`'s dump says it too, as load refuses that: it offers
/// --exclude-disk where the dump would take it.
#[test]
fn an_idle_pool_is_said_on_freebsd() {
    let root = ufs::sample::image("root");
    let vdev = |state: u64| zfs::pack::vdev(3 * MIB, &pool("tank", 888, state, "ada1p1"));
    let said = |on: &str| idle(1).replace("sdk1 of disk sdk", on);
    let on_ada1 = "ada1p1 of disk ada1";
    // On its own disk.
    let t = freebsd_disks(&[(BSD_UFS, &root)], &[(BSD_ZFS, &vdev(1))]);
    let v = freebsd_dump(&t, FakeRunner::default(), &[]);
    let w = zfs_warning(&v);
    assert_eq!(
        w,
        format!("{}{IMPORT}; {WITHOUT_SDK}", said(on_ada1)).replace("sdk", "ada1")
    );
    assert_eq!(refused_pools(&planned(&v)), ["tank"]);
    let v = freebsd_dump(&t, FakeRunner::default(), &offered(&w));
    assert_eq!(zfs_warnings(&v), Vec::<String>::new());
    assert_eq!(refused_pools(&planned(&v)), Vec::<String>::new());
    // On the system's.
    let t = freebsd_disks(&[(BSD_UFS, &root), (BSD_ZFS, &vdev(1))], &[]);
    let w = zfs_warning(&freebsd_dump(&t, FakeRunner::default(), &[]));
    assert_eq!(
        w,
        format!(
            "{}{IMPORT}; {} (ada0 can't be left out: / is mounted from ada0p1)",
            said("ada0p2 of disk ada0"),
            cleared("/dev/ada0p2")
        )
    );
    // Another system's by the labels, but not with this one's hostid.
    let mut cfg = pool("tank", 888, 0, "ada1p1");
    set_in(&mut cfg, &["hostname"], Value::from("fbsd"));
    let t = freebsd_disks(
        &[(BSD_UFS, &root)],
        &[(BSD_ZFS, &zfs::pack::vdev(3 * MIB, &cfg))],
    );
    for (id, first) in [
        ("2216001353\n", "if it holds data, "),
        (
            "7\n",
            "if another system, such as a virtual machine, still uses it (its labels have another hostid), ",
        ),
    ] {
        let r = FakeRunner::default().with("sysctl -n kern.hostid", id);
        let w = zfs_warning(&freebsd_dump(&t, r, &[]));
        let ways = idle(0).replace("sdk1 of disk sdk", on_ada1) + first;
        assert!(w.starts_with(&ways), "{id}: {w}");
    }
    // Beside an imported pool: on that disk alone it goes with it; not so
    // with a device on another disk too.
    let media = zfs::pack::vdev(3 * MIB, &pool("media", 555, 0, "ada1p2"));
    for both in [false, true] {
        let mut ada0: Vec<(&str, &[u8])> = vec![(BSD_UFS, &root)];
        if both {
            ada0.push((BSD_ZFS, &media));
        }
        let t = freebsd_disks(&ada0, &[(BSD_ZFS, &vdev(1)), (BSD_ZFS, &media)]);
        let r = || imported("media", 555, "ada1p2");
        let w = zfs_warning(&freebsd_dump(&t, r(), &[]));
        let ways = if both {
            assert!(offered(&w).is_empty(), "{w}");
            format!(
                "{} (ada1 can't be left out: ada1p2 is a device of the imported pool media)",
                cleared("/dev/ada1p1")
            )
        } else {
            let v = freebsd_dump(&t, r(), &["ada1"]);
            assert_eq!(zfs_warnings(&v), Vec::<String>::new());
            let kept = v.arr_at(&["storage", "zfs", "tools", "imported_pools"]);
            assert_eq!(kept, &[] as &[Value]);
            WITHOUT_SDK.replace("sdk", "ada1")
        };
        assert_eq!(w, format!("{}{IMPORT}; {ways}", said(on_ada1)));
    }
}

/// In a GELI provider, X.eli, it is the same: the pool's device by that
/// name, on X's disk; and what was made in the provider since.
#[test]
fn a_pool_in_geli_is_said_by_its_providers_name() {
    let root = ufs::sample::image("root");
    let mut part = vec![0u8; 3 * MIB];
    let size = 3 * MIB as u64 - 512;
    let last = part.len() - 512;
    let meta =
        crate::probe::geli::sample::sector(7, 0x200, 22, 256, 0, size, 4096, 1, 3_031_038, 0);
    part[last..][..meta.len().min(512)].copy_from_slice(&meta[..meta.len().min(512)]);
    let said = |on: &[u8], mounts: &str, swaps: &str| {
        let t = freebsd_disks(&[(BSD_UFS, &root)], &[(BSD_ZFS, &part)]);
        t.file("/dev/ada1p1.eli", on);
        let r = FakeRunner::default()
            .with("geli list", "Geom name: ada1p1.eli\nState: ACTIVE\nEncryptionAlgorithm: AES-XTS\nKeyLength: 256\nFlags: AUTORESIZE\nProviders:\n1. Name: ada1p1.eli\nConsumers:\n1. Name: ada1p1\n")
            .with("diskinfo /dev/ada1p1.eli", "/dev/ada1p1.eli\t4096\t2097152\t512\n")
            .with("mount -p", mounts)
            .with("swapctl -l", swaps);
        zfs_warning(&freebsd_dump(&t, r, &[]))
    };
    let vdev = zfs::pack::vdev(2 * MIB, &pool("tank", 888, 1, "ada1p1.eli"));
    let w = said(&vdev, "", "");
    assert_eq!(
        w,
        format!("{}{IMPORT}; {WITHOUT_SDK}", idle(1))
            .replace("sdk1", "ada1p1.eli")
            .replace("sdk", "ada1")
    );
    // Beside a pool that is imported, and in GELI too: without the disk the
    // dump would have that pool still, and load would refuse it.
    let idle_one = zfs::pack::vdev(3 * MIB, &pool("tank", 888, 1, "ada1p1"));
    let t = freebsd_disks(&[(BSD_UFS, &root)], &[(BSD_ZFS, &idle_one), (BSD_ZFS, &part)]);
    t.file("/dev/ada1p2.eli", zfs::pack::vdev(2 * MIB, &pool("media", 555, 0, "ada1p2.eli")));
    let r = imported("media", 555, "ada1p2.eli")
        .with("geli list", "Geom name: ada1p2.eli\nState: ACTIVE\nEncryptionAlgorithm: AES-XTS\nKeyLength: 256\nFlags: AUTORESIZE\nProviders:\n1. Name: ada1p2.eli\nConsumers:\n1. Name: ada1p2\n")
        .with("diskinfo /dev/ada1p2.eli", "/dev/ada1p2.eli\t4096\t2097152\t512\n");
    let w = zfs_warning(&freebsd_dump(&t, r, &[]));
    assert!(
        offered(&w).is_empty()
            && w.ends_with(" (ada1 can't be left out: ada1p2.eli is a device of the imported pool media)"),
        "{w}"
    );
    // A UFS made in it since, and swap.
    let mut fs = vdev.clone();
    let sb = 65536..65536 + 1376;
    fs[sb.clone()].copy_from_slice(&ufs::sample::image("srv")[sb]);
    let w = said(&fs, "/dev/ada1p1.eli\t/srv\tufs\trw\t2 2\n", "");
    assert!(
        w.starts_with("ZFS: ada1p1.eli is in use (ufs mounted at /srv), but still has the labels of an older ZFS pool, tank (GUID 888), ")
            && w.ends_with("; or dump again without that disk (--exclude-disk ada1), which leaves out everything on it"),
        "{w}"
    );
    let swap = "Device:       1024-blocks      Used:\n/dev/ada1p1.eli     2048 0\n";
    let w = said(&vdev, "", swap);
    assert!(
        w.starts_with("ZFS: ada1p1.eli is in use (active swap), but still has ")
            && offered(&w).is_empty(),
        "{w}"
    );
}

/// And so do the dumps of `NetBSD`, `OpenBSD` and illumos, which have no
/// --exclude-disk; `NetBSD`'s zfs has no encryption, and `OpenBSD` has no
/// ZFS at all to import it with.
#[test]
fn an_idle_pool_is_said_on_netbsd_openbsd_and_illumos() {
    use crate::other::{self, Family};
    let vdev = zfs::pack::vdev(3 * MIB, &pool("tank", 888, 1, "c5t0d0s0"));
    let second = bsd_gpt(&[(BSD_ZFS, &vdev)]);
    // The system's own disk, with / in its disklabel's "a".
    let first = |ty: u8| {
        let mut img = vec![0u8; 8 * MIB];
        mbr_entry(&mut img[..512], 3, 0x80, ty, 2048, 14336);
        put(&mut img, 2048, &ufs::sample::image("root"));
        img
    };
    let size = "bytes/sector: 512\ntotal sectors: 16384\n\n16 partitions:\n";
    let label = format!("{size} a: 14336 2048 4.2BSD\n");
    let said = |t: &Tree, r: FakeRunner, fam: Family| {
        let sys = Sys::new(t.root(), Box::new(r), true);
        let v = other::dump(&sys, fam, "2026-11-04T00:00:00Z", &[]).unwrap();
        assert_eq!(refused_pools(&planned(&v)), ["tank"], "{fam:?}");
        (zfs_warning(&v), v)
    };
    let on = |dev: &str, disk: &str| {
        idle(1).replace("sdk1 of disk sdk", &format!("{dev} of disk {disk}"))
    };

    let t = Tree::new("not-in-backup-idle-netbsd");
    t.file("/dev/rld0d", first(0xa9))
        .file("/dev/rld1d", &second)
        .file("/etc/fstab", "/dev/ld0a / ffs rw 1 1\n");
    let r = FakeRunner::default()
        .with("uname -s", "NetBSD\n")
        .with("uname -r", "11.0\n")
        .with("hostname", "nb\n")
        .with("sysctl -n machdep.bootmethod", "BIOS\n")
        .with("sysctl -n hw.disknames", "ld0 ld1 dk0")
        .with("disklabel ld0", &label)
        .with("disklabel ld1", size)
        .with(
            "dkctl ld1 listwedges",
            "/dev/rld1: 1 wedge:\ndk0: p, 6144 blocks at 2048, type: zfs\n",
        )
        .with("mount", "/dev/ld0a on / type ffs (local)\n");
    let (w, _) = said(&t, r, Family::NetBsd);
    assert_eq!(
        w,
        format!(
            "{}{}; {}",
            on("dk0", "ld1"),
            IMPORT.replace(",keystatus", ""),
            cleared("dk0")
        )
    );

    let t = Tree::new("not-in-backup-idle-openbsd");
    t.file("/dev/rsd0c", first(0xa6))
        .file("/dev/rsd1c", &second)
        .file("/etc/fstab", "1111111111111111.a / ffs rw 1 1\n");
    let r = FakeRunner::default()
        .with("uname -s", "OpenBSD\n")
        .with("uname -r", "8.0\n")
        .with("hostname", "ob\n")
        .with("dmesg", "OpenBSD 8.0 (GENERIC)\nbios0 at mainbus0\n")
        .with("sysctl -n hw.disknames", "sd0:1111111111111111,sd1:")
        .with(
            "disklabel sd0",
            &label.replace("total", "duid: 1111111111111111\ntotal"),
        )
        .with("disklabel sd1", size)
        .with("mount", "/dev/sd0a on / type ffs (local)\n");
    let (w, _) = said(&t, r, Family::OpenBsd);
    assert_eq!(
        w,
        format!(
            "{}this system has no ZFS: if it holds data, save that on one that has; if it isn't wanted, clear its labels there (`zpool labelclear -f DEVICE`), and dump again",
            on("sd1gpt1", "sd1")
        )
    );

    let (t, r) = super::openindiana::openindiana(true);
    t.file("/dev/rdsk/c5t0d0p0", &second);
    let disks = r.answers["diskinfo -Hp"].clone()
        + &format!("-\tc5t0d0\tVirtio\tBlock Device\t{}\tno\tno\n", 8 * MIB);
    let r = r.with("diskinfo -Hp", &disks);
    let (w, v) = said(&t, r, Family::Illumos);
    let stands = "as it stands (--pools rpool leaves all of c5t0d0 out of the restore instead)";
    assert_eq!(
        w,
        format!(
            "{}{IMPORT}; {}",
            on("c5t0d0s0", "c5t0d0"),
            cleared("c5t0d0s0")
        )
        .replace("as it stands", stands)
    );
    let layout = Layout::from_json(v).unwrap();
    let only = layout.only_pools(&["rpool".to_string()]);
    assert_eq!(only.problems, Vec::<String>::new());
    assert_eq!(
        refused_pools(&planned(&only.layout.v)),
        Vec::<String>::new()
    );
}

/// No recorded machine has a pool that load refuses its dump for, and none
/// gets the warning.
#[test]
fn no_recorded_machine_has_an_idle_pool() {
    let t = Tree::new("not-in-backup-idle-recorded");
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let mut n = 0;
    for name in recorded() {
        let v = super::corpus_dump(&name);
        crate::report::idle_pool_warnings(&sys, None, &v);
        assert!(sys.warnings().is_empty(), "{name}: {:?}", sys.warnings());
        n += v.arr_at(&["storage", "zfs", "pools_from_labels"]).len();
    }
    assert!(n > 20, "{n}");
}

/// The recorded layouts' names (tests/corpus).
fn recorded() -> Vec<String> {
    let dir = format!("{}/tests/corpus", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| std::path::Path::new(&format!("{dir}/{n}/src.json")).is_file())
        .collect();
    names.sort();
    names
}

// ---- a filesystem that another mount hid (covered.rs, load/covered.rs) ----

/// Debian on sda; sdk1 with the ext4 "old" (`uuid(0x33)`) and sdl1 with
/// "new" (`uuid(0x44)`).
fn two_disks() -> Tree {
    let t = machine("not-in-backup-hidden", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "old")));
    data_disk(&t, "sdl", (8, 176), &mbr_disk(&ext4(0x44, "new")));
    t
}

/// The dump of T (`two_disks`) with these lines more in fstab and in the
/// mount table (/ is mount 22), without the disks OUT.
fn hidden_dump(t: &Tree, fstab: &str, mounts: &str, out: &[&str]) -> Value {
    let root = uuid(0x11);
    t.file(
        "/etc/fstab",
        format!("UUID={root} / ext4 errors=remount-ro 0 1\n{fstab}"),
    )
    .file(
        "/proc/self/mountinfo",
        format!("22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n{mounts}"),
    );
    dump(t, FakeRunner::default(), out)
}

/// sdk1 mounted at /srv, and sdl1 over it.
const OLD: &str = "23 22 8:161 / /srv rw,relatime shared:2 - ext4 /dev/sdk1 rw\n";
const NEW: &str = "24 23 8:177 / /srv rw,relatime shared:3 - ext4 /dev/sdl1 rw\n";
/// sdk1 mounted at /srv/data, and sdl1 over /srv.
const BELOW: &str = "23 22 8:161 / /srv/data rw,relatime shared:2 - ext4 /dev/sdk1 rw\n24 22 8:177 / /srv rw,relatime shared:3 - ext4 /dev/sdl1 rw\n";

/// fstab's line that mounts the ext4 with `uuid(ID)` at AT.
fn fstab_line(id: u8, at: &str) -> String {
    format!("UUID={} {at} ext4 defaults 0 2\n", uuid(id))
}

/// Dump V's warnings of hidden filesystems.
fn hidden_warnings(v: &Value) -> Vec<String> {
    let mut w = warning_texts(v);
    w.retain(|w| w.contains(" hidden there by "));
    w
}

/// The mounts that dump V has as hidden and in no backup, or not all of
/// them, each with what it records of the one that hides it.
fn covers(v: &Value) -> Vec<(String, String)> {
    let of = |m: &Value| {
        let at = m.get_str("target")?.to_string();
        let by = m.get("covered_by").filter(|c| !c.is_null())?;
        (by.get_str("seen") != Some("all")).then(|| (at, by.compact()))
    };
    let mounts = v.arr_at(&["storage", "mounts"]);
    mounts.iter().filter_map(of).collect()
}

/// The backup sources of V: what each is of, and where the backup reads it.
fn sources(v: &Value) -> Vec<(String, &str)> {
    let all = v.arr_at(&["storage", "backup_sources"]).iter();
    all.map(|s| {
        let device = s.get_str("device").or(s.get_str("source"));
        (device.unwrap().to_string(), s.get_str("from").unwrap())
    })
    .collect()
}

/// V with its hidden mounts among the backup sources, as dumps had them until
/// 2026-12-24.
fn claimed(v: &Value) -> Value {
    let mut v = v.clone();
    crate::covered::put_back(&mut v);
    if let Some(Value::Arr(sources)) = v.at_mut(&["storage", "backup_sources"]) {
        for s in sources {
            if let Value::Obj(o) = s {
                o.retain(|(k, _)| k != crate::covered::INSTEAD);
            }
        }
    }
    v
}

/// V as a bko-holt wrote it that didn't record what hides a mount.
fn unrecorded(v: &Value) -> Value {
    let mut v = claimed(v);
    if let Some(Value::Obj(storage)) = v.at_mut(&["storage"]) {
        storage.retain(|(k, _)| k != crate::covered::RECORDED && k != crate::covered::ONLY_SEEN_AT);
    }
    if let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) {
        for m in mounts {
            if let Value::Obj(o) = m {
                o.retain(|(k, _)| k != "covered_by");
            }
        }
    }
    v
}

/// What load adds to a text that goes by the order of such a dump's mounts.
const AS_SHOWN: &str = " (as far as this older dump shows)";

/// TEXT, of what hid a mount or was hidden, as load has it from such a dump.
fn as_older(text: &str) -> String {
    let made = "when the dump was made";
    text.replacen(made, &format!("{made}{AS_SHOWN}"), 1)
}

/// V without a word on what is hidden in it, or on what hides it: load's
/// plan, with none of its notes on that.
fn unmentioned(v: &Value) -> Value {
    let mut v = claimed(v);
    if let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) {
        let told = mounts.iter_mut().filter(|m| m.get("covered_by").is_some());
        told.for_each(|m| m.put("covered_by", Value::Null));
    }
    v
}

/// What the mount stage of a plan mounts, in its order: the device and the
/// place, or the dataset.
fn places(b: &Built) -> Vec<String> {
    let of = |c: &Cmd| {
        let argv: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        match argv[..] {
            ["mount", .., dev, at] => Some(format!(
                "{} {}",
                dev.trim_start_matches("/dev/"),
                at.strip_prefix("/mnt/bko-target")?
            )),
            ["zfs", "mount", ds] => Some(ds.to_string()),
            _ => None,
        }
    };
    b.stage(Stage::Mount).iter().filter_map(of).collect()
}

/// The notes of `not_restored` on a hidden filesystem, and on one whose
/// files go onto another, as that which hid it.  (One mounted nowhere has its
/// own, load/unbacked.rs.)
fn hidden_notes(b: &Built) -> Vec<Note> {
    let mut n = not_restored(b);
    n.retain(|n| matches!(n.str_field("what"), Some("covered" | "covering")));
    n
}

/// What they are of (`covered`, `covering`), and the device of each.
fn whats(n: &[Note]) -> Vec<(&str, &str)> {
    n.iter()
        .map(|n| {
            (
                n.str_field("what").unwrap_or_default(),
                n.str_field("device").unwrap_or_default(),
            )
        })
        .collect()
}

/// The filesystems (of dump V, one of `two_disks`) that the backup was read
/// from, but that plan B has on top at none of the places where it was: their
/// files don't go back on them.
fn displaced(v: &Value, b: &Built) -> Vec<String> {
    let layout = Layout::from_json(v.clone()).unwrap();
    // (`planned` gives sdq, sdr... to the disks, in their order.)
    let used = layout.disks.iter().filter(|d| d.used);
    let to: Vec<(String, String)> = used
        .zip('q'..='z')
        .map(|(d, to)| (format!("{}1", d.name), format!("sd{to}1 ")))
        .collect();
    let places = places(b);
    let on_top = |at: &str| {
        let here = |p: &&String| p.split_once(' ').is_some_and(|(_, x)| x == at);
        places.iter().rfind(here)
    };
    let sources = v.arr_at(&["storage", "backup_sources"]);
    let at = |dev: &str| -> Vec<&str> {
        let its = sources.iter().filter(|s| s.get_str("device") == Some(dev));
        its.filter_map(|s| s.get_str("path")).collect()
    };
    let gone = |(dev, to): &&(String, String)| {
        let at = at(dev);
        let back = |at: &&str| *at == "/" || on_top(at).is_some_and(|p| p.starts_with(to));
        !at.is_empty() && !at.iter().any(back)
    };
    to.iter().filter(gone).map(|(dev, _)| dev.clone()).collect()
}

/// Whether two plans are the same: their problems and their commands.
fn same_plan(a: &Built, b: &Built) -> bool {
    a.problems == b.problems && commands(a) == commands(b)
}

/// What to do about a hidden filesystem: HOW to have it in the next backup,
/// as the dump says it (or that there is no simple way), and as load does.
fn ways(how: &str) -> [String; 2] {
    if how.is_empty() {
        let other = "; if it holds data, back it up another way";
        return [
            other.to_string(),
            format!("{other} before restoring onto that disk"),
        ];
    }
    let how = format!("; if it holds data, {how}, then dump and back up again");
    [
        format!("{how}, or back it up another way"),
        format!("{how} (or back it up another way) before restoring onto that disk"),
    ]
}
const UNMOUNT: &str = "unmount what hides it";
const ELSEWHERE: &str = "mount it elsewhere";
const EITHER: &str = "unmount what hides it or mount it elsewhere";
const ONE: &str = "mount one of the two elsewhere instead";
const OTHER: &str = "mount what hides it elsewhere instead";
const TOO: &str = "mount it elsewhere too";
const AGAIN: &str =
    "mount it at /boot/data again, over what hides it (which hides what is in that directory now)";

/// The dump names each filesystem that another mount hides, with where it is
/// mounted, what hides it and what to do, and records that for load; one
/// warning for each, whatever hides it: a disk, at its place or above it, a
/// memory filesystem, a share, an automount, one directory of a filesystem,
/// or a disk that is left out of the dump.
#[test]
fn a_hidden_filesystem_is_said_by_the_dump() {
    let t = two_disks();
    let says = |v: &Value, at: &str, by: &str, how: &str, what: &str, record: &str| {
        let [ways, _] = ways(how);
        assert_eq!(
            hidden_warnings(v),
            [format!(
                "sdk1 holds ext4 \"old\" that is mounted at {at} but hidden there by {by}: no backup of files has {what}, and a restore won't bring it back{ways}"
            )]
        );
        let record = format!("{{\"target\":\"/srv\",{record}}}");
        assert_eq!(covers(v), [(at.to_string(), record)]);
    };
    for (over, by, how, record) in [
        (
            "8:177 / /srv rw - ext4 /dev/sdl1 rw",
            "/dev/sdl1 (ext4 \"new\")",
            ONE,
            r#""source":"/dev/sdl1","fstype":"ext4","device":"sdl1","root":"/""#,
        ),
        (
            "8:1 /data /srv rw - ext4 /dev/sda1 rw",
            "/dev/sda1 (ext4, only its directory /data)",
            EITHER,
            r#""source":"/dev/sda1","fstype":"ext4","device":"sda1","root":"/data""#,
        ),
        (
            "0:55 / /srv rw - tmpfs tmpfs rw",
            "a tmpfs",
            EITHER,
            r#""source":"tmpfs","fstype":"tmpfs","device":null,"root":"/""#,
        ),
        (
            "0:56 / /srv rw - nfs4 nas:/export/srv rw",
            "nas:/export/srv (nfs4)",
            EITHER,
            r#""source":"nas:/export/srv","fstype":"nfs4","device":null,"root":"/""#,
        ),
        (
            "0:57 / /srv rw - autofs systemd-1 rw,fd=52,direct",
            "systemd-1 (autofs)",
            EITHER,
            r#""source":"systemd-1","fstype":"autofs","device":null,"root":"/""#,
        ),
        // (One of whose layers sdk1 is none.)
        (
            "0:58 / /srv rw - overlay overlay rw,lowerdir=/a,upperdir=/b,workdir=/w",
            "an overlay",
            EITHER,
            r#""source":"overlay","fstype":"overlay","device":null,"root":"/""#,
        ),
    ] {
        let v = hidden_dump(&t, "", &format!("{OLD}24 23 {over}\n"), &[]);
        let by = format!("{by}, which is mounted over it");
        says(&v, "/srv", &by, how, "what is on it", record);
    }
    let new = r#""source":"/dev/sdl1","fstype":"ext4","device":"sdl1","root":"/""#;
    let v = hidden_dump(&t, "", BELOW, &[]);
    let by = "/dev/sdl1 (ext4 \"new\"), which is mounted over /srv";
    says(&v, "/srv/data", by, ONE, "what is on it", new);
    // The disk on top left out: it is known by its source.
    let v = hidden_dump(&t, "", &format!("{OLD}{NEW}"), &["sdl"]);
    let by = "/dev/sdl1 (ext4), which is mounted over it";
    let by_source = new.replace("\"sdl1\"", "null");
    says(&v, "/srv", by, EITHER, "what is on it", &by_source);
    // Only a directory of its own on top: the backup has that much.
    let v = hidden_dump(
        &t,
        "",
        &format!("{OLD}24 23 8:161 /sub /srv rw - ext4 /dev/sdk1 rw\n"),
        &[],
    );
    let by = "/dev/sdk1 (ext4 \"old\", only its directory /sub), which is mounted over it";
    let own = r#""source":"/dev/sdk1","fstype":"ext4","device":"sdk1","root":"/sub","seen":"part""#;
    says(&v, "/srv", by, EITHER, "the rest of what is on it", own);
    // Two places of one filesystem, each hidden: one warning.
    let v = hidden_dump(
        &t,
        "",
        &format!(
            "{OLD}{NEW}25 22 8:161 /pub /pub rw - ext4 /dev/sdk1 rw\n26 25 0:55 / /pub rw - tmpfs tmpfs rw\n"
        ),
        &[],
    );
    let w = hidden_warnings(&v);
    assert!(
        w.len() == 1
            && w[0].contains("mounted at /pub (only its directory /pub) but hidden there by a tmpfs, which is mounted over it")
            && w[0].contains("mounted at /srv but hidden there by /dev/sdl1 (ext4 \"new\"), which is mounted over it"),
        "{w:?}"
    );
    assert_eq!(covers(&v).len(), 2);
}

/// load's note of sdk1, hidden at AT by BY, that comes back empty; HOW, as
/// `ways` has it.
fn comes_empty(at: &str, by: &str, how: &str) -> String {
    let [_, ways] = ways(how);
    format!(
        "sdk1: WARNING: its ext4 \"old\" is made anew, EMPTY: it was mounted at {at}, with {by}, when the dump was made, so no backup of files has what was on it, and whatever the target holds there is erased{ways}"
    )
}

/// The same of sdk1 where the restore mounts it at AT, and what the backup
/// has there goes onto it.
fn gets_files(at: &str, by: &str, how: &str) -> String {
    let [_, ways] = ways(how);
    format!(
        "sdk1: WARNING: its ext4 \"old\" is made anew without the files it had: it was mounted at {at}, with {by}, when the dump was made, so no backup of files has those, and whatever the target holds there is erased; the restore mounts it at {at}, and what the backup has under {at}, the files that were seen in its place, goes onto it{ways}"
    )
}

/// load's note of sdl1, which was OVER something at /srv, where the restore
/// mounts sdk1, or as BUT has it.
fn goes_onto(over: &str, but: &str) -> String {
    format!(
        "sdl1: WARNING: its ext4 \"new\" is made anew, EMPTY, and whatever the target holds there is erased: it was mounted {over}at /srv when the dump was made, so the backup has its files under /srv, but the restore mounts {but}; to have them on it again, mount it elsewhere instead, then dump and back up again before restoring onto that disk, or copy them onto it afterwards"
    )
}
const OVER_OLD: &str = "over the ext4 \"old\" on sdk1 ";
const ONTO_OLD: &str = "sdk1 there (fstab's line for /srv), and they go onto that";

/// load mounts by fstab, not by what was on top.  Of two filesystems at one
/// place, the one the restore mounts there gets the files that were seen,
/// and the other comes back empty: the hidden one, or the one that hid it.
/// The notes say which, and the mount stage bears them out.
#[test]
fn of_two_at_one_place_load_says_which_comes_back_empty() {
    let t = two_disks();
    let (old, new) = (fstab_line(0x33, "/srv"), fstab_line(0x44, "/srv"));
    let by = "/dev/sdl1 (ext4 \"new\") mounted over it";
    // fstab; what the mount stage has at /srv, the last on top; what to do.
    for (fstab, at, how) in [
        (String::new(), vec!["sds1 /srv"], ONE),
        (new.clone(), vec!["sds1 /srv"], ELSEWHERE),
        (old.clone(), vec!["sdr1 /srv"], OTHER),
        (
            format!("{old}{new}"),
            vec!["sdr1 /srv", "sds1 /srv"],
            ELSEWHERE,
        ),
        (format!("{new}{old}"), vec!["sds1 /srv", "sdr1 /srv"], OTHER),
    ] {
        let v = hidden_dump(&t, &fstab, &format!("{OLD}{NEW}"), &[]);
        let b = planned(&v);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(places(&b)[1..], at, "{fstab}");
        let gets = at.last() == Some(&"sdr1 /srv");
        let line = |of: &str| fstab.contains(of).then_some("/srv");
        let mut says = vec![(
            if gets {
                gets_files("/srv", by, how)
            } else {
                comes_empty("/srv", by, how)
            },
            "sdk1",
            "covered",
            line(&old),
        )];
        if gets {
            says.push((
                goes_onto(OVER_OLD, ONTO_OLD),
                "sdl1",
                "covering",
                line(&new),
            ));
        }
        let notes = hidden_notes(&b);
        let notes: Vec<_> = notes
            .iter()
            .map(|n| {
                (
                    n.text.clone(),
                    n.str_field("device").unwrap(),
                    n.str_field("what").unwrap(),
                    n.str_field("mount"),
                )
            })
            .collect();
        assert_eq!(notes, says, "{fstab}");
        // Nor is the hidden one said to get its own files back.
        assert!(
            !b.notes
                .iter()
                .any(|n| n.contains("sdk1") && n.contains("its files go back on it")),
            "{:?}",
            b.notes
        );
    }
}

/// One hidden below a covered directory is mounted there again, on the
/// other's directory, whether fstab names it or the mount stage follows the
/// running mounts, and gets what that one had there; nothing of the other
/// is lost.  The note of a mount without a line (load/unlisted.rs) doesn't
/// say that its own files go back on it.
#[test]
fn one_hidden_below_a_covered_directory_gets_the_others_files() {
    let t = two_disks();
    let (data, srv) = (fstab_line(0x33, "/srv/data"), fstab_line(0x44, "/srv"));
    for (fstab, how) in [
        ("", ONE),
        (data.as_str(), OTHER),
        (srv.as_str(), ELSEWHERE),
        (&format!("{srv}{data}"), TOO),
    ] {
        let v = hidden_dump(&t, fstab, BELOW, &[]);
        let b = planned(&v);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(places(&b)[1..], ["sds1 /srv", "sdr1 /srv/data"], "{fstab}");
        let by = "/dev/sdl1 (ext4 \"new\") mounted over /srv";
        let notes = hidden_notes(&b);
        assert_eq!(notes.len(), 1, "{fstab}: {notes:?}");
        assert_eq!(notes[0].text, gets_files("/srv/data", by, how), "{fstab}");
        let unlisted = "the ext4 on sdk1 was mounted at /srv/data when backed up, though fstab has no line for it: mounted there for the restore, so what the backup has under /srv/data goes onto it: the files that were seen there, with /dev/sdl1 (ext4 \"new\") mounted over /srv, and not its own, which aren't in the backup; the restored fstab doesn't list it, as the source's didn't";
        assert_eq!(
            b.notes.iter().any(|n| n == unlisted),
            !fstab.contains(&data),
            "{fstab}: {:?}",
            b.notes
        );
    }
}

/// What else hides a data disk, and what load says of that: a memory
/// filesystem or an automount isn't in the backup's tree, so the hidden one
/// is mounted there and gets what the backup read in its place, and so it
/// does under a directory of / or of its own bound there; a share is in the
/// tree, and fstab's line decides; a disk that was left out of the dump
/// leaves nothing of the place in the backup.
#[test]
fn what_hides_a_data_disk_decides_what_goes_onto_it() {
    let t = two_disks();
    let line = fstab_line(0x33, "/srv");
    let tmpfs = "24 23 0:55 / /srv rw - tmpfs tmpfs rw\n";
    let autofs = "24 23 0:57 / /srv rw - autofs systemd-1 rw,fd=52,direct\n";
    let share = "24 23 0:56 / /srv rw - nfs4 nas:/export/srv rw\n";
    let root = "24 23 8:1 /data /srv rw - ext4 /dev/sda1 rw\n";
    let own = "24 23 8:161 /sub /srv rw - ext4 /dev/sdk1 rw\n";
    let over = |by: &str| format!("{by} mounted over it");
    let gets = |by: &str, how: &str| gets_files("/srv", &over(by), how);
    let empty = |by: &str, how: &str| comes_empty("/srv", &over(by), how);
    let of_root = |how: &str| gets("/dev/sda1 (ext4, only its directory /data)", how);
    let of_its = |how: &str| {
        gets("/dev/sdk1 (ext4 \"old\", only its directory /sub)", how)
            .replace("without the files", "with only part of the files")
            .replace("has those", "has the rest of what was on it")
    };
    for (fstab, on, out, says) in [
        ("", tmpfs, vec![], gets("a tmpfs", EITHER)),
        (&line, tmpfs, vec![], gets("a tmpfs", UNMOUNT)),
        (&line, autofs, vec![], gets("systemd-1 (autofs)", UNMOUNT)),
        ("", share, vec![], empty("nas:/export/srv (nfs4)", EITHER)),
        (
            &line,
            share,
            vec![],
            gets("nas:/export/srv (nfs4)", UNMOUNT),
        ),
        (&line, NEW, vec!["sdl"], empty("/dev/sdl1 (ext4)", UNMOUNT)),
        ("", NEW, vec!["sdl"], empty("/dev/sdl1 (ext4)", EITHER)),
        ("", root, vec![], of_root(EITHER)),
        (&line, root, vec![], of_root(UNMOUNT)),
        ("", own, vec![], of_its(EITHER)),
        (&line, own, vec![], of_its(UNMOUNT)),
    ] {
        let v = hidden_dump(&t, fstab, &format!("{OLD}{on}"), &out);
        let b = planned(&v);
        assert!(b.problems.is_empty(), "{on}: {:?}", b.problems);
        let notes: Vec<String> = hidden_notes(&b).into_iter().map(|n| n.text).collect();
        assert_eq!(notes, [says], "{fstab}{on}");
        // An older dump lists neither a memory filesystem nor an automount;
        // of the others load tells the same, by their order.
        let was = planned(&unrecorded(&v));
        assert!(same_plan(&b, &was), "{on}");
        let notes = notes.iter().map(|n| as_older(n));
        let told = hidden_notes(&was).into_iter().map(|n| n.text).eq(notes);
        assert_eq!(told, on != tmpfs && on != autofs, "{on}: {:?}", was.notes);
    }
}

/// What hides a disk may be mounted at another place too: then its own files
/// are lost only where the restore mounts it at neither.
#[test]
fn what_hides_a_disk_may_be_seen_elsewhere_too() {
    let t = two_disks();
    let (old, new) = (fstab_line(0x33, "/srv"), fstab_line(0x44, "/mnt/new"));
    let mounts = format!("{OLD}{NEW}25 22 8:177 / /mnt/new rw - ext4 /dev/sdl1 rw\n");
    let (lost, cover) = (("covered", "sdk1"), ("covering", "sdl1"));
    for (fstab, at, says) in [
        (String::new(), vec!["sds1 /mnt/new"], vec![lost]),
        (new.clone(), vec!["sds1 /mnt/new"], vec![lost]),
        (old.clone(), vec!["sdr1 /srv"], vec![lost, cover]),
        (
            format!("{old}{new}"),
            vec!["sdr1 /srv", "sds1 /mnt/new"],
            vec![lost],
        ),
    ] {
        let b = planned(&hidden_dump(&t, &fstab, &mounts, &[]));
        assert_eq!(places(&b)[1..], at, "{fstab}");
        let n = hidden_notes(&b);
        assert_eq!(whats(&n), says, "{fstab}: {n:?}");
        let by = "/dev/sdl1 (ext4 \"new\") mounted over it";
        let says = if fstab.contains(&old) {
            gets_files("/srv", by, OTHER)
        } else {
            comes_empty("/srv", by, ONE)
        };
        assert_eq!(n[0].text, says, "{fstab}");
    }
}

/// sdk1 (or its directory ROOT) and sdl1 at another place, by hand.
fn old_at(root: &str, at: &str) -> String {
    format!("25 22 8:161 {root} {at} rw,relatime shared:4 - ext4 /dev/sdk1 rw\n")
}
fn new_at(root: &str, at: &str) -> String {
    format!("26 22 8:177 {root} {at} rw,relatime shared:5 - ext4 /dev/sdl1 rw\n")
}
const SHARE: &str = "24 23 0:56 / /srv rw - nfs4 nas:/export/srv rw\n";

/// What to do is told by what fstab has at the place, as a restore mounts
/// that, whatever was seen there.  Whoever does it, in any of the ways that the
/// words allow (DONE), has both disks in the next backup, and in its restore
/// each gets its own files.  Where that doesn't hold, no such way is named.
#[test]
#[allow(clippy::too_many_lines)]
fn what_to_do_about_a_hidden_disk_brings_both_back() {
    let t = two_disks();
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    let (old, new) = (fstab_line(0x33, "/srv"), fstab_line(0x44, "/srv"));
    let both = format!("{OLD}{NEW}");
    let tmpfs = format!("{OLD}24 23 0:55 / /srv rw - tmpfs tmpfs rw\n");
    let share = format!("{OLD}{SHARE}");
    // Moved over the other with `mount --move`, it is listed first.
    let moved =
        "24 25 8:177 / /srv rw - ext4 /dev/sdl1 rw\n25 22 8:161 / /srv rw - ext4 /dev/sdk1 rw\n";
    let over_srv = "24 22 0:55 / /srv rw - tmpfs tmpfs rw\n";
    let new_away = format!("{OLD}{}", new_at("/", "/mnt/new"));
    let old_away = format!("{}{}", new_at("/", "/srv"), old_at("/", "/mnt/old"));
    let old_too = format!("{both}{}", old_at("/", "/mnt/old"));
    let old_only = OLD.to_string();
    // A directory of sdl1, mounted nowhere else, or as a whole too.
    let sub = format!("{OLD}24 23 8:177 /sub /srv rw - ext4 /dev/sdl1 rw\n");
    let sub_too = format!("{sub}{}", new_at("/", "/mnt/new"));
    let data = "23 22 8:161 / /srv/data rw - ext4 /dev/sdk1 rw\n";
    let below = BELOW.to_string();
    let new_from_above = format!("{data}{}", new_at("/", "/mnt/new"));
    let below_too = format!("{BELOW}{}", old_at("/", "/mnt/old"));
    // A third disk where sdk1 is hidden, on what hides it.
    let third = "25 24 8:193 / /srv/data rw - ext4 /dev/sdm1 rw\n";
    // One between the two, itself read elsewhere, where the restore mounts it.
    let between = format!("{both}27 24 0:55 / /srv rw - tmpfs tmpfs rw\n");
    let between = format!("{between}{}", new_at("/", "/mnt/new"));
    let under = third.replace("25 24 ", "25 23 ");
    let under = format!("{data}{under}{over_srv}27 22 8:193 / /mnt/third rw - ext4 /dev/sdm1 rw\n");
    let in_boot = BELOW.replace("/srv", "/boot");
    let on_top = "27 24 8:161 / /boot/data rw - ext4 /dev/sdk1 rw\n";
    let boot_x = |all: Vec<String>| -> Vec<String> {
        let to_x = |mounts: String| mounts.replace(" /srv ", " /boot/x ");
        all.into_iter().map(to_x).collect()
    };
    let with = |mounts: &str| vec![format!("{mounts}{}", old_at("/", "/mnt/old"))];
    let each = vec![new_away.clone(), old_away.clone(), old_too.clone()];
    let it = vec![old_away.clone(), old_too.clone()];
    let moved_all = [it.clone(), with(moved), vec![new_away.clone()]].concat();
    let in_boot_x = [boot_x(each.clone()), boot_x(moved_all.clone())];
    let [both_x, moved_x] = [boot_x(vec![both.clone()]), boot_x(vec![moved.into()])];
    for (fstab, mounts, how, done) in [
        (String::new(), &both, ONE, each.clone()),
        (old.clone(), &both, OTHER, vec![new_away.clone()]),
        (new.clone(), &both, ELSEWHERE, it.clone()),
        (format!("{old}{new}"), &both, ELSEWHERE, it.clone()),
        (format!("{new}{old}"), &both, OTHER, vec![new_away.clone()]),
        // Hidden at a place that isn't the one fstab has it at.
        (fstab_line(0x33, "/data"), &both, ONE, each.clone()),
        (fstab_line(0x44, "/data"), &both, ONE, each),
        // What isn't a disk of the dump can go.
        (
            String::new(),
            &tmpfs,
            EITHER,
            vec![
                old_only.clone(),
                old_too.replace(NEW, "24 23 0:55 / /srv rw - tmpfs tmpfs rw\n"),
            ],
        ),
        (old.clone(), &tmpfs, UNMOUNT, vec![old_only.clone()]),
        (
            String::new(),
            &share,
            EITHER,
            vec![
                old_only.clone(),
                format!("{SHARE}{}", old_at("/", "/mnt/old")),
                format!("{share}{}", old_at("/", "/mnt/old")),
            ],
        ),
        (old.clone(), &share, UNMOUNT, vec![old_only]),
        (
            "nas:/export/srv /srv nfs4 defaults 0 0\n".to_string(),
            &share,
            ELSEWHERE,
            vec![format!("{share}{}", old_at("/", "/mnt/old"))],
        ),
        (String::new(), &sub, ELSEWHERE, vec![]),
        (old.clone(), &sub, TOO, vec![]),
        (
            String::new(),
            &sub_too,
            EITHER,
            [vec![new_away.clone()], with(&sub_too)].concat(),
        ),
        (old.clone(), &sub_too, UNMOUNT, vec![new_away.clone()]),
        // Unmounted, the tmpfs would leave sdk1 where fstab has sdl1.
        (new.clone(), &tmpfs, ELSEWHERE, with(&tmpfs)),
        (String::new(), &moved.to_string(), ONE, moved_all),
        // From above.  Where fstab has what hides it there, the system mounts
        // it there again.
        (
            String::new(),
            &below,
            ONE,
            [vec![new_from_above.clone()], it.clone(), with(BELOW)].concat(),
        ),
        (
            fstab_line(0x33, "/srv/data"),
            &below,
            OTHER,
            vec![new_from_above],
        ),
        (
            format!("{new}{}", fstab_line(0x33, "/srv/data")),
            &below,
            TOO,
            vec![below_too.clone()],
        ),
        (new.clone(), &below, ELSEWHERE, [it, with(BELOW)].concat()),
        (
            String::new(),
            &format!("{data}{over_srv}"),
            EITHER,
            [vec![data.to_string()], with(&format!("{data}{over_srv}"))].concat(),
        ),
        (
            fstab_line(0x44, "/srv/data"),
            &format!("{data}{over_srv}"),
            ELSEWHERE,
            with(&format!("{data}{over_srv}")),
        ),
        // A third would hide it there next, and at its own place it would hide
        // the third.
        (
            String::new(),
            &format!("{BELOW}{third}"),
            ELSEWHERE,
            with(&format!("{BELOW}{third}")),
        ),
        (
            fstab_line(0x33, "/srv/data"),
            &format!("{BELOW}{third}"),
            TOO,
            with(&format!("{BELOW}{third}")),
        ),
        (
            fstab_line(0x33, "/srv/data"),
            &format!("{data}{over_srv}{third}"),
            TOO,
            with(&format!("{data}{over_srv}{third}")),
        ),
        (String::new(), &between, ELSEWHERE, with(&between)),
        (old.clone(), &between, TOO, with(&between)),
        (String::new(), &under, ELSEWHERE, with(&under)),
        (fstab_line(0x33, "/srv/data"), &under, TOO, with(&under)),
        // The restore needs it where fstab has it.
        (
            format!(
                "{}{}",
                fstab_line(0x44, "/boot"),
                fstab_line(0x33, "/boot/data")
            ),
            &in_boot,
            AGAIN,
            vec![format!("{in_boot}{on_top}")],
        ),
        // Not what was mounted in /boot by hand.
        (String::new(), &both_x[0], ONE, in_boot_x[0].clone()),
        (String::new(), &moved_x[0], ONE, in_boot_x[1].clone()),
    ] {
        let v = hidden_dump(&t, &fstab, mounts, &[]);
        let [dump, load] = ways(how);
        let said = hidden_warnings(&v);
        assert!(
            said.len() == 1 && said[0].ends_with(&dump),
            "{fstab}{mounts}{said:?}"
        );
        let notes = hidden_notes(&planned(&v));
        assert!(
            whats(&notes)[0] == ("covered", "sdk1") && notes[0].text.ends_with(&load),
            "{fstab}{mounts}{notes:?}"
        );
        for mounts in done {
            let v = hidden_dump(&t, &fstab, &mounts, &[]);
            let b = planned(&v);
            let (said, notes) = (hidden_warnings(&v), hidden_notes(&b));
            assert!(
                said.is_empty() && notes.is_empty(),
                "{fstab}{mounts}{said:?}{notes:?}"
            );
            assert!(b.problems.is_empty(), "{fstab}{mounts}{:?}", b.problems);
            assert!(
                displaced(&v, &b).is_empty(),
                "{fstab}{mounts}{:?}",
                places(&b)
            );
            let hidden = crate::covered::Hidden::of(&v);
            for d in ["sdk1", "sdl1", "sdm1"] {
                assert!(
                    !mounts.contains(d) || hidden.has_read(&v, &[d.to_string()]),
                    "{fstab}{mounts}{d}"
                );
            }
        }
    }
}

/// The restore mounts sdk1 where fstab has it below /boot (`noauto`) as well as
/// where it was mounted by hand.  Of what the backup has at the first place it
/// leaves out that directory alone, not what is in it, which goes onto sdk1 too:
/// or onto another that a second line of fstab mounts there.
#[test]
fn a_directory_left_out_alone_gives_the_files_in_it() {
    let t = two_disks();
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    let fstab = fstab_line(0x33, "/boot/data").replace("defaults", "noauto");
    let mounts = BELOW.replace("/srv/data", "/srv/x");
    let out = "; the backup's /boot/data itself (the directory of the filesystem below) is left out, so that it doesn't stand for the filesystem's root, but files in it, if the backup has any, go onto ";
    let two = format!("{fstab}{}", fstab_line(0x55, "/boot/data"));
    for (fstab, onto) in [
        (&two, "what another fstab line mounts over it"),
        (&fstab, "the ext4 on sdk1"),
    ] {
        let b = planned(&hidden_dump(&t, fstab, &mounts, &[]));
        let out = format!("{out}{onto}");
        assert!(b.notes.iter().any(|n| n.ends_with(&out)), "{:#?}", b.notes);
    }
    let b = planned(&hidden_dump(&t, &fstab, &mounts, &[]));
    let n = hidden_notes(&b);
    assert!(n[0].text.contains("; the restore mounts it at /boot/data and /srv/x, and what the backup has under /boot/data and /srv/x, the files that were seen there without it, goes onto it; "), "{n:?}");
}

/// The restore mounts at a place what fstab has there, whatever the backup
/// was read from: load says of each disk that was, and isn't mounted there,
/// that it comes back empty, whether the dump found something hidden or not.
/// Of one that gets its files back, or that load/unlisted.rs has a note of,
/// it says nothing.
#[test]
#[allow(clippy::too_many_lines)]
fn what_was_read_where_the_restore_mounts_another_is_said() {
    let t = two_disks();
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    let (old, new) = (fstab_line(0x33, "/srv"), fstab_line(0x44, "/srv"));
    let both = format!("{OLD}{NEW}");
    let srv = new_at("/", "/srv");
    let old_away = format!("{srv}{}", old_at("/", "/mnt/old"));
    let old_too = format!("{both}{}", old_at("/", "/mnt/old"));
    let nfs = "nas:/export/srv /srv nfs4 defaults 0 0\n".to_string();
    let onto = |dev: &str| ONTO_OLD.replace("sdk1", dev);
    let nothing = "nothing at /srv, so they don't go back on it";
    let over_share = "over nas:/export/srv (nfs4) ";
    let share = format!("{}{NEW}", SHARE.replace("24 23", "23 22"));
    let twice = format!("{srv}{}", srv.replace("26 22", "27 26"));
    for (fstab, mounts, over, but) in [
        // sdk1 is mounted elsewhere only, or nowhere.
        (old.clone(), &old_away, "", onto("sdk1")),
        (old.clone(), &srv, "", onto("sdk1")),
        // (sdl1, mounted there twice, hid no other.)
        (old.clone(), &twice, "", onto("sdk1")),
        // Another there, or nothing: a share, a memory filesystem.
        (fstab_line(0x55, "/srv"), &both, OVER_OLD, onto("sdm1")),
        (fstab_line(0x55, "/srv"), &srv, "", onto("sdm1")),
        (nfs.clone(), &share, over_share, nothing.to_string()),
        (nfs, &srv, "", nothing.to_string()),
        (
            "tmpfs /srv tmpfs defaults 0 0\n".to_string(),
            &srv,
            "",
            nothing.to_string(),
        ),
    ] {
        let v = hidden_dump(&t, &fstab, mounts, &[]);
        let b = planned(&v);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let mut n = hidden_notes(&b);
        n.retain(|n| n.str_field("what") == Some("covering"));
        assert_eq!(n.len(), 1, "{fstab}{mounts}{:?}", b.notes);
        assert_eq!(n[0].text, goes_onto(over, &but), "{fstab}{mounts}");
        assert_eq!(n[0].str_field("device"), Some("sdl1"));
        assert_eq!(displaced(&v, &b), ["sdl1"], "{fstab}{mounts}");
        // Done as it says, and nothing is lost.
        let away = mounts.replace(" /srv rw,relatime shared:3 ", " /mnt/new rw ");
        let away = away.replace(" /srv rw,relatime shared:5 ", " /mnt/new rw ");
        assert!(away != *mounts, "{mounts}");
        let v = hidden_dump(&t, &fstab, &away, &[]);
        let b = planned(&v);
        let (n, not) = (hidden_notes(&b), displaced(&v, &b));
        assert!(!whats(&n).contains(&("covering", "sdl1")), "{away}{n:?}");
        assert!(!not.contains(&"sdl1".to_string()), "{away}{:?}", places(&b));
    }
    for (fstab, mounts, out) in [
        (String::new(), &both, vec![]),
        (String::new(), &old_too, vec![]),
        (old.clone(), &old_too, vec![]),
        (String::new(), &old_away, vec![]),
        (new.clone(), &both, vec![]),
        (new.replace("defaults", "noauto"), &old_away, vec![]),
        (fstab_line(0x44, "/data"), &old_away, vec![]),
        // A line of a disk that isn't in the dump: load mounts what was there.
        (old.clone(), &both, vec!["sdk"]),
        // Seen at two places (load/unlisted.rs says what becomes of them).
        (
            String::new(),
            &format!("{srv}27 22 8:177 / /mnt/new rw - ext4 /dev/sdl1 rw\n"),
            vec![],
        ),
    ] {
        let v = hidden_dump(&t, &fstab, mounts, &out);
        let n = hidden_notes(&planned(&v));
        assert!(
            !n.iter().any(|n| n.str_field("what") == Some("covering")),
            "{fstab}{mounts}{n:?}"
        );
    }
    // It hid sdk1, and itself below that.
    let v = hidden_dump(
        &t,
        &fstab_line(0x55, "/srv"),
        &format!(
            "{srv}{}{}",
            old_at("/", "/srv").replace("25 22", "27 26"),
            srv.replace("26 22", "28 27")
        ),
        &[],
    );
    let n = hidden_notes(&planned(&v));
    assert_eq!(n[1].text, goes_onto(OVER_OLD, &onto("sdm1")), "{n:?}");
    // Only a directory of it was there: mounted elsewhere, it isn't followed.
    let v = hidden_dump(&t, &old, &new_at("/sub", "/srv"), &[]);
    let n = hidden_notes(&planned(&v));
    assert!(
        whats(&n) == [("covering", "sdl1")]
            && n[0].text.ends_with(
                "and they go onto that; to have them on it again, copy them onto it afterwards"
            ),
        "{n:?}"
    );
    // The root can't be elsewhere: its line is wrong.  (Where the restore
    // mounts none, the plan has a problem.)
    let v = hidden_dump(&t, "", "", &[]);
    let root_line = |to: Option<&str>| {
        let mut v = v.clone();
        let Some(Value::Arr(lines)) = v.at_mut(&["storage", "fstab"]) else {
            panic!("{v:?}")
        };
        lines[0].put("resolves_to", to);
        lines[0].put("type", if to.is_some() { "ext4" } else { "xfs" });
        planned(&v)
    };
    let n = hidden_notes(&root_line(Some("sdk1")));
    assert!(
        whats(&n) == [("covering", "sda1")]
            && n[0].text.ends_with("but the restore mounts sdk1 there (fstab's line for /), and they go onto that; to have them on it again, correct that line, then dump and back up again before restoring onto that disk"),
        "{n:?}"
    );
    let right = hidden_notes(&planned(&v));
    assert!(right.is_empty(), "{right:?}");
    let none = root_line(None);
    assert!(!none.problems.is_empty() && hidden_notes(&none).is_empty());
}

/// The dump records which of two mounts at one place was seen, also where
/// nothing is lost: load needn't guess by their order, which is wrong of one
/// that was moved over the other, and of two directories whose names read
/// alike (they aren't UTF-8).  No other mount has a word more.
#[test]
fn of_two_at_one_place_the_dump_says_which_was_seen() {
    let t = two_disks();
    let by = |v: &Value| -> Vec<(String, Option<String>)> {
        let mounts = v.arr_at(&["storage", "mounts"]).iter();
        mounts
            .map(|m| {
                let by = m.get("covered_by").map(|c| {
                    let what = c.get_str("seen").or(c.get_str("source"));
                    what.unwrap_or("null").to_string()
                });
                (m.get_str("target").unwrap().to_string(), by)
            })
            .collect()
    };
    let is = |at: &str, by: Option<&str>| (at.to_string(), by.map(str::to_string));
    let away = old_at("/", "/mnt/old");
    let v = hidden_dump(&t, "", &format!("{OLD}{NEW}"), &[]);
    let said = [
        is("/", None),
        is("/srv", Some("/dev/sdl1")),
        is("/srv", Some("null")),
    ];
    assert_eq!(by(&v), said);
    let v = hidden_dump(&t, "", &format!("{OLD}{NEW}{away}"), &[]);
    let said = [
        is("/", None),
        is("/srv", Some("all")),
        is("/srv", Some("null")),
        is("/mnt/old", None),
    ];
    assert_eq!(by(&v), said);
    let v = hidden_dump(&t, "", &format!("{}{away}", new_at("/", "/srv")), &[]);
    assert_eq!(
        by(&v),
        [is("/", None), is("/srv", None), is("/mnt/old", None)]
    );

    // sdl1 was mounted first, and moved to /srv: it is listed first.  (It is
    // taken for the hidden one where the restore's mounts go by that.)
    let moved =
        "24 25 8:177 / /srv rw - ext4 /dev/sdl1 rw\n25 22 8:161 / /srv rw - ext4 /dev/sdk1 rw\n";
    let v = hidden_dump(&t, "", moved, &[]);
    let said = [
        is("/", None),
        is("/srv", Some("null")),
        is("/srv", Some("/dev/sdl1")),
    ];
    assert_eq!(by(&v), said);
    let n = hidden_notes(&planned(&v));
    assert_eq!(whats(&n), [("covered", "sdk1"), ("covering", "sdl1")]);
    // With sdk1 seen elsewhere nothing says that it was lost.
    let v = hidden_dump(
        &t,
        "",
        &format!("{moved}{}", away.replace("25 ", "27 ")),
        &[],
    );
    assert!(hidden_warnings(&v).is_empty() && covers(&v).is_empty());
    let b = planned(&v);
    assert!(hidden_notes(&b).is_empty(), "{:?}", b.notes);
    assert_eq!(places(&b)[1..], ["sds1 /srv", "sdr1 /mnt/old"]);

    // /srv/caf\xe9 and /srv/caf\xe8, in Latin-1.
    let mut mi = b"22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n".to_vec();
    for (id, name, dev) in [
        (23, 0xe9, "8:161 / /srv/caf"),
        (24, 0xe8, "8:177 / /srv/caf"),
    ] {
        mi.extend(format!("{id} 22 {dev}").as_bytes());
        mi.push(name);
        let disk = if id == 23 { "sdk1" } else { "sdl1" };
        mi.extend(format!(" rw - ext4 /dev/{disk} rw\n").as_bytes());
    }
    t.file("/proc/self/mountinfo", mi);
    let v = dump(&t, FakeRunner::default(), &[]);
    let caf = "/srv/caf\u{fffd}";
    let said = [is("/", None), is(caf, Some("null")), is(caf, Some("null"))];
    assert_eq!(by(&v), said);
    let n = hidden_notes(&planned(&v));
    assert!(hidden_warnings(&v).is_empty() && n.is_empty(), "{n:?}");
}

/// What a plan leaves out of the restore of what the backup has.
fn left_out(b: &Built) -> Vec<String> {
    let out = globs(b).into_iter().filter(|(out, _)| *out);
    out.map(|(_, g)| g).collect()
}

/// The same, with what is let through again below that: whether it is left out.
fn globs(b: &Built) -> Vec<(bool, String)> {
    let of = |c: &Cmd| {
        let why = c.why.as_ref()?;
        if let Some(g) = why.strip_prefix("leave out ") {
            return Some((true, g.split_once(" too (")?.0.to_string()));
        }
        let g = why.strip_prefix("but restore ")?;
        Some((false, g.split_once(" (")?.0.to_string()))
    };
    b.stage(Stage::Restore).iter().filter_map(of).collect()
}

/// load's notes of the filesystems that it mounts where they were read, not
/// where another mount hid them (load/elsewhere.rs), and of the lines of fstab
/// that it leaves out for that.
fn moved_notes(b: &Built) -> Vec<String> {
    let mut n = b.notes.clone();
    n.retain(|n| {
        n.contains(": it isn't mounted there for the restore")
            || n.contains(" isn't mounted for the restore: the ext4 ")
    });
    n
}

/// Its note of WHAT, which fstab has at AT, where BY hid it, and which was read
/// at TO; SEEN: what becomes of what was seen at AT.
fn back_at(to: &str, what: &str, at: &str, by: &str, seen: &str) -> String {
    format!(
        "fstab's {at} ({what}) was hidden when the source was dumped, with {by}: it isn't mounted there for the restore, but at {to}, where the backup has its files; what the backup has under {at} is what was seen there, and {seen}; the restored fstab is the source's, and mounts it there again"
    )
}

/// The disk of `two_disks` that others hide in these tests, as a note names it.
const SDK1: &str = "the ext4 \"old\" on sdk1";
/// What makes the directory that fstab mounts it on.
const DATA_DIR: &str = "\nmkdir -p /mnt/bko-target/srv/data\n";
const PLACE: &str = "Mount: # the place of a filesystem that was hidden there: ";

/// A filesystem that another mount hid where fstab, or whoever mounted it, had
/// it, and that was mounted at a second place too: the backup has its files
/// there, and a restore puts every file back on the filesystem that it came
/// from.  It mounts the hidden one where it was read, and at its hidden place
/// what was seen there, whatever fstab has at the two.  But for that the plan is
/// the one of the same machine without the hidden mount and those lines.  The
/// dump warns of nothing, and records what hid it.
#[test]
#[allow(clippy::too_many_lines)]
fn one_hidden_and_read_elsewhere_has_its_own_files_back() {
    let t = two_disks();
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    let (fstab_old, fstab_new) = (
        |at: &str| fstab_line(0x33, at),
        |at: &str| fstab_line(0x44, at),
    );
    let fstab_third = |at: &str| fstab_line(0x55, at);
    let away = old_at("/", "/mnt/old");
    let below = format!("{BELOW}{away}");
    let same = format!("{OLD}{NEW}{away}");
    // The two disks each over the other, at the other's place in fstab.
    let swapped = "23 22 8:161 / /srv rw - ext4 /dev/sdk1 rw\n24 23 8:177 / /srv rw - ext4 /dev/sdl1 rw\n25 22 8:177 / /mnt/old rw - ext4 /dev/sdl1 rw\n26 25 8:161 / /mnt/old rw - ext4 /dev/sdk1 rw\n";
    let of_sdl1 = |over: &str| format!("/dev/sdl1 (ext4 \"new\") mounted over {over}");
    let by_new =
        |at: &str, over: &str| back_at("/mnt/old", SDK1, at, &of_sdl1(over), "goes back onto sdl1");
    let not_there = |dev: &str| {
        format!(
            "fstab's /mnt/old ({dev}) isn't mounted for the restore: {SDK1} was mounted there when the source was dumped, and what the backup has under /mnt/old goes back onto that; the restored fstab is the source's"
        )
    };
    let both = vec!["sds1 /srv", "sdr1 /mnt/old"];
    // fstab, and what of it the restore mounts; the mounts; what the notes say.
    for (fstab, used, mounts, says) in [
        // Hidden below the directory that sdl1 is mounted over.
        (
            fstab_old("/srv/data"),
            String::new(),
            &below,
            vec![by_new("/srv/data", "/srv")],
        ),
        (
            fstab_new("/srv") + &fstab_old("/srv/data"),
            fstab_new("/srv"),
            &below,
            vec![by_new("/srv/data", "/srv")],
        ),
        (
            fstab_old("/srv/data") + &fstab_third("/mnt/old"),
            String::new(),
            &below,
            vec![by_new("/srv/data", "/srv"), not_there("sdm1")],
        ),
        // (With no line for it there's nothing to say.)
        (fstab_old("/mnt/old"), fstab_old("/mnt/old"), &below, vec![]),
        (String::new(), String::new(), &below, vec![]),
        // Hidden at its own place.
        (
            fstab_old("/srv"),
            String::new(),
            &same,
            vec![by_new("/srv", "it")],
        ),
        (
            fstab_new("/srv") + &fstab_old("/srv"),
            fstab_new("/srv"),
            &same,
            vec![by_new("/srv", "it")],
        ),
        (fstab_new("/srv"), fstab_new("/srv"), &same, vec![]),
        (
            fstab_new("/mnt/old"),
            String::new(),
            &same,
            vec![not_there("sdl1")],
        ),
        (String::new(), String::new(), &same, vec![]),
        (
            fstab_old("/srv") + &fstab_new("/mnt/old"),
            String::new(),
            &swapped.to_string(),
            vec![
                by_new("/srv", "it"),
                back_at(
                    "/srv",
                    "the ext4 \"new\" on sdl1",
                    "/mnt/old",
                    "/dev/sdk1 (ext4 \"old\") mounted over it",
                    "goes back onto sdk1",
                ),
            ],
        ),
    ] {
        let v = hidden_dump(&t, &fstab, mounts, &[]);
        assert!(hidden_warnings(&v).is_empty() && covers(&v).is_empty());
        let by = v.arr_at(&["storage", "mounts"])[1]
            .get("covered_by")
            .unwrap();
        let by = ["source", "seen"].map(|k| by.get_str(k).unwrap_or_default());
        assert_eq!(by, ["/dev/sdl1", "all"], "{mounts}");
        let b = planned(&v);
        assert!(b.problems.is_empty(), "{fstab}{mounts}{:?}", b.problems);
        assert_eq!(places(&b)[1..], both, "{fstab}{mounts}");
        assert_eq!(moved_notes(&b), says, "{fstab}{mounts}{:?}", b.notes);
        assert!(hidden_notes(&b).is_empty(), "{fstab}{mounts}{:?}", b.notes);
        assert!(displaced(&v, &b).is_empty() && left_out(&b).is_empty());
        // The hidden mounts are the first of each two.
        let seen = |l: &&str| {
            !(l.starts_with("23 ") || mounts.as_str() == swapped && l.starts_with("25 "))
        };
        let seen = mounts.lines().filter(seen);
        let seen: String = seen.fold(String::new(), |all, l| {
            let (id, rest) = l.split_once(' ').unwrap();
            let (_, rest) = rest.split_once(' ').unwrap();
            format!("{all}{id} 22 {rest}\n")
        });
        let alone = commands(&planned(&hidden_dump(&t, &used, &seen, &[])));
        // (fstab's directory for it is made, and has its SELinux label, where it
        // is on /: sdl1 hides that here too.)
        let mut its = commands(&b);
        let all = its.len();
        its.retain(|c| !(c.starts_with(PLACE) && c.contains(DATA_DIR)));
        let made = usize::from(fstab.contains("/srv/data") && !fstab.contains("/srv "));
        assert_eq!(all - its.len(), made, "{fstab}{mounts}{its:#?}");
        let label = " \"$r\"/srv/data;";
        let labelled = its.iter_mut().filter(|c| c.contains(label));
        assert_eq!(labelled.map(|c| *c = c.replace(label, ";")).count(), made);
        assert!(its == alone, "{fstab}{mounts}{its:#?}{alone:#?}");
    }
}

/// What refuses a line of fstab that the restore mounts refuses one that it
/// doesn't, as the place was hidden: the restored fstab has it too.  Not one of
/// a disk that isn't restored.
#[test]
fn a_line_that_isnt_mounted_as_its_place_was_hidden_is_still_checked() {
    let t = two_disks();
    let mounts = format!("{OLD}{NEW}{}", old_at("/", "/mnt/old"));
    let v = hidden_dump(&t, &fstab_line(0x33, "/srv"), &mounts, &[]);
    let with = |k: &str, x: &str| {
        let mut v = v.clone();
        let Some(Value::Arr(all)) = v.at_mut(&["storage", "fstab"]) else {
            panic!("no fstab");
        };
        let line = all.iter_mut().find(|l| l.get_str("file") == Some("/srv"));
        *line.unwrap().at_mut(&[k]).unwrap() = Value::from(x);
        v
    };
    let said = |v: &Value| {
        let b = planned(v);
        let says = moved_notes(&b);
        assert!(says.iter().any(|n| n.starts_with("fstab's /srv (")), "{says:?}");
        b.problems.iter().map(|p| p.to_string()).collect::<Vec<_>>()
    };
    assert!(said(&v).is_empty());
    let p = said(&with("options", "X-mount.subdir=a"));
    assert!(p.len() == 1 && p[0].contains("mounts with X-mount.subdir=a"), "{p:?}");
    let p = said(&with("type", "data"));
    assert!(p.len() == 1 && p[0].contains("isn't a filesystem type"), "{p:?}");
    // (Its disk left out: nothing is mounted at either place.)
    let mut v = with("type", "data");
    *v.at_mut(&["storage", "fstab", "1", "resolves_to"]).unwrap() = Value::from("sdz9");
    assert!(planned(&v).problems.is_empty());
}

/// Where one was hidden below another such, that one's own files have the
/// directory: none is made on what is below both.
#[test]
fn a_hidden_place_on_another_hidden_disk_is_in_its_files() {
    let t = two_disks();
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    let fstab = fstab_line(0x33, "/srv") + &fstab_line(0x55, "/srv/data");
    let mounts = format!(
        "{OLD}24 23 8:193 / /srv/data rw - ext4 /dev/sdm1 rw\n25 23 8:177 / /srv rw - ext4 /dev/sdl1 rw\n{}27 22 8:193 / /mnt/x rw - ext4 /dev/sdm1 rw\n",
        old_at("/", "/mnt/old").replace("25 22", "26 22")
    );
    let b = planned(&hidden_dump(&t, &fstab, &mounts, &[]));
    let shown = ["sds1 /srv", "sdr1 /mnt/old", "sdt1 /mnt/x"];
    assert_eq!(places(&b)[1..], shown, "{:?}", b.notes);
    assert_eq!(moved_notes(&b).len(), 2, "{:?}", b.notes);
    let made = commands(&b);
    let made: Vec<&String> = made.iter().filter(|c| c.starts_with(PLACE)).collect();
    assert!(made.is_empty(), "{made:?}");
}

/// What isn't a disk of the dump may hide it as well.  A memory filesystem's
/// files, and a second copy of what another place has, go back nowhere: the
/// restored system mounts the disk there, as fstab has it, and nothing of a disk
/// is lost.  A share's stay out for the same reason, and what is seen of a disk
/// that was left out of the dump isn't in the backup.  One directory of sdl1
/// is all that the backup has of that.
#[test]
fn what_isnt_a_disk_of_the_dump_may_hide_one_read_elsewhere() {
    let t = two_disks();
    let away = old_at("/", "/mnt/old");
    let at = |fs: &str| format!("{OLD}24 23 {fs}\n{away}");
    let above = format!(
        "23 22 8:161 / /srv/data rw - ext4 /dev/sdk1 rw\n24 22 0:55 / /srv rw - tmpfs tmpfs rw\n{away}"
    );
    let out = "is left out of the restore";
    for (place, mounts, by, seen) in [
        (
            "/srv",
            at("0:55 / /srv rw - tmpfs tmpfs rw"),
            "a tmpfs mounted over it",
            out,
        ),
        ("/srv/data", above, "a tmpfs mounted over /srv", out),
        (
            "/srv",
            at("0:57 / /srv rw - autofs systemd-1 rw,fd=52,direct"),
            "systemd-1 (autofs) mounted over it",
            out,
        ),
        (
            "/srv",
            at("0:56 / /srv rw - nfs4 nas:/export/srv rw"),
            "nas:/export/srv (nfs4) mounted over it",
            out,
        ),
        (
            "/srv",
            at("8:1 /data /srv rw - ext4 /dev/sda1 rw"),
            "/dev/sda1 (ext4, only its directory /data) mounted over it",
            out,
        ),
        (
            "/srv",
            at("8:161 /sub /srv rw - ext4 /dev/sdk1 rw"),
            "/dev/sdk1 (ext4 \"old\", only its directory /sub) mounted over it",
            out,
        ),
        (
            "/srv",
            at("8:177 /sub /srv rw - ext4 /dev/sdl1 rw"),
            "/dev/sdl1 (ext4 \"new\", only its directory /sub) mounted over it",
            "goes into the directory there",
        ),
    ] {
        for listed in [true, false] {
            let fstab = if listed {
                fstab_line(0x33, place)
            } else {
                String::new()
            };
            let v = hidden_dump(&t, &fstab, &mounts, &[]);
            assert!(hidden_warnings(&v).is_empty(), "{mounts}");
            for (v, older) in [(claimed(&v), true), (v, false)] {
                let b = planned(&v);
                assert!(b.problems.is_empty(), "{mounts}{:?}", b.problems);
                assert_eq!(places(&b)[1..], ["sdr1 /mnt/old"], "{fstab}{mounts}");
                assert!(hidden_notes(&b).is_empty(), "{mounts}{:?}", b.notes);
                // Only a share is in the backup there by now.  (It comes back as
                // a directory, where fstab has no line for the place, as it does
                // with nothing below it.)
                let share = by.starts_with("nas:");
                let gone = seen == out && if share { listed } else { older };
                let says = back_at("/mnt/old", SDK1, place, by, seen);
                let what = format!(
                    "; what the backup has under {place} is what was seen there, and {seen}"
                );
                let says = match (listed, gone || seen != out) {
                    (true, true) => vec![says],
                    (true, false) => vec![says.replace(&what, "")],
                    (false, _) if gone => vec![format!(
                        "{SDK1} was mounted at {place} too when backed up, but hidden there, with {by}: it isn't mounted there for the restore, but at /mnt/old, where the backup has its files{what}"
                    )],
                    (false, _) => vec![],
                };
                assert_eq!(moved_notes(&b), says, "{fstab}{mounts}");
                let all: Vec<String> = gone.then(|| format!("{place}/**")).into_iter().collect();
                assert_eq!(left_out(&b), all, "{fstab}{mounts}");
                // The directory itself isn't the one that was seen, either.
                let made = format!("\nmkdir -p /mnt/bko-target{place}\n");
                let made = |c: &String| c.starts_with(PLACE) && c.contains(&made);
                let below = listed && place == "/srv/data";
                let made = commands(&b).iter().any(made);
                assert_eq!(made, gone || below, "{fstab}{mounts}");
                // (Its label is the policy's only where the backup hasn't it.)
                let label = format!(" \"$r\"{place};");
                let labelled = commands(&b).iter().any(|c| c.contains(&label));
                assert_eq!(labelled, gone, "{fstab}{mounts}");
                let b = commands(&planned_with(&v, &["--repo", "/srv/r"]));
                let both = format!("\n!{place}/**\n!{place}\n");
                let both = b.iter().any(|c| c.contains(&both));
                assert_eq!(both, gone, "{fstab}{mounts}");
            }
        }
    }
}

/// One on LVM, and a btrfs or one subvolume of it, is put back the same way:
/// the subvolume where it was mounted a second time, or through a mount of the
/// btrfs that shows it.
#[test]
fn one_on_lvm_or_btrfs_read_elsewhere_has_its_own_files_back() {
    let t = two_disks();
    lvm_disk(&t, &[("data", 16, ext4(0x66, "lvdata"))]);
    let no = std::fs::read_to_string(t.p("/sys/block/dm-21/dev")).unwrap();
    let lv = |id: u32, at: &str| {
        format!(
            "{id} 22 {} / {at} rw - ext4 /dev/mapper/nas-data rw\n",
            no.trim()
        )
    };
    let over = "24 22 8:177 / /srv rw - ext4 /dev/sdl1 rw\n";
    let below = "/dev/sdl1 (ext4 \"new\") mounted over /srv";
    let onto = "goes back onto sdl1";
    let mounts = format!("{}{over}{}", lv(23, "/srv/data"), lv(25, "/mnt/old"));
    let b = planned(&hidden_dump(
        &t,
        &fstab_line(0x66, "/srv/data"),
        &mounts,
        &[],
    ));
    assert_eq!(places(&b)[1..], ["sds1 /srv", "mapper/nas-data /mnt/old"]);
    let what = "the ext4 \"lvdata\" on nas/data";
    assert_eq!(
        moved_notes(&b),
        [back_at("/mnt/old", what, "/srv/data", below, onto)]
    );

    // A btrfs, whole.
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&btrfs_of(100, 1 << 20)));
    let top = |id: u32, at: &str| {
        format!("{id} 22 0:33 / {at} rw - btrfs /dev/sdm1 rw,subvolid=5,subvol=/\n")
    };
    let mounts = format!("{}{over}{}", top(23, "/srv/data"), top(25, "/mnt/old"));
    let line = "/dev/sdm1 /srv/data btrfs defaults 0 0\n";
    let b = planned(&hidden_dump(&t, line, &mounts, &[]));
    assert_eq!(places(&b)[1..], ["sds1 /srv", "sdt1 /mnt/old"]);
    let what = "the btrfs \"old\" on sdm1";
    assert_eq!(
        moved_notes(&b),
        [back_at("/mnt/old", what, "/srv/data", below, onto)]
    );

    // The system's own @home, under a disk.
    let at = |at: &str| {
        format!(
            "0:25 /@home {at} rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid=257,subvol=/@home"
        )
    };
    let top = "0:25 / /mnt/top rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid=5,subvol=/";
    let line = "UUID=b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf /home btrfs defaults,subvol=@home 0 0\n";
    let what = "subvolume @home of the btrfs on vda6";
    let by = "/dev/sdk1 (ext4 \"data\") mounted over it";
    let back = |to: &str| back_at(to, what, "/home", by, "goes back onto sdk1");
    for (second, last, says) in [
        (at("/mnt/home"), "sdr6 /mnt/home", back("/mnt/home")),
        (
            top.to_string(),
            "sdr6 /mnt/top",
            back("/mnt/top/@home")
                .replace(", but at ", ", and its files come back at ")
                .replace(
                    "where the backup has its files",
                    "where the backup has them",
                ),
        ),
    ] {
        let t = super::bios_btrfs();
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "data")));
        for l in [
            format!("30 26 {}", at("/home")),
            "31 30 8:161 / /home rw - ext4 /dev/sdk1 rw".to_string(),
            format!("32 26 {second}"),
        ] {
            mounted(&t, &l);
        }
        let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
        t.file("/etc/fstab", fstab + line);
        let r = super::bios_btrfs_runner().with(
            "btrfs subvolume list -a -p -u -q /",
            &subvolume_list(&["@rootfs", "@home"]),
        );
        let b = planned(&run(&t, true, r));
        // (sdk goes to sdq, vda to sdr.)
        let shown = ["sdr1 /boot", "sdq1 /home", last];
        assert_eq!(places(&b)[1..], shown);
        assert_eq!(moved_notes(&b), [says]);
        assert!(
            hidden_notes(&b).is_empty() && b.problems.is_empty(),
            "{:?}",
            b.notes
        );
        assert!(left_out(&b).is_empty(), "{:?}", left_out(&b));
    }
}

/// One of another type by --reformat, and one whose second place was hidden too,
/// are mounted where fstab has them: those plans are what they were.  What was
/// seen at the hidden place goes onto the filesystem there then, and load says
/// that its own files are elsewhere in the backup, and how to have them back.
#[test]
#[allow(clippy::too_many_lines)]
fn one_that_isnt_put_back_is_said_to_have_its_files_elsewhere() {
    let t = two_disks();
    reformat_tools(&t);
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    let at = |at: &str, over: &str| {
        let away = old_at("/", "/mnt/old");
        format!("23 22 8:161 / {at} rw - ext4 /dev/sdk1 rw\n24 22 {over}\n{away}")
    };
    let below = at("/srv/data", "8:177 / /srv rw - ext4 /dev/sdl1 rw");
    let swapped = |at: &str, by: &str, clear: &str| {
        format!(
            "sdk1: WARNING: its ext4 \"old\" is made anew without the files it had, and whatever the target holds there is erased: it was mounted at /mnt/old when the dump was made, so the backup has its files under /mnt/old, but the restore puts those into the directory there, and mounts it at {at}, where {by}: what was seen there goes onto it; to have its own on it again, {clear}, then dump and back up again before restoring onto that disk, or copy them onto it afterwards"
        )
    };
    let is_put_back = |b: &Built| {
        let old = b
            .notes
            .iter()
            .any(|n| n.contains("its files are restored at "));
        old || !moved_notes(b).is_empty()
    };
    for (fstab, mounts, shown, says) in [
        (
            fstab_line(0x33, "/srv/data"),
            below.clone(),
            vec!["sds1 /srv", "sdr1 /srv/data"],
            swapped(
                "/srv/data",
                "/dev/sdl1 (ext4 \"new\") was mounted over /srv",
                OTHER,
            ),
        ),
        (
            fstab_line(0x33, "/srv"),
            at("/srv", "0:55 / /srv rw - tmpfs tmpfs rw").replace("24 22 ", "24 23 "),
            vec!["sdr1 /srv"],
            swapped("/srv", "a tmpfs was mounted over it", UNMOUNT),
        ),
        // Below the tmpfs sdl1, which the restore mounts at /mnt/new: to unmount
        // that isn't enough.
        (
            fstab_line(0x55, "/srv") + &fstab_line(0x33, "/srv/data"),
            below.clone() + "27 24 0:55 / /srv rw - tmpfs tmpfs rw\n" + &new_at("/", "/mnt/new"),
            vec!["sdt1 /srv", "sds1 /mnt/new", "sdr1 /srv/data"],
            swapped(
                "/srv/data",
                "a tmpfs was mounted over /srv",
                &AGAIN.replace("/boot/data", "/srv/data"),
            ),
        ),
    ] {
        let v = hidden_dump(&t, &fstab, &mounts, &[]);
        let place = shown.iter().find_map(|p| p.strip_prefix("sdr1 "));
        let b = planned(&reformatted(v, place.unwrap(), "xfs"));
        assert_eq!(places(&b)[1..], shown, "{mounts}{:?}", b.problems);
        assert!(b.notes.contains(&says), "{mounts}{:#?}", b.notes);
        assert!(!is_put_back(&b), "{:?}", b.notes);
    }
    // Hidden at both.
    let mounts = below + "26 22 8:193 / /mnt rw - ext4 /dev/sdm1 rw\n";
    let v = hidden_dump(&t, &fstab_line(0x33, "/srv/data"), &mounts, &[]);
    let b = planned(&v);
    let shown = ["sdt1 /mnt", "sds1 /srv", "sdr1 /srv/data"];
    assert_eq!(places(&b)[1..], shown);
    assert!(same_plan(&b, &planned(&unmentioned(&v))));
    assert_eq!(left_out(&b), ["/mnt/old/**"]);
    let says = "WARNING: what the backup has under /mnt/old is left out of the restore: it is what was seen there, with /dev/sdm1 (ext4 \"third\") mounted over /mnt, and not the files of the ext4 on sdk1, which was hidden there and is mounted at /srv/data for the restore; restore it by hand afterwards";
    assert!(b.notes.iter().any(|n| n == says), "{:#?}", b.notes);
    assert!(!is_put_back(&b), "{:?}", b.notes);
    // An older dump doesn't tell that of the second, which the mount over the
    // directory above hid too.
    let mounts = "23 22 8:161 / /srv rw - ext4 /dev/sdk1 rw\n24 23 8:161 / /srv/data rw - ext4 /dev/sdk1 rw\n25 23 8:1 /usr /srv rw - ext4 /dev/sda1 rw\n";
    let v = unrecorded(&hidden_dump(&t, &fstab_line(0x33, "/srv"), mounts, &[]));
    let b = planned(&v);
    assert_eq!(places(&b)[1..], ["sdr1 /srv"]);
    assert_eq!(left_out(&b), ["/srv/data/**"]);
    let by = "/dev/sda1 (ext4, only its directory /usr) was mounted over it";
    let says = swapped("/srv", by, UNMOUNT)
        .replace("/mnt/old", "/srv/data")
        .replace("puts those into the directory there", "leaves those out")
        .replace("copy them", "restore them")
        .replace("onto it afterwards", "onto it by hand afterwards");
    assert!(b.notes.contains(&as_older(&says)), "{:#?}", b.notes);
    assert!(!is_put_back(&b), "{:?}", b.notes);
}

/// One that was read only where the boot stage has another of fstab's isn't
/// mounted there: its files go onto that one, and load says so, as of one of
/// two disks that hid each other so.
#[test]
fn one_read_only_where_the_boot_stage_has_another_isnt_put_back() {
    let t = two_disks();
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    let goes = |disk: &str, what: &str, over: &str, on: &str, at: &str| {
        format!(
            "{disk}: WARNING: its ext4 \"{what}\" is made anew without the files it had, and whatever the target holds there is erased: it was mounted over the ext4 \"{over}\" on {on} at {at} when the dump was made, so the backup has its files under {at}, but the restore mounts {on} there (fstab's line for {at}), and they go onto that; to have them on it again, mount it elsewhere instead, then dump and back up again before restoring onto that disk, or copy them onto it afterwards"
        )
    };
    let on = |k: &str, l: &str| fstab_line(0x33, k) + &fstab_line(0x55, l);
    let k_at_boot = "26 25 8:161 / /boot rw - ext4 /dev/sdk1 rw\n";
    for (fstab, mounts, shown, says) in [
        (
            on("/srv/data", "/boot"),
            "23 22 8:161 / /srv/data rw - ext4 /dev/sdk1 rw\n24 22 8:177 / /srv rw - ext4 /dev/sdl1 rw\n25 22 8:193 / /boot rw - ext4 /dev/sdm1 rw\n".to_string() + k_at_boot,
            vec!["sdt1 /boot", "sds1 /srv", "sdr1 /srv/data"],
            vec![goes("sdk1", "old", "third", "sdm1", "/boot")],
        ),
        (
            on("/boot", "/usr"),
            "23 22 8:161 / /boot rw - ext4 /dev/sdk1 rw\n24 22 8:193 / /usr rw - ext4 /dev/sdm1 rw\n25 23 8:193 / /boot rw - ext4 /dev/sdm1 rw\n26 24 8:161 / /usr rw - ext4 /dev/sdk1 rw\n".into(),
            vec!["sdr1 /boot", "sdt1 /usr"],
            vec![
                goes("sdm1", "third", "old", "sdk1", "/boot"),
                goes("sdk1", "old", "third", "sdm1", "/usr"),
            ],
        ),
    ] {
        let v = hidden_dump(&t, &fstab, &mounts, &[]);
        let b = planned(&v);
        assert_eq!(places(&b)[1..], shown, "{mounts}");
        assert!(same_plan(&b, &planned(&unmentioned(&v))), "{mounts}");
        assert!(left_out(&b).is_empty(), "{:?}", left_out(&b));
        for n in &says {
            assert!(b.notes.contains(n), "{n}\n{:#?}", b.notes);
        }
    }
}

/// Where fstab has only another at the place of the boot stage's where one was
/// hidden, that is mounted there, and the hidden one where it was read, with its
/// own files.
#[test]
fn one_hidden_where_the_boot_stage_has_another_comes_back_where_it_was_read() {
    let t = two_disks();
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    let away = old_at("/", "/mnt/old");
    let new = fstab_line(0x44, "/boot/x");
    for (fstab, over, shown) in [
        (
            new.clone(),
            "24 23 0:55 / /boot/x rw - tmpfs tmpfs rw",
            vec!["sds1 /boot/x", "sdr1 /mnt/old"],
        ),
        (
            fstab_line(0x55, "/boot") + &new,
            "24 22 8:193 / /boot rw - ext4 /dev/sdm1 rw",
            vec!["sdt1 /boot", "sds1 /boot/x", "sdr1 /mnt/old"],
        ),
    ] {
        let mounts = format!("23 22 8:161 / /boot/x rw - ext4 /dev/sdk1 rw\n{over}\n{away}");
        let v = hidden_dump(&t, &fstab, &mounts, &[]);
        let b = planned(&v);
        assert_eq!(places(&b)[1..], shown, "{mounts}{:#?}", b.notes);
        assert!(left_out(&b).is_empty(), "{mounts}{:?}", left_out(&b));
        let hand = "the ext4 on sdk1 was mounted at /mnt/old when backed up, though fstab has no line for it: mounted there for the restore, so that its files go back on it;";
        let of_it: Vec<&String> = b.notes.iter().filter(|n| n.contains("sdk1")).collect();
        assert!(of_it.len() == 1 && of_it[0].starts_with(hand), "{of_it:#?}");
    }
}

/// How full a filesystem was, for a restore onto a smaller disk, is what the dump
/// has of the place where it was seen: where a disk hid it, that is how full the
/// disk was.  Hidden everywhere, it is as one that was mounted nowhere: its own
/// superblock says.
#[test]
fn a_hidden_one_isnt_as_full_as_what_hid_it() {
    let t = two_disks();
    let away = old_at("/", "/mnt/old");
    // In MiB, each mount's size and the space used there: sdl1 has 1 MiB in use.
    let dump = |mounts: &str, of_old: &[(u64, u64)]| {
        let mut v = hidden_dump(&t, &fstab_line(0x33, "/srv"), mounts, &[]);
        if let Some(Value::Arr(all)) = v.at_mut(&["storage", "mounts"]) {
            let sizes = [(4 << 20, 1); 2].iter().chain(of_old);
            for (e, (size, used)) in all.iter_mut().skip(1).zip(sizes) {
                e.put("size_bytes", size << 20);
                e.put("used_bytes", used << 20);
            }
        }
        v
    };
    let on = |v: &Value, mib: u64| {
        let x = crate::load::fit::verdict(v, "sdk", "sdq", mib << 20).to_json();
        let s = |k: &str| x.get_str(k).map(str::to_string);
        (
            s("mount"),
            x.get_u64("used_bytes").map(|n| n >> 20),
            s("verdict"),
        )
    };
    let says = |at: &str, used: Option<u64>, verdict: &str| {
        (Some(at.to_string()), used, Some(verdict.to_string()))
    };
    for (at, two) in [
        ("/srv", format!("{OLD}{NEW}")),
        ("/srv/data", BELOW.to_string()),
    ] {
        let v = dump(&format!("{two}{away}"), &[(60, 50)]);
        for v in [&v, &unrecorded(&v)] {
            assert_eq!(
                on(v, 40),
                says("/mnt/old", Some(50), "data_wont_fit"),
                "{at}"
            );
            assert_eq!(on(v, 100), says("/mnt/old", Some(50), "bigger"), "{at}");
        }
        let v = dump(&two, &[]);
        assert_eq!(on(&v, 100), says(at, None, "bigger"));
        // (`ext4`'s superblock counts no free blocks.)
        assert_eq!(on(&v, 40), says(at, Some(64), "data_wont_fit"));
        assert_eq!(on(&dump("", &[]), 40).1, Some(64));
    }
}

/// A dump from before bko-holt recorded what hides such a one tells it by the
/// order of its mounts, and by what each has for the size of its filesystem and
/// the space used on it: of a hidden one those are of what was seen there.
/// The plan is the one of the same machine's new dump then, but for what an
/// older one can't show.
#[test]
fn an_older_dump_tells_one_read_elsewhere_by_order_and_size() {
    let t = two_disks();
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    // In MiB: of the three disks, and of a memory filesystem.
    let (old, new, third, tmpfs) = ((60, 11), (60, 23), (60, 37), (1024, 0));
    let older = |v: &Value, sizes: &[(u64, u64)]| {
        let mut v = unrecorded(v);
        if let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) {
            for (e, (all, used)) in mounts.iter_mut().skip(1).zip(sizes) {
                e.put("size_bytes", all << 20);
                e.put("used_bytes", used << 20);
            }
        }
        v
    };
    let away = old_at("/", "/mnt/old");
    let below = format!("{BELOW}{away}");
    let back = |at: &str, over: &str| {
        let by = format!("/dev/sdl1 (ext4 \"new\") mounted over {over}");
        let says = back_at("/mnt/old", SDK1, at, &by, "goes back onto sdl1");
        says.replace(" was dumped,", &format!(" was dumped{AS_SHOWN},"))
    };
    let line = |at: &str| fstab_line(0x33, at);
    for (fstab, mounts, sizes, says) in [
        (
            line("/srv/data"),
            &below,
            vec![new, new, old],
            back("/srv/data", "/srv"),
        ),
        (line("/srv/data"), &below, vec![], back("/srv/data", "/srv")),
        (
            line("/srv"),
            &format!("{OLD}{NEW}{away}"),
            vec![new, new, old],
            back("/srv", "it"),
        ),
    ] {
        let v = hidden_dump(&t, &fstab, mounts, &[]);
        let (b, was) = (planned(&v), planned(&older(&v, &sizes)));
        assert!(same_plan(&b, &was), "{mounts}{:?}", places(&was));
        assert_eq!(places(&was)[1..], ["sds1 /srv", "sdr1 /mnt/old"]);
        assert_eq!(moved_notes(&was), [says], "{:?}", was.notes);
    }
    // sdk1 was seen at /srv/data after all, or not at /mnt/old either.
    let v = hidden_dump(&t, &line("/srv/data"), &below, &[]);
    for sizes in [[old, new, old], [new, new, tmpfs]] {
        let b = planned(&older(&v, &sizes));
        assert_eq!(places(&b)[1..], ["sds1 /srv", "sdr1 /srv/data"]);
        assert_eq!(left_out(&b), ["/mnt/old/**"]);
        assert!(same_plan(&b, &planned(&unmentioned(&v))));
    }
    // A memory filesystem isn't in the dump: only its size is.
    let mounts = "23 22 8:193 / /srv rw - ext4 /dev/sdm1 rw\n24 23 0:55 / /srv rw - tmpfs tmpfs rw\n25 22 8:193 / /mnt/old rw - ext4 /dev/sdm1 rw\n";
    let v = claimed(&hidden_dump(&t, &fstab_line(0x55, "/srv"), mounts, &[]));
    let b = planned(&older(&v, &[tmpfs, third]));
    for b in [&b, &planned(&v)] {
        assert_eq!(places(b)[1..], ["sdt1 /mnt/old"]);
        assert_eq!(left_out(b), ["/srv/**"]);
    }
    let what = "the ext4 \"third\" on sdm1";
    let says = back_at(
        "/mnt/old",
        what,
        "/srv",
        "a tmpfs mounted over it",
        "is left out of the restore",
    );
    assert_eq!(moved_notes(&planned(&v)), std::slice::from_ref(&says));
    let older_says = says.replace(", with a tmpfs mounted over it", AS_SHOWN);
    assert_eq!(moved_notes(&b), [older_says]);
    let b = planned(&older(&v, &[]));
    assert_eq!(places(&b)[1..], ["sdt1 /srv"]);
    // Both of sdk1's were hidden, one of them by what is over a directory above
    // it: it isn't taken to have been read there.
    let on = "24 23 8:161 / /srv/data rw - ext4 /dev/sdk1 rw\n25 23 8:177 / /srv rw - ext4 /dev/sdl1 rw\n";
    let beside = "23 22 8:161 / /srv/data rw - ext4 /dev/sdk1 rw\n24 22 8:161 / /srv rw - ext4 /dev/sdk1 rw\n25 24 8:177 / /srv rw - ext4 /dev/sdl1 rw\n";
    for mounts in [&format!("{OLD}{on}"), beside] {
        let v = hidden_dump(&t, &line("/srv"), mounts, &[]);
        assert_eq!(covers(&v).len(), 2, "{mounts}");
        for sizes in [vec![], vec![new, new, new]] {
            let b = planned(&older(&v, &sizes));
            assert!(same_plan(&b, &planned(&unmentioned(&v))), "{mounts}");
            assert_eq!(whats(&hidden_notes(&b)), [("covering", "sdl1")]);
        }
    }
    // Two were at /srv/data, both hidden: what was seen there is no disk's
    // that the dump has at that place.
    let mounts = "23 22 8:193 / /srv/data rw - ext4 /dev/sdm1 rw\n24 22 8:177 / /srv rw - ext4 /dev/sdl1 rw\n25 24 8:161 / /srv/data rw - ext4 /dev/sdk1 rw\n26 24 8:161 / /srv rw - ext4 /dev/sdk1 rw\n";
    let v = hidden_dump(&t, "", mounts, &[]);
    let b = planned(&older(&v, &[old, old, old, old]));
    assert_eq!(places(&b)[1..], ["sdr1 /srv"]);
    assert!(same_plan(&b, &planned(&v)) && left_out(&b).is_empty());
    let lost = [("covered", "sdm1"), ("covered", "sdl1")];
    assert_eq!(whats(&hidden_notes(&b)), lost);
}

/// Mounts as the kernel stacks them: each one's parent, by its place here, what
/// it is of, and where.  / is the first.
struct Stack(Vec<(usize, char, String)>);

impl Stack {
    fn new() -> Self {
        Self(vec![(usize::MAX, 'r', "/".to_string())])
    }

    /// The one that a look-up of AT ends at.
    fn top(&self, at: &str) -> usize {
        let dirs = at.match_indices('/').skip(1).map(|(i, _)| &at[..i]);
        dirs.chain([at]).fold(0, |on, dir| {
            let next = |on: &usize| {
                let mut all = self.0.iter();
                all.position(|(under, _, d)| under == on && d == dir)
            };
            std::iter::successors(Some(on), next).last().unwrap_or(on)
        })
    }

    fn mount(&mut self, what: char, at: &str) {
        self.0.push((self.top(at), what, at.to_string()));
    }

    /// Where WHAT is seen.
    fn seen(&self, what: char) -> Vec<&str> {
        let all = self.0.iter().enumerate();
        let its = all.filter(|(i, (_, w, at))| *w == what && self.top(at) == *i);
        its.map(|(_, (_, _, at))| at.as_str()).collect()
    }

    /// The lines of the mount table, but for /'s.
    fn table(&self) -> String {
        let line = |(i, (under, what, at)): (usize, &(usize, char, String))| {
            let fs = match what {
                't' => "0:55 / AT rw - tmpfs tmpfs rw".to_string(),
                d => format!(
                    "8:{} / AT rw - ext4 /dev/sd{d}1 rw",
                    (*d as u32 - 97) * 16 + 1
                ),
            };
            format!("{} {} {}\n", 22 + i, 22 + under, fs.replace("AT", at))
        };
        self.0.iter().enumerate().skip(1).map(line).collect()
    }
}

/// Whatever three disks and a memory filesystem hide of each other at three
/// places, and whatever fstab has there: a disk that was read at one place comes
/// back there, whole, where another hid it at a second one, unless the boot
/// stage needs either as fstab has it; and no disk loses its files without a
/// warning.  What the notes say of where the backup has them is so.
#[test]
fn no_disk_is_lost_in_silence_whatever_hides_which() {
    let t = two_disks();
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    let disks = [('k', 0x33), ('l', 0x44), ('m', 0x55)];
    let mut state = 1u64;
    let mut any = |n: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(state >> 33).unwrap() % n
    };
    let mut put_back = 0;
    for round in 0..300 {
        let at = if round % 3 == 2 {
            ["/boot", "/boot/data", "/mnt/x"]
        } else {
            ["/srv", "/srv/data", "/mnt/x"]
        };
        let mut was = Stack::new();
        for _ in 0..2 + any(3) {
            was.mount(['k', 'l', 'm', 'k', 'l', 'm', 't'][any(7)], at[any(3)]);
        }
        let lines: Vec<((char, u8), &str)> =
            (0..any(4)).map(|_| (disks[any(3)], at[any(3)])).collect();
        let fstab: String = lines
            .iter()
            .map(|((_, id), at)| fstab_line(*id, at))
            .collect();
        let shown = format!("{fstab}{}", was.table());
        let v = hidden_dump(&t, &fstab, &was.table(), &[]);
        // The backup reads each disk where it is seen, and nowhere else.
        let mut read: Vec<(String, &str)> = disks
            .iter()
            .flat_map(|(d, _)| {
                was.seen(*d)
                    .into_iter()
                    .map(move |at| (format!("sd{d}1"), at))
            })
            .collect();
        read.sort_by_key(|(_, at)| *at);
        assert_eq!(sources(&v)[1..], read, "{shown}");
        let b = planned(&v);
        // Dumps that had it at the places where it was hidden too are restored
        // the same way, but for what was seen there.
        let older = planned(&claimed(&v));
        assert_eq!(places(&older), places(&b), "{shown}");
        assert_eq!(hidden_notes(&older), hidden_notes(&b), "{shown}");
        let same = left_out(&older) == left_out(&b);
        assert!(!same || same_plan(&older, &b), "{shown}");
        let mut is = Stack::new();
        for p in &places(&b)[1..] {
            let (dev, at) = p.split_once(' ').unwrap();
            // (sdr1 is sdk1's, and so on.)
            is.mount(char::from(dev.as_bytes()[2] - 7), at);
        }
        let out = left_out(&b);
        // (One without `/**` leaves out the directory itself alone; the last that
        // matches counts.)
        let is_out = |at: &str| {
            let is_its = |(_, g): &(bool, String)| {
                let dir = g.strip_suffix("/**");
                dir.is_some_and(|dir| at == dir || at.starts_with(&format!("{dir}/")))
            };
            globs(&b)
                .iter()
                .rfind(|g| is_its(g))
                .is_some_and(|(out, _)| *out)
        };
        for (d, _) in disks {
            let read = was.seen(d);
            let back = |at: &&str| is.seen(d).contains(at) && !is_out(at);
            let of = |n: &&String| n.starts_with(&format!("sd{d}1: WARNING: "));
            let said: Vec<&String> = b.notes.iter().filter(of).collect();
            let is_back = read.iter().any(back);
            assert!(is_back || !said.is_empty(), "sd{d}1: {shown}{:#?}", b.notes);
            // Whether fstab has another at a place that the boot stage needs.
            let is_taken = |at: &str| {
                let mut here = lines.iter().filter(|(_, p)| *p == at);
                at.starts_with("/boot") && here.any(|((w, _), _)| *w != d)
            };
            let mut mounts = was.0.iter().filter(|(_, w, _)| *w == d);
            let is_hidden = mounts.any(|(_, _, at)| !read.contains(&at.as_str()));
            if is_hidden && read.iter().any(|at| !is_taken(at)) {
                assert!(is_back, "sd{d}1: {shown}{:?} {out:?}", places(&b));
                put_back += 1;
            }
            for n in said {
                let Some((_, under)) = n.split_once("so the backup has its files under ") else {
                    continue;
                };
                let (under, _) = under.split_once(", but the restore ").unwrap();
                assert!(read.contains(&under), "{shown}{n}");
            }
        }
        for n in moved_notes(&b) {
            if let Some((what, to)) = n.split_once(", but at ") {
                let (to, _) = to.split_once(", where the backup has its files").unwrap();
                let d = disks
                    .iter()
                    .find(|(d, _)| what.contains(&format!(" on sd{d}1")));
                assert!(was.seen(d.unwrap().0).contains(&to), "{shown}{n}");
                assert!(is.seen(d.unwrap().0).contains(&to), "{shown}{n}");
            }
        }
    }
    assert!(put_back > 25, "{put_back}");
}

/// Mounts that have no device number in the dump (all have one on Linux) go
/// by their devices: two filesystems aren't taken for one, which would leave
/// out a note, or make a false one.
#[test]
fn mounts_without_device_numbers_go_by_their_devices() {
    let t = two_disks();
    let numberless = |v: &Value, all: bool| {
        let mut v = v.clone();
        if let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) {
            for m in mounts.iter_mut().skip(if all { 0 } else { 2 }) {
                m.put("devno", Value::Null);
            }
        }
        v
    };
    let both = format!("{OLD}{NEW}");
    let twice = format!(
        "{}26 22 8:161 / /srv rw - ext4 /dev/sdk1 rw\n27 26 8:177 / /srv/data rw - ext4 /dev/sdl1 rw\n",
        old_at("/", "/mnt/old")
    );
    let (covered, covering) = (("covered", "sdk1"), ("covering", "sdl1"));
    for (fstab, mounts, all, says) in [
        (String::new(), &both, true, vec![covered]),
        (
            fstab_line(0x33, "/srv"),
            &both,
            true,
            vec![covered, covering],
        ),
        // (sdk1 as it was at /mnt/old has its number.)
        (fstab_line(0x33, "/mnt/old"), &twice, false, vec![]),
    ] {
        let v = hidden_dump(&t, &fstab, mounts, &[]);
        let told = |v: &Value| -> Vec<String> {
            let notes = hidden_notes(&planned(v));
            assert_eq!(whats(&notes), says, "{fstab}{mounts}{notes:?}");
            notes.into_iter().map(|n| n.text).collect()
        };
        let as_ever = told(&v);
        let v = numberless(&v, all);
        assert_eq!(told(&v), as_ever, "{fstab}{mounts}");
        let by_order: Vec<String> = as_ever.iter().map(|n| as_older(n)).collect();
        assert_eq!(told(&unrecorded(&v)), by_order, "{fstab}{mounts}");
    }
}

/// An older dump's hidden mounts are found once for a plan, and only among
/// those that share a place: a machine with thousands of mounts (datasets,
/// containers) isn't kept waiting for them.
#[test]
fn thousands_of_mounts_are_no_matter() {
    let t = two_disks();
    let mut v = unrecorded(&hidden_dump(&t, "", &format!("{OLD}{NEW}"), &[]));
    let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) else {
        unreachable!()
    };
    for i in 0..10_000 {
        let mut m = mounts[0].clone();
        for (k, x) in [("target", "/tank/"), ("source", "tank/"), ("devno", "0:9")] {
            m.put(k, format!("{x}{i}"));
        }
        m.put("fstype", "zfs");
        m.put("device", Value::Null);
        mounts.push(m);
    }
    let start = std::time::Instant::now();
    let n = hidden_notes(&planned(&v));
    let took = start.elapsed().as_secs();
    assert_eq!(whats(&n), [("covered", "sdk1")]);
    assert!(took < 20, "{took} s, not one or two");
}

/// fstab has the hidden one at another place, where nothing was mounted: it isn't
/// mounted there for the restore, and what the backup has there, the root's own,
/// goes back into the root.
#[test]
fn a_hidden_disk_gets_nothing_of_what_was_at_fstabs_place_for_it() {
    let t = two_disks();
    let v = hidden_dump(&t, &fstab_line(0x33, "/data"), &format!("{OLD}{NEW}"), &[]);
    let b = planned(&v);
    assert_eq!(places(&b)[1..], ["sds1 /srv"]);
    let n = hidden_notes(&b);
    let start = "sdk1: WARNING: its ext4 \"old\" is made anew, EMPTY: it was mounted at /srv, with ";
    assert!(n.len() == 1 && n[0].text.starts_with(start), "{n:?}");
    let says = "fstab's /data (sdk1) wasn't mounted, as fstab spells it, when the source was dumped: the backup has none of its files, so it is made empty and not mounted for the restore; what the backup has under /data is as a rule the filesystem below's own, and goes back there; the restored system mounts sdk1 there, as fstab says, and those files are then below it, on sda1";
    assert!(b.notes.iter().any(|n| n == says), "{:#?}", b.notes);
}

/// An overlay whose layers are directories in the disk that it hides shows
/// what they hold: only the rest of the disk is in no backup.
#[test]
fn an_overlay_of_directories_in_the_hidden_disk_has_part_of_it() {
    let t = two_disks();
    let over = |at: &str, layers: &str| {
        format!("24 23 0:58 / {at} rw - overlay overlay rw,{layers},workdir=/w\n")
    };
    for (mounts, at, by) in [
        (
            format!("{OLD}{}", over("/srv", "lowerdir=/srv/base,upperdir=/up")),
            "/srv",
            "an overlay mounted over it",
        ),
        (
            format!("{OLD}{}", over("/srv", "lowerdir=/a:/b,upperdir=/srv/up")),
            "/srv",
            "an overlay mounted over it",
        ),
        (
            format!(
                "23 22 8:161 / /srv/data rw - ext4 /dev/sdk1 rw\n{}",
                over("/srv", "lowerdir=/srv/data/base:/srv").replace("24 23", "24 22"),
            ),
            "/srv/data",
            "an overlay mounted over /srv",
        ),
    ] {
        let v = hidden_dump(&t, "", &mounts, &[]);
        let said = hidden_warnings(&v);
        assert!(
            said.len() == 1
                && said[0].contains(": no backup of files has the rest of what is on it, and "),
            "{said:?}"
        );
        assert!(covers(&v)[0].1.ends_with(r#","seen":"part"}"#));
        let b = planned(&v);
        let n = hidden_notes(&b);
        let says = gets_files(at, by, EITHER)
            .replace("without the files", "with only part of the files")
            .replace("has those", "has the rest of what was on it");
        assert_eq!((n.len(), &n[0].text), (1, &says));
        let part = format!("with {by}, and not the rest of its own, which aren't in the backup;");
        assert!(b.notes.iter().any(|n| n.contains(&part)), "{:?}", b.notes);
    }
}

/// A view of its own place, a bindfs or a union in user space that has the
/// place as a branch, shows the disk below it: the backup has its files.  Its
/// source there is the view, though, which no restore mounts.  So without
/// fstab's line for the disk they go into the directory, or onto what another
/// line mounts there, and load says so.
#[test]
fn a_disk_seen_through_a_view_of_its_place_has_its_files_in_the_backup() {
    let t = two_disks();
    let over = |fs: &str| format!("24 23 0:61 / /srv rw - {fs} rw\n");
    let goes = |over: &str, but: &str| {
        let says = goes_onto(over, but).replace("sdl1: ", "sdk1: ");
        says.replace("\"new\" is", "\"old\" is")
    };
    let nothing = "nothing at /srv, so they don't go back on it";
    let line = "sdl1 there (fstab's line for /srv), and they go onto that";
    // (sdl1, mounted nowhere, is refused in place for that.)
    let disks = [("sda", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
    let (on, args) = (itself(&t, &disks), in_place(&disks));
    for (source, over) in [
        ("/srv", over("fuse.bindfs /srv")),
        ("/srv/", over("fuse.gocryptfs /srv/")),
        ("/srv:/mnt/b", over("fuse.mergerfs /srv:/mnt/b")),
        ("/mnt/b;/srv", over("fuse.mhddfs /mnt/b;/srv")),
        (
            "/srv",
            over("fuse.bindfs /srv") + "25 24 0:62 / /srv rw - fuse.bindfs /srv rw\n",
        ),
    ] {
        for (fstab, says) in [
            (String::new(), Some(goes("", nothing))),
            (fstab_line(0x33, "/srv"), None),
            (fstab_line(0x44, "/srv"), Some(goes("", line))),
        ] {
            let v = hidden_dump(&t, &fstab, &format!("{OLD}{over}"), &[]);
            assert!(hidden_warnings(&v).is_empty() && covers(&v).is_empty());
            assert!(sources(&v).contains(&(source.to_string(), "/srv")));
            for v in [&v, &unrecorded(&v)] {
                let b = planned(v);
                let notes = hidden_notes(&b).into_iter().map(|n| n.text);
                assert_eq!(
                    notes.collect::<Vec<_>>(),
                    says.iter().cloned().collect::<Vec<_>>(),
                    "{fstab}{over}"
                );
                let refused = only_copies(v, &on, &args, &[]);
                let of: Vec<_> = refused.iter().map(|p| p.str_field("dev")).collect();
                assert_eq!(of, [Some("sdl1")], "{fstab}{over}");
            }
        }
    }
    // Read at another place too, it comes back from there, and what a union has
    // under /srv, the files of its other branch as well, is left out.
    for fs in ["fuse.mergerfs /srv:/mnt/b", "fuse.mhddfs /mnt/b;/srv"] {
        let mounts = format!("{OLD}{}{}", over(fs), old_at("/", "/mnt/old"));
        let v = hidden_dump(&t, &fstab_line(0x33, "/srv"), &mounts, &[]);
        for v in [&v, &unrecorded(&v)] {
            let b = planned(v);
            assert_eq!(places(&b)[1..], ["sdr1 /mnt/old"], "{fs}");
            assert_eq!(left_out(&b), ["/srv/**"], "{fs}");
        }
    }
}

/// A btrfs's top level under a union that has its place as a branch isn't taken
/// for one whose subvolumes were read elsewhere: it stays where fstab has it.
#[test]
fn a_btrfs_under_a_union_of_its_place_stays_there() {
    let mut img = btrfs::sample::image("pool", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    for (b, i) in img[0x10020..0x10030].iter_mut().zip(0xe0u8..) {
        *b = i;
    }
    let t = machine(
        "not-in-backup-top",
        "UUID=e0e1e2e3-e4e5-e6e7-e8e9-eaebecedeeef /srv btrfs defaults 0 0\n",
        "23 22 0:33 / /srv rw - btrfs /dev/sdk1 rw,subvolid=5,subvol=/\n24 23 0:61 / /srv rw - fuse.mergerfs /srv:/mnt/b rw\n",
    );
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&img));
    let v = dump(&t, FakeRunner::default(), &[]);
    assert!(hidden_warnings(&v).is_empty() && covers(&v).is_empty());
    let b = planned(&v);
    assert_eq!(places(&b)[1..], ["sdr1 /srv"], "{:?}", b.notes);
    assert!(left_out(&b).is_empty() && hidden_notes(&b).is_empty());
}

/// A union of directories in the disk that it hides has only what is in them,
/// as an overlay has.  One that names others, or that mergerfs named itself,
/// without what all the paths begin with, isn't known to have any.  Nor has one
/// what is below another disk at its place: that one was its branch.
#[test]
fn a_view_of_a_place_shows_only_what_was_seen_there() {
    let t = two_disks();
    let srv = |id: &str, fs: &str| format!("{id} 0:61 / /srv rw - {fs} rw\n");
    let part = r#","seen":"part"}"#;
    for (over, has_part) in [
        (srv("24 23", "fuse.mergerfs /srv/a:/srv/b"), true),
        (srv("24 23", "fuse.mergerfs /mnt/a:/mnt/b"), false),
        (srv("24 23", "fuse.mergerfs srv:mnt/b"), false),
        (srv("24 23", "fuse.sshfs nas:/srv"), false),
        (
            format!("{NEW}{}", srv("25 24", "fuse.mergerfs /srv:/mnt/b")),
            false,
        ),
        (
            format!(
                "24 23 0:55 / /srv rw - tmpfs tmpfs rw\n{}",
                srv("25 24", "fuse.bindfs /srv")
            ),
            false,
        ),
        (
            format!(
                "{NEW}{}",
                srv("25 24", "overlay overlay rw,lowerdir=/srv/a:/b,ro")
            ),
            false,
        ),
    ] {
        let v = hidden_dump(&t, "", &format!("{OLD}{over}"), &[]);
        let said = hidden_warnings(&v);
        assert!(said[0].starts_with("sdk1 "), "{said:?}");
        let rest = said[0].contains(": no backup of files has the rest of what is on it, and ");
        assert_eq!(rest, has_part, "{said:?}");
        assert_eq!(covers(&v)[0].1.ends_with(part), has_part, "{over}");
        // Nor is it said that its files go elsewhere.
        let notes = hidden_notes(&planned(&v));
        let mut said = whats(&notes);
        said.retain(|(_, dev)| *dev == "sdk1");
        assert_eq!(said, [("covered", "sdk1")], "{over}");
    }
}

/// --pools leaves out the pool that hid a disk, and what the backup has of
/// it: nothing goes onto the disk, though it is mounted at the place.
#[test]
fn a_left_out_pool_that_hid_a_disk_gives_it_nothing() {
    let t = two_disks();
    let media = pool("media", 555, 0, "sdm1");
    pool_disk(&t, "sdm", (8, 192), &media);
    pool_disk(&t, "sdn", (8, 208), &pool("tank", 888, 0, "sdn1"));
    let row = |name: &str, at: &str| {
        format!(
            "{name}\tfilesystem\t900\t2000\t900\t{at}\ton\tyes\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\n"
        )
    };
    let of_media = |k: &str| k.replace("tank", "media");
    let get = "zpool get -H -p -o property,value,source all tank";
    let status = "zpool status -j --json-int -P tank";
    let state = |name: &str, dev: &str| {
        format!(
            r#"{{"pools": {{"{name}": {{"name": "{name}", "state": "ONLINE", "vdevs": {{"{name}": {{"name": "{name}", "vdev_type": "root", "vdevs": {{"/dev/{dev}": {{"name": "/dev/{dev}", "vdev_type": "disk", "path": "/dev/{dev}"}}}}}}}}}}}}}}"#
        )
    };
    let runner = imported("tank", 888, "sdn1")
        .with("zpool list -H -o name", "tank\nmedia\n")
        .with(
            &of_media(get),
            "size\t1000\t-\nguid\t555\t-\nashift\t12\tlocal\n",
        )
        .with(&of_media(status), &state("media", "sdm1"))
        .with(
            ZFS_LIST,
            &[row("media", "/srv"), row("tank", "/tank")].concat(),
        );
    t.file(
        "/etc/fstab",
        format!("UUID={} / ext4 defaults 0 1\n{}", uuid(0x11), fstab_line(0x33, "/srv")),
    )
    .file(
        "/proc/self/mountinfo",
        format!("22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n{OLD}24 23 0:50 / /srv rw - zfs media rw\n25 22 0:51 / /tank rw - zfs tank rw\n"),
    );
    let v = run(&t, true, runner);
    let said = hidden_warnings(&v);
    assert!(
        said.len() == 1 && said[0].contains(" hidden there by media (zfs), "),
        "{said:?}"
    );
    let layout = Layout::from_json(v).unwrap();
    let only = layout.only_pools(&["tank".to_string()]);
    assert_eq!(only.problems, Vec::<String>::new());
    let to = ["sda", "sdk", "sdl", "sdn"].iter().zip("qrst".chars());
    let mapping = Mapping {
        pairs: to
            .map(|(d, to)| (d.to_string(), format!("sd{to}")))
            .collect(),
        ..Default::default()
    };
    let args = ["l.json", "--repo", "/r"].map(String::from);
    let Ok(Parsed::Run(opts)) = parse_args(&args) else {
        unreachable!()
    };
    let b = crate::load::commands::build(&only.layout, &opts, &mapping);
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(
        places(&b).contains(&"sdr1 /srv".to_string()),
        "{:?}",
        places(&b)
    );
    let rest: Vec<String> = b.stage(Stage::Restore).iter().map(Cmd::shell).collect();
    assert!(rest.iter().any(|c| c.contains("\n!/srv/**\n")), "{rest:?}");
    let n = hidden_notes(&b);
    let by = "media (zfs) mounted over it";
    assert_eq!((n.len(), &n[0].text), (1, &comes_empty("/srv", by, OTHER)));
}

/// Of a filesystem whose files the restore leaves out it says that they are to be
/// restored by hand, not copied from where they aren't: a dataset, mounted by
/// hand over a disk that is mounted where it was read.
#[test]
fn what_the_restore_leaves_out_is_to_be_restored_by_hand() {
    let t = two_disks();
    pool_disk(&t, "sdn", (8, 208), &pool("tank", 888, 0, "sdn1"));
    let old = [
        old_at("/", "/srv/data"),
        old_at("/", "/mnt/old").replace("25 22", "26 22"),
    ];
    let set = "27 25 0:51 / /srv/data rw - zfs tank rw\n";
    hidden_dump(
        &t,
        &fstab_line(0x33, "/srv/data"),
        &(old.concat() + set),
        &[],
    );
    let row = "tank\tfilesystem\t900\t2000\t900\t/tank\ton\tyes\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\n";
    let v = run(&t, true, imported("tank", 888, "sdn1").with(ZFS_LIST, row));
    let b = planned(&v);
    assert!(
        left_out(&b).contains(&"/srv/data/**".to_string()),
        "{:?}",
        left_out(&b)
    );
    let n = hidden_notes(&b);
    assert!(
        whats(&n) == [("covering", "tank")]
            && n[0].text.ends_with(" so the backup has its files under /srv/data, but the restore leaves those out; to have them on it again, restore them onto it by hand afterwards"),
        "{n:?}"
    );
}

/// On other disks only words: the plan of a dump with a hidden filesystem is
/// the one it had without them, its problems, commands and exit status.  There
/// is nothing to accept, but `--accept-empty` may name it all the same, as it
/// may one that was mounted nowhere.
#[test]
fn a_hidden_filesystem_is_no_problem_on_other_disks() {
    let t = two_disks();
    let on = rescue(&["vdc", "vdd", "vde"]);
    let maps = ["--map", "sda=vdc", "--map", "sdk=vdd", "--map", "sdl=vde"];
    let same = format!("{OLD}{NEW}");
    for (fstab, mounts) in [
        (String::new(), same.as_str()),
        (fstab_line(0x33, "/srv"), &same),
        (fstab_line(0x33, "/srv/data"), BELOW),
    ] {
        let v = hidden_dump(&t, &fstab, mounts, &[]);
        let quiet = unmentioned(&v);
        let (b, was) = (planned(&v), planned(&quiet));
        let covered = |b: &Built| whats(&hidden_notes(b)).contains(&("covered", "sdk1"));
        assert!(covered(&b), "{fstab}: {:?}", b.notes);
        assert!(hidden_notes(&was).is_empty(), "{fstab}: {:?}", was.notes);
        assert!(same_plan(&b, &was) && was.unbacked.is_empty(), "{fstab}");
        for (v, said) in [(&v, true), (&quiet, false)] {
            let (code, text) = load(v, &on, &maps);
            assert_eq!(code, crate::load::EXIT_OK, "{text}");
            assert_eq!(
                text.contains("sdk1: WARNING: its ext4 \"old\" is made anew"),
                said,
                "{text}"
            );
            for (dev, taken) in [("sdk1", said), ("sdl1", false)] {
                let mut args = maps.to_vec();
                args.extend(["--accept-empty", dev]);
                let (code, text) = load(v, &on, &args);
                assert_eq!(code == crate::load::EXIT_OK, taken, "{dev}: {text}");
            }
        }
    }
}

/// A filesystem on a whole disk, with no partition table, is as one on a
/// partition: hidden, hidden but read elsewhere, and mounted nowhere, in the
/// dump, the plan, and a restore onto the disks it is on.
#[test]
fn a_whole_disks_filesystem_is_as_a_partitions() {
    let machine = |whole: bool| {
        let t = machine("not-in-backup-disks", "", "");
        for (d, nr, id, label) in [("sdk", 160, 0x33, "old"), ("sdl", 176, 0x44, "new")] {
            let fs = ext4(id, label);
            data_disk(&t, d, (8, nr), &if whole { fs } else { mbr_disk(&fs) });
        }
        t
    };
    let whole = |s: &str| {
        ["sdk", "sdl", "vdd", "vde", "sdr", "sds"]
            .iter()
            .fold(s.to_string(), |s, d| s.replace(&format!("{d}1"), d))
            .replace(" 8:161 ", " 8:160 ")
            .replace(" 8:177 ", " 8:176 ")
    };
    let disks = [("sda", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
    let args = in_place(&disks);
    let line = fstab_line(0x33, "/srv");
    let away = old_at("/", "/mnt/old");
    let mut refused = Vec::new();
    for (fstab, mounts) in [
        (String::new(), format!("{OLD}{NEW}")),
        (line.clone(), format!("{OLD}{NEW}")),
        (line.clone(), BELOW.to_string()),
        (line.clone(), format!("{OLD}{NEW}{away}")),
        (line, String::new()),
        (String::new(), NEW.replace("24 23", "24 22")),
    ] {
        let [part, disk] = [false, true].map(|is_whole| {
            let t = machine(is_whole);
            let of = |s: &str| if is_whole { whole(s) } else { s.to_string() };
            let v = hidden_dump(&t, &fstab, &of(mounts.as_str()), &[]);
            let warnings: Vec<String> = hidden_warnings(&v).iter().map(|w| whole(w)).collect();
            let b = planned(&v);
            let notes = [hidden_notes(&b), not_restored(&b)].concat();
            let notes = notes.iter().map(|n| whole(&n.text));
            let notes: Vec<String> = notes.chain(moved_notes(&b).iter().map(|n| whole(n))).collect();
            let places: Vec<String> = places(&b).iter().map(|p| whole(p)).collect();
            let only = only_copies(&v, &itself(&t, &disks), &args, &[]);
            let only: Vec<String> = only.iter().map(|p| whole(&p.text)).collect();
            (warnings, notes, places, only)
        });
        assert_eq!(part, disk, "{fstab}{mounts}");
        refused.push(disk.3.len());
    }
    assert_eq!(refused, [1, 1, 1, 0, 2, 1]);
}

/// On the source's own disks the restore would erase the only copy of what is
/// on a hidden filesystem: `only_copy`, exit 4, which says what hid it, and
/// what to do about it as the note does.  `--accept-empty sdk1` leads to the
/// plan there was.  Not so of the one that hid it, whose files are in the
/// backup.
#[test]
fn restored_in_place_a_hidden_filesystem_is_refused() {
    use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
    let t = two_disks();
    let disks = [("sda", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
    let (on, args) = (itself(&t, &disks), in_place(&disks));
    let both = format!("{OLD}{NEW}");
    let tmpfs = format!("{OLD}24 23 0:55 / /srv rw - tmpfs tmpfs rw\n");
    let by = "at /srv, with /dev/sdl1 (ext4 \"new\") mounted over it";
    let above = "at /srv/data, with /dev/sdl1 (ext4 \"new\") mounted over /srv";
    let memory = "at /srv, with a tmpfs mounted over it";
    // The restore needs /boot/data where fstab has it, and sdl1 would hide it
    // there next.
    let in_boot = "23 22 8:161 / /boot/data rw - ext4 /dev/sdk1 rw\n24 22 0:55 / /boot rw - tmpfs tmpfs rw\n25 24 8:177 / /boot/data rw - ext4 /dev/sdl1 rw\n";
    let (old, new) = (fstab_line(0x33, "/srv"), fstab_line(0x44, "/srv"));
    for (fstab, mounts, mount, at, way) in [
        ("", both.as_str(), "", by, ONE),
        (&old, &both, "/srv", by, OTHER),
        (&new, &both, "", by, ELSEWHERE),
        ("", BELOW, "", above, ONE),
        ("", &tmpfs, "", memory, EITHER),
        (&new, &tmpfs, "", memory, ELSEWHERE),
        (
            &fstab_line(0x33, "/boot/data"),
            in_boot,
            "/boot/data",
            "at /boot/data, with a tmpfs mounted over /boot",
            "",
        ),
    ] {
        let v = hidden_dump(&t, fstab, mounts, &[]);
        let mut args = args.clone();
        if !mounts.contains("sdl1") {
            // (Mounted nowhere there, sdl1 is refused for that.)
            args.extend(["--accept-empty".to_string(), "sdl1".to_string()]);
        }
        let p = only_copies(&v, &on, &args, &[]);
        let told = Some(way).filter(|w| !w.is_empty());
        assert_eq!(why_and_way(&p[0]), ("hidden", told), "{fstab}{mounts}");
        let way = if way.is_empty() {
            "back it up another way (or copy off what it holds), then give --accept-empty sdk1 to restore onto /dev/vdd without them".to_string()
        } else {
            format!(
                "{way}, then dump and back up again (or copy off what it holds) before restoring onto /dev/vdd, or give --accept-empty sdk1 to restore without them"
            )
        };
        assert_eq!(p.len(), 1, "{fstab}{mounts}{p:?}");
        assert_eq!(
            p[0].text,
            format!(
                "sdk1: its ext4 \"old\" is on /dev/vdd1 right now, as the dump found it, but it was hidden when the dump was made, mounted {at}, so no backup of files has what is on it: this is its only copy, and the restore would erase it and make it anew without those files; {way}"
            )
        );
        let field = |k: &str| p[0].str_field(k).unwrap_or("none");
        assert_eq!(
            ["dev", "target", "type", "mount"].map(field),
            ["sdk1", "vdd", "ext4", mount]
        );
        // The note is there as well, and says the same of what to do.
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, text) = load(&v, &on, &args);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{text}");
        assert!(text.contains(&p[0].text), "{text}");
        assert!(text.contains("sdk1: WARNING: its ext4 \"old\" is made anew"));
        let accept = [&args[..], &["--accept-empty", "sdk1"]].concat();
        let (code, text) = load(&v, &on, &accept);
        assert_eq!(code, EXIT_OK, "{text}");
        assert!(text.contains("sdk1: WARNING: its ext4 \"old\" is made anew"));
        let (code, was) = load(&unmentioned(&v), &on, &args);
        assert_eq!(code, EXIT_OK, "{was}");
        // (The notes go by what was seen there.)
        let run = |text: &str| -> Vec<String> {
            let lines = text.lines().filter(|l| !l.starts_with("#   - "));
            lines.map(str::to_string).collect()
        };
        assert!(run(&was).iter().all(|l| run(&text).contains(l)), "{text}");
    }
    // Without the tmpfs sdl1, which the restore mounts at /mnt/new, would hide it.
    let between = format!("{both}27 24 0:55 / /srv rw - tmpfs tmpfs rw\n");
    let between = format!("{between}{}", new_at("/", "/mnt/new"));
    let p = only_copies(&hidden_dump(&t, "", &between, &[]), &on, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(why_and_way(&p[0]), ("hidden", Some(ELSEWHERE)));
}

/// Only where a target holds it as the dump found it, in a run that would make
/// it anew: not on a blank disk, nor over an earlier restore's, which has its
/// UUID but was made later, nor in a run of a later stage.  One that has all
/// its files in the backup isn't refused, wherever it was hidden, and whether
/// they go back onto it (/boot is fstab's) or not.
#[test]
fn only_what_the_target_holds_as_it_was_is_refused() {
    let t = two_disks();
    let made = |at: u32| {
        let mut fs = ext4(0x33, "old");
        fs[1024 + 264..1024 + 268].copy_from_slice(&at.to_le_bytes());
        mbr_disk(&fs)
    };
    data_disk(&t, "sdk", (8, 160), &made(1_765_000_000));
    let disks = [("sda", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
    let args = in_place(&disks);
    let on = itself(&t, &disks);
    let v = hidden_dump(&t, "", &format!("{OLD}{NEW}"), &[]);
    let count = |on: &Tree, more: &[&str]| only_copies(&v, on, &args, more).len();
    assert_eq!(count(&on, &[]), 1);
    assert_eq!(count(&on, &["--only", "format"]), 1);
    assert_eq!(count(&on, &["--only", "mount"]), 0);
    for other in [made(1_765_086_400), vec![0u8; 72 * MIB]] {
        data_disk(&t, "sdk", (8, 160), &other);
        assert_eq!(count(&itself(&t, &disks), &[]), 0);
    }
    data_disk(&t, "sdk", (8, 160), &made(1_765_000_000));
    let away = old_at("/", "/mnt/old");
    for (fstab, mounts) in [
        (String::new(), format!("{OLD}{NEW}{away}")),
        (fstab_line(0x33, "/srv/data"), format!("{BELOW}{away}")),
        (
            fstab_line(0x33, "/boot/data"),
            format!("{BELOW}{away}").replace("/srv", "/boot"),
        ),
    ] {
        let v = hidden_dump(&t, &fstab, &mounts, &[]);
        assert_eq!(only_copies(&v, &on, &args, &[]).len(), 0, "{mounts}");
    }
}

/// An XFS "old" of 64 MiB made at MADE, with USED inodes and as many blocks in
/// use; at 0: one that doesn't show when (a v4).
fn xfs_of(made: u64, used: u64) -> Vec<u8> {
    let mut fs = xfs::sample::made("old", made, used);
    fs[8..16].copy_from_slice(&16_384u64.to_be_bytes());
    fs[84..88].copy_from_slice(&4096u32.to_be_bytes());
    // (And a log that fits in a group: the sample's is as big as the disk.)
    fs[96..100].copy_from_slice(&1024u32.to_be_bytes());
    fs[144..152].copy_from_slice(&(16_384 - used).to_be_bytes());
    if made == 0 {
        fs.truncate(65536);
    }
    fs
}

/// A btrfs "old" of 64 MiB at GENERATION, with USED bytes in use, and a UUID
/// of its own.
fn btrfs_of(generation: u64, used: u64) -> Vec<u8> {
    let mut fs = btrfs::sample::image("old", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    let s = &mut fs[0x10000..];
    s[0x20..0x30].fill(0x33);
    s[0x48..0x50].copy_from_slice(&generation.to_le_bytes());
    s[0x70..0x78].copy_from_slice(&(64 * MIB as u64).to_le_bytes());
    s[0x78..0x80].copy_from_slice(&used.to_le_bytes());
    fs
}

/// The start of an exFAT of 64 MiB.
fn exfat() -> Vec<u8> {
    let mut b = vec![0u8; 65536];
    b[3..11].copy_from_slice(b"EXFAT   ");
    b[72..80].copy_from_slice(&SECTORS.to_le_bytes());
    b[100..104].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    b[105] = 1;
    b[108..110].copy_from_slice(&[9, 3]);
    b[510..512].copy_from_slice(&[0x55, 0xaa]);
    b
}

/// A FAT "OLD" with FILES in it.
fn fat_with(files: &[Node]) -> Vec<u8> {
    fat16(20_000, 7, "OLD", files)
}

/// What `only_copy` says of a filesystem that a target holds: that it is the
/// dump's, that it may be, and that it is a FAT with files on it.
const FOUND: &str = ", as the dump found it";
const UNSURE: &str = " (or one that a restore has made there since: it doesn't show which)";
const WITH_FILES: &str = ", with files on it";
/// Not the dump's, but it doesn't show that nothing came onto it since: that is
/// refused where the filesystem was mounted nowhere, `UNSURE`.
const NEWER: &str = "newer";

/// A filesystem as the dump found it and as a target holds it: the type it is
/// mounted as, the two, a field that an older dump doesn't have, and what is
/// said of it ("": it isn't refused; or `NEWER`).
type Again = (&'static str, Vec<u8>, Vec<u8>, &'static str, &'static str);

fn found_again() -> Vec<Again> {
    // An ext's creation time and free blocks, an XFS's and its inodes in use,
    // and a btrfs's generation and bytes in use.
    type Figures = (&'static str, [u64; 2], [u64; 2], &'static str, &'static str);
    const MADE: u64 = 1_765_000_000;
    const DAY: u64 = 86_400;
    let figures: [Figures; 23] = [
        // A file less than at the dump.
        ("ext4", [MADE, 100], [MADE, 200], "", FOUND),
        ("xfs", [MADE, 900], [MADE, 800], "", FOUND),
        ("btrfs", [51234, 9000], [51240, 8000], "", FOUND),
        // An earlier restore's, as it was made, and in use since.
        ("xfs", [MADE, 900], [MADE + DAY, 3], "", ""),
        ("btrfs", [51234, 9000], [9, 100], "", NEWER),
        ("ext4", [MADE, 200], [MADE + DAY, 100], "", ""),
        // (Or the dump's own, which xfs_repair gave a new root inode.)
        ("xfs", [MADE, 900], [MADE + DAY, 950], "", UNSURE),
        ("xfs", [MADE, 3], [MADE + DAY, 3], "", NEWER),
        ("btrfs", [51234, 9000], [187, 9500], "", NEWER),
        // A young one, which a restore's soon outgrows.
        ("btrfs", [10, 9000], [10, 9000], "", UNSURE),
        ("btrfs", [10, 9000], [14, 100], "", UNSURE),
        ("btrfs", [10, 9000], [9, 100], "", NEWER),
        // Nothing tells when it was made: one with files on it is refused.
        ("xfs", [0, 900], [0, 800], "", UNSURE),
        ("xfs", [0, 900], [0, 3], "", ""),
        ("xfs", [0, 3], [0, 3], "", UNSURE),
        ("xfs", [MADE, 900], [MADE, 900], "mkfs_time", UNSURE),
        ("xfs", [MADE, 900], [MADE + DAY, 3], "mkfs_time", ""),
        ("btrfs", [51234, 9000], [9, 100], "generation", UNSURE),
        ("ext4", [MADE, 100], [MADE, 100], "mkfs_time", UNSURE),
        ("ext4", [MADE, 100], [MADE + DAY, 200], "mkfs_time", UNSURE),
        // (mke2fs gives every one a time: that without isn't a restore's.)
        ("ext4", [0, 100], [0, 200], "", FOUND),
        ("ext4", [0, 200], [MADE, 100], "", NEWER),
        ("ext4", [MADE, 100], [0, 100], "", NEWER),
    ];
    let ext = |made: u64, free: u64| {
        let mut fs = ext4(0x33, "old");
        for (at, figure) in [(12, free), (264, made)] {
            let figure = u32::try_from(figure).unwrap();
            fs[1024 + at..][..4].copy_from_slice(&figure.to_le_bytes());
        }
        fs
    };
    let image = |ty: &str, [first, second]: [u64; 2]| match ty {
        "ext4" => ext(first, second),
        "xfs" => xfs_of(first, second),
        _ => btrfs_of(first, second),
    };
    let figures = figures.into_iter();
    let mut all: Vec<_> = figures
        .map(|(ty, was, now, lacks, says)| (ty, image(ty, was), image(ty, now), lacks, says))
        .collect();
    let bcachefs = |internal: u8| {
        let mut fs = bcachefs::sample::image("old", 0);
        fs[4096 + 40] = internal;
        fs
    };
    let f2fs = || f2fs::sample::image("old", 0);
    let mine = || fat_with(&[file("a.txt", "mine")]);
    all.extend([
        ("bcachefs", bcachefs(1), bcachefs(1), "", FOUND),
        ("bcachefs", bcachefs(1), bcachefs(2), "", NEWER),
        // Load makes neither of these, and the others show nothing.
        ("ntfs3", ntfs(), ntfs(), "", FOUND),
        ("exfat", exfat(), exfat(), "", FOUND),
        ("f2fs", f2fs(), f2fs(), "", UNSURE),
        ("vfat", mine(), mine(), "", UNSURE),
        ("vfat", mine(), fat_with(&[]), "", NEWER),
    ]);
    all
}

/// Which filesystem of the same type and UUID on a target is the dump's, and
/// which one a restore has made since: a mounted one uses less now and then,
/// and an earlier restore's more than the dump's did.  By what a new one has
/// anew; with nothing to tell them apart by, it is refused, in words that
/// don't claim that it is the dump's.
#[test]
fn what_a_restore_made_anew_is_told_from_the_dumps_own() {
    let disks = [("sda", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
    let args = in_place(&disks);
    let accept = ["--accept-empty", "sdk1"];
    let t = two_disks();
    let on = itself(&t, &disks);
    for (i, (ty, was, now, lacks, says)) in found_again().into_iter().enumerate() {
        let old = match ty {
            "btrfs" => {
                "23 22 0:77 / /srv rw - btrfs /dev/sdk1 rw,subvolid=5,subvol=/\n".to_string()
            }
            _ => OLD.replace("ext4", ty),
        };
        for (mounts, hidden) in [(format!("{old}{NEW}"), true), (String::new(), false)] {
            std::fs::write(t.p("/dev/sdk1"), &was).unwrap();
            let mut v = hidden_dump(&t, "", &mounts, &[]);
            let of = ["storage", "disks", "1", "partitions", "0", "content"];
            assert!(v.at(&of).and_then(|c| c.get_str("type")).is_some());
            if !lacks.is_empty() {
                set_in(&mut v, &[&of[..], &[lacks]].concat(), Value::Null);
            }
            std::fs::write(on.p("/dev/vdd1"), &now).unwrap();
            let p = only_copies(&v, &on, &args, &[]).into_iter();
            let p: Vec<Problem> = p.filter(|p| p.str_field("dev") == Some("sdk1")).collect();
            // (Load leaves the partition of the last two empty.)
            let makes = !["ntfs3", "exfat"].contains(&ty);
            let says = match says {
                NEWER if hidden => "",
                NEWER => UNSURE,
                says => says,
            };
            let refused = !says.is_empty();
            let what = format!("{i} {ty} {hidden}: {p:?}");
            assert_eq!(p.len(), usize::from(refused), "{what}");
            let Some(p) = p.first() else {
                continue;
            };
            let is = |says: &str| {
                p.text
                    .contains(&format!(" is on /dev/vdd1 right now{says}, but"))
            };
            assert!(is(says), "{what}");
            let then = match ty {
                "ntfs3" | "exfat" => "would erase it and leave its partition EMPTY; ",
                _ if hidden => "would erase it and make it anew without those files; ",
                _ => "would erase it and make it anew, EMPTY; ",
            };
            assert!(p.text.contains(then), "{what}");
            let (lack, way) = if hidden {
                ("hidden", Some(ONE))
            } else {
                ("unmounted", makes.then_some("mount it"))
            };
            assert_eq!(why_and_way(p), (lack, way), "{what}");
            let given = problems(&v, &on, &args, &accept);
            let no = |p: &Problem| {
                p.str_field("why").is_some() && p.str_field("dev") == Some("sdk1")
                    || p.text.starts_with("--accept-empty sdk1: ")
            };
            assert!(!given.iter().any(no), "{what}: {given:?}");
        }
    }
}

/// Of a btrfs one problem for each device, as `--accept-empty` takes those,
/// names all that was hidden: the top level, whose subvolumes are in the
/// backup but not the rest, or each hidden subvolume.  None where the backup
/// has every subvolume that the dump lists.
#[test]
fn a_hidden_btrfs_is_refused_in_place_with_all_that_was_hidden() {
    const BY: &str = "with /dev/sdk1 (ext4 \"stick\") mounted over";
    let stick = |t: &Tree| data_disk(t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "stick")));
    let btrfs = |id: u32, name: &str, at: &str| {
        format!(
            "{id} 26 0:25 /{name} {at} rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid={id},subvol=/{name}"
        )
    };
    let over = |id: u32| format!("90 {id} 8:161 / /mnt rw - ext4 /dev/sdk1 rw");
    let top = [btrfs(5, "", "/mnt"), over(5)];
    let two = [
        btrfs(40, "@old", "/mnt/old"),
        btrfs(41, "@media", "/mnt/media"),
        over(26),
    ];
    let disks = [("vda", "vdc"), ("sdk", "vdd")];
    for (mounts, list, told, says) in [
        (&top[..], &["@rootfs"][..], None, None),
        (
            &top,
            &["@rootfs", "@old"],
            Some(ONE),
            Some(format!(
                "it was hidden when the dump was made, mounted at /mnt, {BY} it, so a backup of files has only part of what is on it: this may be the only copy of the rest, and the restore would erase it and make it anew without those files; {ONE}, then dump and back up again (or copy off what it holds) before restoring onto /dev/vdc, or give --accept-empty vda6 to restore without them"
            )),
        ),
        (
            &two,
            &["@rootfs", "@old", "@media"],
            Some(ELSEWHERE),
            Some(format!(
                "its subvolume @old was hidden when the dump was made, mounted at /mnt/old, {BY} /mnt, and so was its subvolume @media, mounted at /mnt/media, {BY} /mnt, so no backup of files has what is on those: this may be its only copy, and the restore would erase it and make it anew without those files; {ELSEWHERE}, then dump and back up again (or copy off what it holds) before restoring onto /dev/vdc, or give --accept-empty vda6 to restore without them"
            )),
        ),
    ] {
        let t = super::bios_btrfs();
        stick(&t);
        for m in mounts {
            mounted(&t, m);
        }
        let all = "btrfs subvolume list -a -p -u -q /";
        let r = super::bios_btrfs_runner().with(all, &subvolume_list(list));
        let v = run(&t, true, r);
        let said = only_copies(&v, &itself(&t, &disks), &in_place(&disks), &[]);
        // (The backup has @rootfs, though nothing of what was hidden.)
        for p in &said {
            assert_eq!(why_and_way(p), ("hidden_part", told), "{mounts:?}");
        }
        let said: Vec<String> = said.into_iter().map(|p| p.text).collect();
        let whole = says.map(|s| {
            // (A young one: a restore's could be at its generation.)
            format!("vda6: its btrfs is on /dev/vdc6 right now{UNSURE}, but {s}")
        });
        assert_eq!(said, whole.into_iter().collect::<Vec<_>>(), "{mounts:?}");
    }

    // A btrfs on two disks.
    let t = machine("not-in-backup-pool", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&btrfs_of_two(1)));
    data_disk(&t, "sdl", (8, 176), &mbr_disk(&btrfs_of_two(2)));
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "new")));
    mounted(
        &t,
        "91 22 0:77 / /srv rw - btrfs /dev/sdk1 rw,subvolid=5,subvol=/",
    );
    mounted(&t, "92 91 8:193 / /srv rw - ext4 /dev/sdm1 rw");
    let v = run(&t, true, FakeRunner::default());
    let disks = [
        ("sda", "vdc"),
        ("sdk", "vdd"),
        ("sdl", "vde"),
        ("sdm", "vdf"),
    ];
    let (on, args) = (itself(&t, &disks), in_place(&disks));
    let devs = |more: &[&str]| -> Vec<String> {
        let p = only_copies(&v, &on, &args, more).into_iter();
        p.map(|p| p.str_field("dev").unwrap().to_string()).collect()
    };
    assert_eq!(devs(&[]), ["sdk1", "sdl1"]);
    for p in only_copies(&v, &on, &args, &[]) {
        assert_eq!(why_and_way(&p), ("hidden", Some(ONE)), "{p:?}");
    }
    assert_eq!(devs(&["--accept-empty", "sdk1"]), ["sdl1"]);
    let both = ["--accept-empty", "sdk1", "--accept-empty", "sdl1"];
    assert_eq!(devs(&both).len(), 0);
}

/// `only_copy`'s `why` is of the whole filesystem: `hidden` only where the
/// backup has none of its files, whatever of it was hidden.
#[test]
fn a_hidden_filesystem_that_the_backup_has_some_of_is_said_to_be_that() {
    let t = two_disks();
    let disks = [("sda", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
    let args = in_place(&disks);
    let why = |v: &Value, on: &Tree| -> Vec<String> {
        let p = only_copies(v, on, &args, &[]).into_iter();
        p.map(|p| why_and_way(&p).0.to_string()).collect()
    };
    let on = itself(&t, &disks);
    let same = format!("{OLD}{NEW}");
    let mut v = hidden_dump(&t, "", &same, &[]);
    assert_eq!(why(&v, &on), ["hidden"]);
    // Read by the backup itself, which mounts it for that.
    let Some(Value::Arr(sources)) = v.at_mut(&["storage", "backup_sources"]) else {
        panic!()
    };
    let own = r#"{"path": "/old", "from": null, "device": "sdk1", "fstype": "ext4", "source": "/dev/sdk1", "subvol": null, "mount": {"device": "/dev/sdk1", "fstype": "ext4", "options": "ro"}}"#;
    sources.push(crate::json::parse(own).unwrap());
    assert_eq!(why(&v, &on), ["hidden_part"]);
    // One directory of it is what covers it, so the backup has that; mounted
    // by hand elsewhere, it is no backup source.
    let over = "24 23 8:161 /sub /srv rw - ext4 /dev/sdk1 rw\n";
    let sdl1 = "26 22 8:177 / /new rw - ext4 /dev/sdl1 rw\n";
    for (mounts, says) in [
        (format!("{OLD}{over}{sdl1}"), "hidden_part"),
        (format!("{same}{}", old_at("/sub", "/zzz")), "hidden"),
    ] {
        let v = hidden_dump(&t, "", &mounts, &[]);
        assert_eq!(why(&v, &on), [says], "{mounts}");
    }
    // A btrfs with one subvolume mounted, and that hidden; then another too.
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&btrfs_of_two(1)));
    let on = itself(&t, &disks);
    let sv = |id: u32, sv: &str, at: &str| {
        format!("{id} 22 0:77 /{sv} {at} rw - btrfs /dev/sdk1 rw,subvolid={id},subvol=/{sv}\n")
    };
    let hid = sv(23, "@data", "/srv") + NEW;
    for (mounts, says) in [
        (hid.clone(), "hidden"),
        (hid + &sv(27, "@more", "/more"), "hidden_part"),
    ] {
        let v = hidden_dump(&t, "", &mounts, &[]);
        assert_eq!(why(&v, &on), [says], "{mounts}");
    }
}

/// A partition of an own tree that another disk hid, in a dump made before
/// that refused it: its files are in no backup, so it is refused in place as
/// well, on `SteamOS` too.  A data disk there isn't (it is
/// `disk_not_in_backup`'s).
#[test]
fn an_own_trees_hidden_partition_is_refused_in_place() {
    // (Whether its young btrfs is the dump's can't be told.)
    for (os, disk, dev, at, is) in [
        ("SteamOS", "vda", "vda8", "/home", "is"),
        ("KDE Linux", "nvme0n1", "nvme0n1p2", "/system", "may be"),
    ] {
        let (t, v) = dumped_over_own_data(os, at);
        let disks = [
            (disk, "vdc"),
            ("sdk", "vdd"),
            ("sdl", "vde"),
            ("sdm", "vdf"),
        ];
        let (on, args) = (itself(&t, &disks), in_place(&disks));
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 1, "{dev}: {p:?}");
        assert_eq!(p[0].str_field("dev"), Some(dev));
        assert_eq!(why_and_way(&p[0]), ("hidden", Some(UNMOUNT)), "{dev}");
        let says = format!(
            "it was hidden when the dump was made, mounted at {at}, with /dev/sdk1 (ext4 \"stick\") mounted over it, so no backup of files has what is on it: this {is} its only copy, and the restore would erase it and make it anew without those files; {UNMOUNT}, then dump and back up again (or copy off what it holds) before restoring onto /dev/vdc, or give --accept-empty {dev} to restore without them"
        );
        assert!(p[0].text.ends_with(&says), "{}", p[0].text);
        let mut given = args.clone();
        given.extend(["--accept-empty".to_string(), dev.to_string()]);
        assert!(only_copies(&v, &on, &given, &[]).is_empty(), "{dev}");
        let given: Vec<&str> = given.iter().map(String::as_str).collect();
        let (_, text) = load(&v, &on, &given);
        assert!(
            !text.contains(&format!("--accept-empty {dev}: not ")),
            "{text}"
        );
    }
}

/// user's own beside the system's: each one's name, disk and tree.
fn that_take_extra() -> [(&'static str, &'static str, Tree); 3] {
    let th = tinyhat::live_tree(&tinyhat::Th::default());
    [
        ("KDE Linux", "nvme0n1", kdelinux::kdelinux_tree(true)),
        ("Tiny Hat", "vda", th),
        ("Ubuntu Core", "vda", ubuntu_core::snapcore_tree(false)),
    ]
}

/// The dump of T, the tree of OS among those.
fn dump_of_os(os: &str, t: &Tree) -> Value {
    dump_of_os_with(os, t, FakeRunner::default())
}

/// The same, where the commands that MORE has answers for give those.
fn dump_of_os_with(os: &str, t: &Tree, more: FakeRunner) -> Value {
    let mut r = match os {
        "KDE Linux" => kdelinux::kdelinux_runner(),
        "Tiny Hat" => tinyhat::runner("/dev/vda2", "/dev/vda3"),
        _ => return ubuntu_core::snapcore_run(&ubuntu_core::snapcore_sys_with(t, "", more)),
    };
    r.answers.extend(more.answers);
    run(t, true, r)
}

/// Why the dump V of an own-tree system is refused, if it is.
fn dump_refused(v: &Value) -> Option<String> {
    use crate::{easyos, puppy, snapcore, sysupdate, tinyhat, zimaos};
    [
        snapcore::refusal,
        tinyhat::refusal,
        puppy::refusal,
        zimaos::refusal,
        easyos::refusal,
        sysupdate::refusal,
    ]
    .iter()
    .find_map(|r| r(v))
}

/// A partition of the user's own on the system's disk of KDE Linux, Tiny Hat
/// and Ubuntu Core, mounted when the dump was made: the backup never has its
/// files.  Onto another disk the note alone says so, as before; in place it is
/// the only copy, refused with words that don't say to mount it and back up
/// again.  `--accept-empty` leaves the plan's other problems, and its note.
#[test]
fn an_extra_partition_on_the_systems_disk_is_refused_in_place() {
    use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
    for (os, disk, t) in that_take_extra() {
        let dev = extra(&t, disk, Some("/media/mine"));
        let v = dump_of_os(os, &t);
        assert_eq!(dump_refused(&v), None, "{os}");
        let disks = [(disk, "vdc")];
        let (on, args) = (itself(&t, &disks), in_place(&disks));
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 1, "{os}: {p:?}");
        let (_, tree) = crate::load::unbacked::own_tree(&v).unwrap();
        let n = dev.trim_start_matches(disk).trim_start_matches('p');
        assert_eq!(
            p[0].text,
            format!(
                "{dev}: its ext4 \"mine\" is on /dev/vdc{n} right now, as the dump found it, but the backup of {os} is its own tree, {tree}, so no backup of files has what is on it, though it was mounted at /media/mine when the dump was made: this is its only copy, and the restore would erase it and make it anew, EMPTY; back it up another way (or copy off what it holds), then give --accept-empty {dev} to restore onto /dev/vdc with it made anew empty"
            )
        );
        let field = |k: &str| p[0].str_field(k).unwrap_or("none");
        assert_eq!(
            ["dev", "target", "type", "mount"].map(field),
            [&dev, "vdc", "ext4", ""]
        );
        assert_eq!(why_and_way(&p[0]), ("own_tree", None), "{os}");
        let accept = ["--accept-empty", dev.as_str()];
        let texts = |p: Vec<Problem>| -> Vec<String> { p.into_iter().map(|p| p.text).collect() };
        let mut other = problems(&v, &on, &args, &[]);
        other.retain(|p| p.code != ProblemCode::OnlyCopy);
        assert_eq!(
            texts(problems(&v, &on, &args, &accept)),
            texts(other),
            "{os}"
        );
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let note = format!(
            "{dev}: WARNING: its ext4 \"mine\" is made anew, EMPTY: it was mounted at /media/mine when the dump was made, but the backup of {os} is its own tree, {tree}, so no backup of files has what was on it"
        );
        let (code, text) = load(&v, &on, &args);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{text}");
        assert!(text.contains(&p[0].text) && text.contains(&note), "{text}");
        let (code, text) = load(&v, &on, &[&args[..], &accept].concat());
        // (The other two's partitions are too small for what is in them.)
        assert_eq!(code == EXIT_OK, os == "KDE Linux", "{text}");
        assert!(text.contains(&note), "{text}");

        // Onto another disk, and once the partition holds something else.
        let blank = rescue(&["vdc"]);
        let map = ["--map".to_string(), format!("{disk}=vdc")];
        assert_eq!(only_copies(&v, &blank, &map, &[]).len(), 0, "{os}");
        assert!(
            !texts(problems(&v, &blank, &map, &accept))
                .iter()
                .any(|p| p.contains(&dev))
        );
        std::fs::write(on.p(&format!("/dev/vdc{n}")), vec![0u8; MIB]).unwrap();
        assert_eq!(only_copies(&v, &on, &in_place(&disks), &[]).len(), 0);
    }
}

/// One of any type, and another system's ESP: refused where the target holds
/// the dump's own, or a FAT with files on it, in words for what becomes of it.
/// An empty FAT and one that a restore has made since keep their note alone.
#[test]
fn an_extra_partition_of_any_type_is_refused_in_place() {
    const EMPTY: &str = "make it anew, EMPTY; ";
    const ESP_EMPTY: &str =
        "make it anew, EMPTY, so that a system that starts from it wouldn't any more; ";
    const LEFT: &str = "leave its partition EMPTY; ";
    // The filesystem's type, what is on it at the dump and at the restore, what
    // is said of it (none: it isn't refused), and what becomes of it.
    type Case<'a> = (&'a str, Vec<u8>, Vec<u8>, Option<&'a str>, &'a str);
    let made = 1_765_000_000;
    let (xfs, btrfs) = (|used| xfs_of(made, used), btrfs_of);
    let files = || fat_with(&[file("a.txt", "mine")]);
    let none = || fat_with(&[]);
    let plain: Vec<Case<'_>> = vec![
        ("xfs", xfs(900), xfs(800), Some(FOUND), EMPTY),
        (
            "btrfs",
            btrfs(51234, 9000),
            btrfs(51240, 8000),
            Some(FOUND),
            EMPTY,
        ),
        ("btrfs", btrfs(51234, 9000), btrfs(9, 9000), None, EMPTY),
        ("ntfs3", ntfs(), ntfs(), Some(FOUND), LEFT),
        ("exfat", exfat(), exfat(), Some(FOUND), LEFT),
        ("vfat", files(), files(), Some(WITH_FILES), EMPTY),
        ("vfat", files(), none(), None, EMPTY),
    ];
    let esps: Vec<Case<'_>> = vec![
        ("vfat", files(), files(), Some(WITH_FILES), ESP_EMPTY),
        ("vfat", files(), none(), None, ESP_EMPTY),
    ];
    for (ty, cases) in [(LINUX, plain), (crate::parttable::ESP, esps)] {
        for (os, disk, t) in that_take_extra() {
            let dev = extra_of(&t, disk, Some("/media/mine"), [ty, "ext4"], &cases[0].1);
            let n = dev.trim_start_matches(disk).trim_start_matches('p');
            let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
            let disks = [(disk, "vdc")];
            let (on, args) = (itself(&t, &disks), in_place(&disks));
            for (i, (fs, was, now, says, then)) in cases.iter().enumerate() {
                let what = format!("{os}: {fs} {i}");
                let line = |ty: &str| format!("- {ty} /dev/{dev} ");
                t.file("/proc/self/mountinfo", mi.replace(&line("ext4"), &line(fs)));
                std::fs::write(t.p(&format!("/dev/{dev}")), was).unwrap();
                let v = dump_of_os(os, &t);
                assert_eq!(dump_refused(&v), None, "{what}");
                std::fs::write(on.p(&format!("/dev/vdc{n}")), now).unwrap();
                let p = only_copies(&v, &on, &args, &[]);
                assert_eq!(p.len(), usize::from(says.is_some()), "{what}: {p:?}");
                for (p, says) in p.iter().zip(says) {
                    let is = format!(
                        " is on /dev/vdc{n} right now{says}, but the backup of {os} is its own tree, "
                    );
                    let then = format!(
                        "though it was mounted at /media/mine when the dump was made: this is its only copy, and the restore would erase it and {then}back it up another way"
                    );
                    let starts = p.text.starts_with(&format!("{dev}: its "));
                    assert!(starts && p.text.contains(&is), "{what}: {}", p.text);
                    assert!(p.text.contains(&then), "{what}: {}", p.text);
                    assert_eq!(why_and_way(p), ("own_tree", None), "{what}");
                    let field = p.str_field("dev").zip(p.str_field("target"));
                    assert_eq!(field, Some((dev.as_str(), "vdc")), "{what}");
                    let given = problems(&v, &on, &args, &["--accept-empty", &dev]);
                    assert!(
                        !given.iter().any(|p| p.text.contains(&dev)),
                        "{what}: {given:?}"
                    );
                }
                // The note, on any disk.
                let layout = Layout::from_json(v).unwrap();
                let notes = plan_on(&layout, &disks).notes;
                let of_it = |n: &&String| n.starts_with(&format!("{dev}: "));
                let notes: Vec<&String> = notes.iter().filter(of_it).collect();
                assert_eq!(notes.len(), 1, "{what}: {notes:?}");
                let ends = match (*then, ty) {
                    (LEFT, _) => "isn't restored by BackOtter; the partition is left empty",
                    (_, LINUX) => {
                        "is erased; if it holds data, back it up another way before restoring onto that disk"
                    }
                    _ => {
                        "is erased; if another system starts from it, back it up another way before restoring onto that disk"
                    }
                };
                assert!(notes[0].ends_with(ends), "{what}: {}", notes[0]);
            }
        }
    }
}

/// Another system's ESP that wasn't mounted has the note, as the boot stage
/// puts nothing back into it, and is refused in place.  It is another's where
/// the backup has an ESP of that disk: the system's own has no such note.
#[test]
fn another_systems_esp_is_said_to_come_back_empty() {
    for (os, disk, t) in that_take_extra() {
        let fs = fat_with(&[file("a.txt", "mine")]);
        let dev = extra_of(&t, disk, None, [crate::parttable::ESP, "vfat"], &fs);
        let mut v = dump_of_os(os, &t);
        let disks = [(disk, "vdc")];
        let refused = |v: &Value| {
            let p = only_copies(v, &itself(&t, &disks), &in_place(&disks), &[]);
            p.len()
        };
        assert_eq!(refused(&v), 1, "{os}");
        let notes = |v: &Value| {
            let layout = Layout::from_json(v.clone()).unwrap();
            not_restored(&plan_on(&layout, &disks))
        };
        let all = notes(&v);
        assert_eq!(whats(&all), [("unmounted_fs", dev.as_str())], "{os}");
        let (_, tree) = crate::load::unbacked::own_tree(&v).unwrap();
        assert_eq!(
            all[0].text,
            format!(
                "{dev}: WARNING: its vfat \"OLD\" is made anew, EMPTY: it was mounted nowhere when the dump was made, and the backup of {os} is its own tree, {tree}, so no backup of files has what was on it, and whatever the target holds there is erased; if another system starts from it, back it up another way before restoring onto that disk"
            )
        );
        let esps: Vec<String> = Layout::from_json(v.clone())
            .unwrap()
            .disks
            .iter()
            .flat_map(|d| &d.parts)
            .filter(|p| [crate::parttable::ESP, "0xef"].contains(&p.ptype.as_str()))
            .map(|p| p.name.clone())
            .collect();
        let Some(Value::Arr(own)) = v.at_mut(&["storage", "backup_sources"]) else {
            panic!()
        };
        own.retain(|b| !esps.iter().any(|e| b.get_str("device") == Some(e)));
        assert!(!whats(&notes(&v)).contains(&("unmounted_fs", &dev)), "{os}");
        assert_eq!(refused(&v), 0, "{os}");
    }
}

/// Another system's ESP that fstab has at /boot, unmounted: the dump says it once,
/// as any partition beside the tree, and not that it has no ESP or that mounting
/// this one helps.
#[test]
fn another_systems_esp_at_boot_is_said_once_by_the_dump() {
    let mut n = 0;
    for (os, disk, t) in that_take_extra() {
        let fs = fat_with(&[file("a.txt", "mine")]);
        let dev = extra_of(&t, disk, None, [crate::parttable::ESP, "vfat"], &fs);
        let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap_or_default();
        let own = |l: &&str| l.split_whitespace().nth(1) != Some("/boot");
        let fstab: Vec<&str> = fstab.lines().filter(own).collect();
        for (at, ty) in [("/boot", "vfat"), ("/boot/", "auto")] {
            let line = format!("/dev/{dev} {at} {ty} noauto 0 2");
            t.file("/etc/fstab", format!("{}\n{line}\n", fstab.join("\n")));
            let v = dump_of_os(os, &t);
            let warnings = v.arr_at(&["warnings"]).iter().filter_map(Value::as_str);
            let its = |w: &&str| w.contains(&dev) || w.contains("fstab mounts a vfat");
            let w: Vec<&str> = warnings.filter(its).collect();
            let starts = format!(
                "{dev} holds vfat \"OLD\" that nothing had mounted (fstab's line for /boot, noauto): no backup of files has what is on it, and a restore makes it anew, empty; if another system starts from it, back it up another way (the backup of {os} is its own tree, "
            );
            assert!(w.len() == 1 && w[0].starts_with(&starts), "{os}: {w:#?}");
            n += 1;
        }
    }
    assert!(n > 0);
}

/// One that wasn't mounted is refused too, in words that don't say to mount it
/// and back up again, and one that a share hid as the extra partition it is.  A data disk's is left out with its disk
/// (`disk_not_in_backup`).  One mounted at a place of the tree's own was read
/// there: it isn't refused, but the system's partition under it is.
/// `SteamOS` keeps its warning, and the dump refuses the disk of the others.
#[test]
fn an_extra_partition_is_refused_for_what_it_is() {
    let texts = |p: Vec<Problem>| -> Vec<String> { p.into_iter().map(|p| p.text).collect() };
    let of = |v: &Value, t: &Tree, disk: &str| {
        let disks = [(disk, "vdc")];
        texts(only_copies(v, &itself(t, &disks), &in_place(&disks), &[]))
    };
    for (os, disk, t) in that_take_extra() {
        let dev = extra(&t, disk, None);
        let v = dump_of_os(os, &t);
        // (Mounted, it is the extra partition: no way to have it backed up.)
        let disks = [(disk, "vdc")];
        for p in only_copies(&v, &itself(&t, &disks), &in_place(&disks), &[]) {
            assert_eq!(why_and_way(&p), ("unmounted", None), "{os}");
        }
        let p = of(&v, &t, disk);
        let (_, tree) = crate::load::unbacked::own_tree(&v).unwrap();
        let but = format!(
            "it was mounted nowhere when the dump was made, and the backup of {os} is its own tree, {tree}, so no backup of files has what "
        );
        assert!(
            p.len() == 1
                && p[0].starts_with(&format!("{dev}: its ext4 \"mine\" is on /dev/vdc"))
                && p[0].ends_with(&format!(" right now, as the dump found it, but {but}is on it: this is its only copy, and the restore would erase it and make it anew, EMPTY; back it up another way (or copy off what it holds), then give --accept-empty {dev} to restore onto /dev/vdc with it made anew empty")),
            "{os}: {p:?}"
        );
        let layout = Layout::from_json(v).unwrap();
        let notes = not_restored(&plan_on(&layout, &disks));
        assert_eq!(whats(&notes), [("unmounted_fs", dev.as_str())], "{os}");
        assert_eq!(
            notes[0].text,
            format!(
                "{dev}: WARNING: its ext4 \"mine\" is made anew, EMPTY: {but}was on it, and whatever the target holds there is erased; if it holds data, back it up another way before restoring onto that disk"
            )
        );
    }
    for (os, disk, t) in that_take_extra() {
        let dev = extra(&t, disk, Some("/media/mine"));
        mounted(&t, "981 980 0:99 / /media/mine rw - tmpfs tmpfs rw");
        let p = of(&dump_of_os(os, &t), &t, disk);
        assert!(
            p.len() == 1
                && p[0].starts_with(&format!("{dev}: "))
                && p[0].contains("though it was mounted at /media/mine when the dump was made"),
            "{os}: {p:?}"
        );
    }
    let kde = kdelinux::kdelinux_tree(true);
    data_disk(&kde, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "old")));
    mounted(&kde, "985 1 8:161 / /media/old rw - ext4 /dev/sdk1 rw");
    let v = dump_of_os("KDE Linux", &kde);
    let disks = [("nvme0n1", "vdc"), ("sdk", "vdd")];
    let p = problems(&v, &itself(&kde, &disks), &in_place(&disks), &[]);
    let codes: Vec<ProblemCode> = p.iter().map(|p| p.code).collect();
    assert_eq!(codes, [ProblemCode::DiskNotInBackup], "{p:?}");

    let kde = kdelinux::kdelinux_tree(true);
    let dev = extra(&kde, "nvme0n1", Some("/system"));
    let mi = kde.p("/proc/self/mountinfo");
    let mounts = std::fs::read_to_string(&mi).unwrap();
    let on = mounts.lines().find(|l| l.contains(" /system ")).unwrap();
    let id = on.split(' ').next().unwrap();
    std::fs::write(&mi, mounts.replace("980 1 ", &format!("980 {id} "))).unwrap();
    let p = of(&dump_of_os("KDE Linux", &kde), &kde, "nvme0n1");
    assert!(
        p.len() == 1 && p[0].starts_with("nvme0n1p2: ") && p[0].contains(&format!("/dev/{dev} ")),
        "{p:?}"
    );

    let st = steamos::Steam::default();
    let t = steamos::steamos_tree(st);
    let dev = extra(&t, "vda", Some("/media/mine"));
    let v = run(&t, true, steamos::steamos_runner(st));
    assert_eq!(of(&v, &t, "vda"), Vec::<String>::new());
    let warned =
        format!("SteamOS: WARNING: {dev} (ext4) of the system's disk is not in the backup");
    assert!(planned(&v).notes.iter().any(|n| n.starts_with(&warned)));

    let others = |at: Option<&str>| {
        let add = |t: &Tree| {
            let nvme = t.p("/sys/block/nvme0n1").exists();
            extra(t, if nvme { "nvme0n1" } else { "vda" }, at);
        };
        for (os, _, v) in own_trees(&add) {
            let why = dump_refused(&v).unwrap_or_default();
            let refuses = ["Puppy", "EasyOS", "ZimaOS"].contains(&os);
            assert_eq!(
                why.contains("other partitions besides"),
                refuses,
                "{os}: {why}"
            );
        }
    };
    others(None);
    others(Some("/media/mine"));
}

/// A dump made before it recorded what hides a mount: of two filesystems at
/// one place load tells it by their order, with the same words, and says that
/// it does, in its notes and in the refusal in place.  Of what no order tells
/// it doesn't say so: what the dump has at a place where nothing else was, but
/// fstab has another.  One below a covered directory it can't tell.
#[test]
fn an_older_dump_with_two_at_one_place_is_told_the_same() {
    let t = two_disks();
    let disks = [("sda", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
    let (on, args) = (itself(&t, &disks), in_place(&disks));
    let both = format!("{OLD}{NEW}");
    let as_older = |all: Vec<String>| -> Vec<String> { all.iter().map(|t| as_older(t)).collect() };
    for fstab in [
        String::new(),
        fstab_line(0x33, "/srv"),
        fstab_line(0x44, "/srv"),
    ] {
        let v = hidden_dump(&t, &fstab, &both, &[]);
        let older = unrecorded(&v);
        let (b, was) = (planned(&v), planned(&older));
        assert!(same_plan(&b, &was), "{fstab}");
        assert!(!hidden_notes(&was).is_empty(), "{fstab}");
        assert_eq!(as_older(b.notes), was.notes, "{fstab}");
        let refused = |v: &Value| -> Vec<String> {
            let all = only_copies(v, &on, &args, &[]).into_iter();
            all.map(|p| p.text).collect()
        };
        assert_eq!(as_older(refused(&v)), refused(&older), "{fstab}");
        assert_eq!(refused(&older).len(), 1, "{fstab}");
    }
    let v = hidden_dump(&t, "", BELOW, &[]);
    let (b, was) = (planned(&v), planned(&unrecorded(&v)));
    assert!(same_plan(&b, &was) && hidden_notes(&was).is_empty());
    let beside = format!("{both}27 22 8:193 / /mnt/x rw - ext4 /dev/sdm1 rw\n");
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    let v = hidden_dump(&t, &fstab_line(0x33, "/mnt/x"), &beside, &[]);
    let n = hidden_notes(&planned(&unrecorded(&v)));
    assert_eq!(whats(&n), [("covered", "sdk1"), ("covering", "sdm1")]);
    let told = |n: &Note| n.text.contains(AS_SHOWN);
    assert_eq!([&n[0], &n[1]].map(told), [true, false], "{n:?}");
}

/// Nothing is said of a hidden mount that nothing is lost of: of what isn't
/// on the dump's disks, of a filesystem that is seen all the same, by what
/// covers it or at another place, and of one hidden only while the dump runs.
/// Where fstab names sdk1 at the place, though, what was seen there may go onto
/// that, and load says so of sdl1.
#[test]
fn a_hidden_mount_that_loses_nothing_is_not_said() {
    let t = two_disks();
    t.disk("loop0", "7:0", &ext4(0x55, "image"), 512)
        .file("/sys/block/loop0/loop/backing_file", "/var/image.img\n");
    let quiet = |what: &str, mounts: &str, out: &[&str]| {
        for fstab in ["", &fstab_line(0x33, "/srv")] {
            let v = hidden_dump(&t, fstab, mounts, out);
            assert!(hidden_warnings(&v).is_empty(), "{what}: {v:?}");
            assert!(covers(&v).is_empty(), "{what}: {:?}", covers(&v));
            let b = planned(&v);
            let notes = hidden_notes(&b);
            if displaced(&v, &b).is_empty() {
                assert!(notes.is_empty(), "{what}: {notes:?}");
            } else {
                assert!(!fstab.is_empty(), "{what}: {:?}", places(&b));
                assert_eq!(whats(&notes), [("covering", "sdl1")], "{what}: {notes:?}");
            }
        }
    };
    for (what, under) in [
        ("a tmpfs", "0:55 / /srv rw - tmpfs tmpfs rw"),
        (
            "an automount",
            "0:57 / /srv rw - autofs systemd-1 rw,direct",
        ),
        ("a share", "0:56 / /srv rw - nfs4 nas:/export/srv rw"),
        ("a loop mount", "7:0 / /srv rw - ext4 /dev/loop0 rw"),
        ("the same filesystem", "8:177 / /srv rw - ext4 /dev/sdl1 rw"),
        (
            "a directory of it",
            "8:177 /sub /srv rw - ext4 /dev/sdl1 rw",
        ),
    ] {
        quiet(what, &format!("23 22 {under}\n{NEW}"), &[]);
    }
    let same = format!("{OLD}{NEW}");
    quiet("a disk left out", &same, &["sdk"]);
    for at in ["/", "/sub"] {
        // (One directory of it elsewhere doesn't have the rest.)
        let mounts = format!("{same}25 22 8:161 {at} /zzz rw - ext4 /dev/sdk1 rw\n");
        if at == "/" {
            quiet("seen at another place", &mounts, &[]);
        } else {
            assert_eq!(covers(&hidden_dump(&t, "", &mounts, &[])).len(), 1);
        }
    }
    // systemd-sysext's overlay over a /usr of its own, which is a layer.
    let usr = "23 22 8:161 / /usr rw - ext4 /dev/sdk1 rw\n24 23 0:60 / /usr ro - overlay sysext ro,lowerdir=/run/systemd/sysext/meta/usr:/run/ext/usr:/usr\n";
    quiet("a system extension", usr, &[]);
    // And one that is hidden there as well as shown elsewhere through its
    // overlay's upper directory.
    let etc = "23 22 8:161 / /etc rw - ext4 /dev/sdk1 rw\n24 23 0:60 / /etc rw - overlay overlay rw,lowerdir=/usr/etc,upperdir=/etc,workdir=/w\n";
    quiet("an overlay on its own upper directory", etc, &[]);
    // The rescue stick's own /run over the tree it dumps, in a chroot there.
    let run = "23 22 8:161 / /run/media/old rw - ext4 /dev/sdk1 rw\n24 22 0:22 / /run rw - tmpfs tmpfs rw\n";
    quiet("the stick's /run", run, &[]);
}

/// A backup source is where the filesystem that it names is read: one that
/// another mount hides is none there, whatever the order of the mounts.  Where
/// what hides it shows some of its files, which no source has elsewhere, it
/// stays one.
#[test]
fn a_hidden_filesystem_is_no_backup_source_there() {
    let t = two_disks();
    let away = old_at("/", "/mnt/old");
    let at = |place: &str, over: &str| {
        format!("23 22 8:161 / {place} rw - ext4 /dev/sdk1 rw\n24 {over}\n")
    };
    let over_srv = "22 8:177 / /srv rw - ext4 /dev/sdl1 rw";
    let tmpfs = "23 0:55 / /srv rw - tmpfs tmpfs rw";
    let layers =
        "23 0:60 / /srv rw - overlay overlay rw,lowerdir=/srv/a,upperdir=/srv/b,workdir=/w";
    let part = "23 8:161 /sub /srv rw - ext4 /dev/sdk1 rw";
    let old = |at| ("sdk1", at);
    let new = ("sdl1", "/srv");
    for (mounts, read) in [
        (at("/srv/data", over_srv), vec![new]),
        (at("/srv/data", over_srv) + &away, vec![old("/mnt/old"), new]),
        (at("/srv/deep/er", over_srv), vec![new]),
        (at("/srv", tmpfs), vec![]),
        (at("/srv", tmpfs) + &away, vec![old("/mnt/old")]),
        // sdl1 was moved over it: it is listed first.
        (
            "23 25 8:177 / /srv rw - ext4 /dev/sdl1 rw\n25 22 8:161 / /srv rw - ext4 /dev/sdk1 rw\n"
                .to_string(),
            vec![new],
        ),
        // Mounted there twice, it is read all the same.
        (at("/srv", "23 8:161 / /srv rw - ext4 /dev/sdk1 rw"), vec![old("/srv")]),
        // Some of its files are.
        (at("/srv", layers), vec![old("/srv")]),
        (at("/srv", layers) + &away, vec![old("/mnt/old")]),
        (at("/srv", part), vec![old("/srv")]),
        (at("/srv", part) + &away, vec![old("/mnt/old")]),
        (
            at("/usr", "23 0:60 / /usr ro - overlay sysext ro,lowerdir=/run/e:/usr"),
            vec![old("/usr")],
        ),
        // The rescue stick's own /run is off again when the backup reads it.
        (
            at("/run/media/old", "22 0:22 / /run rw - tmpfs tmpfs rw"),
            vec![old("/run/media/old")],
        ),
    ] {
        let v = hidden_dump(&t, "", &mounts, &[]);
        let mut all = vec![("sda1", "/")];
        all.extend(read);
        let all: Vec<(String, &str)> = all.iter().map(|(d, at)| (d.to_string(), *at)).collect();
        assert_eq!(sources(&v), all, "{mounts}");
        // load has it back, and plans as before.
        let claimed = claimed(&v);
        let mut twice = claimed.clone();
        crate::covered::put_back(&mut twice);
        assert_eq!(twice.compact(), claimed.compact(), "{mounts}");
        let (b, was) = (planned(&v), planned(&claimed));
        assert_eq!(places(&b), places(&was), "{mounts}");
        assert_eq!(hidden_notes(&b), hidden_notes(&was), "{mounts}");
    }
}

/// On an ostree system a hidden mount has its line in fstab all the same: the
/// dump doesn't say that none matches it.
#[test]
fn a_hidden_mount_of_an_ostree_system_has_its_line_in_fstab() {
    let t = kinoite_ostree();
    let mounts = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    std::fs::remove_file(t.p("/proc/self/mountinfo")).unwrap();
    let over = "230 82 0:70 / /var/home rw,relatime - tmpfs tmpfs rw\n";
    t.file("/proc/self/mountinfo", mounts + over);
    let v = run(&t, true, kinoite_runner());
    let w = warning_texts(&v);
    let hidden = " whose subvolume home is mounted at /var/home but hidden there by a tmpfs, which is mounted over it: ";
    assert!(w.len() == 1 && w[0].contains(hidden), "{w:?}");
    let all = v.arr_at(&["storage", "backup_sources"]).iter();
    let paths: Vec<&str> = all.filter_map(|s| s.get_str("path")).collect();
    assert_eq!(paths, ["/", "/boot", "/boot/efi", "/var"]);
}

/// What hid a mount is recorded where its filesystem was seen at another place
/// too, so that load can tell what the backup has where; not where nothing of it
/// is the dump's to say (a loop mount's file is on a filesystem that is).
#[test]
fn what_hid_one_seen_elsewhere_is_recorded() {
    let t = two_disks();
    t.disk("loop0", "7:0", &ext4(0x55, "image"), 512)
        .file("/sys/block/loop0/loop/backing_file", "/var/image.img\n");
    let away = old_at("/", "/mnt/old");
    let by_new = r#"{"target":"/srv","source":"/dev/sdl1","fstype":"ext4","device":"sdl1","root":"/","seen":"all"}"#;
    let by_memory = r#"{"target":"/srv","source":"tmpfs","fstype":"tmpfs","device":null,"root":"/","seen":"all"}"#;
    let looped = BELOW.replace("8:161", "7:0").replace("sdk1", "loop0");
    for (mounts, by) in [
        (format!("{BELOW}{away}"), Some(by_new)),
        (
            format!("{BELOW}{away}").replace(
                "8:177 / /srv rw,relatime shared:3 - ext4 /dev/sdl1",
                "0:55 / /srv rw - tmpfs tmpfs",
            ),
            Some(by_memory),
        ),
        (looped, None),
    ] {
        let v = hidden_dump(&t, "", &mounts, &[]);
        assert!(hidden_warnings(&v).is_empty() && covers(&v).is_empty());
        let of = |m: &Value| m.get("covered_by").map(Value::compact);
        let all: Vec<Option<String>> = v.arr_at(&["storage", "mounts"]).iter().map(of).collect();
        assert_eq!(all[1].as_deref(), by, "{mounts}");
        assert!(all.iter().skip(2).all(Option::is_none), "{mounts}{all:?}");
    }
}

/// What dump V records of what hid each of its mounts but the root's.
fn records(v: &Value) -> Vec<String> {
    let of = |m: &Value| m.get("covered_by").map_or("-".to_string(), Value::compact);
    let all = v.arr_at(&["storage", "mounts"]).iter();
    all.skip(1).map(of).collect()
}

/// One that `mount --move` brought below a disk that was mounted later isn't
/// hidden, though the order of the mounts looks like that.  The dump says so of
/// it, where load would take it for hidden, and the plan is that of the same
/// mounts made in their order.  No other dump says anything new.
#[test]
fn one_that_was_moved_there_is_recorded_as_seen() {
    let t = two_disks();
    let old = |ids: &str, at: &str| format!("{ids} 8:161 / {at} rw - ext4 /dev/sdk1 rw\n");
    let new = |ids: &str, at: &str| format!("{ids} 8:177 / {at} rw - ext4 /dev/sdl1 rw\n");
    let fstab = [
        fstab_line(0x33, "/home"),
        fstab_line(0x44, "/srv"),
        fstab_line(0x33, "/srv/data"),
    ];
    let dump = |mounts: &[String]| hidden_dump(&t, &fstab.concat(), &mounts.concat(), &[]);
    let home = [old("23 22", "/home")];
    let below = [old("24 25", "/srv/data"), new("25 22", "/srv")];
    let moved = dump(&[&home[..], &below].concat());
    assert_eq!(records(&moved), ["-", "null", "-"]);
    let in_order = [new("24 22", "/srv"), old("25 24", "/srv/data")];
    let in_order = dump(&[&home[..], &in_order].concat());
    assert_eq!(records(&in_order), ["-"; 3]);
    // Mounted once, or where load goes by what else the dump records.
    assert_eq!(records(&dump(&below)), ["-"; 2]);
    let two = [old("27 22", "/mnt/z"), new("28 27", "/mnt/z")];
    let said = records(&dump(&[&home[..], &below, &two].concat()));
    assert_eq!([&said[..3], &said[4..]], [&["-"; 3][..], &["null"]]);

    let (b, was) = (planned(&moved), planned(&in_order));
    let all = ["sdr1 /home", "sds1 /srv", "sdr1 /srv/data"];
    assert_eq!(places(&b)[1..], all);
    assert!(
        same_plan(&b, &was) && b.notes == was.notes,
        "{:#?}",
        b.notes
    );
    assert!(hidden_warnings(&moved).is_empty() && moved_notes(&b).is_empty());
    // An older dump can't tell.
    let mut older = unrecorded(&moved);
    assert_eq!(places(&planned(&older))[1..], all[..2]);
    assert_eq!(crate::load::elsewhere::taken_for_hidden(&older), [2]);
    let ostree = crate::json::Obj::new().set("deployment", "x").build();
    older.at_mut(&["boot"]).unwrap().put("ostree", ostree);
    let none = crate::load::elsewhere::taken_for_hidden(&older);
    assert!(none.is_empty(), "{none:?}");
}

/// So it says of one that only the rescue stick's own /run is over, while it
/// dumps the tree of a system: the size there is another filesystem's.
#[test]
fn what_only_the_sticks_run_is_over_is_recorded_as_seen() {
    let t = two_disks();
    let mounts = "23 22 8:161 / /run/media/old rw - ext4 /dev/sdk1 rw\n24 22 0:22 / /run rw - tmpfs tmpfs rw\n25 22 8:161 / /home rw - ext4 /dev/sdk1 rw\n";
    assert_eq!(records(&hidden_dump(&t, "", mounts, &[])), ["-"; 2]);
    // (Linux asks the kernel, any other system df.)
    t.dir("/run/media/old");
    let df = format!("df -Pk {}", t.root().join("run/media/old").display());
    let size = "Filesystem 1024-blocks Used Available Capacity Mounted on\ntmpfs 900000000 0 900000000 0% /run\n";
    let v = dump(&t, FakeRunner::default().with(&df, size), &[]);
    assert_eq!(records(&v), ["null", "-"]);
}

/// The start of an NTFS of 64 MiB.
fn ntfs() -> Vec<u8> {
    let mut b = vec![0u8; 65536];
    b[3..11].copy_from_slice(b"NTFS    ");
    b[11..13].copy_from_slice(&512u16.to_le_bytes());
    b[13] = 8;
    b[0x28..0x30].copy_from_slice(&(SECTORS - 1).to_le_bytes());
    b[0x48..0x50].copy_from_slice(&0x0123_4567_89ab_cdefu64.to_le_bytes());
    b[510..512].copy_from_slice(&[0x55, 0xaa]);
    b
}

/// A partition that the restore leaves empty anyhow (an NTFS), under
/// another: it isn't said to be made.  Where fstab names it, the restore
/// mounts nothing there, and the one that hid it gets nothing back either.
/// Over another it has no note of its own: that is what format's says.
#[test]
fn a_windows_partition_and_another_at_one_place() {
    let t = machine("not-in-backup-ntfs", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "old")));
    data_disk(&t, "sdl", (8, 176), &mbr_disk(&ntfs()));
    let (ext, win) = (
        "8:161 / /srv rw - ext4 /dev/sdk1 rw",
        "8:177 / /srv rw - ntfs3 /dev/sdl1 rw",
    );
    let notes = |fstab: &str, under: &str, over: &str| {
        let v = hidden_dump(&t, fstab, &format!("23 22 {under}\n24 23 {over}\n"), &[]);
        let n = hidden_notes(&planned(&v));
        n.into_iter().map(|n| n.text).collect::<Vec<_>>()
    };
    let n = notes("UUID=0123456789ABCDEF /srv ntfs3 nofail 0 0\n", win, ext);
    assert_eq!(n.len(), 2, "{n:?}");
    let by = "it was mounted at /srv, with /dev/sdk1 (ext4 \"old\") mounted over it, when the dump was made";
    assert!(
        n[0].starts_with(&format!(
            "sdl1: WARNING: its ntfs isn't made again, its partition left EMPTY: {by}, so no backup of files has what was on it, "
        )),
        "{}",
        n[0]
    );
    assert_eq!(
        n[1],
        "sdk1: WARNING: its ext4 \"old\" is made anew, EMPTY, and whatever the target holds there is erased: it was mounted over the ntfs on sdl1 at /srv when the dump was made, so the backup has its files under /srv, but the restore leaves those out; to have them on it again, mount it elsewhere instead, then dump and back up again before restoring onto that disk, or restore them onto it by hand afterwards"
    );
    let n = notes(&fstab_line(0x33, "/srv"), ext, win);
    let by = "/dev/sdl1 (ntfs3) mounted over it";
    assert_eq!(n, [gets_files("/srv", by, OTHER)]);
}

/// An ESP under another mount: the boot stage writes the boot loader into
/// it, so it is never said to come back empty.
#[test]
fn a_hidden_esp_is_said_to_lose_its_files() {
    let t = super::uefi_shim();
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "data")));
    mounted(&t, "30 27 8:161 / /boot/efi rw - ext4 /dev/sdk1 rw");
    let esp = "/boot/efi vfat umask=0077 0 1\n";
    for listed in [true, false] {
        if !listed {
            let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
            let fstab: String = fstab
                .split_inclusive('\n')
                .filter(|l| !l.ends_with(esp))
                .collect();
            t.file("/etc/fstab", fstab);
        }
        let v = run(&t, true, FakeRunner::default());
        let w = hidden_warnings(&v);
        assert!(
            w.len() == 1
                && w[0].starts_with("nvme1n1p1 holds vfat that is mounted at /boot/efi but hidden there by /dev/sdk1 (ext4 \"data\"), which is mounted over it: no backup of files has what is on it, and a restore brings back at most the boot loader; "),
            "{w:?}"
        );
        let n = hidden_notes(&planned(&v));
        assert_eq!(n.len(), if listed { 2 } else { 1 }, "{n:?}");
        assert!(
            n[0].text
                .starts_with("nvme1n1p1: WARNING: its vfat is made anew without the files it had: it was mounted at /boot/efi, with /dev/sdk1 (ext4 \"data\") mounted over it, "),
            "{}",
            n[0].text
        );
        assert_eq!(
            n[0].text.contains("; the restore mounts it at /boot/efi, "),
            listed,
            "{}",
            n[0].text
        );
    }
}

/// A btrfs by its subvolumes: one of them hidden is said, with its name,
/// unless its top level is mounted too, or the same subvolume is on top.
#[test]
fn a_hidden_btrfs_subvolume_is_said() {
    let home =
        "0:25 /@home /home rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid=257,subvol=/@home";
    let disk = "8:161 / /home rw - ext4 /dev/sdk1 rw";
    let top = "32 26 0:25 / /mnt/top rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid=5,subvol=/";
    let line = "UUID=b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf /home btrfs defaults,subvol=@home 0 0\n";
    let of = |mounts: &[String]| {
        let t = super::bios_btrfs();
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "data")));
        for l in mounts {
            mounted(&t, l);
        }
        let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
        t.file("/etc/fstab", fstab + line);
        let r = super::bios_btrfs_runner().with(
            "btrfs subvolume list -a -p -u -q /",
            "ID 256 gen 99 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000001 path @rootfs\nID 257 gen 99 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000002 path @home\n",
        );
        run(&t, true, r)
    };
    let v = of(&[format!("30 26 {home}"), format!("31 30 {disk}")]);
    let w = hidden_warnings(&v);
    assert!(
        w.len() == 1
            && w[0].starts_with("vda6 holds btrfs whose subvolume @home is mounted at /home but hidden there by /dev/sdk1 (ext4 \"data\"), which is mounted over it: "),
        "{w:?}"
    );
    let b = planned(&v);
    let n = hidden_notes(&b);
    assert_eq!(n.len(), 2, "{n:?}");
    assert!(
        n[0].text.starts_with("vda6: WARNING: subvolume @home of its btrfs is made anew without the files it had: ")
            && n[0].text.contains("; the restore mounts it at /home, ")
            && n[1].text.contains("it was mounted over subvolume @home of the btrfs on vda6 at /home when the dump was made, so the backup has its files under /home, but the restore mounts subvolume @home of vda6 there (fstab's line for /home), "),
        "{n:?}"
    );
    assert_eq!(
        (n[0].str_field("mount"), n[1].str_field("mount")),
        (Some("/home"), None)
    );
    assert!(same_plan(&b, &planned(&unmentioned(&v))));

    // The other way round: the cover is named with its subvolume.
    let v = of(&[format!("30 26 {disk}"), format!("31 30 {home}")]);
    let w = hidden_warnings(&v);
    assert!(
        w.len() == 1
            && w[0].contains(" hidden there by /dev/vda6 (btrfs, subvolume @home), which "),
        "{w:?}"
    );
    assert!(
        covers(&v)[0]
            .1
            .ends_with(r#""root":"/@home","subvol":"/@home"}"#)
    );
    let n = hidden_notes(&planned(&v));
    assert!(
        n.len() == 1
            && n[0]
                .text
                .starts_with("sdk1: WARNING: its ext4 \"data\" is made anew, EMPTY: "),
        "{n:?}"
    );

    for shown in [
        vec![
            format!("30 26 {home}"),
            format!("31 30 {disk}"),
            top.to_string(),
        ],
        vec![format!("30 26 {home}"), format!("31 30 {home}")],
    ] {
        let v = of(&shown);
        assert!(covers(&v).is_empty() && hidden_warnings(&v).is_empty());
        let n = hidden_notes(&planned(&v));
        assert!(n.is_empty(), "{n:?}");
    }
}

/// `btrfs subvolume list -a -p -u -q` of a btrfs with the subvolumes ALL.
fn subvolume_list(all: &[&str]) -> String {
    let of = |(i, p): (usize, &&str)| {
        format!(
            "ID {} gen 99 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-00000000000{i} path {p}\n",
            256 + i
        )
    };
    all.iter().enumerate().map(of).collect()
}

/// A btrfs whose top level is hidden has its subvolumes in the backup all
/// the same, where they are mounted by themselves: the system's, under a
/// stick at /mnt or under its own @rootfs, as in a repair; a data disk's under
/// its @data, as fstab has that.  It never comes back EMPTY then.  Where the
/// backup has all the subvolumes that the dump lists nothing is said, else
/// that the rest is missing.
#[test]
#[allow(clippy::too_many_lines)]
fn a_hidden_btrfs_top_level_has_its_subvolumes_in_the_backup() {
    let system = |over: &str, subvolumes: &[&str]| {
        let t = super::bios_btrfs();
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "stick")));
        mounted(
            &t,
            "32 26 0:25 / /mnt rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid=5,subvol=/",
        );
        mounted(&t, &format!("33 32 {over}"));
        let r = super::bios_btrfs_runner();
        run(
            &t,
            true,
            r.with(
                "btrfs subvolume list -a -p -u -q /",
                &subvolume_list(subvolumes),
            ),
        )
    };
    let mut img = btrfs::sample::image("pool", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    for (b, i) in img[0x10020..0x10030].iter_mut().zip(0xe0u8..) {
        *b = i;
    }
    // (NAME as fstab and the kernel have it, with `\040` for a space.)
    let data_as = |name: &str, subvolumes: &[&str], more: &str| {
        let t = machine(
            "not-in-backup-top",
            &format!(
                "UUID=e0e1e2e3-e4e5-e6e7-e8e9-eaebecedeeef /srv btrfs defaults,subvol={name} 0 0\n"
            ),
            &format!(
                "23 22 0:33 / /srv rw - btrfs /dev/sdk1 rw,subvolid=5,subvol=/\n24 23 0:33 /{name} /srv rw - btrfs /dev/sdk1 rw,subvolid=257,subvol=/{name}\n{more}"
            ),
        );
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&img));
        let r = FakeRunner::default();
        dump(
            &t,
            r.with(
                "btrfs subvolume list -a -p -u -q /srv",
                &subvolume_list(subvolumes),
            ),
            &[],
        )
    };
    let data = |subvolumes: &[&str], more: &str| data_as("@data", subvolumes, more);
    let stick = "8:161 / /mnt rw - ext4 /dev/sdk1 rw";
    let own =
        "0:25 /@rootfs /mnt rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid=256,subvol=/@rootfs";
    let top = "25 22 0:33 / /mnt/top rw - btrfs /dev/sdk1 rw,subvolid=5,subvol=/\n";
    for v in [
        system(stick, &["@rootfs"]),
        system(own, &["@rootfs"]),
        data(&["x", "@data"], top),
        // (One that is in @data is seen there.)
        data(&["@data", "@data/sub"], ""),
        data_as("@my\\040data", &["x", "@my data"], top),
        data_as("@my\\040data", &["@my data"], ""),
    ] {
        assert!(
            hidden_warnings(&v).is_empty() && covers(&v).is_empty(),
            "{v:?}"
        );
        let b = planned(&v);
        assert!(hidden_notes(&b).is_empty(), "{:?}", b.notes);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
    }
    let by_stick = "/dev/sdk1 (ext4 \"stick\")";
    let by_own = "/dev/vda6 (btrfs, subvolume @rootfs)";
    let by_data = "/dev/sdk1 (btrfs \"pool\", subvolume @data)";
    for (v, dev, at, by, how) in [
        (
            system(stick, &["@rootfs", "@old"]),
            "vda6 btrfs",
            "/mnt",
            by_stick,
            ONE,
        ),
        (
            system(own, &["@rootfs", "@old"]),
            "vda6 btrfs",
            "/mnt",
            by_own,
            ONE,
        ),
        // fstab names @data there, so it's the top level that is to go.
        (
            data(&["@data", "@old"], ""),
            "sdk1 btrfs \"pool\"",
            "/srv",
            by_data,
            ELSEWHERE,
        ),
        // The list failed.
        (
            data(&[], ""),
            "sdk1 btrfs \"pool\"",
            "/srv",
            by_data,
            ELSEWHERE,
        ),
    ] {
        let [dump, load] = ways(how);
        let (dev, what) = dev.split_once(' ').unwrap();
        assert_eq!(
            hidden_warnings(&v),
            [format!(
                "{dev} holds {what} that is mounted at {at} but hidden there by {by}, which is mounted over it: a backup of files has its subvolumes that are mounted by themselves, but none has the rest of what is on it, and a restore won't bring it back{dump}"
            )]
        );
        assert!(covers(&v)[0].1.ends_with(r#","seen":"subvolumes"}"#));
        let b = planned(&v);
        let n = hidden_notes(&b);
        let says = format!(
            "{dev}: WARNING: its {what} is made anew with only part of the files it had: it was mounted at {at}, with {by} mounted over it, when the dump was made, so no backup of files has the rest of what was on it, and whatever the target holds there is erased{load}"
        );
        assert_eq!((n.len(), &n[0].text), (1, &says), "{:?}", b.notes);
    }
}

/// What the dump tells of a btrfs it asks where that is seen: at a mount of it
/// that another hides, the other's filesystem would answer, or none.  Its top
/// level, seen nowhere, may hold files that are in none of its subvolumes: those
/// are in no backup, and said.  Where it has none nothing is.
#[test]
#[allow(clippy::too_many_lines)]
fn a_btrfs_is_asked_where_it_is_seen() {
    const FSID: &str = "e0e1e2e3-e4e5-e6e7-e8e9-eaebecedeeef";
    let mut img = btrfs::sample::image("pool", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    for (b, i) in img[0x10020..0x10030].iter_mut().zip(0xe0u8..) {
        *b = i;
    }
    let own = format!("/run/bko-holt/btrfs-{FSID}");
    // The btrfs's top level at /pool, under sdl1, its subvolumes sv1 and
    // dir/sv2 mounted by themselves or not, and FILES in its top level.
    let of = |seen: bool, files: &[&str], mounts: bool| {
        let line = |s: &str| format!("UUID={FSID} {s} 0 0\n");
        let fstab = [
            line("/pool btrfs subvolid=5"),
            line("/sv1 btrfs subvol=/sv1"),
            line("/sv2 btrfs subvol=/dir/sv2"),
        ];
        let mut mi = "23 22 0:33 / /pool rw - btrfs /dev/sdk1 rw,subvolid=5,subvol=/\n24 23 8:177 / /pool rw - ext4 /dev/sdl1 rw\n".to_string();
        if seen {
            mi += "25 22 0:33 /sv1 /sv1 rw - btrfs /dev/sdk1 rw,subvolid=256,subvol=/sv1\n26 22 0:33 /dir/sv2 /sv2 rw - btrfs /dev/sdk1 rw,subvolid=257,subvol=/dir/sv2\n";
        }
        let t = machine("not-in-backup-asked", &fstab.concat(), &mi);
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&img));
        data_disk(&t, "sdl", (8, 176), &mbr_disk(&ext4(0x44, "new")));
        for f in ["sv1/in-sv1", "dir/sv2/in-sv2"].iter().chain(files) {
            t.file(&format!("{own}/{f}"), "");
        }
        let list = |all: &[&str]| subvolume_list(all).replace(" path ", " path <FS_TREE>/");
        let mut r = FakeRunner::default()
            .with("btrfs subvolume list -a -p -u -q /pool", &list(&["others"]))
            .with(
                "btrfs subvolume list -a -p -u -q /sv1",
                &list(&["sv1", "dir/sv2"]),
            )
            .with(
                "btrfs subvolume get-default /pool",
                "ID 256 gen 9 top level 5 path others",
            )
            .with("btrfs subvolume get-default /sv1", "ID 5 (FS_TREE)")
            .with("btrfs subvolume list -a -r /sv1", "");
        for at in ["/sv1", "/sv2", &own] {
            r = r.with(&format!("btrfs property get -t i {at}"), "");
        }
        if mounts {
            r = r
                .with(
                    &format!("mount -t btrfs -o ro,noexec,nodev,nosuid,subvolid=5 /dev/sdk1 {own}"),
                    "",
                )
                .with(&format!("umount {own}"), "")
                .with(&format!("btrfs property get -t s {own}"), "ro=true\n");
        }
        let calls = r.calls.clone();
        let v = dump(&t, r, &[]);
        let asked = calls
            .borrow()
            .iter()
            .any(|c| c.starts_with("btrfs ") && c.contains(" /pool"));
        assert!(!asked, "{:?}", calls.borrow());
        v
    };
    let fs = |v: &Value| v.arr_at(&["storage", "btrfs"])[0].clone();
    let paths = |f: &Value| {
        let all = f.arr_at(&["subvolumes"]).iter();
        let all = all.map(|s| s.get_str("path").unwrap().to_string());
        all.collect::<Vec<_>>()
    };
    let said = |v: &Value| {
        let mut w = warning_texts(v);
        w.retain(|w| w.starts_with("btrfs"));
        w
    };
    for (files, own_files) in [
        (&[][..], false),
        (&["ONLY-HERE"], true),
        (&["dir/ONLY-THERE"], true),
        (&["dir2/file"], true),
    ] {
        let v = of(true, files, true);
        let f = fs(&v);
        assert_eq!(paths(&f), ["<FS_TREE>/sv1", "<FS_TREE>/dir/sv2"]);
        assert_eq!(
            f.at(&["default_subvolume", "id"]).and_then(Value::as_u64),
            Some(5)
        );
        let top = |k: &str| f.at(&["top_level", k]).and_then(Value::as_bool);
        assert_eq!(
            (top("own_files"), top("readonly")),
            (Some(own_files), Some(true))
        );
        assert!(said(&v).is_empty(), "{:?}", said(&v));
        let w = hidden_warnings(&v);
        assert_eq!(w.len(), usize::from(own_files), "{files:?}: {w:?}");
        let rest = ": a backup of files has its subvolumes that are mounted by themselves, but none has the rest of what is on it, and a restore won't bring it back; ";
        assert!(w.iter().all(|w| w.contains(rest)), "{w:?}");
        let entries = v.arr_at(&["storage", "mounts"]);
        let e = entries
            .iter()
            .find(|e| e.get_str("target") == Some("/pool"));
        assert_eq!(
            e.unwrap().str_at(&["covered_by", "seen"]),
            Some(if own_files { "subvolumes" } else { "all" })
        );
    }
    // It can't be looked into.
    let v = of(true, &["ONLY-HERE"], false);
    assert_eq!(fs(&v).get("top_level"), Some(&Value::Null));
    assert_eq!(
        said(&v),
        [format!(
            "btrfs {FSID}: a read-only mount of its top level, which another mount hides at /pool, failed at {own}: files that it has outside its subvolumes would be in no backup"
        )]
    );
    // None of it is seen.
    let v = of(false, &[], true);
    let f = fs(&v);
    assert_eq!(
        (paths(&f).len(), f.get("top_level")),
        (0, Some(&Value::Null))
    );
    assert_eq!(
        said(&v),
        [format!(
            "btrfs {FSID}: another mount covers it at /pool: its subvolumes and its default subvolume aren't recorded; unmount what covers it and dump again"
        )]
    );
    assert!(hidden_warnings(&v)[0].contains(": no backup of files has what is on it, "));
}

/// The top level of the system's btrfs was seen at /mnt, where the restore
/// mounts the stick that fstab names: with its subvolumes back in their own
/// places nothing of it is lost, or only the rest is.
#[test]
fn a_btrfs_top_level_read_where_another_is_mounted() {
    for list in [&["@rootfs"][..], &["@rootfs", "@old"]] {
        let t = super::bios_btrfs();
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "stick")));
        mounted(
            &t,
            "32 26 0:25 / /mnt rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid=5,subvol=/",
        );
        let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
        t.file("/etc/fstab", fstab + &fstab_line(0x33, "/mnt"));
        let runner = super::bios_btrfs_runner()
            .with("btrfs subvolume list -a -p -u -q /", &subvolume_list(list));
        let v = run(&t, true, runner);
        let b = planned(&v);
        assert!(
            places(&b).contains(&"sdq1 /mnt".to_string()),
            "{:?}",
            places(&b)
        );
        let n = hidden_notes(&b);
        if list.len() == 1 {
            assert!(n.is_empty(), "{n:?}");
        } else {
            assert!(
                whats(&n) == [("covering", "vda6")]
                    && n[0].text.starts_with("vda6: WARNING: its btrfs is made anew with only part of the files it had, and whatever the target holds there is erased: it was mounted at /mnt when the dump was made, so the backup has its files under /mnt, but the restore mounts sdk1 there (fstab's line for /mnt), and they go onto that; "),
                "{n:?}"
            );
        }
    }
}

/// Some stacks that ordinary systems have, with nothing lost: a tree bound on
/// itself, with what is mounted in it or read-only (docker, systemd's
/// `ProtectHome`, /nix/store), an automount and its own mount, an encrypted
/// directory over itself, and /usr/local moved onto a system extension.
#[test]
fn ordinary_stacks_are_quiet() {
    let t = two_disks();
    let sdk = |line: &str| format!("{line} rw - ext4 /dev/sdk1 rw\n");
    let sdl = |line: &str| format!("{line} rw - ext4 /dev/sdl1 rw\n");
    let top = sdk("23 22 8:161 / /srv");
    for mounts in [
        format!(
            "{top}{}{}{}",
            sdl("24 23 8:177 / /srv/sub"),
            sdk("30 23 8:161 / /srv"),
            sdl("31 30 8:177 / /srv/sub")
        ),
        format!(
            "{top}{}31 30 0:70 / /srv/x rw - overlay overlay rw,lowerdir=/x\n",
            sdk("30 23 8:161 / /srv")
        ),
        format!("{top}30 23 8:161 /store /srv/store ro - ext4 /dev/sdk1 rw\n"),
        format!("{top}30 23 8:161 / /srv ro - ext4 /dev/sdk1 rw\n"),
        format!(
            "23 22 0:57 / /srv rw - autofs systemd-1 rw,direct\n{}",
            sdk("24 23 8:161 / /srv")
        ),
        format!("{top}24 23 0:80 / /srv rw - fuse.gocryptfs /srv/ rw\n"),
        format!(
            "{}30 22 0:60 / /usr ro - overlay sysext ro,lowerdir=/run/e:/usr\n",
            sdk("23 30 8:161 / /usr/local")
        ),
    ] {
        // (Without a line in fstab a disk below a view comes back empty:
        // `a_disk_seen_through_a_view_of_its_place_has_its_files_in_the_backup`.)
        let line = fstab_line(0x33, "/srv");
        let fstab = if mounts.contains("gocryptfs") {
            &line
        } else {
            ""
        };
        let v = hidden_dump(&t, fstab, &mounts, &[]);
        assert!(
            hidden_warnings(&v).is_empty() && covers(&v).is_empty(),
            "{mounts}"
        );
        let b = planned(&v);
        let n = hidden_notes(&b);
        assert!(n.is_empty(), "{mounts}{n:?}");
        let by_hand = |n: &&String| n.contains("though fstab has no line for it: mounted there");
        for n in b.notes.iter().filter(by_hand) {
            assert!(n.contains(" so that its files go back on it; "), "{n}");
        }
    }
}

/// The packages in T that --reformat asks for.
pub(super) fn reformat_tools(t: &Tree) {
    let f = "/var/lib/dpkg/status";
    let mut s = std::fs::read_to_string(t.p(f)).unwrap();
    for (p, v) in [("e2fsprogs", "1.47.2-3"), ("xfsprogs", "6.13.0-2")] {
        let _ = write!(
            s,
            "\nPackage: {p}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n"
        );
    }
    t.file(f, s);
}

/// Dump V for a restore that makes the filesystem at AT one of the type TO.
pub(super) fn reformatted(v: Value, at: &str, to: &str) -> Value {
    let how = reformat::work_out(&v, &[(at.to_string(), to.to_string())]);
    reformat::apply(v, &how)
}

/// With --reformat a btrfs is left with one mount, its other subvolumes
/// directories of that or gone: a hidden one of those isn't said to be made
/// anew, and the one it keeps is known by its place.  Their files, in those
/// directories by now, haven't gone astray.
#[test]
fn a_hidden_subvolume_of_a_btrfs_made_another_type() {
    let edited = |t: &Tree, r: FakeRunner, at: &str, to: &str| {
        reformat_tools(t);
        reformatted(run(t, true, r), at, to)
    };
    // / and /home of one btrfs, the latter under a disk.
    let t = super::bios_btrfs();
    let b = planned(&edited(&t, super::bios_btrfs_runner(), "/", "xfs"));
    assert_eq!(places(&b), ["sdq6 ", "sdq1 /boot"]);
    assert!(net::last_notes(&b).is_empty(), "{:?}", b.notes);
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "data")));
    mounted(
        &t,
        "30 26 0:25 /@home /home rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid=257,subvol=/@home",
    );
    mounted(&t, "31 30 8:161 / /home rw - ext4 /dev/sdk1 rw");
    let b = planned(&edited(&t, super::bios_btrfs_runner(), "/", "xfs"));
    // (sdk goes to sdq, vda to sdr.)
    assert_eq!(places(&b).last().unwrap(), "sdq1 /home");
    let n = hidden_notes(&b);
    assert_eq!(n.len(), 1, "{n:?}");
    assert!(
        n[0].text.starts_with("vda6: WARNING: subvolume @home of its btrfs isn't made again (--reformat): it was mounted at /home, with /dev/sdk1 (ext4 \"data\") mounted over it, when the dump was made, so no backup of files has what was on it, "),
        "{}",
        n[0].text
    );
    // A data disk's, whose one mount is the hidden one.
    let mut img = btrfs::sample::image("pool", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    for (b, i) in img[0x10020..0x10030].iter_mut().zip(0xe0u8..) {
        *b = i;
    }
    let t = machine(
        "not-in-backup-reformat",
        "UUID=e0e1e2e3-e4e5-e6e7-e8e9-eaebecedeeef /srv btrfs defaults,subvol=@data 0 0\n",
        "23 22 0:33 /@data /srv rw - btrfs /dev/sdk1 rw,subvolid=257,subvol=/@data\n24 23 8:177 / /srv rw - ext4 /dev/sdl1 rw\n",
    );
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&img));
    data_disk(&t, "sdl", (8, 176), &mbr_disk(&ext4(0x44, "new")));
    let b = planned(&edited(&t, FakeRunner::default(), "/srv", "ext4"));
    assert_eq!(places(&b)[1..], ["sdr1 /srv"]);
    let n = hidden_notes(&b);
    assert_eq!(n.len(), 2, "{n:?}");
    assert!(
        n[0].text.starts_with("sdk1: WARNING: subvolume @data of its btrfs \"pool\" is made anew without the files it had: ")
            && n[0].text.contains("; the restore mounts it at /srv, ")
            && n[1].text.starts_with("sdl1: WARNING: its ext4 \"new\" is made anew, EMPTY, ")
            && n[1].text.contains(" but the restore mounts sdk1 there (fstab's line for /srv), "),
        "{n:?}"
    );
}

/// A ZFS dataset under a disk's mount, and a disk under a dataset's: the
/// restore mounts a dataset at its mountpoint after fstab's lines, so that
/// it is on top.  The store of a pool's key file is left out on purpose, and
/// nothing is said of it.
#[test]
fn a_hidden_zfs_dataset_is_said() {
    let list = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies";
    let of = |key: &str, mounts: [&str; 2], fstab: &str| {
        let (t, r) = super::zfs_root_tree();
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "data")));
        mounted(&t, &format!("28 26 {}", mounts[0]));
        mounted(&t, &format!("29 28 {}", mounts[1]));
        t.file("/etc/fstab", fstab);
        let row = |name: &str, at: &str, mount: &str| {
            format!(
                "{name}\tfilesystem\t900\t2000\t900\t{at}\t{mount}\t{key}\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\n"
            )
        };
        let all = [
            row("rpool", "/", "off\tno"),
            row("rpool/ROOT/debian", "/", "noauto\tyes"),
            row("rpool/data", "/data", "on\tyes"),
        ];
        run(&t, true, r.with(list, &all.concat()))
    };
    let plain = "off\t-\tnone\tnone\t-";
    let set = "0:40 / /data rw - zfs rpool/data rw,xattr,posixacl";
    let disk = "8:161 / /data rw - ext4 /dev/sdk1 rw";
    for fstab in ["", &fstab_line(0x33, "/data")] {
        let v = of(plain, [set, disk], fstab);
        let w = hidden_warnings(&v);
        assert!(
            w.len() == 1
                && w[0].starts_with("The ZFS dataset rpool/data is mounted at /data but hidden there by /dev/sdk1 (ext4 \"data\"), which is mounted over it: no backup of files has what is on it, "),
            "{w:?}"
        );
        let b = planned(&v);
        assert_eq!(places(&b).last().unwrap(), "rpool/data");
        let n = hidden_notes(&b);
        assert_eq!(n.len(), 2, "{n:?}");
        assert!(
            n[0].text.starts_with("rpool/data: WARNING: the ZFS dataset is made anew without the files it had: ")
                && n[0].text.contains("; the restore mounts it at /data, ")
                && n[1].text.contains("it was mounted over the ZFS dataset rpool/data at /data when the dump was made, so the backup has its files under /data, but the restore mounts the ZFS dataset rpool/data there, "),
            "{n:?}"
        );
        assert!(same_plan(&b, &planned(&unmentioned(&v))));

        let v = of(plain, [disk, set], fstab);
        let w = hidden_warnings(&v);
        assert!(
            w.len() == 1 && w[0].contains(" hidden there by rpool/data (zfs), which "),
            "{w:?}"
        );
        let b = planned(&v);
        assert_eq!(places(&b).last().unwrap(), "rpool/data");
        let n = hidden_notes(&b);
        assert!(
            n.len() == 1
                && n[0]
                    .text
                    .starts_with("sdk1: WARNING: its ext4 \"data\" is made anew, EMPTY: "),
            "{n:?}"
        );
    }
    // (A pool encrypted with a key file in there, or with a passphrase.)
    let store = "8:161 / /run/keystore/rpool rw - ext4 /dev/sdk1 rw";
    let over = "0:55 / /run/keystore/rpool rw - tmpfs tmpfs rw";
    for (key, said) in [
        ("raw\tfile:///run/keystore/rpool/system.key", 0),
        ("passphrase\tprompt", 1),
    ] {
        let v = of(
            &format!("aes-256-gcm\trpool\t{key}\tavailable"),
            [store, over],
            "",
        );
        assert_eq!(hidden_warnings(&v).len(), said, "{key}");
        assert_eq!(covers(&v).len(), said, "{key}");
    }
}

/// The seven systems whose backup is their own partitions, and where each has
/// its data, on one of them.
const OWN_DATA: [(&str, &str); 7] = [
    ("KDE Linux", "/system"),
    ("Tiny Hat", "/persist"),
    ("Puppy", "/initrd/mnt/dev_save"),
    ("EasyOS", "/mnt/vda2"),
    ("Ubuntu Core", "/run/mnt/data"),
    ("ZimaOS", "/var/lib/casaos_data"),
    ("SteamOS", "/home"),
];

/// A machine of OS, one of those.
fn own_machine(os: &str) -> Tree {
    match os {
        "KDE Linux" => kdelinux::kdelinux_tree(true),
        "Tiny Hat" => tinyhat::live_tree(&tinyhat::Th::default()),
        "Puppy" => puppy::live_tree(12, false),
        "EasyOS" => easyos::live_tree(false, Some("0")),
        "Ubuntu Core" => ubuntu_core::snapcore_tree(false),
        "ZimaOS" => zimaos::live_tree(false),
        _ => steamos::steamos_tree(steamos::Steam::default()),
    }
}

/// `bko-holt dump` on T, a machine of OS, without the disks OUT: the dump, or
/// why it is refused (exit 3).  (Not where that is only that the inode flags
/// of `EasyOS`'s folders can't be read off Linux.)
fn own_dump(os: &str, t: &Tree, out: &[&str]) -> Result<Value, String> {
    own_dump_with(os, t, out, FakeRunner::default())
}

/// The same, where the commands that MORE has answers for give those.
fn own_dump_with(os: &str, t: &Tree, out: &[&str], more: FakeRunner) -> Result<Value, String> {
    let mut runner = match os {
        "KDE Linux" => kdelinux::kdelinux_runner(),
        "Tiny Hat" => tinyhat::runner("/dev/vda2", "/dev/vda3"),
        "SteamOS" => steamos::steamos_runner(steamos::Steam::default()),
        _ => FakeRunner::default(),
    };
    let sys = if os == "Ubuntu Core" {
        ubuntu_core::snapcore_sys_with(t, "", more)
    } else {
        runner.answers.extend(more.answers);
        Sys::new(t.root(), Box::new(runner), true)
    };
    let out: Vec<String> = out.iter().map(ToString::to_string).collect();
    let disks = crate::choose_disks(&sys, &[], &out).unwrap();
    let v = crate::dump_with(&sys, &disks, &crate::luksheader::Options::default());
    v.or_else(|e| {
        let flags = e.contains("inode flags are read only on Linux");
        if !flags || cfg!(target_os = "linux") {
            return Err(e);
        }
        // (The report that the dump would write.)
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let (only, exclude) = crate::report::choose_disks(&sys, &[], &out).unwrap();
        let easy = crate::easyos::live_os(&sys);
        let luks = crate::luksheader::Options::default();
        let at = "2026-12-12T00:00:00Z";
        crate::report::build_with(&sys, easy.as_ref(), at, &only, &exclude, &luks)
    })
}

/// One more mount of T, at AT, on the one that is seen at ON: ROOT of the
/// device numbered NR, SOURCE with the filesystem FSTYPE.
fn mount_on(t: &Tree, on: &str, at: &str, [nr, root, fstype, source]: [&str; 4]) {
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    let field = |l: &str, n: usize| l.split(' ').nth(n).map(str::to_string);
    let mut there = mi.lines().rev();
    let there = there.find(|l| field(l, 4).as_deref() == Some(on)).unwrap();
    let id = 900 + mi.lines().count();
    mounted(
        t,
        &format!(
            "{id} {} {nr} {root} {at} rw - {fstype} {source} rw",
            field(there, 0).unwrap()
        ),
    );
}

/// The one partition of the disk sdk, an ext4, as a mount.
const STICK: [&str; 4] = ["8:161", "/", "ext4", "/dev/sdk1"];

/// A machine of OS with that disk.
fn with_stick(os: &str) -> Tree {
    let t = own_machine(os);
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "stick")));
    t
}

/// That disk mounted over what T has at AT, of which nothing is seen there
/// then.
fn cover(t: &Tree, at: &str) {
    mount_on(t, at, at, STICK);
    let _ = std::fs::remove_dir_all(t.p(at));
    t.file(&format!("{at}/film.mkv"), "x");
}

/// Why the dump of OS is refused: DEV, which holds WHAT and is mounted at AT,
/// is hidden there by BY, mounted at OVER.
fn refused_for(os: &str, [dev, what, at]: [&str; 3], by: &str, over: &str) -> String {
    let source = by.split(' ').next().unwrap();
    let it = if over == at { "it" } else { over };
    format!(
        "{os}: {dev} holds {what} that is mounted at {at} but hidden there by {by}, which is mounted over {it}: a backup would have that disk's files as the system's own, and none of what is on {dev}; unmount {source} from {over}, then dump and back up while it is unmounted (no backup of {os} has what is on {source}: back that up another way)"
    )
}

/// Another disk mounted over one of the own partitions of such a system,
/// whichever of them it is: the backup would have that disk's files as the
/// system's, so the dump is refused (the user, 2026-12-24).  That is all that
/// is said of it, nor is anything said to be missing that is only hidden.
#[test]
fn another_disk_over_an_own_trees_partition_refuses_the_dump() {
    let mut seen = Vec::new();
    for (os, _) in OWN_DATA {
        let v = own_dump(os, &own_machine(os), &[]).unwrap();
        for s in v.arr_at(&["storage", "backup_sources"]) {
            let (Some(dev), Some(at)) = (s.get_str("device"), s.get_str("from")) else {
                continue;
            };
            if at == "/" {
                continue;
            }
            let content = crate::load::layout::find_device(&v, dev).unwrap();
            let label = content.str_at(&["content", "label"]);
            let what = format!(
                "{}{}",
                content.str_at(&["content", "type"]).unwrap(),
                label.map(|l| format!(" \"{l}\"")).unwrap_or_default()
            );
            let t = with_stick(os);
            cover(&t, at);
            assert_eq!(
                own_dump(os, &t, &[]).unwrap_err(),
                refused_for(os, [dev, &what, at], "/dev/sdk1 (ext4 \"stick\")", at)
            );
            seen.push(format!("{os} {dev} {at}"));
        }
    }
    let all = [
        "KDE Linux nvme0n1p2 /system",
        "KDE Linux nvme0n1p1 /boot",
        "Tiny Hat vda3 /persist",
        "Tiny Hat vda1 /media/vda1",
        "Puppy vda2 /initrd/mnt/dev_save",
        "EasyOS vda2 /mnt/vda2",
        "Ubuntu Core vda2 /run/mnt/ubuntu-seed",
        "Ubuntu Core vda3 /run/mnt/ubuntu-boot",
        "Ubuntu Core vda4 /run/mnt/ubuntu-save",
        "Ubuntu Core vda5 /run/mnt/data",
        "ZimaOS vda7 /mnt/overlay",
        "ZimaOS vda8 /var/lib/casaos_data",
        "SteamOS vda2 /efi",
        "SteamOS vda1 /esp",
        "SteamOS vda8 /home",
        "SteamOS vda6 /var",
    ];
    assert_eq!(seen, all);
    let covered = |os: &str| {
        let t = with_stick(os);
        let at = OWN_DATA.iter().find(|x| x.0 == os).unwrap().1;
        cover(&t, at);
        t
    };
    let th = run(
        &covered("Tiny Hat"),
        true,
        tinyhat::runner("/dev/vda2", "/dev/vda3"),
    );
    for (key, v) in [
        ("tinyhat", th),
        ("puppy", puppy::live_run(&covered("Puppy")).0),
        ("easyos", easyos::live_run(&covered("EasyOS")).0),
        ("zimaos", zimaos::live_run(&covered("ZimaOS")).0),
    ] {
        let codes = v.at(&["boot", key, "refusal_codes"]).unwrap();
        assert_eq!(codes.compact(), "[\"covered\"]", "{key}");
        assert_eq!(hidden_warnings(&v).len(), 0, "{key}");
    }
}

/// However the other disk has the filesystem: on LVM, LUKS or md, a btrfs
/// (whose mounts have no device number of the disk's), only a directory of
/// it, over a folder above, over something else that hid the partition
/// already, and on a disk that the dump is to leave out.
#[test]
fn whatever_another_disk_has_over_an_own_trees_partition_refuses_the_dump() {
    let home = ["vda8", "ext4 \"home\"", "/home"];
    let over_home = |t: &Tree, m: [&str; 4], by: &str| {
        mount_on(t, "/home", "/home", m);
        assert_eq!(
            own_dump("SteamOS", t, &[]).unwrap_err(),
            refused_for("SteamOS", home, by, "/home")
        );
    };
    let t = own_machine("SteamOS");
    share_disk(&t, false);
    let lv = ["251:21", "/", "ext4", "/dev/mapper/nas-share"];
    over_home(&t, lv, "/dev/mapper/nas-share (ext4 \"share\")");

    let t = with_stick("SteamOS");
    t.disk("dm-30", "251:30", &ext4(0x44, "secret"), 512)
        .file("/sys/block/dm-30/dm/name", "secret\n")
        .file(
            "/sys/block/dm-30/dm/uuid",
            "CRYPT-LUKS2-33333333333333333333333333333333-secret\n",
        );
    stacked(&t, "sdk1", "dm-30");
    let luks = ["251:30", "/", "ext4", "/dev/mapper/secret"];
    over_home(&t, luks, "/dev/mapper/secret (ext4 \"secret\")");

    let t = with_stick("SteamOS");
    data_disk(&t, "sdl", (8, 176), &mbr_disk(&ext4(0x44, "old")));
    array(&t, "1.2", &["sdk1", "sdl1"], &ext4(0x55, "array"));
    let md = ["9:0", "/", "ext4", "/dev/md0"];
    over_home(&t, md, "/dev/md0 (ext4 \"array\")");

    let t = with_stick("SteamOS");
    let directory = ["8:161", "/deck", "ext4", "/dev/sdk1"];
    let by = "/dev/sdk1 (ext4 \"stick\", only its directory /deck)";
    over_home(&t, directory, by);

    let t = with_stick("SteamOS");
    mount_on(&t, "/home", "/home", ["0:91", "/", "tmpfs", "tmpfs"]);
    over_home(&t, STICK, "/dev/sdk1 (ext4 \"stick\")");

    let system = ["nvme0n1p2", "btrfs", "/system"];
    let t = own_machine("KDE Linux");
    let pool = btrfs::sample::image("pool", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&pool));
    let btrfs = ["0:95", "/", "btrfs", "/dev/sdk1"];
    mount_on(&t, "/system", "/system", btrfs);
    assert_eq!(
        own_dump("KDE Linux", &t, &[]).unwrap_err(),
        refused_for("KDE Linux", system, "/dev/sdk1 (btrfs \"pool\")", "/system")
    );

    let t = with_stick("EasyOS");
    mount_on(&t, "/mnt/vda2", "/mnt/vda2", STICK);
    let own = ["vda2", "ext4 \"easyos2\"", "/mnt/vda2"];
    assert_eq!(
        own_dump("EasyOS", &t, &["sdk"]).unwrap_err(),
        refused_for("EasyOS", own, "/dev/sdk1 (ext4)", "/mnt/vda2")
    );

    let t = with_stick("Puppy");
    mount_on(&t, "/", "/initrd/mnt", STICK);
    let own = ["vda2", "ext4", "/initrd/mnt/dev_save"];
    assert_eq!(
        own_dump("Puppy", &t, &[]).unwrap_err(),
        refused_for("Puppy", own, "/dev/sdk1 (ext4 \"stick\")", "/initrd/mnt")
    );
}

/// Of two ESPs at one place KDE Linux's is the one on its own disk, whichever
/// comes first by name: under the other it refuses the dump, over it not.
#[test]
fn kde_linux_knows_its_own_esp_from_another_disks() {
    let own_line = |t: &Tree| -> String {
        let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        let mut esp = mi
            .lines()
            .filter(|l| l.contains(" /boot ") && l.contains("vfat"));
        esp.next().unwrap().to_string()
    };
    let with_esp = || {
        let t = own_machine("KDE Linux");
        let mut img = mbr_disk(&fat::sample::fat32(131_072, 7, "OTHER"));
        img[446 + 4] = 0xef;
        data_disk(&t, "hda", (3, 0), &img);
        t
    };
    let other = ["3:1", "/", "vfat", "/dev/hda1"];
    let t = with_esp();
    mount_on(&t, "/boot", "/boot", other);
    let own = ["nvme0n1p1", "vfat", "/boot"];
    assert_eq!(
        own_dump("KDE Linux", &t, &[]).unwrap_err(),
        refused_for("KDE Linux", own, "/dev/hda1 (vfat \"OTHER\")", "/boot")
    );

    let t = with_esp();
    let line = own_line(&t);
    let mi = t.p("/proc/self/mountinfo");
    let all = std::fs::read_to_string(&mi).unwrap();
    std::fs::write(&mi, all.replace(&format!("{line}\n"), "")).unwrap();
    mount_on(&t, "/boot", "/boot", other);
    let all = std::fs::read_to_string(&mi).unwrap();
    let below = all.lines().next_back().unwrap().split(' ').next().unwrap();
    let mut on_top: Vec<&str> = line.split(' ').collect();
    on_top[1] = below;
    mounted(&t, &on_top.join(" "));
    let v = own_dump("KDE Linux", &t, &[]).unwrap();
    let esp = v.at(&["boot", "sysupdate", "kdelinux", "esp"]).unwrap();
    assert_eq!(esp.get_str("device"), Some("nvme0n1p1"));
    let mut sources = v.arr_at(&["storage", "backup_sources"]).iter();
    let esp = sources
        .find(|s| s.get_str("from") == Some("/boot"))
        .unwrap();
    assert_eq!(esp.get_str("device"), Some("nvme0n1p1"));
}

/// A system that knows its own ESP: its name in `boot.sysupdate`, its
/// machine, and the dump of that.
type EspMachine = (&'static str, fn() -> Tree, fn(&Tree) -> Value);

/// Mounted elsewhere, before the system's own, it isn't taken for that
/// either: of KDE Linux and GNOME OS, another disk's, and one more on the
/// system's.  The dump is the same as with it mounted last.
#[test]
fn an_esp_mounted_elsewhere_is_not_the_systems() {
    let fat = fat::sample::fat32(131_072, 7, "OTHER");
    let other = |t: &Tree, own: bool| -> String {
        let nvme = t.p("/sys/block/nvme0n1").exists();
        if own {
            let disk = if nvme { "nvme0n1" } else { "vda" };
            let esp = [crate::parttable::ESP, "vfat"];
            return extra_of(t, disk, None, esp, &fat);
        }
        let mut img = mbr_disk(&fat);
        img[446 + 4] = 0xef;
        data_disk(t, "hda", (3, 0), &img);
        "hda1".to_string()
    };
    let machines: [EspMachine; 2] = [
        (
            "kdelinux",
            || own_machine("KDE Linux"),
            |t| own_dump("KDE Linux", t, &[]).unwrap(),
        ),
        (
            "gnomeos",
            || super::gnomeos::gnomeos_tree(false),
            |t| run(t, true, FakeRunner::default()),
        ),
    ];
    for (os, machine, dump) in machines {
        for own in [false, true] {
            let said = |first: bool| {
                let t = machine();
                let dev = other(&t, own);
                let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
                let all = crate::blockdev::scan(&sys);
                let nr = &all.iter().find(|b| b.name == dev).unwrap().devno;
                let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
                let line = format!("970 1 {nr} / /run/media/me/OTHER rw - vfat /dev/{dev} rw\n");
                let all = if first { line + &mi } else { mi + &line };
                t.file("/proc/self/mountinfo", all);
                let v = dump(&t);
                let its = v.at(&["boot", "sysupdate", os]).unwrap().compact();
                let of = |s: &Value| {
                    let of = |k: &str| s.get_str(k).unwrap_or_default().to_string();
                    [of("path"), of("from"), of("device")]
                };
                let mut sources: Vec<[String; 3]> = v
                    .arr_at(&["storage", "backup_sources"])
                    .iter()
                    .map(of)
                    .collect();
                sources.sort();
                let mut w = warning_texts(&v);
                w.sort();
                (its, sources, w)
            };
            let (its, sources, w) = said(true);
            let esp = sources.iter().find(|s| s[1] == "/boot").unwrap();
            assert!(esp[2].ends_with("p1") || esp[2] == "vda1", "{sources:?}");
            assert_eq!((its, sources, w), said(false), "{os} {own}");
        }
    }
}

/// Nothing else refuses the dump: not a disk mounted at a folder below, nor a
/// share over the partition, nor, on `SteamOS`, whatever isn't another disk.
/// The warning says what is lost, and nothing says that what hides it, which
/// the backup reads, isn't in the backup.
#[test]
fn what_else_is_over_an_own_trees_partition_only_warns() {
    let outside = |v: &Value, at: &str| {
        let is = |w: &&String| w.contains(&format!(": {at} (")) && w.contains(" is not in the ");
        warning_texts(v).iter().filter(is).count()
    };
    for (os, at) in OWN_DATA {
        let t = with_stick(os);
        let below = format!("{at}/games");
        mount_on(&t, at, &below, STICK);
        let v = own_dump(os, &t, &[]).unwrap();
        assert_eq!(hidden_warnings(&v).len(), 0, "{os}");
        assert_eq!(outside(&v, &below), 1, "{os}");

        let t = own_machine(os);
        let share = ["0:90", "/", "nfs4", "nas:/export/x"];
        mount_on(&t, at, at, share);
        let v = own_dump(os, &t, &[]).unwrap();
        let w = hidden_warnings(&v);
        let says = format!(
            " that is mounted at {at} but hidden there by nas:/export/x (nfs4), which is mounted over it: a backup of files reads that instead, and none has what is on it, and a restore won't bring it back; unmount what hides it, then dump and back up again"
        );
        assert!(w.len() == 1 && w[0].contains(&says), "{os}: {w:?}");
        assert_eq!(outside(&v, at), 0, "{os}");
    }

    let over_home = |t: &Tree, m: [&str; 4], warned: usize| {
        mount_on(t, "/home", "/home", m);
        let v = own_dump("SteamOS", t, &[]).unwrap();
        let w = hidden_warnings(&v);
        assert_eq!(w.len(), warned, "{m:?}: {w:?}");
        assert_eq!(outside(&v, "/home"), 0, "{m:?}");
    };
    for (m, warned) in [
        (["0:91", "/", "tmpfs", "tmpfs"], 1),
        (["0:92", "/", "overlay", "overlay"], 1),
        (["0:93", "/", "zfs", "tank/home"], 1),
        // Itself, whole or not.
        (["254:8", "/", "ext4", "/dev/vda8"], 0),
        (["254:8", "/deck", "ext4", "/dev/vda8"], 1),
    ] {
        over_home(&own_machine("SteamOS"), m, warned);
    }
    // Mounted once more, on top of the disk: what is lost is the disk's.
    let t = with_stick("SteamOS");
    mount_on(&t, "/home", "/home", STICK);
    over_home(&t, ["254:8", "/", "ext4", "/dev/vda8"], 1);
    let t = own_machine("SteamOS");
    t.disk("loop9", "7:9", &ext4(0x44, "file"), 512)
        .file("/sys/block/loop9/loop/backing_file", "/var/x.img\n");
    over_home(&t, ["7:9", "/", "ext4", "/dev/loop9"], 1);
    let t = own_machine("SteamOS");
    let mine = format!("/dev/{}", extra(&t, "vda", None));
    over_home(&t, ["254:9", "/", "ext4", &mine], 1);
}

/// A machine of OS, and its dump as one made before 2026-12-24 is, which
/// nothing refused: the disk of `with_stick` mounted over the system's own
/// data at AT, and sdm1 over sdl1 at /media/disk.
fn dumped_over_own_data(os: &str, at: &str) -> (Tree, Value) {
    let t = with_stick(os);
    data_disk(&t, "sdl", (8, 176), &mbr_disk(&ext4(0x44, "old")));
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "new")));
    mounted(&t, "991 1 8:177 / /media/disk rw - ext4 /dev/sdl1 rw");
    mounted(&t, "992 991 8:193 / /media/disk rw - ext4 /dev/sdm1 rw");
    mounted(&t, "993 1 8:161 / /media/stick rw - ext4 /dev/sdk1 rw");
    let v = own_dump(os, &t, &[]).unwrap().compact();
    let v = v.replace("\"/media/stick\"", &format!("\"{at}\""));
    let mut v = crate::json::parse(&v).unwrap();
    let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) else {
        panic!("{os}: no mounts")
    };
    let by = crate::json::Obj::new()
        .set("target", at)
        .set("source", "/dev/sdk1")
        .set("fstype", "ext4")
        .set("device", "sdk1")
        .set("root", "/");
    let mut two = mounts
        .iter_mut()
        .filter(|m| m.get_str("target") == Some(at));
    two.next().unwrap().put("covered_by", by.build());
    two.next().unwrap().put("covered_by", Value::Null);
    (t, v)
}

/// Load of such a dump has one note for each filesystem, and refuses nothing
/// for them that it didn't: what it says of any data disk (`not_in_tree`)
/// stays as it was.
#[test]
fn an_older_dump_with_a_disk_over_an_own_trees_partition_is_said_by_load() {
    for (os, at) in OWN_DATA {
        let (_, v) = dumped_over_own_data(os, at);
        let said = hidden_warnings(&v);
        assert!(
            said.len() == 1
                && said[0].starts_with("sdl1 holds ext4 \"old\" that is mounted at /media/disk but hidden there by /dev/sdm1 (ext4 \"new\"), which is mounted over it: no backup of files has what is on it, and a restore won't bring it back; if it holds data, back it up another way (the backup of ")
                && said[0].contains(&format!("(the backup of {os} is its own tree, ")),
            "{os}: {said:?}"
        );
        let plan = planned(&v);
        let n = not_restored(&plan);
        let of = |what: &str| -> Vec<&str> {
            n.iter()
                .filter(|n| n.str_field("what") == Some(what))
                .filter_map(|n| n.str_field("device"))
                .collect()
        };
        assert_eq!(of("covering"), ["sdk1"], "{os}: {n:?}");
        let covered = of("covered");
        if os == "SteamOS" {
            assert_eq!(covered, ["vda8", "sdl1"], "{os}: {n:?}");
            assert_eq!(n.len(), 3, "{os}: {n:?}");
        } else {
            assert_eq!(of("not_in_tree"), ["sdl1", "sdm1"], "{os}: {n:?}");
            assert_eq!((covered.len(), n.len()), (1, 4), "{os}: {n:?}");
        }
        let own = n
            .iter()
            .find(|n| {
                n.str_field("what") == Some("covered") && n.str_field("device") != Some("sdl1")
            })
            .unwrap();
        assert!(
            own.text.contains(" is made anew without the files it had: it was mounted at ")
                && own.text.contains(", the files that were seen in its place, goes onto it; unmount what hides it, then dump and back up again before restoring onto that disk"),
            "{os}: {}",
            own.text
        );
        let by = n
            .iter()
            .find(|n| n.str_field("what") == Some("covering"))
            .unwrap();
        assert!(
            by.text.starts_with("sdk1: WARNING: its ext4 \"stick\" is made anew, EMPTY, and whatever the target holds there is erased: it was mounted over the ")
                && by.text.ends_with(" there, and they go onto that; unmount it, then dump and back up again, and back it up another way, before restoring onto that disk"),
            "{os}: {}",
            by.text
        );
        assert!(same_plan(&plan, &planned(&unmentioned(&v))), "{os}");
    }
}

/// A partition that the backup has an image of (`ZimaOS`'s p1, at
/// /mnt/boot) loses nothing under another disk.
#[test]
fn a_hidden_partition_with_an_image_is_not_said() {
    let t = zimaos::live_tree(false);
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "stick")));
    mounted(&t, "990 27 8:161 / /mnt/boot rw - ext4 /dev/sdk1 rw");
    let v = zimaos::live_run(&t).0;
    assert!(hidden_warnings(&v).is_empty() && covers(&v).is_empty());
    let n = not_restored(&planned(&v));
    assert!(
        n.len() == 1 && n[0].str_field("what") == Some("not_in_tree"),
        "{n:?}"
    );
}

/// No recorded machine's layout has one, none's restore mounts another
/// filesystem where the backup was read from one, and no file of theirs goes
/// astray.  The first says little: a recorded layout has no mount IDs and no
/// two mounts at one place, so load has nothing to guess by, and what the dump
/// finds on a real Linux isn't tried here.  (kinoite44's whole mount table is in
/// mounts.rs' tests, with nothing hidden; `ordinary_stacks_are_quiet` has
/// made-up ones.)  The BSDs' and illumos' mount tables have no IDs at all, and
/// never have one.
#[test]
fn no_recorded_machine_has_a_hidden_filesystem() {
    for name in recorded() {
        let v = super::corpus_dump(&name);
        let found = crate::covered::Hidden::of(&v).found;
        assert!(found.is_empty(), "{name}: {found:?}");
        let b = planned(&v);
        let n = hidden_notes(&b);
        assert!(n.is_empty(), "{name}: {n:?}");
        let n = net::last_notes(&b);
        assert!(n.is_empty(), "{name}: {n:?}");
    }
    for name in ["netbsd11", "omnios58"] {
        let mut v = super::corpus_dump(name);
        let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) else {
            panic!("{name}")
        };
        // Another disk's, later at the same place.
        let mut twin = mounts[0].clone();
        twin.put("source", "/dev/xd9e");
        twin.put("device", "xd9e");
        mounts.push(twin);
        let layout = Layout::from_json(v).unwrap();
        let Ok(Parsed::Run(opts)) = parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        let mapping = Mapping::default();
        let b = crate::load::commands::build(&layout, &opts, &mapping);
        assert!(
            hidden_notes(&b)
                .iter()
                .all(|n| !matches!(n.str_field("what"), Some("covered" | "covering"))),
            "{name}: {:?}",
            b.notes
        );
    }
}

/// A bug report's dump names nobody in the new field: a home directory, a
/// label and a share's credentials get the stand-ins they have elsewhere in
/// it, and it plans the same (`run` checks that).
#[test]
fn what_hides_a_mount_is_redacted() {
    let t = machine(
        "not-in-backup-redact",
        "",
        "23 22 8:161 / /home/marguerite/disk rw - ext4 /dev/sdk1 rw\n24 23 8:177 / /home/marguerite/disk rw - ext4 /dev/disk/by-label/margueritesdisk rw\n",
    );
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "old")));
    data_disk(
        &t,
        "sdl",
        (8, 176),
        &mbr_disk(&ext4(0x44, "margueritesdisk")),
    );
    let v = run(&t, true, FakeRunner::default());
    assert!(covers(&v)[0].1.contains("marguerite"));
    let (red, _) = crate::redact::redact(&v);
    assert!(!red.compact().contains("marguerite"), "{}", red.compact());
    let mounts = red.arr_at(&["storage", "mounts"]);
    let hid = mounts
        .iter()
        .find(|m| m.get("covered_by").is_some())
        .unwrap();
    let by = hid.get("covered_by").unwrap();
    assert_eq!(by.get_str("target"), hid.get_str("target"));
    let on = mounts
        .iter()
        .rfind(|m| m.get_str("target") == hid.get_str("target"));
    assert_eq!(by.get_str("source"), on.unwrap().get_str("source"));
}
