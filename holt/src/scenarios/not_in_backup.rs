// ---- files that are in no backup, and what says so ----
//
// The dump sees the filesystem or the pool, no backup of files has what is
// in it, and a restore makes it anew empty or refuses the dump (the user,
// 2026-12-23): a mounted filesystem on an LV that isn't part of an own tree
// (load/unbacked.rs), a ZFS pool that isn't imported (report/zfs.rs), a
// filesystem that another mount hid (covered.rs, load/covered.rs).  A test
// for each such warning and for each case that must stay quiet.  A warning
// only adds words: the plan's problems and commands and the exit status are
// what they were.

use super::audit_probe::{SECTORS, START, ext4, machine, mbr_disk, planned, uuid};
use super::audit_r2bugreport::planned_on;
use super::{
    MIB, easyos, kdelinux, puppy, put, run, set_in, tinyhat, ubuntu_core, warning_texts, zimaos,
};
use crate::json::Value;
use crate::load::codes::{Note, NoteCode};
use crate::load::commands::{Built, Cmd};
use crate::load::{Parsed, Stage, parse_args, reformat};
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::probe::{btrfs, lvm, ufs, xfs, zfs};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;
use std::fmt::Write as _;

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

/// `bko-holt load` of V, the whole command, on rescue system T: its exit
/// status and what it prints.
fn load(v: &Value, t: &Tree, args: &[&str]) -> (u8, String) {
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = parse_args(&a) else {
        panic!("{a:?}")
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let (code, out, err) = crate::load::run(&o, &v.pretty(), &sys);
    (code, out + &err)
}

// ---- a mounted filesystem on an LV, left out of an own tree ----

/// A data disk sdk with LVM on its one partition, the volume group nas: the
/// LV `blob` (dm-20), in use, with nothing on it that is recognised, so an
/// image in every backup; and LVS, dm-21 on: (name, extents of 4 MiB, what
/// is on it).
fn lvm_disk(t: &Tree, lvs: &[(&str, u64, Vec<u8>)]) {
    let mut blob = vec![0u8; 4 * MIB];
    blob[100_000..100_010].copy_from_slice(b"some bytes");
    let all: Vec<(&str, u64, Vec<u8>)> = std::iter::once(("blob", 1, blob))
        .chain(lvs.iter().cloned())
        .collect();
    let id = |n: &str| format!("{n:x<6}");
    let mut text = "nas {\nid = \"Nasvgg-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nseqno = 3\nformat = \"lvm2\"\nstatus = [\"RESIZEABLE\", \"READ\", \"WRITE\"]\nflags = []\nextent_size = 8192\nmax_lv = 0\nmax_pv = 0\nmetadata_copies = 0\n\nphysical_volumes {\n\npv0 {\nid = \"Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\ndevice = \"/dev/sdk1\"\n\nstatus = [\"ALLOCATABLE\"]\nflags = []\ndev_size = 143360\npe_start = 2048\npe_count = 17\n}\n}\n\nlogical_volumes {\n".to_string();
    let mut first = 0;
    for (n, extents, _) in &all {
        let _ = write!(
            text,
            "\n{n} {{\nid = \"{}-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\nflags = []\ncreation_time = 1762300000\ncreation_host = \"nas\"\nsegment_count = 1\n\nsegment1 {{\nstart_extent = 0\nextent_count = {extents}\n\ntype = \"striped\"\nstripe_count = 1\n\nstripes = [\n\"pv0\", {first}\n]\n}}\n}}\n",
            id(n)
        );
        first += extents;
    }
    text += "}\n}\n# Generated by LVM2 version 2.03.23(2) (2023-11-21)\n\ncontents = \"Text Format Volume Group\"\nversion = 1\n\ndescription = \"\"\n\ncreation_host = \"nas\"\ncreation_time = 1794670300\n";
    let mut img = vec![0u8; 72 * MIB];
    mbr_entry(&mut img[..512], 0, 0, 0x8e, 2048, 143_360);
    put(&mut img, 2048, &lvm::sample::pv_with(512, 1 << 20, &text));
    t.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, 2048, 143_360, &img)
        .file("/sys/block/sdk/device/model", "");
    for (i, (n, extents, on)) in all.iter().enumerate() {
        let dm = format!("dm-{}", 20 + i);
        let mut b = vec![0u8; usize::try_from(*extents).unwrap() * 4 * MIB];
        put(&mut b, 0, on);
        t.disk(&dm, &format!("251:{}", 20 + i), &b, 512)
            .file(&format!("/sys/block/{dm}/dm/name"), format!("nas-{n}\n"))
            .file(
                &format!("/sys/block/{dm}/dm/uuid"),
                format!(
                    "LVM-Nasvggaaaabbbbccccddddeeeeffffff{}aaaabbbbccccddddeeeeffffff\n",
                    id(n)
                ),
            )
            .file(&format!("/sys/block/{dm}/slaves/sdk1"), "")
            .file(&format!("/sys/block/sdk/sdk1/holders/{dm}"), "")
            .symlink(&format!("/dev/mapper/nas-{n}"), &format!("../{dm}"));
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

/// Beside an LV that is backed up as an image, a mounted ext4 on another LV
/// of a data disk comes back empty on every own-tree system: one
/// `not_restored` note says so, naming it as LVM does.  (That disk holds a
/// backup source, the image, so but for `ZimaOS` nothing refuses it as "not
/// in the backup": the note is all that is said.)  Mounted nowhere it keeps
/// the note it had (rawvol.rs `unmounted_lv_note`), and that alone.
/// Problems and commands are the same either way.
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
        assert_eq!(b.problems, i.problems, "{os}");
        assert_eq!(
            b.problems
                .iter()
                .any(|p| p.contains("--leave-out-disk sdk")),
            *os == "ZimaOS",
            "{os}: {:?}",
            b.problems
        );
        assert_eq!(commands(&b), commands(&i), "{os}");
        assert!(b.unbacked.is_empty() && i.unbacked.is_empty(), "{os}");
    }
}

