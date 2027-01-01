//! `MidnightBSD` 4.1 (docs/design/midnightbsd.md): FreeBSD 13 underneath, with
//! GPT partition types of its own.  Its two test guests, `midnightbsd41`
//! (UFS) and `midnightbsd41-zfs`, dumped and planned; then the table is
//! written on another disk and read back.
//!
//! What the guests said, from ~/backotter-work/midnightbsd-facts:
//! - midnightbsd41.txt and midnightbsd41-zfs.txt: uname, os-release,
//!   kern.disks, machdep.bootmethod, the partitions (`gpart list`), the first
//!   sector, `mount -p`, `swapinfo -k`, loader.conf, and strings of the boot
//!   partition; of the UFS guest `dumpfs -m /` and `tunefs -p /` (a dump
//!   asks them of the device);
//! - probe-41-zfs.txt: the ZFS guest's fstab, the pool's version and
//!   compatibility, `zpool status` and `bectl list`;
//! - features-41-zfs.txt: the pool's features and their states, and the
//!   datasets' local properties.
//!
//! The UFS guest's fstab is from its probe on the host that ran it
//! (vms/probe-41-ufs/probe.txt), not in that directory.
//!
//! Made from those: `zpool status -P` (recorded without -P: the vdev was
//! vtbd0p3), the pool's bootfs (bectl's active environment), and `zfs list`'s
//! names, mount points, canmount, mounted and atime (`mount -p` and the local
//! properties).
//!
//! Stand-ins, in none of them: the disks' GUIDs, what diskinfo says, swapctl
//! (`swapinfo -k`'s text is given), the UFS superblock (`ufs::sample`), the
//! pool's and its vdev's GUIDs and the rest of its labels, the source column
//! of the pool's features, `zfs list`'s other columns, and the boot
//! partitions' bytes but for the strings.

use super::{arr, plan_text, s, u};
use crate::bytes::{ByteSource, FileSource, unbase64};
use crate::json::Value;
use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
use crate::parttable::build::{GptSpec, gpt_copies};
use crate::parttable::{GptBackup, Table, read_table};
use crate::probe::{ufs, zfs};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;
use std::os::unix::fs::FileExt;

const BOOT: &str = "85d5e45e-237c-11e1-b4b3-e89a8f7fc3a7";
const SWAP: &str = "85d5e45b-237c-11e1-b4b3-e89a8f7fc3a7";
const UFS: &str = "0394ef8b-237e-11e1-b4b3-e89a8f7fc3a7";
const ZFS: &str = "85d5e45d-237c-11e1-b4b3-e89a8f7fc3a7";

/// Both guests' vtbd0: its size, and its first sector (pmbr, which looks for
/// a partition of the type BOOT, and the protective MBR).
const DISK: u64 = 17_179_869_184;
const MBR: &str = "/DHAjsCO2I7QvAAOvhp8vxoGueYB86TpAIqA+oByC4o2dQSAxoA48nICsoDo0QC2AbsADr6RB+isAGaBPgAORUZJIHUNZoE+BA5QQVJUdQLrH4D+AQ+FuwC2AL4QEr+RB2aDLAFmg1wEALkEAPOl68C+SA67ABDobACJ3r+ZB7kQAPOmdUCJ3411ILvAB47DMdtW6FAAXmaLRShmOwR1D2aLRSxmO0QEdQWOw+lRdWaDBAFmg1QEAIzAg8AgPQCQc02OwOvMZv8OUA50UaFUDgHDgfsAEnKiZoMGSA4BZoMWTA4A64tm/3QEZv80BlNqAWoQiea4AELNE4PEEHIaw74AEscEHgC4AEjNE3ILw74xB+sWvkcH6xG+XwfrDL59B+sHuwcAtA7NEKyEwHX06/5Cb290IGxvYWRlciB0b28gbGFyZ2UASW52YWxpZCBwYXJ0aXRpb24gdGFibGUASS9PIGVycm9yIGxvYWRpbmcgYm9vdCBsb2FkZXIATWlzc2luZyBib290IGxvYWRlcgABAAAAAAAAAF7k1YV8I+ERtLPomo9/w6eQkJCQkJCQkJCQkJCQkJAAAAAAAAAAAAIA7v///wEAAAD///8BAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAVao=";

/// What `zfs list` is asked for a dump.
const ZFS_LIST: &str = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies";

