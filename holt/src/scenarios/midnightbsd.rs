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
    parts: &[Part; 3],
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
            "tunefs: POSIX.1e ACLs: (-a)                                disabled\n\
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
             tunefs: volume label: (-L)                                 \n",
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