/// The whole command line: KDE Linux and that disk are restored as before,
/// exit 0, and the plan says what comes back empty.
#[test]
fn a_mounted_lv_outside_an_own_tree_is_no_problem() {
    let r = rescue(&["vdc", "vdd"]);
    let maps = ["--map", "nvme0n1=vdc", "--map", "sdk=vdd"];
    for at_media in [true, false] {
        let t = kdelinux::kdelinux_tree(true);
        share_disk(&t, at_media);
        let v = run(&t, true, kdelinux::kdelinux_runner());
        let (code, text) = load(&v, &r, &maps);
        assert_eq!(code, crate::load::EXIT_OK, "{text}");
        assert_eq!(
            text.contains("nas/share: WARNING: its ext4 \"share\" is made anew, EMPTY"),
            at_media,
            "{text}"
        );
        // Nothing to accept: it is made anew without a question.
        let mut a = maps.to_vec();
        a.extend(["--accept-empty", "dm-21"]);
        let (code, text) = load(&v, &r, &a);
        assert_eq!(code, crate::load::EXIT_PLAN_PROBLEMS, "{text}");
    }
}

/// A btrfs on the LVs nas/a and nas/b, devids 1 and 2.
fn btrfs_on_two(t: &Tree) {
    let dev = |devid: u8| {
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
    };
    lvm_disk(t, &[("a", 8, dev(1)), ("b", 8, dev(2))]);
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

/// `bko-holt dump` of T, its commands answered by R, without the disks OUT
/// (--exclude-disk).
fn dump(t: &Tree, r: FakeRunner, out: &[&str]) -> Value {
    let sys = Sys::new(t.root(), Box::new(r), true);
    let out: Vec<String> = out.iter().map(ToString::to_string).collect();
    let (only, exclude) = crate::report::choose_disks(&sys, &[], &out).unwrap();
    let os = crate::osrel::read(&sys);
    let luks = crate::luksheader::Options::default();
    crate::report::build_with(
        &sys,
        os.as_ref(),
        "2026-11-04T00:00:00Z",
        &only,
        &exclude,
        &luks,
    )
}

/// Dump V's warnings of ZFS.
fn zfs_warnings(v: &Value) -> Vec<String> {
    let mut w = warning_texts(v);
    w.retain(|w| w.starts_with("ZFS"));
    w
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

/// What the dump says of the pool on sdk1, up to the ways out.
fn idle(state: u64) -> &'static str {
    match state {
        1 => {
            "ZFS: the exported ZFS pool tank (GUID 888) on sdk1 of disk sdk isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump as it stands; "
        }
        2 => {
            "ZFS: the ZFS pool tank (GUID 888) on sdk1 of disk sdk was destroyed, but its labels are still there: nothing that was in it is in the backup, and bko-holt load may refuse this dump as it stands; "
        }
        _ => {
            "ZFS: the ZFS pool tank (GUID 888) on sdk1 of disk sdk isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump as it stands; "
        }
    }
}
const WITHOUT_SDK: &str = "if it isn't wanted, dump again without that disk (--exclude-disk sdk), which leaves out everything on it";

/// A data disk with a pool nothing imported, in use when its machine died,
/// exported or destroyed: load refuses the dump, and the dump says so, with
/// the ways out, which are ways out.  The warning is all that is new: the
/// plan is the same without it.
#[test]
fn a_pool_that_isnt_imported_is_said_by_the_dump() {
    let r = rescue(&["vdb", "vdc"]);
    let maps = ["--map", "sda=vdb", "--map", "sdk=vdc"];
    for state in [0, 1, 2] {
        let t = machine("not-in-backup-idle", "", "");
        pool_disk(&t, "sdk", (8, 160), &pool("tank", 888, state, "sdk1"));
        let v = run(&t, true, FakeRunner::default());
        let import = if state == 2 {
            "to have it back, import it (`zpool import -D 888`), then dump and back up again; "
        } else {
            "if it holds data, import it (`zpool import 888`), then dump and back up again; "
        };
        assert_eq!(
            zfs_warnings(&v),
            [format!("{}{import}{WITHOUT_SDK}", idle(state))],
            "{state}"
        );
        let b = planned_on(&v, "sda");
        // (Of a destroyed one the dump only says that load may refuse it.)
        if state != 2 {
            assert_eq!(refused_pools(&b), ["tank"], "{state}: {:?}", b.problems);
            let (code, text) = load(&v, &r, &maps);
            assert_eq!(code, crate::load::EXIT_PLAN_PROBLEMS, "{state}: {text}");
        }
        let mut quiet = v.clone();
        set_in(&mut quiet, &["warnings"], Value::Arr(Vec::new()));
        let without = planned_on(&quiet, "sda");
        assert_eq!(
            (&b.problems, commands(&b)),
            (&without.problems, commands(&without)),
            "{state}"
        );
        // Without that disk there is nothing to say, and load takes the dump.
        let v = dump(&t, FakeRunner::default(), &["sdk"]);
        assert!(
            zfs_warnings(&v).is_empty(),
            "{state}: {:?}",
            zfs_warnings(&v)
        );
        let (code, text) = load(&v, &r, &maps[..2]);
        assert_eq!(code, crate::load::EXIT_OK, "{state}: {text}");
    }
}

/// Which devices and disks it names: a pool on two disks, one on a whole
/// disk, one that `zpool create tank /dev/sdk` gave a table of its own; and
/// a pool without a GUID, which `zpool import` takes by its name.
#[test]
fn the_pools_devices_and_disks_are_named() {
    let said = |add: &dyn Fn(&Tree)| {
        let t = machine("not-in-backup-idle-devs", "", "");
        add(&t);
        let v = run(&t, true, FakeRunner::default());
        let w = zfs_warnings(&v);
        assert_eq!(refused_pools(&planned_on(&v, "sda")), ["tank"]);
        assert_eq!(w.len(), 1, "{w:?}");
        w[0].clone()
    };
    let cfg = pool("tank", 888, 0, "sdk1");
    let w = said(&|t| {
        pool_disk(t, "sdk", (8, 160), &cfg);
        pool_disk(t, "sdl", (8, 176), &cfg);
    });
    assert!(
        w.contains(" on sdk1, sdl1 of disks sdk, sdl isn't imported: ")
            && w.ends_with("; if it isn't wanted, dump again without those disks (--exclude-disk sdk --exclude-disk sdl), which leaves out everything on them"),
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
    let Value::Obj(mut o) = cfg.clone() else {
        unreachable!()
    };
    o.retain(|(k, _)| k != "pool_guid");
    let w = said(&|t| pool_disk(t, "sdk", (8, 160), &Value::Obj(o.clone())));
    assert!(
        w.contains(" ZFS pool tank on sdk1 of disk sdk isn't imported: ")
            && w.contains("(`zpool import tank`)"),
        "{w}"
    );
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
        zfs_warnings(&v),
        [
            "ZFS: the ZFS pool tank (GUID 888) on sda2 of disk sda isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump as it stands; if it holds data, import it (`zpool import 888`), then dump and back up again; if it isn't wanted, clear its labels (`zpool labelclear`) and dump again (sda can't be left out: / is mounted from sda1)"
        ]
    );
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    assert!(crate::report::choose_disks(&sys, &[], &["sda".to_string()]).is_err());
    // Nor is the last disk there is.
    let t = machine("not-in-backup-idle-net", "", "");
    t.file(
        "/proc/self/mountinfo",
        "22 1 0:30 / / rw,relatime shared:1 - nfs4 nas:/srv/root rw\n",
    );
    let img = mbr_disk(&zfs::pack::vdev(64 * MIB, &pool("tank", 888, 0, "sda1")));
    data_disk(&t, "sda", (8, 0), &img);
    let w = zfs_warnings(&run(&t, true, FakeRunner::default()));
    assert!(
        w.len() == 1
            && w[0].ends_with(
                "; if it isn't wanted, clear its labels (`zpool labelclear`) and dump again"
            ),
        "{w:?}"
    );
}

/// An LV with a pool on it is a virtual machine's disk as like as not: the
/// next dump has an image of it once nothing has it active.
#[test]
fn a_pool_on_an_lv_may_be_a_virtual_machines() {
    let t = machine("not-in-backup-idle-lv", "", "");
    let vdev = zfs::pack::vdev(64 * MIB, &pool("tank", 888, 0, "vda"));
    lvm_disk(&t, &[("guest", 16, vdev)]);
    let v = run(&t, true, FakeRunner::default());
    let w = zfs_warnings(&v);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].starts_with("ZFS: the ZFS pool tank (GUID 888) on dm-21 (nas-guest) of disk sdk isn't imported: ")
            && w[0].contains("; if a virtual machine uses it, stop that and deactivate the volume (`lvchange -an nas/guest`), so that the next dump has an image of it; if it isn't wanted, "),
        "{w:?}"
    );
    assert_eq!(refused_pools(&planned_on(&v, "sda")), ["tank"]);
}