type Part = (&'static str, &'static str, u64, u64, u64, &'static str);

/// The partitions, as `gpart list` has them: type, GUID, first and last LBA,
/// attributes, label.
const UFS_PARTS: [Part; 3] = [
    (
        SWAP,
        "b0a221d1-f6a3-11f1-8c5f-c39f246eb309",
        40,
        4_194_343,
        0,
        "",
    ),
    (
        BOOT,
        "b0a27106-f6a3-11f1-8c5f-c39f246eb309",
        4_194_344,
        4_195_367,
        0,
        "",
    ),
    (
        UFS,
        "b0a2b0a6-f6a3-11f1-8c5f-c39f246eb309",
        4_195_368,
        33_554_391,
        0,
        "",
    ),
];
const ZFS_PARTS: [Part; 3] = [
    (
        BOOT,
        "168eef29-f6a4-11f1-9c79-a722fc08c7cb",
        40,
        1063,
        0,
        "gptboot0",
    ),
    (
        SWAP,
        "169211c4-f6a4-11f1-9c79-a722fc08c7cb",
        2048,
        4_196_351,
        0,
        "swap0",
    ),
    (
        ZFS,
        "16945da0-f6a4-11f1-9c79-a722fc08c7cb",
        4_196_352,
        33_552_383,
        0,
        "zfs0",
    ),
];

/// A guest with PARTS on its disk, and what is ON it by first LBA and byte
/// from there; R answers its commands.
fn guest(
    tag: &str,
    parts: &[Part],
    on: &[(u64, u64, Vec<u8>)],
    r: FakeRunner,
) -> (Tree, FakeRunner) {
    let t = Tree::new(tag);
    let spec = GptSpec {
        disk_guid: "bc000000-0000-4000-8000-000000000041",
        parts: parts.to_vec(),
    };
    // (Sparse: 16 GiB, as the guests' disks.)
    t.file("/dev/vtbd0", unbase64(MBR).unwrap());
    let f = std::fs::File::options()
        .write(true)
        .open(t.p("/dev/vtbd0"))
        .unwrap();
    f.set_len(DISK).unwrap();
    for (lba, b) in gpt_copies(33_554_431, (40, 33_554_391), 512, &spec) {
        f.write_all_at(&b, lba as u64 * 512).unwrap();
    }
    for (lba, at, b) in on {
        f.write_all_at(b, lba * 512 + at).unwrap();
    }
    t.file("/etc/os-release", crate::osrel::tests::MIDNIGHTBSD);
    let r = r
        .with("uname -s", "MidnightBSD\n")
        .with("uname -r", "4.1.0\n")
        .with(
            "uname -v",
            "MidnightBSD 4.1.0 stable/4.1-n14581-7c2a7f74a8 GENERIC\n",
        )
        .with("sysctl -n kern.disks", "cd0 vtbd0\n")
        .with("sysctl -n machdep.bootmethod", "BIOS\n")
        .with(
            "diskinfo -v vtbd0",
            &format!("vtbd0\n\t512         \t# sectorsize\n\t{DISK}\t# mediasize in bytes (16G)\n"),
        );
    (t, r)
}

/// Its boot partition's bytes: these strings of it, each ended by a NUL.
fn boot_code(strings: &[&str]) -> Vec<u8> {
    strings
        .iter()
        .flat_map(|s| [s.as_bytes(), b"\0"].concat())
        .collect()
}

const GPTBOOT: [&str; 3] = ["BTX halted", "MidnightBSD/x86 boot", "gptboot"];
const GPTZFSBOOT: [&str; 4] = [
    "BTX halted",
    "ZFS: can't open root filesystem",
    "/boot/zfsloader",
    "MidnightBSD boot",
];

/// `tunefs -p` of its UFS.
const TUNEFS: &str = "tunefs: POSIX.1e ACLs: (-a)                                disabled\n\
             tunefs: NFSv4 ACLs: (-N)                                   disabled\n\
             tunefs: MAC multilabel: (-l)                               disabled\n\
             tunefs: soft updates: (-n)                                 enabled\n\
             tunefs: soft update journaling: (-j)                       enabled\n\
             tunefs: gjournal: (-J)                                     disabled\n\
             tunefs: trim: (-t)                                         enabled\n\
             tunefs: maximum blocks per file in a cylinder group: (-e)  4096\n\
             tunefs: average file size: (-f)                            16384\n\
             tunefs: average number of files in a directory: (-s)       64\n\
             tunefs: minimum percentage of free space: (-m)             8%\n\
             tunefs: space to hold for metadata blocks: (-k)            6400\n\
             tunefs: optimization preference: (-o)                      time\n\
             tunefs: volume label: (-L)                                 \n";

/// The UFS guest: swap, boot, /.
fn ufs_guest() -> (Tree, FakeRunner) {
    let r = FakeRunner::default()
        .with("mount -p", "/dev/vtbd0p3\t\t/\t\t\tufs\trw\t\t1 1\ndevfs\t\t\t/dev\t\t\tdevfs\trw\t\t0 0\n")
        // (swapinfo -k's words: swapctl -l's name and 1-KiB blocks are in
        // the same two columns.)
        .with(
            "swapctl -l",
            "Device          1K-blocks     Used    Avail Capacity\n/dev/vtbd0p1      2097152        0  2097152     0%\n",
        )
        .with(
            "dumpfs -m /dev/vtbd0p3",
            "# newfs command for / (/dev/vtbd0p3)\nnewfs -O 2 -U -a 32 -b 32768 -d 32768 -e 4096 -f 4096 -g 16384 -h 64 -i 8192 -j -k 6400 -m 8 -o time -s 29359024 -t /dev/vtbd0p3 \n",
        )
        .with(
            "tunefs -p /dev/vtbd0p3",
            TUNEFS,
        );
    let on = [
        (4_194_344, 0, boot_code(&GPTBOOT)),
        (4_195_368, 0, ufs::sample::image("")),
    ];
    let (t, r) = guest("scn-midnightbsd-ufs", &UFS_PARTS, &on, r);
    t.file("/etc/fstab", "# Device\tMountpoint\tFStype\tOptions\tDump\tPass#\n/dev/vtbd0p3\t/\t\tufs\trw\t1\t1\n/dev/vtbd0p1\tnone\t\tswap\tsw\t0\t0\n")
        .file("/boot/loader.conf", "boot_multicons=\"YES\"\nconsole=\"comconsole,vidconsole\"\nautoboot_delay=\"3\"\n");
    (t, r)
}

/// The ZFS guest: boot, swap, zroot.
fn zfs_guest() -> (Tree, FakeRunner) {
    // Name, mount point, canmount, whether mounted, atime.
    let datasets = [
        ("zroot", "/zroot", "on", "yes", "off"),
        ("zroot/ROOT", "none", "on", "no", "off"),
        ("zroot/ROOT/default", "/", "noauto", "yes", "off"),
        ("zroot/tmp", "/tmp", "on", "yes", "off"),
        ("zroot/usr", "/usr", "off", "no", "off"),
        ("zroot/usr/home", "/usr/home", "on", "yes", "off"),
        ("zroot/usr/mports", "/usr/mports", "on", "yes", "off"),
        ("zroot/usr/src", "/usr/src", "on", "yes", "off"),
        ("zroot/var", "/var", "off", "no", "off"),
        ("zroot/var/audit", "/var/audit", "on", "yes", "off"),
        ("zroot/var/crash", "/var/crash", "on", "yes", "off"),
        ("zroot/var/log", "/var/log", "on", "yes", "off"),
        ("zroot/var/mail", "/var/mail", "on", "yes", "on"),
        ("zroot/var/tmp", "/var/tmp", "on", "yes", "off"),
    ];
    let list: String = datasets
        .iter()
        .map(|(name, at, canmount, mounted, atime)| {
            format!("{name}\tfilesystem\t1000\t2000\t96\t{at}\t{canmount}\t{mounted}\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tnfsv4\ton\tlegacy\tnone\toff\tsensitive\t{atime}\toff\t1\n")
        })
        .collect();
    let mut get = "guid\t4141\t-\nversion\t-\tdefault\nbootfs\tzroot/ROOT/default\tlocal\ncompatibility\toff\tdefault\n".to_string();
    // The 33 features of its OpenZFS 2.1.15, with those in use.
    for (state, names) in [
        (
            "active",
            "empty_bpobj lz4_compress spacemap_histogram enabled_txg hole_birth extensible_dataset embedded_data userobj_accounting project_quota spacemap_v2 log_spacemap",
        ),
        (
            "enabled",
            "async_destroy multi_vdev_crash_dump bookmarks filesystem_limits large_blocks large_dnode sha512 skein encryption device_removal obsolete_counts zpool_checkpoint allocation_classes resilver_defer bookmark_v2 redaction_bookmarks redacted_datasets bookmark_written livelist device_rebuild zstd_compress draid",
        ),
    ] {
        for n in names.split(' ') {
            get += &format!("feature@{n}\t{state}\tlocal\n");
        }
    }
    let r = FakeRunner::default()
        .with(
            "mount -p",
            "zroot/ROOT/default\t/\t\t\tzfs\trw,noatime,nfsv4acls \t0 0\n\
             devfs\t\t\t/dev\t\t\tdevfs\trw\t\t0 0\n\
             zroot/tmp\t\t/tmp\t\t\tzfs\trw,nosuid,noatime,nfsv4acls \t0 0\n\
             zroot/var/mail\t\t/var/mail\t\tzfs\trw,nfsv4acls \t0 0\n\
             zroot/usr/home\t\t/usr/home\t\tzfs\trw,noatime,nfsv4acls \t0 0\n\
             zroot/var/tmp\t\t/var/tmp\t\tzfs\trw,nosuid,noatime,nfsv4acls \t0 0\n\
             zroot/var/log\t\t/var/log\t\tzfs\trw,noexec,nosuid,noatime,nfsv4acls \t0 0\n\
             zroot\t\t\t/zroot\t\t\tzfs\trw,noatime,nfsv4acls \t0 0\n\
             zroot/var/audit\t\t/var/audit\t\tzfs\trw,noexec,nosuid,noatime,nfsv4acls \t0 0\n\
             zroot/usr/mports\t/usr/mports\t\tzfs\trw,nosuid,noatime,nfsv4acls \t0 0\n\
             zroot/var/crash\t\t/var/crash\t\tzfs\trw,noexec,nosuid,noatime,nfsv4acls \t0 0\n\
             zroot/usr/src\t\t/usr/src\t\tzfs\trw,noatime,nfsv4acls \t0 0\n",
        )
        .with(
            "swapctl -l",
            "Device          1K-blocks     Used    Avail Capacity\n/dev/vtbd0p2      2097152        0  2097152     0%\n",
        )
        .with("zpool list -H -o name", "zroot\n")
        .with("zpool get -H -p -o property,value,source all zroot", &get)
        // (Its 2.1 zpool has no `status -j`.)
        .with(
            "zpool status -P zroot",
            "  pool: zroot\n state: ONLINE\nconfig:\n\n\tNAME              STATE     READ WRITE CKSUM\n\tzroot             ONLINE       0     0     0\n\t  /dev/vtbd0p3    ONLINE       0     0     0\n\nerrors: No known data errors\n",
        )
        .with(ZFS_LIST, &list)
        .with_zfs_props(
            "zroot\tmountpoint\t/zroot\tlocal\nzroot\tcompression\tlz4\tlocal\nzroot\tatime\toff\tlocal\n\
             zroot/ROOT\tmountpoint\tnone\tlocal\n\
             zroot/ROOT/default\tmountpoint\t/\tlocal\nzroot/ROOT/default\tcanmount\tnoauto\tlocal\n\
             zroot/tmp\tmountpoint\t/tmp\tlocal\nzroot/tmp\texec\ton\tlocal\nzroot/tmp\tsetuid\toff\tlocal\n\
             zroot/usr\tmountpoint\t/usr\tlocal\nzroot/usr\tcanmount\toff\tlocal\n\
             zroot/usr/mports\tsetuid\toff\tlocal\n\
             zroot/var\tmountpoint\t/var\tlocal\nzroot/var\tcanmount\toff\tlocal\n\
             zroot/var/audit\texec\toff\tlocal\nzroot/var/audit\tsetuid\toff\tlocal\n\
             zroot/var/crash\texec\toff\tlocal\nzroot/var/crash\tsetuid\toff\tlocal\n\
             zroot/var/log\texec\toff\tlocal\nzroot/var/log\tsetuid\toff\tlocal\n\
             zroot/var/mail\tatime\ton\tlocal\n\
             zroot/var/tmp\tsetuid\toff\tlocal\n",
        );
    let cfg = crate::json::parse(
        r#"{"version": 5000, "name": "zroot", "state": 0, "txg": 4, "pool_guid": 4141, "hostname": "", "top_guid": 5, "guid": 5, "vdev_children": 1,
            "vdev_tree": {"type": "disk", "id": 0, "guid": 5, "path": "/dev/vtbd0p3", "whole_disk": 1, "ashift": 12},
            "features_for_read": {"com.delphix:hole_birth": true, "com.delphix:embedded_data": true}}"#,
    )
    .unwrap();
    let mut on = vec![(40, 0, boot_code(&GPTZFSBOOT))];
    let labels = zfs::pack::labels(29_356_032 * 512, &cfg);
    on.extend(labels.into_iter().map(|(at, b)| (4_196_352, at, b)));
    let (t, r) = guest("scn-midnightbsd-zfs", &ZFS_PARTS, &on, r);
    t.file("/etc/fstab", "# Device\t\tMountpoint\tFStype\tOptions\t\tDump\tPass#\n/dev/vtbd0p2\t\tnone\tswap\tsw\t\t0\t0\n")
        .file("/boot/loader.conf", "kern.geom.label.disk_ident.enable=\"0\"\nkern.geom.label.gptid.enable=\"0\"\ncryptodev_load=\"YES\"\nzfs_load=\"YES\"\nboot_multicons=\"YES\"\nconsole=\"comconsole,vidconsole\"\nautoboot_delay=\"3\"\n");
    (t, r)
}

/// `FreeBSD`'s types for the same.
const FREEBSD: [(&str, &str); 4] = [
    (BOOT, "83bd6b9d-7f41-11dc-be0b-001560b84f0f"),
    (SWAP, "516e7cb5-6ecf-11d6-8ff8-00022d09712b"),
    (UFS, "516e7cb6-6ecf-11d6-8ff8-00022d09712b"),
    (ZFS, "516e7cba-6ecf-11d6-8ff8-00022d09712b"),
];
/// The ZFS guest's partitions with a UFS and a Windows beside them.
const NEIGHBOURS: [Part; 5] = [
    ZFS_PARTS[0],
    ZFS_PARTS[1],
    (
        ZFS,
        "16945da0-f6a4-11f1-9c79-a722fc08c7cb",
        4_196_352,
        33_350_000,
        0,
        "zfs0",
    ),
    (
        UFS,
        "16945da0-f6a4-11f1-9c79-a722fc08c7cc",
        33_351_680,
        33_400_000,
        0,
        "",
    ),
    (
        "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7",
        "16945da0-f6a4-11f1-9c79-a722fc08c7cd",
        33_400_832,
        33_552_383,
        0,
        "",
    ),
];

/// The ZFS guest, as `MidnightBSD` or (FREE) `FreeBSD`, with the `NEIGHBOURS`,
/// that nothing had mounted, and the datasets MORE, `zfs list`'s lines.  OBJECTS:
/// how many files each unmounted one holds (`zfs userspace`).
fn neighbours(free: bool, more: &str, objects: &[(&str, u64)]) -> (Tree, FakeRunner) {
    let (old, mut r) = zfs_guest();
    let conf = std::fs::read(old.p("/boot/loader.conf")).unwrap();
    *r.answers.get_mut(ZFS_LIST).unwrap() += more;
    for (name, n) in objects {
        r = r.with(
            &format!("zfs userspace -H -p -n -t all -o type,name,quota,objquota,objused {name}"),
            &format!("POSIX User\t0\tnone\tnone\t{n}\n"),
        );
    }
    let cfg = crate::json::parse(
        r#"{"version": 5000, "name": "zroot", "state": 0, "txg": 4, "pool_guid": 4141, "hostname": "", "top_guid": 5, "guid": 5, "vdev_children": 1,
            "vdev_tree": {"type": "disk", "id": 0, "guid": 5, "path": "/dev/vtbd0p3", "whole_disk": 1, "ashift": 12}}"#,
    )
    .unwrap();
    let mut parts = NEIGHBOURS;
    for p in parts.iter_mut().filter(|_| free) {
        p.0 = FREEBSD.iter().find(|(m, _)| *m == p.0).map_or(p.0, |f| f.1);
    }
    let mut on = vec![
        (40, 0, boot_code(&GPTZFSBOOT)),
        (parts[3].2, 0, ufs::sample::image("old")),
        (parts[4].2, 3, b"-FVE-FS-".to_vec()),
    ];
    let labels = zfs::pack::labels((parts[2].3 - parts[2].2 + 1) * 512, &cfg);
    on.extend(labels.into_iter().map(|(at, b)| (parts[2].2, at, b)));
    let tag = if free { "scn-freebsd-beside" } else { "scn-midnightbsd-beside" };
    let newfs = "newfs -O 2 -U -a 32 -b 32768 -d 32768 -e 4096 -f 4096 -g 16384 -h 64 -i 8192 -k 6400 -m 8 -o time -s 48321 /dev/vtbd0p4\n";
    let r = r
        .with("dumpfs -m /dev/vtbd0p4", newfs)
        .with("tunefs -p /dev/vtbd0p4", TUNEFS);
    let (t, mut r) = guest(tag, &parts, &on, r);
    t.file("/etc/fstab", "/dev/vtbd0p2\tnone\tswap\tsw\t0\t0\n")
        .file("/boot/loader.conf", conf);
    if free {
        t.file("/etc/os-release", "NAME=FreeBSD\nVERSION=\"14.3-RELEASE\"\nVERSION_ID=\"14.3\"\nID=freebsd\n");
        r = r
            .with("uname -s", "FreeBSD\n")
            .with("uname -r", "14.3-RELEASE\n")
            .with("uname -v", "FreeBSD 14.3-RELEASE GENERIC\n");
    }
    (t, r)
}