/// An XFS made over an older pool's disk leaves that one's labels, and load
/// refuses the dump for them, its files backed up or not: said, but never to
/// import that pool or to clear the labels, which would destroy the XFS.
/// The same for a disk that was partitioned since, and for a volume group.
#[test]
fn an_old_pools_labels_under_what_is_in_use_are_not_to_be_cleared() {
    let cfg = pool("tank", 888, 0, "sdk1");
    let mut fs = zfs::pack::vdev(64 * MIB, &cfg);
    fs[..4096].copy_from_slice(&xfs::sample::image("srv")[..4096]);
    let srv = "24 22 8:161 / /srv rw,relatime shared:3 - xfs /dev/sdk1 rw\n";
    let t = machine(
        "not-in-backup-idle-xfs",
        "/dev/sdk1 /srv xfs defaults 0 2\n",
        srv,
    );
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&fs));
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(
        zfs_warnings(&v),
        [
            "ZFS: sdk1 is in use (xfs mounted at /srv), but still has the labels of an older ZFS pool, tank (GUID 888), that isn't imported: bko-holt load refuses this dump as it stands; don't import that pool or clear its labels (`zpool labelclear`), which would destroy what sdk1 holds now: save that, wipe sdk1 and make it anew, then dump and back up again; or dump again without that disk (--exclude-disk sdk), which leaves out everything on it"
        ]
    );
    assert_eq!(refused_pools(&planned_on(&v, "sda")), ["tank"]);
    // Not mounted: which of the two is there isn't known.
    let t = machine("not-in-backup-idle-xfs2", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&fs));
    let w = zfs_warnings(&run(&t, true, FakeRunner::default()));
    assert!(
        w.len() == 1
            && w[0].starts_with(idle(0))
            && w[0].ends_with(&format!("{WITHOUT_SDK}; sdk1 has the signature of xfs too: make sure first which of the two it holds")),
        "{w:?}"
    );
    // Label 1 of a pool that once had the whole of sda, below partition 1.
    let t = machine("not-in-backup-idle-whole", "", "");
    let mut img = std::fs::read(t.p("/dev/sda")).unwrap();
    put(
        &mut img,
        (256 + 16) * 2,
        &zfs::pack::packed(&pool("tank", 888, 0, "sda")),
    );
    data_disk(&t, "sda", (8, 0), &img);
    let w = zfs_warnings(&run(&t, true, FakeRunner::default()));
    assert!(
        w.len() == 1
            && w[0].starts_with(
                "ZFS: sda is in use (it has partitions), but still has the labels of "
            )
            && w[0]
                .ends_with(": save that, wipe sda and make it anew, then dump and back up again"),
        "{w:?}"
    );
    // The same label in a PV with an active LV.
    let t = machine("not-in-backup-idle-pv", "", "");
    share_disk(&t, false);
    let mut img = std::fs::read(t.p("/dev/sdk")).unwrap();
    put(&mut img, 2048 + (256 + 16) * 2, &zfs::pack::packed(&cfg));
    data_disk(&t, "sdk", (8, 160), &img);
    let w = zfs_warnings(&run(&t, true, FakeRunner::default()));
    assert!(
        w.len() == 1
            && w[0].starts_with("ZFS: sdk1 is in use (LVM2_member, with dm-20, dm-21 on it), but still has the labels of ")
            && w[0].contains("don't import that pool or clear its labels"),
        "{w:?}"
    );
}