/// What a rescue system refuses of the dump V restored onto the disk of T, as it is
/// (its device nodes made here) and with the arguments MORE: load/unbacked.rs's and
/// load/zfslost.rs's, as load/plan.rs has them.
fn refused(t: &Tree, v: &Value, more: &[&str]) -> Vec<crate::load::codes::Problem> {
    use crate::load::{unbacked, zfslost};
    let fam = Some(crate::other::Family::FreeBsd);
    let disk = std::fs::File::open(t.p("/dev/vtbd0")).unwrap();
    for (i, p) in NEIGHBOURS.iter().enumerate() {
        let node = format!("/dev/vtbd0p{}", i + 1);
        let size = (p.3 - p.2 + 1) * 512;
        t.file(&node, b"");
        let f = std::fs::File::options().write(true).open(t.p(&node)).unwrap();
        f.set_len(size).unwrap();
        // (The ends: the rest holds nothing.)
        for at in [0, size.saturating_sub(1 << 20)] {
            let mut b = vec![0u8; 1 << 20];
            let n = disk.read_at(&mut b, p.2 * 512 + at).unwrap();
            f.write_all_at(&b[..n.min(usize::try_from(size - at).unwrap())], at).unwrap();
        }
    }
    let r = FakeRunner::default()
        .with("mount -p", "")
        .with("sysctl -n kern.disks", "vtbd0\n")
        .with(
            "diskinfo -v vtbd0",
            &format!("vtbd0\n\t512         \t# sectorsize\n\t{DISK}\t# mediasize in bytes (16G)\n"),
        );
    let sys = Sys::new(t.root(), Box::new(r), true);
    let args = ["l.json", "--map", "vtbd0=vtbd0", "--erase", "vtbd0"];
    let args: Vec<String> = args.iter().chain(more).map(|a| (*a).to_string()).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    let l = Layout::from_json(v.clone()).unwrap();
    let m = Mapping {
        pairs: vec![("vtbd0".into(), "vtbd0".into())],
        ..Mapping::default()
    };
    let b = commands::build(&l, &o, &m);
    // (A name that answers for nothing is a problem of the plan.)
    assert!(b.problems.is_empty(), "{more:?}: {:?}", b.problems);
    let system = crate::other::load::scan(&sys, crate::other::Family::FreeBsd, &o, &[]);
    let mut p = unbacked::only_copy_problems(fam, &l, &o, &sys, &system, &m, &b);
    p.extend(zfslost::problems(fam, &l, &o, &sys, &system, &m));
    p
}

/// The dump of guest T, whose commands R answers, as `bko-holt dump` makes
/// it, and its plan onto vtbd1.
fn dumped((t, r): (Tree, FakeRunner)) -> (Tree, Value, commands::Built) {
    let sys = Sys::new(t.root(), Box::new(r), true);
    let v = crate::other::dump(
        &sys,
        crate::other::Family::FreeBsd,
        "2026-12-26T00:00:00Z",
        &[],
    )
    .unwrap();
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let m = Mapping {
        pairs: vec![("vtbd0".into(), "vtbd1".into())],
        ..Mapping::default()
    };
    let b = commands::build(&l, &o, &m);
    (t, v, b)
}

/// What both guests' dumps and plans have in common.  BOOT_AT and SWAP_AT
/// are the indexes of those partitions; KIND and STRINGS the boot code's.
fn check(
    v: &Value,
    b: &commands::Built,
    boot_at: usize,
    swap_at: usize,
    kind: &str,
    strings: &[&str],
) {
    assert_eq!(s(v, &["os", "family"]), "freebsd");
    assert_eq!(s(v, &["os", "id"]), "midnightbsd");
    assert_eq!(s(v, &["os", "version_id"]), "4.1.0");
    assert_eq!(s(v, &["os", "kernel_name"]), "MidnightBSD");
    assert_eq!(s(v, &["firmware", "mode"]), "bios");
    // Nothing on it is unknown, or missing from the dump.
    assert_eq!(arr(v, &["warnings"]), &Vec::<Value>::new());
    assert!(crate::load::unrecognised::unused(v).is_empty());
    let disk = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(disk, &["boot_code", "kind"]), "freebsd-pmbr");
    let parts = arr(disk, &["partitions"]);
    let boot = &parts[boot_at];
    assert_eq!(
        (s(boot, &["type"]), s(boot, &["type_name"])),
        (BOOT, "MidnightBSD boot")
    );
    assert_eq!(s(boot, &["boot_code", "kind"]), kind);
    let image = unbase64(s(boot, &["boot_code", "image_b64"])).unwrap();
    assert!(image.starts_with(&boot_code(strings)));
    let blocks = arr(v, &["boot", "boot_partitions"]);
    assert_eq!(blocks.len(), 1);
    assert_eq!(s(&blocks[0], &["partition"]), s(boot, &["name"]));
    let swap = &parts[swap_at];
    assert_eq!(
        (s(swap, &["type"]), s(swap, &["type_name"])),
        (SWAP, "MidnightBSD swap")
    );
    let swaps = arr(v, &["storage", "swaps"]);
    assert_eq!(swaps.len(), 1);
    assert_eq!(s(&swaps[0], &["device"]), s(swap, &["name"]));
    assert_eq!(u(&swaps[0], &["size_bytes"]), 2_147_483_648);

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // bko-holt writes the table itself; no command names a type, which the
    // rescue system's gpart might not know.
    let part = b.stage(Stage::Partition);
    let writes = |c: &&commands::Cmd| {
        c.argv
            .iter()
            .any(|a| a.contains(" write-table l.json vtbd0 /dev/vtbd1 "))
    };
    assert_eq!(part.iter().filter(writes).count(), 1);
    for (_, cmds) in &b.stages {
        for c in cmds.iter().filter(|c| !c.is_note()) {
            let words = c.argv.join(" ");
            assert!(
                !words.contains("mnbsd-") && !words.contains("freebsd-"),
                "{words}"
            );
            assert!(
                !words.contains("gpart add") && !words.contains("gpart bootcode"),
                "{words}"
            );
        }
    }
    let said = plan_text(b);
    assert!(
        said.contains("the boot code (MBR, mnbsd-boot) was written with the partition table"),
        "{said}"
    );
}