/// What zpool answers of an imported pool NAME with this GUID on DEV.
fn imported(name: &str, guid: u64, dev: &str) -> FakeRunner {
    FakeRunner::default()
        .with("zpool list -H -o name", &format!("{name}\n"))
        .with(
            &format!("zpool get -H -p -o property,value,source all {name}"),
            &format!("size\t1000\t-\nguid\t{guid}\t-\nashift\t12\tlocal\n"),
        )
        .with(
            &format!("zpool status -j --json-int -P {name}"),
            &format!(
                r#"{{"pools": {{"{name}": {{"name": "{name}", "state": "ONLINE", "vdevs": {{"{name}": {{"name": "{name}", "vdev_type": "root", "vdevs": {{"/dev/{dev}": {{"name": "/dev/{dev}", "vdev_type": "disk", "path": "/dev/{dev}"}}}}}}}}}}}}}}"#
            ),
        )
        .with("zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot", "")
        .with("zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all", "")
}

/// The dump keeps quiet where load does: a pool that is imported (by its
/// GUID: it may have been renamed), a spare's or a cache device's label,
/// which has no pool's name, and a pool on an LV the backup has an image of.
/// One with an imported pool's name keeps the warning it had, and where
/// zpool failed with ZFS mounted that failure's is all: what is imported
/// isn't known.
#[test]
fn a_pool_load_takes_is_not_said() {
    let quiet = |what: &str, add: &dyn Fn(&Tree), r: FakeRunner| {
        let t = machine("not-in-backup-idle-quiet", "", "");
        add(&t);
        let v = run(&t, true, r);
        assert!(
            zfs_warnings(&v).is_empty(),
            "{what}: {:?}",
            zfs_warnings(&v)
        );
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
    let w = zfs_warnings(&run(&t, true, imported("tank", 888, "sdk1")));
    assert!(
        w.len() == 1 && w[0].starts_with("ZFS: an exported ZFS pool tank (GUID 999, on sdl1) has the imported tank's name but isn't it"),
        "{w:?}"
    );

    let t = machine("not-in-backup-idle-error", "", "");
    tank(&t);
    mounted(
        &t,
        "24 22 0:41 / /tank rw,relatime shared:3 - zfs tank rw,xattr,noacl",
    );
    let v = run(&t, true, FakeRunner::default());
    let w = zfs_warnings(&v);
    assert!(
        w.len() == 1 && w[0].starts_with("ZFS file systems are mounted, but "),
        "{w:?}"
    );
    // Not where they only say that there is none: it isn't imported.
    let none = FakeRunner::default().with("zpool list -H -o name", "");
    let t = machine("not-in-backup-idle-none", "", "");
    tank(&t);
    let w = zfs_warnings(&run(&t, true, none));
    assert!(w.len() == 1 && w[0].starts_with(idle(0)), "{w:?}");
}

/// A machine on ZFS with a second pool that isn't imported: only that one is
/// said.
#[test]
fn an_idle_pool_beside_an_imported_one_is_said() {
    let (t, r) = super::zfs_root_tree();
    pool_disk(&t, "vdk", (254, 160), &pool("tank", 888, 1, "vdk1"));
    let w = zfs_warnings(&run(&t, true, r));
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(w[0], format!("{}if it holds data, import it (`zpool import 888`), then dump and back up again; {WITHOUT_SDK}", idle(1)).replace("sdk", "vdk"));
}

/// `FreeBSD`'s dump says it too, as load refuses that: it offers
/// --exclude-disk where the dump would take it.
#[test]
fn an_idle_pool_is_said_on_freebsd() {
    use crate::other::Family;
    const UFS: &str = "516e7cb6-6ecf-11d6-8ff8-00022d09712b";
    const ZFS: &str = "516e7cba-6ecf-11d6-8ff8-00022d09712b";
    let vdev = zfs::pack::vdev(3 * MIB, &pool("tank", 888, 1, "ada1p1"));
    let gpt = |parts: &[(&str, &[u8])]| {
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
    };
    let root = ufs::sample::image("root");
    // The pool on its own disk, then on the system's.
    for own in [true, false] {
        let t = Tree::new("not-in-backup-idle-freebsd");
        let sda: Vec<(&str, &[u8])> = if own {
            vec![(UFS, &root)]
        } else {
            vec![(UFS, &root), (ZFS, &vdev)]
        };
        t.file("/dev/ada0", gpt(&sda))
            .file(
                "/dev/ada1",
                if own {
                    gpt(&[(ZFS, &vdev)])
                } else {
                    vec![0u8; 8 * MIB]
                },
            )
            .file("/etc/fstab", "/dev/ada0p1\t/\tufs\trw\t1\t1\n");
        let disk = |n: &str| {
            format!(
                "{n}\n\t512         \t# sectorsize\n\t8388608     \t# mediasize in bytes (8.0M)\n"
            )
        };
        let r = FakeRunner::default()
            .with("sysctl -n kern.disks", "ada1 ada0")
            .with("sysctl -n machdep.bootmethod", "BIOS")
            .with("diskinfo -v ada0", &disk("ada0"))
            .with("diskinfo -v ada1", &disk("ada1"))
            .with("mount -p", "/dev/ada0p1\t/\tufs\trw\t1 1\n");
        let sys = Sys::new(t.root(), Box::new(r), true);
        let v = crate::other::freebsd::report(&sys, Family::FreeBsd, None, "2026-11-04T00:00:00Z");
        let (on, rid) = if own {
            (
                "ada1p1 of disk ada1",
                "dump again without that disk (--exclude-disk ada1), which leaves out everything on it",
            )
        } else {
            (
                "ada0p2 of disk ada0",
                "clear its labels (`zpool labelclear`) and dump again (ada0 can't be left out: / is mounted from ada0p1)",
            )
        };
        assert_eq!(
            zfs_warnings(&v),
            [format!(
                "ZFS: the exported ZFS pool tank (GUID 888) on {on} isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump as it stands; if it holds data, import it (`zpool import 888`), then dump and back up again; if it isn't wanted, {rid}"
            )]
        );
    }
}

/// And so do the dumps of `NetBSD`, `OpenBSD` and illumos, which have no
/// --exclude-disk; `OpenBSD` has no ZFS to import it with either.  Recorded
/// machines, with that pool's label record added.
#[test]
fn an_idle_pool_is_said_on_netbsd_openbsd_and_illumos() {
    use crate::other::Family;
    for (name, fam) in [
        ("netbsd11", Family::NetBsd),
        ("openbsd8", Family::OpenBsd),
        ("omnios58", Family::Illumos),
    ] {
        let mut v = super::corpus_dump(name);
        let Some(Value::Arr(labels)) = v.at_mut(&["storage", "zfs", "pools_from_labels"]) else {
            panic!("{name}")
        };
        labels.push(
            crate::json::parse(
                r#"{"name": "tank", "pool_guid": "888", "state": 0, "member_devices": ["xd1e"]}"#,
            )
            .unwrap(),
        );
        let layout = crate::load::layout::Layout::from_json(v.clone()).unwrap();
        let Ok(Parsed::Run(opts)) = parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        let mapping = crate::load::target::Mapping::default();
        let b = crate::load::commands::build(&layout, &opts, &mapping);
        assert_eq!(refused_pools(&b), ["tank"], "{name}: {:?}", b.problems);
        let t = Tree::new("not-in-backup-idle-other");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        crate::report::idle_pool_warnings(&sys, Some(fam), &v);
        let ways = if fam == Family::OpenBsd {
            "this system has no ZFS: if it holds data, save that on one that has; if it isn't wanted, clear its labels there (`zpool labelclear`), and dump again"
        } else {
            "if it holds data, import it (`zpool import 888`), then dump and back up again; if it isn't wanted, clear its labels (`zpool labelclear`) and dump again"
        };
        assert_eq!(
            sys.warnings(),
            [format!(
                "ZFS: the ZFS pool tank (GUID 888) on xd1e isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump as it stands; {ways}"
            )],
            "{name}"
        );
    }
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

/// The mounts that dump V has as hidden, each with what it records of the
/// one that hides it.
fn covers(v: &Value) -> Vec<(String, String)> {
    let of = |m: &Value| {
        let at = m.get_str("target")?.to_string();
        Some((at, m.get("covered_by")?.compact()))
    };
    let mounts = v.arr_at(&["storage", "mounts"]);
    mounts.iter().filter_map(of).collect()
}

/// V as a bko-holt wrote it that didn't record what hides a mount.
fn unrecorded(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) {
        for m in mounts {
            if let Value::Obj(o) = m {
                o.retain(|(k, _)| k != "covered_by");
            }
        }
    }
    v
}

/// V with nothing hidden in it, what was on top at one place being mounted
/// at another: load's plan, with none of its words on them.
fn unmentioned(v: &Value) -> Value {
    let hidden = covers(v);
    let mut v = unrecorded(v);
    if let Some(Value::Arr(mounts)) = v.at_mut(&["storage", "mounts"]) {
        for (at, _) in hidden {
            let there = |m: &&mut Value| m.get_str("target") == Some(&at);
            if mounts.iter_mut().filter(there).count() > 1 {
                let on_top = mounts.iter_mut().rfind(there).unwrap();
                on_top.put("target", "/elsewhere");
            }
        }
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

/// The notes of `not_restored` on a hidden filesystem, and on the one that
/// hid it.  (One mounted nowhere has its own, load/unbacked.rs.)
fn hidden_notes(b: &Built) -> Vec<Note> {
    let mut n = not_restored(b);
    n.retain(|n| matches!(n.str_field("what"), Some("covered" | "covering")));
    n
}

/// Whether two plans are the same: their problems, their commands and what
/// they ask --accept-empty for.
fn same_plan(a: &Built, b: &Built) -> bool {
    a.problems == b.problems
        && commands(a) == commands(b)
        && a.unbacked.is_empty() == b.unbacked.is_empty()
}

/// The dump names each filesystem that another mount hides, with where it is
/// mounted, what hides it and what to do, and records that for load; one
/// warning for each, whatever hides it: a disk, at its place or above it, a
/// memory filesystem, a share, an automount, one directory of a filesystem,
/// or a disk that is left out of the dump.
#[test]
fn a_hidden_filesystem_is_said_by_the_dump() {
    let t = two_disks();
    let says = |v: &Value, at: &str, by: &str, what: &str, record: &str| {
        assert_eq!(
            hidden_warnings(v),
            [format!(
                "sdk1 holds ext4 \"old\" that is mounted at {at} but hidden there by {by}: no backup of files has {what}, and a restore won't bring it back; if it holds data, unmount what hides it or mount it elsewhere, then dump and back up again, or back it up another way"
            )]
        );
        let record = format!("{{\"target\":\"/srv\",{record}}}");
        assert_eq!(covers(v), [(at.to_string(), record)]);
    };
    for (over, by, record) in [
        (
            "8:177 / /srv rw - ext4 /dev/sdl1 rw",
            "/dev/sdl1 (ext4 \"new\")",
            r#""source":"/dev/sdl1","fstype":"ext4","device":"sdl1","root":"/""#,
        ),
        (
            "8:1 /data /srv rw - ext4 /dev/sda1 rw",
            "/dev/sda1 (ext4, only its directory /data)",
            r#""source":"/dev/sda1","fstype":"ext4","device":"sda1","root":"/data""#,
        ),
        (
            "0:55 / /srv rw - tmpfs tmpfs rw",
            "a tmpfs",
            r#""source":"tmpfs","fstype":"tmpfs","device":null,"root":"/""#,
        ),
        (
            "0:56 / /srv rw - nfs4 nas:/export/srv rw",
            "nas:/export/srv (nfs4)",
            r#""source":"nas:/export/srv","fstype":"nfs4","device":null,"root":"/""#,
        ),
        (
            "0:57 / /srv rw - autofs systemd-1 rw,fd=52,direct",
            "systemd-1 (autofs)",
            r#""source":"systemd-1","fstype":"autofs","device":null,"root":"/""#,
        ),
        // (One of whose layers sdk1 is none.)
        (
            "0:58 / /srv rw - overlay overlay rw,lowerdir=/a,upperdir=/b,workdir=/w",
            "an overlay",
            r#""source":"overlay","fstype":"overlay","device":null,"root":"/""#,
        ),
    ] {
        let v = hidden_dump(&t, "", &format!("{OLD}24 23 {over}\n"), &[]);
        let by = format!("{by}, which is mounted over it");
        says(&v, "/srv", &by, "what is on it", record);
    }
    let new = r#""source":"/dev/sdl1","fstype":"ext4","device":"sdl1","root":"/""#;
    let v = hidden_dump(&t, "", BELOW, &[]);
    let by = "/dev/sdl1 (ext4 \"new\"), which is mounted over /srv";
    says(&v, "/srv/data", by, "what is on it", new);
    // The disk on top left out: it is known by its source.
    let v = hidden_dump(&t, "", &format!("{OLD}{NEW}"), &["sdl"]);
    let by = "/dev/sdl1 (ext4), which is mounted over it";
    says(
        &v,
        "/srv",
        by,
        "what is on it",
        &new.replace("\"sdl1\"", "null"),
    );
    // Only a directory of its own on top: the backup has that much.
    let v = hidden_dump(
        &t,
        "",
        &format!("{OLD}24 23 8:161 /sub /srv rw - ext4 /dev/sdk1 rw\n"),
        &[],
    );
    let by = "/dev/sdk1 (ext4 \"old\", only its directory /sub), which is mounted over it";
    let own = r#""source":"/dev/sdk1","fstype":"ext4","device":"sdk1","root":"/sub""#;
    says(&v, "/srv", by, "the rest of what is on it", own);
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

/// What the notes say after the reason, on a system whose mounts are the
/// backup.
const WAYS: &str = "; if it holds data, unmount what hides it or mount it elsewhere, then dump and back up again (or back it up another way) before restoring onto that disk";

/// load's note of sdk1, hidden at AT by BY, that comes back empty.
fn comes_empty(at: &str, by: &str) -> String {
    format!(
        "sdk1: WARNING: its ext4 \"old\" is made anew, EMPTY: it was mounted at {at}, with {by}, when the dump was made, so no backup of files has what was on it, and whatever the target holds there is erased{WAYS}"
    )
}

/// The same of sdk1 where the restore mounts it at AT, and what the backup
/// has there goes onto it.
fn gets_files(at: &str, by: &str) -> String {
    format!(
        "sdk1: WARNING: its ext4 \"old\" is made anew without the files it had: it was mounted at {at}, with {by}, when the dump was made, so no backup of files has those, and whatever the target holds there is erased; the restore mounts it at {at}, and what the backup has under {at}, the files that were seen in its place, goes onto it{WAYS}"
    )
}

/// load mounts by fstab, not by what was on top.  Of two filesystems at one
/// place, the one the restore mounts there gets the files that were seen,
/// and the other comes back empty: the hidden one, or the one that hid it.
/// The notes say which, and the mount stage bears them out.
#[test]
fn of_two_at_one_place_load_says_which_comes_back_empty() {
    let t = two_disks();
    let (old, new) = (fstab_line(0x33, "/srv"), fstab_line(0x44, "/srv"));
    let by = "/dev/sdl1 (ext4 \"new\") mounted over it";
    let cover = "sdl1: WARNING: its ext4 \"new\" is made anew, EMPTY, and whatever the target holds there is erased: it was mounted over the ext4 \"old\" on sdk1 at /srv when the dump was made, so the backup has its files under /srv, but the restore mounts sdk1 there (fstab's line for /srv), and they go onto that; to have them on it again, mount it elsewhere, then dump and back up again before restoring onto that disk, or copy them onto it afterwards";
    // fstab; what the mount stage has at /srv, the last on top.
    for (fstab, at) in [
        (String::new(), vec!["sds1 /srv"]),
        (new.clone(), vec!["sds1 /srv"]),
        (old.clone(), vec!["sdr1 /srv"]),
        (format!("{old}{new}"), vec!["sdr1 /srv", "sds1 /srv"]),
        (format!("{new}{old}"), vec!["sds1 /srv", "sdr1 /srv"]),
    ] {
        let v = hidden_dump(&t, &fstab, &format!("{OLD}{NEW}"), &[]);
        let b = planned(&v);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(places(&b)[1..], at, "{fstab}");
        let gets = at.last() == Some(&"sdr1 /srv");
        let line = |of: &str| fstab.contains(of).then_some("/srv");
        let mut says = vec![(
            if gets {
                gets_files("/srv", by)
            } else {
                comes_empty("/srv", by)
            },
            "sdk1",
            "covered",
            line(&old),
        )];
        if gets {
            says.push((cover.to_string(), "sdl1", "covering", line(&new)));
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
    for fstab in ["", data.as_str(), srv.as_str(), &format!("{srv}{data}")] {
        let v = hidden_dump(&t, fstab, BELOW, &[]);
        let b = planned(&v);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(places(&b)[1..], ["sds1 /srv", "sdr1 /srv/data"], "{fstab}");
        let by = "/dev/sdl1 (ext4 \"new\") mounted over /srv";
        let notes = hidden_notes(&b);
        assert_eq!(notes.len(), 1, "{fstab}: {notes:?}");
        assert_eq!(notes[0].text, gets_files("/srv/data", by), "{fstab}");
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
    let gets = |by: &str| gets_files("/srv", &over(by));
    let empty = |by: &str| comes_empty("/srv", &over(by));
    let of_root = gets("/dev/sda1 (ext4, only its directory /data)");
    let of_its = gets("/dev/sdk1 (ext4 \"old\", only its directory /sub)")
        .replace("the files it had:", "the files it had outside /sub:");
    for (fstab, on, out, says) in [
        ("", tmpfs, vec![], gets("a tmpfs")),
        (&line, tmpfs, vec![], gets("a tmpfs")),
        (&line, autofs, vec![], gets("systemd-1 (autofs)")),
        ("", share, vec![], empty("nas:/export/srv (nfs4)")),
        (&line, share, vec![], gets("nas:/export/srv (nfs4)")),
        (&line, NEW, vec!["sdl"], empty("/dev/sdl1 (ext4)")),
        ("", NEW, vec!["sdl"], empty("/dev/sdl1 (ext4)")),
        ("", root, vec![], of_root.clone()),
        (&line, root, vec![], of_root),
        ("", own, vec![], of_its.clone()),
        (&line, own, vec![], of_its),
    ] {
        let v = hidden_dump(&t, fstab, &format!("{OLD}{on}"), &out);
        let b = planned(&v);
        assert!(b.problems.is_empty(), "{on}: {:?}", b.problems);
        let notes: Vec<String> = hidden_notes(&b).into_iter().map(|n| n.text).collect();
        assert_eq!(notes, [says], "{fstab}{on}");
        // An older dump lists neither a memory filesystem nor an automount;
        // of the others load tells the same.
        let was = planned(&unrecorded(&v));
        assert!(same_plan(&b, &was), "{on}");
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
    for (fstab, at, whats) in [
        (String::new(), vec!["sds1 /mnt/new"], vec!["covered"]),
        (new.clone(), vec!["sds1 /mnt/new"], vec!["covered"]),
        (old.clone(), vec!["sdr1 /srv"], vec!["covered", "covering"]),
        (
            format!("{old}{new}"),
            vec!["sdr1 /srv", "sds1 /mnt/new"],
            vec!["covered"],
        ),
    ] {
        let b = planned(&hidden_dump(&t, &fstab, &mounts, &[]));
        assert_eq!(places(&b)[1..], at, "{fstab}");
        let n = hidden_notes(&b);
        let what: Vec<&str> = n.iter().filter_map(|n| n.str_field("what")).collect();
        assert_eq!(what, whats, "{fstab}: {n:?}");
        let by = "/dev/sdl1 (ext4 \"new\") mounted over it";
        let says = if fstab.contains(&old) {
            gets_files("/srv", by)
        } else {
            comes_empty("/srv", by)
        };
        assert_eq!(n[0].text, says, "{fstab}");
    }
}

/// Only words: the plan of a dump with a hidden filesystem is the one it had
/// without them, its problems, commands and exit status; nothing is asked of
/// --accept-empty, nor taken by it.
#[test]
fn a_hidden_filesystem_is_no_problem() {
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
        assert!(!hidden_notes(&b).is_empty(), "{fstab}: {:?}", b.notes);
        assert!(hidden_notes(&was).is_empty(), "{fstab}: {:?}", was.notes);
        assert!(same_plan(&b, &was) && b.unbacked.is_empty(), "{fstab}");
        for (v, said) in [(&v, true), (&quiet, false)] {
            let (code, text) = load(v, &on, &maps);
            assert_eq!(code, crate::load::EXIT_OK, "{text}");
            assert_eq!(
                text.contains("sdk1: WARNING: its ext4 \"old\" is made anew"),
                said,
                "{text}"
            );
            let mut args = maps.to_vec();
            args.extend(["--accept-empty", "sdk1"]);
            let (code, text) = load(v, &on, &args);
            assert_eq!(code, crate::load::EXIT_PLAN_PROBLEMS, "{text}");
        }
    }
}

/// A dump made before it recorded what hides a mount: of two filesystems at
/// one place load tells it by their order, with the same words.  One below a
/// covered directory it can't tell.
#[test]
fn an_older_dump_with_two_at_one_place_is_told_the_same() {
    let t = two_disks();
    for fstab in [
        String::new(),
        fstab_line(0x33, "/srv"),
        fstab_line(0x44, "/srv"),
    ] {
        let v = hidden_dump(&t, &fstab, &format!("{OLD}{NEW}"), &[]);
        let (b, was) = (planned(&v), planned(&unrecorded(&v)));
        assert!(same_plan(&b, &was), "{fstab}");
        assert!(!hidden_notes(&was).is_empty(), "{fstab}");
        assert_eq!(b.notes, was.notes, "{fstab}");
    }
    let v = hidden_dump(&t, "", BELOW, &[]);
    let (b, was) = (planned(&v), planned(&unrecorded(&v)));
    assert!(same_plan(&b, &was) && hidden_notes(&was).is_empty());
}

/// Nothing is said where nothing is lost: of what isn't on the dump's disks,
/// of a filesystem that is seen all the same, by what covers it or at
/// another place, and of one hidden only while the dump runs.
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
            assert!(notes.is_empty(), "{what}: {notes:?}");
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

/// A partition that the restore leaves empty anyhow (an NTFS), under
/// another: it isn't said to be made.  Where fstab names it, the restore
/// mounts nothing there, and the one that hid it gets nothing back either.
/// Over another it has no note of its own: that is what format's says.
#[test]
fn a_windows_partition_and_another_at_one_place() {
    let mut ntfs = vec![0u8; 65536];
    ntfs[3..11].copy_from_slice(b"NTFS    ");
    ntfs[11..13].copy_from_slice(&512u16.to_le_bytes());
    ntfs[13] = 8;
    ntfs[0x28..0x30].copy_from_slice(&(SECTORS - 1).to_le_bytes());
    ntfs[0x48..0x50].copy_from_slice(&0x0123_4567_89ab_cdefu64.to_le_bytes());
    ntfs[510..512].copy_from_slice(&[0x55, 0xaa]);
    let t = machine("not-in-backup-ntfs", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "old")));
    data_disk(&t, "sdl", (8, 176), &mbr_disk(&ntfs));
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
        "sdk1: WARNING: its ext4 \"old\" is made anew, EMPTY, and whatever the target holds there is erased: it was mounted over the ntfs on sdl1 at /srv when the dump was made, so the backup has its files under /srv, but the restore mounts nothing at /srv, so they don't go back on it; to have them on it again, mount it elsewhere, then dump and back up again before restoring onto that disk, or copy them onto it afterwards"
    );
    let n = notes(&fstab_line(0x33, "/srv"), ext, win);
    assert_eq!(n, [gets_files("/srv", "/dev/sdl1 (ntfs3) mounted over it")]);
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
            && n[1].text.contains("it was mounted over subvolume @home of the btrfs on vda6 at /home when the dump was made, so the backup has its files under /home, but the restore mounts vda6 there (fstab's line for /home), "),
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

/// With --reformat a btrfs is left with one mount, its other subvolumes
/// directories of that or gone: a hidden one of those isn't said to be made
/// anew, and the one it keeps is known by its place.
#[test]
fn a_hidden_subvolume_of_a_btrfs_made_another_type() {
    let edited = |t: &Tree, r: FakeRunner, at: &str, to: &str| {
        let f = "/var/lib/dpkg/status";
        let mut s = std::fs::read_to_string(t.p(f)).unwrap();
        for (p, v) in [("e2fsprogs", "1.47.2-3"), ("xfsprogs", "6.13.0-2")] {
            let _ = write!(
                s,
                "\nPackage: {p}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n"
            );
        }
        t.file(f, s);
        let v = run(t, true, r);
        let how = reformat::work_out(&v, &[(at.to_string(), to.to_string())]);
        reformat::apply(v, &how)
    };
    // / and /home of one btrfs, the latter under a disk.
    let t = super::bios_btrfs();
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
    let list = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot";
    let of = |key: &str, mounts: [&str; 2], fstab: &str| {
        let (t, r) = super::zfs_root_tree();
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "data")));
        mounted(&t, &format!("28 26 {}", mounts[0]));
        mounted(&t, &format!("29 28 {}", mounts[1]));
        t.file("/etc/fstab", fstab);
        let row = |name: &str, at: &str, mount: &str| {
            format!(
                "{name}\tfilesystem\t900\t2000\t900\t{at}\t{mount}\t{key}\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tformD\ton\tsensitive\ton\ton\t1\t-\n"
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
                && n[1].text.contains("it was mounted over the ZFS dataset rpool/data at /data when the dump was made, so the backup has its files under /data, but the restore mounts rpool/data there, "),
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

/// Where the systems whose backup is their own tree have their data, on a
/// partition of its own.
const OWN_DATA: [&str; 7] = [
    "/system",
    "/persist",
    "/initrd/mnt/dev_save",
    "/mnt/vda2",
    "/run/mnt/data",
    "/var/lib/casaos_data",
    "/home",
];

/// On T, such a system: sdk1 over its data, and sdm1 over sdl1 at
/// /media/disk.
fn cover_own_data(t: &Tree) {
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    let (id, at) = OWN_DATA
        .iter()
        .find_map(|at| {
            let mut on = mi.lines().filter(|l| l.split(' ').nth(4) == Some(at));
            Some((on.next_back()?.split(' ').next()?, at))
        })
        .unwrap();
    data_disk(t, "sdk", (8, 160), &mbr_disk(&ext4(0x33, "stick")));
    data_disk(t, "sdl", (8, 176), &mbr_disk(&ext4(0x44, "old")));
    data_disk(t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "new")));
    mounted(t, &format!("990 {id} 8:161 / {at} rw - ext4 /dev/sdk1 rw"));
    mounted(t, "991 1 8:177 / /media/disk rw - ext4 /dev/sdl1 rw");
    mounted(t, "992 991 8:193 / /media/disk rw - ext4 /dev/sdm1 rw");
}

/// On the seven systems whose backup is their own partitions: one of those
/// under another disk is said, as the backup reads that disk's files in its
/// place, and so is a data disk under another.  Nothing refuses the dump for
/// it that didn't before, and load has one note for each filesystem: what it
/// says of any data disk (`not_in_tree`) stays as it was.
#[test]
fn an_own_trees_partition_under_a_data_disk_is_said() {
    let mut all: Vec<(&str, Value)> = own_trees(&cover_own_data)
        .into_iter()
        .map(|(os, _, v)| (os, v))
        .collect();
    let st = super::steamos::Steam::default();
    let t = super::steamos::steamos_tree(st);
    cover_own_data(&t);
    let v = run(&t, true, super::steamos::steamos_runner(st));
    all.push(("SteamOS", v));
    for (os, v) in &all {
        let said = hidden_warnings(v);
        assert_eq!(said.len(), 2, "{os}: {said:?}");
        let (own, data) = if said[0].starts_with("sdl1 ") {
            (&said[1], &said[0])
        } else {
            (&said[0], &said[1])
        };
        assert!(
            own.contains(" but hidden there by /dev/sdk1 (ext4 \"stick\"), which is mounted over it: a backup of files reads that instead, and none has what is on it, and a restore won't bring it back; unmount what hides it, then dump and back up again"),
            "{os}: {own}"
        );
        assert!(
            data.starts_with("sdl1 holds ext4 \"old\" that is mounted at /media/disk but hidden there by /dev/sdm1 (ext4 \"new\"), which is mounted over it: no backup of files has what is on it, and a restore won't bring it back; if it holds data, back it up another way (the backup of ")
                && data.contains(&format!("(the backup of {os} is its own tree, ")),
            "{os}: {data}"
        );
        let plan = planned(v);
        let n = not_restored(&plan);
        let of = |what: &str| -> Vec<&str> {
            n.iter()
                .filter(|n| n.str_field("what") == Some(what))
                .filter_map(|n| n.str_field("device"))
                .collect()
        };
        assert_eq!(of("covering"), ["sdk1"], "{os}: {n:?}");
        let covered = of("covered");
        if *os == "SteamOS" {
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
        assert!(same_plan(&plan, &planned(&unmentioned(v))), "{os}");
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

/// No recorded machine's layout has one, as far as load can tell from it;
/// and the BSDs' and illumos' mount tables, which have no IDs, never do.
#[test]
fn no_recorded_machine_has_a_hidden_filesystem() {
    for name in recorded() {
        let v = super::corpus_dump(&name);
        let found = crate::covered::of_dump(&v);
        assert!(found.is_empty(), "{name}: {found:?}");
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
        let layout = crate::load::layout::Layout::from_json(v).unwrap();
        let Ok(Parsed::Run(opts)) = parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        let mapping = crate::load::target::Mapping::default();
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