/// write-table puts the dump V's table on a new disk of the same size: pmbr,
/// both GPTs (so the types and GUIDs) and the boot partition's code are the
/// source's, byte for byte.
fn written_back(t: &Tree, v: &Value, parts: &[Part; 3], boot_at: usize) {
    t.file("/l.json", v.pretty()).file("/new", b"");
    let new = std::fs::File::options()
        .write(true)
        .open(t.p("/new"))
        .unwrap();
    new.set_len(DISK).unwrap();
    let path = |p: &str| t.p(p).to_string_lossy().into_owned();
    let args = [
        path("/l.json"),
        "vtbd0".into(),
        path("/new"),
        DISK.to_string(),
    ];
    assert_eq!(crate::load::writetable::main(&args), 0);
    let open = |p: &str| FileSource::open_sized(&t.p(p), DISK).unwrap();
    let (old, new) = (open("/dev/vtbd0"), open("/new"));
    let boot = parts[boot_at];
    let boot_len = usize::try_from((boot.3 - boot.2 + 1) * 512).unwrap();
    for (at, len) in [
        (512, 33 * 512),
        (DISK - 33 * 512, 33 * 512),
        (boot.2 * 512, boot_len),
    ] {
        assert!(new.read_at(at, len) == old.read_at(at, len), "at byte {at}");
    }
    // The first sector too, but for one byte: a plain protective MBR's CHS
    // isn't in a dump, so load writes fdisk's end marker (fe ff ff) for
    // gpart's (ff ff ff), as for every FreeBSD.
    let mut mbr = old.read_at(0, 512);
    assert_eq!(mbr[451], 0xff);
    mbr[451] = 0xfe;
    assert_eq!(new.read_at(0, 512), mbr);
    let Some(Table::Gpt { gpt, .. }) = read_table(&new, 512) else {
        panic!("no GPT")
    };
    assert!(gpt.primary_ok && gpt.backup == GptBackup::Ok);
    assert_eq!(
        (gpt.first_usable_lba, gpt.last_usable_lba),
        (40, 33_554_391)
    );
    let read: Vec<_> = gpt
        .parts
        .iter()
        .map(|p| {
            (
                p.type_guid.as_str(),
                p.uuid.as_str(),
                p.first_lba,
                p.last_lba,
                p.attributes,
                p.name.as_str(),
            )
        })
        .collect();
    assert_eq!(read, parts);
}

#[test]
fn midnightbsd_on_ufs() {
    let (t, v, b) = dumped(ufs_guest());
    check(&v, &b, 1, 0, "gptboot", &GPTBOOT);
    let root = v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap();
    assert_eq!(
        (s(root, &["type_name"]), s(root, &["content", "type"])),
        ("MidnightBSD UFS", "ufs")
    );
    let made: Vec<String> = b
        .stage(Stage::Format)
        .iter()
        .filter(|c| !c.is_note())
        .map(|c| {
            // (bko-holt's own path left out.)
            let own = usize::from(c.argv.get(1).is_some_and(|a| a == "ufs-id"));
            c.argv[own..].join(" ")
        })
        .collect();
    assert_eq!(
        made,
        [
            "newfs -O 2 -U -a 32 -b 32768 -d 32768 -e 4096 -f 4096 -g 16384 -h 64 -i 8192 -j -k 6400 -m 8 -o time -s 29359024 -t /dev/vtbd1p3",
            "ufs-id --may-fail /dev/vtbd1p3 6a1b2c3d01020304"
        ]
    );
    written_back(&t, &v, &UFS_PARTS, 1);
}

#[test]
fn midnightbsd_on_zfs() {
    let (t, v, b) = dumped(zfs_guest());
    check(&v, &b, 0, 1, "gptzfsboot", &GPTZFSBOOT);
    let pool = v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap();
    assert_eq!(
        (s(pool, &["type_name"]), s(pool, &["content", "type"])),
        ("MidnightBSD ZFS", "zfs_member")
    );
    let made = plan_text(&b);
    // Only the source's features, by name: its boot code may know no newer ones.
    assert_eq!(made.matches("-o feature@").count(), 33, "{made}");
    assert!(
        made.contains("zpool create -f -d ") && made.contains(" zroot /dev/vtbd1p3"),
        "{made}"
    );
    assert!(made.contains(" zroot/usr/mports\n"), "{made}");
    written_back(&t, &v, &ZFS_PARTS, 0);
}

/// The join of BSD night's rule for the partitions and main's for ZFS (the user,
/// 2026-12-29): on its own disk, a `FreeBSD` or `MidnightBSD` with another boot
/// environment, a UFS and a `BitLocker` that no backup has is asked about each once,
/// and one name answers for one thing.  Never about the running system's own
/// datasets, a jail's, or the empty ones above them.
#[test]
fn what_no_backup_has_beside_the_running_system_is_asked_about_once() {
    let set = |name: &str, used: u64, refers: u64, at: &str, can: &str, up: &str, origin: &str| {
        format!("{name}\tfilesystem\t{used}\t2000\t{refers}\t{at}\t{can}\t{up}\toff\t-\tnone\tnone\t-\t{origin}\tlz4\t131072\t-\t-\tnfsv4\ton\tlegacy\tnone\toff\tsensitive\toff\toff\t1\n")
    };
    let was = "zroot/ROOT/default@2026-12-06-23:36:03-0";
    // One with 700 MiB of its own, and one with nothing: `bectl create`'s.
    let big = set("zroot/ROOT/old", 700 << 20, 800 << 20, "/", "noauto", "no", was);
    let same = set("zroot/ROOT/same", 8192, 850 << 20, "/", "noauto", "no", was);
    // A jail's, which the jail mounts, and an empty one that takes more room than
    // main's limit for one (a wide raidz).
    let jail = set("zroot/jails/web", 90 << 20, 90 << 20, "/jails/web", "on", "yes", "-");
    let wide = set("zroot/jails", 300 << 10, 300 << 10, "/jails", "off", "no", "-");
    let more = [big, same, jail, wide].concat();
    let objects = [
        ("zroot/ROOT", 2),
        ("zroot/usr", 2),
        ("zroot/var", 2),
        ("zroot/jails", 2),
        ("zroot/ROOT/old", 21_939),
        ("zroot/ROOT/same", 22_000),
    ];
    for free in [false, true] {
        let (t, mut r) = neighbours(free, &more, &objects);
        // (What it sees of the host hides nothing of it.)
        let mounts = r.answers.get_mut("mount -p").unwrap();
        *mounts += "zroot/jails/web\t/jails/web\tzfs\trw\t0 0\n/usr/mports\t/jails/web/usr/mports\tnullfs\tro\t0 0\ndevfs\t/jails/web/dev\tdevfs\trw\t0 0\n";
        let (t, v, b) = dumped((t, r));
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let id = if free { "freebsd" } else { "midnightbsd" };
        assert_eq!((s(&v, &["os", "id"]), s(&v, &["os", "family"])), (id, "freebsd"));

        // The dump warns of each once, too.
        let w: Vec<&str> = arr(&v, &["warnings"]).iter().filter_map(Value::as_str).collect();
        for x in ["vtbd0p4", "vtbd0p5", "zroot/ROOT/old", "zroot/ROOT/same"] {
            assert_eq!(w.iter().filter(|w| w.contains(x)).count(), 1, "{x}: {w:#?}");
        }

        // Each in one note, wherever the plan goes.
        let of = |x: &str| -> Vec<&String> { b.notes.iter().filter(|n| n.contains(x)).collect() };
        let idle = of("zroot/ROOT/old");
        assert_eq!(idle.len(), 1, "{idle:#?}");
        assert_eq!(
            *idle[0],
            "ZFS datasets that weren't mounted when the dump was made, so the backup has none of their files: zroot/ROOT/old (800 MiB); they are made empty, so none of them can be started (mount them, or load their keys, and dump and back up again to have them)"
        );
        let clone = of("zroot/ROOT/same");
        assert_eq!(clone.len(), 1, "{clone:#?}");
        assert!(clone[0].starts_with("ZFS clones that weren't mounted when the dump was made, "));
        assert!(clone[0].contains("; the backup has none of their files, so none of them can be started, and a restore doesn't ask first"), "{clone:?}");
        let ufs = of("its ufs \"old\"");
        assert!(ufs.len() == 1 && ufs[0].starts_with("vtbd0p4: WARNING: "), "{ufs:#?}");
        let windows = of("vtbd0p5");
        assert!(windows.len() == 1 && windows[0].contains("it holds BitLocker, and comes back EMPTY"), "{windows:#?}");
        // The empties, and what is mounted, in none.
        let quiet = |n: &&String| {
            ["zroot/usr", "zroot/var", "zroot/jails", "zroot/ROOT (", "zroot/ROOT/default"].iter().any(|x| n.contains(x))
                && n.starts_with("ZFS ")
        };
        let said: Vec<_> = b.notes.iter().filter(quiet).collect();
        assert!(said.is_empty(), "{said:#?}");

        // Onto its own disk: three things, three problems.
        let p = refused(&t, &v, &[]);
        let dev = |p: &crate::load::codes::Problem| p.str_field("dev").unwrap().to_string();
        let mut devs: Vec<String> = p.iter().map(dev).collect();
        devs.sort_unstable();
        assert_eq!(devs, ["vtbd0p3", "vtbd0p4", "vtbd0p5"], "{p:#?}");
        let pool = p.iter().find(|p| dev(p) == "vtbd0p3").unwrap();
        let starts = "ZFS pool zroot is on /dev/vtbd0p3 right now, as the dump found it, and no backup has its dataset zroot/ROOT/old (800 MiB) (it was mounted nowhere when the dump was made): this is its only copy";
        assert!(pool.starts_with(starts) && !pool.contains("same"), "{}", pool.text);
        let bit = p.iter().find(|p| dev(p) == "vtbd0p5").unwrap();
        assert_eq!(bit.field("unrecognised"), Some(&Value::Bool(true)));

        // One name each: the pool, the dataset or its device; the partitions.
        for (name, left) in [
            ("zroot", ["vtbd0p4", "vtbd0p5"]),
            ("zroot/ROOT/old", ["vtbd0p4", "vtbd0p5"]),
            ("vtbd0p3", ["vtbd0p4", "vtbd0p5"]),
            ("vtbd0p4", ["vtbd0p3", "vtbd0p5"]),
            ("vtbd0p5", ["vtbd0p3", "vtbd0p4"]),
        ] {
            let mut devs: Vec<String> = refused(&t, &v, &["--accept-empty", name]).iter().map(dev).collect();
            devs.sort_unstable();
            assert_eq!(devs, left, "{name}");
        }
        let all = ["--accept-empty", "zroot", "--accept-empty", "vtbd0p4", "--accept-empty", "vtbd0p5"];
        assert!(refused(&t, &v, &all).is_empty());

        // With a mount over all of the jail's dataset, no backup has that either:
        // the dump warns, a note says it, and the pool's one problem names both.
        let mut v = v.clone();
        let mounts = v.at_mut(&["storage", "mounts"]).and_then(Value::as_array_mut).unwrap();
        let mut over = mounts.iter().find(|m| m.get_str("fstype") == Some("nullfs")).unwrap().clone();
        over.put("target", "/jails/web");
        mounts.push(over);
        let p = refused(&t, &v, &["--accept-empty", "vtbd0p4", "--accept-empty", "vtbd0p5"]);
        assert_eq!(p.len(), 1, "{p:#?}");
        let both = "no backup has its dataset zroot/ROOT/old (800 MiB), dataset zroot/jails/web (90 MiB, hidden) (";
        assert!(p[0].contains(both), "{}", p[0].text);
    }
}

/// With something mounted by FUSE, a partition that the dump doesn't know may be that:
/// asked about, but not as what no backup has.
#[test]
fn a_bitlocker_that_may_be_mounted_by_fuse_may_be_the_only_copy() {
    let (t, mut r) = neighbours(false, "", &[]);
    *r.answers.get_mut("mount -p").unwrap() += "/dev/fuse\t/mnt/win\tfusefs\trw\t0 0\n";
    let (t, v, b) = dumped((t, r));
    let fuse = "something was mounted by FUSE when the dump was made, and the dump can't say from which device";
    let w: Vec<&str> = arr(&v, &["warnings"]).iter().filter_map(Value::as_str).filter(|w| w.contains("vtbd0p5")).collect();
    assert!(w.len() == 1 && w[0].starts_with(&format!("vtbd0p5: it holds BitLocker, and {fuse}: this may be the only copy")), "{w:?}");
    let n: Vec<&String> = b.notes.iter().filter(|n| n.contains("vtbd0p5")).collect();
    assert!(n.len() == 1 && n[0].contains(&format!("comes back EMPTY: {fuse}, so this may be the only copy of what was on it, and whatever")), "{n:?}");
    let p = refused(&t, &v, &[]);
    let p = p.iter().find(|p| p.str_field("dev") == Some("vtbd0p5")).unwrap();
    assert!(p.contains(&format!("isn't blank right now, but {fuse}: this may be its only copy")), "{}", p.text);
    assert_eq!((p.str_field("why"), p.field("undated")), (Some("fuse"), Some(&Value::Bool(true))));
}

/// The way for a volume with a UFS that the dump knows is a dataset's: mounted, it is
/// in the next backup.  Another volume beside it has the old one.
#[test]
fn a_volume_with_a_ufs_is_to_be_mounted_and_backed_up() {
    let (t, v, _) = dumped(neighbours(false, "", &[]));
    let with = |sets: &[(&str, &str)]| {
        let mut v = v.clone();
        let all = v.at_mut(&["storage", "zfs", "tools", "datasets"]).and_then(Value::as_array_mut).unwrap();
        for (name, ty) in sets {
            let mut d = all[0].clone();
            d.put("name", *name);
            d.put("type", if *ty == "zfs" { "filesystem" } else { "volume" });
            d.put("mounted", if *ty == "zfs" { Value::from("no") } else { Value::Null });
            d.put("referenced", 50u64 << 20);
            if *ty != "zfs" {
                d.put("volsize", 512u64 << 20);
            }
            if *ty == "ufs" {
                d.put("ufs", crate::json::parse(r#"{"newfs": "newfs -O 2 -U DEVICE", "tunefs": {}, "names": ["/dev/ufs/idle"]}"#).unwrap());
            }
            all.push(d);
        }
        let p = refused(&t, &v, &["--accept-empty", "vtbd0p4", "--accept-empty", "vtbd0p5"]);
        assert_eq!(p.len(), 1, "{p:#?}");
        (p[0].text.clone(), p[0].str_field("way").map(str::to_string))
    };
    let (text, way) = with(&[("zroot/idle", "ufs")]);
    assert!(text.contains("no backup has its volume zroot/idle (512 MiB, 50 MiB of it used) (it was mounted nowhere when the dump was made): this is its only copy"), "{text}");
    assert!(text.contains("; mount it, then dump and back up again (or copy off what is in it), or give --accept-empty zroot to"), "{text}");
    assert_eq!(way.as_deref(), Some("mount it"));
    let (text, way) = with(&[("zroot/idle", "ufs"), ("zroot/vm", "raw"), ("zroot/old", "zfs")]);
    assert!(text.contains("(a backup has files, not volumes, and those datasets, and the volumes with a UFS, were mounted nowhere when the dump was made)"), "{text}");
    assert!(text.contains("; mount the UFS on zroot/idle, then dump and back up again, and copy off what you need of the others (`zfs send`; Proxmox: vzdump), then give --accept-empty zroot"), "{text}");
    assert_eq!(way, None);
}

/// With nothing but the clone that has nothing of its own, and the neighbours gone
/// from the disk since, nothing is asked: a note alone.
#[test]
fn a_boot_environment_with_nothing_of_its_own_is_only_noted() {
    let was = "zroot/ROOT/default@now";
    let same = format!("zroot/ROOT/same\tfilesystem\t8192\t2000\t891289600\t/\tnoauto\tno\toff\t-\tnone\tnone\t-\t{was}\tlz4\t131072\t-\t-\tnfsv4\ton\tlegacy\tnone\toff\tsensitive\toff\toff\t1\n");
    for free in [false, true] {
        let (t, v, b) = dumped(neighbours(free, &same, &[("zroot/ROOT/same", 22_000)]));
        let clones = b.notes.iter().filter(|n| n.contains("zroot/ROOT/same"));
        assert_eq!(clones.count(), 1, "{:#?}", b.notes);
        let f = std::fs::File::options().write(true).open(t.p("/dev/vtbd0")).unwrap();
        for p in &NEIGHBOURS[3..] {
            f.write_all_at(&vec![0u8; 1 << 20], p.2 * 512).unwrap();
        }
        let p = refused(&t, &v, &[]);
        assert!(p.is_empty(), "{p:#?}");
    }
}
