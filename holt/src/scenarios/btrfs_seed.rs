//! A btrfs built on seed devices (load/seeds.rs), with what a real one has:
//! `mkfs.btrfs -L seedy A`, `btrfstune -S 1 A`, A mounted, `btrfs device add
//! B`, on Linux 7.2 with btrfs-progs 7.3 (2026-12-24, two loop devices).

use super::{LINUX, MIB, arr, bios_btrfs, bios_btrfs_runner, corpus_dump, put, run, s, set_at, u};
use crate::json::Value;
use crate::load::codes::{Problem, ProblemCode};
use crate::load::commands::{self, Built};
use crate::load::fit::{self, Target};
use crate::load::layout::Layout;
use crate::load::plan::Planned;
use crate::load::target::Mapping;
use crate::load::{Options, Parsed, Stage, reformat, rewrite};
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::btrfs;
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

/// The seed's UUID, and that of the btrfs built on it (the sprout).
const SEED: &str = "2b26e02d-a977-465f-a82e-3a8bd167787b";
const SPROUT: &str = "aa85a81f-bb6b-4fdb-84eb-b84cab324975";
/// A second sprout, or one on the first.
const OTHER: &str = "5d1f3c62-0b7a-4a1e-9f0e-6c2d9b1a7e44";

/// The sprout's chunk tree as `btrfs inspect-internal dump-tree --noscan
/// --follow -b 248578048` printed it, its many chunks one of each kind.
const TREE: &str = "\
btrfs-progs v7.3
leaf 248578048 items 12 free space 14891 generation 19 owner CHUNK_TREE
leaf 248578048 flags 0x1(WRITTEN) backref revision 1
fs uuid aa85a81f-bb6b-4fdb-84eb-b84cab324975
chunk uuid 0c6f50f7-ae91-40fb-9907-db401c8edb96
\titem 0 key (DEV_ITEMS DEV_ITEM 1) itemoff 16185 itemsize 98
\t\tdevid 1 total_bytes 419430400 bytes_used 176160768
\t\tio_align 4096 io_width 4096 sector_size 4096 type 0
\t\tgeneration 10 start_offset 0 dev_group 0
\t\tseek_speed 0 bandwidth 0
\t\tuuid d34cb4ea-791a-414d-8746-9bda03f18001
\t\tfsid 2b26e02d-a977-465f-a82e-3a8bd167787b
\titem 1 key (DEV_ITEMS DEV_ITEM 2) itemoff 16087 itemsize 98
\t\tdevid 2 total_bytes 419430400 bytes_used 369098752
\t\tio_align 4096 io_width 4096 sector_size 4096 type 0
\t\tgeneration 0 start_offset 0 dev_group 0
\t\tseek_speed 0 bandwidth 0
\t\tuuid 70dff792-1819-4214-b280-1b24b6d3d418
\t\tfsid aa85a81f-bb6b-4fdb-84eb-b84cab324975
\titem 2 key (FIRST_CHUNK_TREE CHUNK_ITEM 13631488) itemoff 16007 itemsize 80
\t\tlength 8388608 owner 2 stripe_len 65536 type DATA|single
\t\tio_align 65536 io_width 65536 sector_size 4096
\t\tnum_stripes 1 sub_stripes 1
\t\t\tstripe 0 devid 1 offset 13631488
\t\t\tdev_uuid d34cb4ea-791a-414d-8746-9bda03f18001
\titem 6 key (FIRST_CHUNK_TREE CHUNK_ITEM 164626432) itemoff 15623 itemsize 112
\t\tlength 50331648 owner 2 stripe_len 65536 type METADATA|DUP
\t\tio_align 65536 io_width 65536 sector_size 4096
\t\tnum_stripes 2 sub_stripes 1
\t\t\tstripe 0 devid 2 offset 1048576
\t\t\tdev_uuid 70dff792-1819-4214-b280-1b24b6d3d418
\t\t\tstripe 1 devid 2 offset 51380224
\t\t\tdev_uuid 70dff792-1819-4214-b280-1b24b6d3d418
\titem 7 key (FIRST_CHUNK_TREE CHUNK_ITEM 248512512) itemoff 15511 itemsize 112
\t\tlength 33554432 owner 2 stripe_len 65536 type SYSTEM|DUP
\t\tio_align 65536 io_width 65536 sector_size 4096
\t\tnum_stripes 2 sub_stripes 1
\t\t\tstripe 0 devid 2 offset 168820736
\t\t\tdev_uuid 70dff792-1819-4214-b280-1b24b6d3d418
\t\t\tstripe 1 devid 2 offset 202375168
\t\t\tdev_uuid 70dff792-1819-4214-b280-1b24b6d3d418
total bytes 838860800
bytes used 168132608
uuid aa85a81f-bb6b-4fdb-84eb-b84cab324975
";

/// What each disk of these machines has, but where a test says otherwise.
const DISK: usize = 400 * MIB;

/// The start of a btrfs device of SIZE: the one numbered ID of the COUNT of
/// the btrfs FSID, which holds USED.
fn device_of(size: usize, fsid: &str, id: u64, count: u64, used: usize, seed: bool) -> Vec<u8> {
    let size = size as u64;
    let mut img = btrfs::sample::image("seedy", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    let sb = &mut img[0x10000..0x11000];
    let hex: String = fsid.chars().filter(|c| *c != '-').collect();
    for (i, b) in sb[0x20..0x30].iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
    }
    let flags = 1 | u64::from(seed) << 32;
    sb[0x38..0x40].copy_from_slice(&flags.to_le_bytes());
    sb[0x70..0x78].copy_from_slice(&(count * size).to_le_bytes());
    sb[0x78..0x80].copy_from_slice(&(used as u64).to_le_bytes());
    sb[0x88..0x90].copy_from_slice(&count.to_le_bytes());
    sb[0xc9..0xd1].copy_from_slice(&id.to_le_bytes());
    sb[0xd1..0xd9].copy_from_slice(&size.to_le_bytes());
    sb[0x10b] = 0xd0 + u8::try_from(id).unwrap();
    img
}

fn device(fsid: &str, id: u64, count: u64, used: usize, seed: bool) -> Vec<u8> {
    device_of(DISK, fsid, id, count, used, seed)
}

/// The disk NAME of T, of SIZE bytes and starting with IMG.
fn disk(t: &Tree, name: &str, size: usize, img: &[u8]) {
    let devno = match name.strip_prefix("dm-") {
        Some(n) => format!("253:{n}"),
        None => format!("254:{}", 16 * (name.as_bytes()[2] - b'a')),
    };
    t.disk(name, &devno, img, 512).file(
        &format!("/sys/block/{name}/size"),
        format!("{}\n", size / 512),
    );
    let node = std::fs::OpenOptions::new()
        .write(true)
        .open(t.p(&format!("/dev/{name}")));
    node.unwrap().set_len(size as u64).unwrap();
}

/// `bios_btrfs_runner`, and no subvolumes in what is mounted at /srv and
/// /srv2.
fn runner() -> FakeRunner {
    ["/srv", "/srv2"].iter().fold(bios_btrfs_runner(), |r, at| {
        r.with(&format!("btrfs subvolume list -a -p -u -q {at}"), "")
    })
}

/// The btrfs FSID as sysfs has it while it is mounted: its devices, each a
/// name, its number and the UUID it has itself.
fn in_sysfs(t: &Tree, fsid: &str, devs: &[(&str, u64, &str)]) {
    let fs = format!("/sys/fs/btrfs/{fsid}");
    for (name, id, of) in devs {
        t.dir(&format!("{fs}/devices/{name}"))
            .file(&format!("{fs}/devinfo/{id}/fsid"), format!("{of}\n"));
    }
    t.dir(&format!("{fs}/allocation/data/single"))
        .dir(&format!("{fs}/allocation/metadata/dup"))
        .dir(&format!("{fs}/allocation/system/dup"));
}

/// `bios_btrfs` with MOUNTS (lines of mountinfo) and FSTAB more.
fn machine(mounts: &str, fstab: &str) -> Tree {
    let t = bios_btrfs();
    let more = |f: &str, l: &str| {
        let was = std::fs::read_to_string(t.root().join(&f[1..])).unwrap();
        t.file(f, was + l);
    };
    more("/proc/self/mountinfo", mounts);
    more("/etc/fstab", fstab);
    t
}

/// A mount of the btrfs built on a seed, by DEV at AT.
fn mount(dev: &str, at: &str) -> String {
    let n = 40 + at.len();
    format!(
        "{n} 26 0:{n} / {at} rw,relatime shared:{n} - btrfs /dev/{dev} rw,ssd,discard=async,space_cache=v2,subvolid=5,subvol=/\n"
    )
}

/// The seed on vdc and the sprout on vdd, USED bytes in it, mounted at /srv,
/// where fstab has it by the label both have.
fn sprouted(used: usize) -> Tree {
    let t = machine(
        &mount("vdd", "/srv"),
        "LABEL=seedy /srv btrfs defaults 0 0\n",
    );
    disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, true));
    disk(&t, "vdd", DISK, &device(SPROUT, 2, 2, used, false));

    in_sysfs(&t, SPROUT, &[("vdc", 1, SEED), ("vdd", 2, SPROUT)]);
    t
}

/// The layout V planned for disks here with names of their own, of BYTES
/// (a source disk's name, its target's size) where given.
fn plan(v: &Value, bytes: &[(&str, u64)]) -> Built {
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    plan_as(v.clone(), bytes, &o)
}

/// As `plan`, with `--reformat MOUNT=TO`, as `load::run` does it; the source
/// has ext4's and XFS's tools.
fn reformatted(v: &Value, mount: &str, to: &str, bytes: &[(&str, u64)]) -> Built {
    let a = ["--reformat", &format!("{mount}={to}"), "l.json"].map(str::to_string);
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let mut v = v.clone();
    for tools in ["e2fsprogs", "xfsprogs"] {
        set_at(&mut v, &["boot", "packages", tools], "1.47.2-3".into());
    }
    crate::load::seeds::merged(&mut v);
    let r = reformat::work_out(&v, &o.reformats);
    plan_as(reformat::apply(v, &r), bytes, &o)
}

fn plan_as(v: Value, bytes: &[(&str, u64)], o: &Options) -> Built {
    let l = Layout::from_json(v).unwrap();
    let to = |d: &str| (d.to_string(), d.replace("vd", "vt"));
    commands::build(
        &l,
        o,
        &Mapping {
            pairs: l.disks.iter().map(|d| to(&d.name)).collect(),
            target_bytes: bytes.iter().map(|(d, b)| (d.to_string(), *b)).collect(),
            ..Mapping::default()
        },
    )
}

/// The mkfs.btrfs of B that make the btrfs FSID: what each has after its
/// sector size (profiles and devices).
fn mkfs(b: &Built, fsid: &str) -> Vec<String> {
    b.stage(Stage::Format)
        .iter()
        .filter(|c| {
            c.argv.first().is_some_and(|a| a == "mkfs.btrfs") && c.argv.iter().any(|a| a == fsid)
        })
        .map(|c| {
            let i = c.argv.iter().position(|a| a == "-s").unwrap() + 2;
            c.argv[i..].join(" ")
        })
        .collect()
}

fn warnings(v: &Value) -> Vec<&str> {
    arr(v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect()
}

fn entry<'a>(v: &'a Value, fsid: &str) -> &'a Value {
    arr(v, &["storage", "btrfs"])
        .iter()
        .find(|f| s(f, &["uuid"]) == fsid)
        .unwrap_or_else(|| panic!("no btrfs {fsid}"))
}

/// The line of fstab for FILE, to change.
fn fstab_line<'a>(v: &'a mut Value, file: &str) -> &'a mut Value {
    let Some(Value::Arr(a)) = v.at_mut(&["storage", "fstab"]) else {
        panic!("no fstab")
    };
    a.iter_mut().find(|e| s(e, &["file"]) == file).unwrap()
}

/// As `entry`, to change.
fn entry_mut<'a>(v: &'a mut Value, fsid: &str) -> &'a mut Value {
    let Some(Value::Arr(a)) = v.at_mut(&["storage", "btrfs"]) else {
        panic!("no storage.btrfs")
    };
    a.iter_mut().find(|f| s(f, &["uuid"]) == fsid).unwrap()
}

/// The seeds the dump V has the btrfs FSID built on.
fn seeds(v: &Value, fsid: &str) -> String {
    entry(v, fsid)
        .get("seeds")
        .map_or_else(String::new, Value::compact)
}

/// The note or problem of B that names the btrfs FSID.
fn one<'a>(l: &'a [String], fsid: &str) -> &'a str {
    let mut of = l.iter().filter(|n| n.starts_with(&format!("btrfs {fsid}")));
    let (Some(n), None) = (of.next(), of.next()) else {
        panic!("not one of {fsid}: {l:#?}");
    };
    n
}

/// The reported machine: the dump says what is built on what, and that a
/// backup has it all; the restore makes one btrfs, with the UUID and the
/// partitions the source's had, and the plan says what doesn't come back.
#[test]
fn a_btrfs_on_a_seed_comes_back_as_one() {
    let v = run(&sprouted(60 * MIB), true, runner());
    assert_eq!(
        seeds(&v, SPROUT),
        format!(r#"[{{"devid":1,"uuid":"{SEED}","device":"vdc"}}]"#)
    );
    assert_eq!(entry(&v, SEED).get("seeds"), None);
    let w = warnings(&v);
    assert!(
        !w.iter().any(|w| w.contains("nothing had mounted")),
        "{w:#?}"
    );
    let line: Vec<&&str> = w.iter().filter(|w| w.contains("seed")).collect();
    assert_eq!(
        line,
        [&format!("btrfs {SPROUT} (vdd) is built on a seed device: vdc (its device 1, btrfs {SEED}); a backup has its files as they are now, those on the seed too, but not what it has changed or deleted of the seed's, and a restore makes no seed device").as_str()]
    );
    // The label both have is the mounted one's.
    let line = arr(&v, &["storage", "fstab"])
        .iter()
        .find(|e| s(e, &["file"]) == "/srv")
        .unwrap();
    assert_eq!(s(line, &["resolves_to"]), "vdd");

    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(mkfs(&b, SPROUT), ["-d single -m dup /dev/vtc /dev/vtd"]);
    assert_eq!(mkfs(&b, SEED), Vec::<String>::new());
    assert_eq!(
        one(&b.notes, SPROUT),
        format!(
            "btrfs {SPROUT} was built on the seed device vdc (btrfs {SEED}): it's made as one ordinary btrfs on vdc, vdd, with its files as they were; vdc is no seed any more, and what it had changed or deleted of the files there isn't in the backup"
        )
    );
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains("EMPTY") || n.contains("both")),
        "{:#?}",
        b.notes
    );
    assert_eq!(b.notes.iter().filter(|n| n.contains("seed")).count(), 1);
    // Merged already (a layout one stage hands another) stays as it is.
    let l = Layout::from_json(v).unwrap();
    assert_eq!(
        Layout::from_json(l.v.clone()).unwrap().v.compact(),
        l.v.compact()
    );
}

/// Linux before 5.17: sysfs has the devices' names, but not whose each is.
#[test]
fn a_btrfs_on_a_seed_of_an_older_kernel() {
    let t = machine(
        &mount("vdd", "/srv"),
        &format!("UUID={SPROUT} /srv btrfs defaults 0 0\n"),
    );
    disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, true));
    disk(&t, "vdd", DISK, &device(SPROUT, 2, 2, 60 * MIB, false));
    t.dir(&format!("/sys/fs/btrfs/{SPROUT}/devices/vdc"))
        .dir(&format!("/sys/fs/btrfs/{SPROUT}/devices/vdd"));
    let v = run(&t, true, runner());
    assert_eq!(
        seeds(&v, SPROUT),
        format!(r#"[{{"devid":1,"uuid":"{SEED}","device":"vdc"}}]"#)
    );
    assert_eq!(entry(&v, SPROUT).get("mounted"), Some(&Value::Bool(true)));
    assert_eq!(entry(&v, SEED).get("mounted"), Some(&Value::Bool(false)));
    let w = warnings(&v);
    assert!(
        !w.iter().any(|w| w.contains("nothing had mounted")),
        "{w:#?}"
    );
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    // (Its profiles, not in this sysfs, as mkfs.btrfs has them on one
    // device: on two it would take raid1 for the metadata.)
    assert_eq!(mkfs(&b, SPROUT), ["-d single -m dup /dev/vtc /dev/vtd"]);
}

/// Mounted nowhere: its chunk tree says what it is built on, and with what
/// profiles; that no backup has its files is still said, of both.
#[test]
fn an_unmounted_btrfs_on_a_seed() {
    let t = machine("", "LABEL=seedy /srv btrfs noauto 0 0\n");
    disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, true));
    disk(&t, "vdd", DISK, &device(SPROUT, 2, 2, 60 * MIB, false));

    let r = runner()
        .with(
            "btrfs inspect-internal dump-super /dev/vdd",
            "chunk_root_generation\t19\nchunk_root\t\t248578048\ndev_item.devid\t\t2\n",
        )
        .with(
            "btrfs inspect-internal dump-tree --noscan --follow -b 248578048 /dev/vdd /dev/vdc /dev/vda6",
            TREE,
        );
    let v = run(&t, true, r);
    assert_eq!(
        seeds(&v, SPROUT),
        format!(r#"[{{"devid":1,"uuid":"{SEED}","device":"vdc"}}]"#)
    );
    assert_eq!(
        entry(&v, SPROUT)
            .get("allocation_profiles")
            .unwrap()
            .compact(),
        r#"{"data":["single"],"metadata":["dup"],"system":["dup"]}"#
    );
    let warned = warnings(&v);
    assert!(
        warned.iter().any(
            |w| w.contains("is built on a seed device") && w.contains("nothing had it mounted")
        ),
        "{warned:#?}"
    );
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(mkfs(&b, SPROUT), ["-d single -m dup /dev/vtc /dev/vtd"]);
}

/// A seed under two sprouts, both mounted: neither gets it, each is made on
/// its own disk, and one whose files don't fit there stops the plan before
/// anything is wiped, with the numbers.
#[test]
fn two_btrfs_on_one_seed() {
    let two = |used: usize| {
        let t = machine(
            &(mount("vdd", "/srv") + &mount("vde", "/srv2")),
            &format!(
                "UUID={SPROUT} /srv btrfs defaults 0 0\nUUID={OTHER} /srv2 btrfs defaults 0 0\n"
            ),
        );
        disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, true));
        disk(&t, "vdd", DISK, &device(SPROUT, 2, 2, 60 * MIB, false));
        disk(&t, "vde", DISK, &device(OTHER, 2, 2, used, false));

        in_sysfs(&t, SPROUT, &[("vdc", 1, SEED), ("vdd", 2, SPROUT)]);
        in_sysfs(&t, OTHER, &[("vdc", 1, SEED), ("vde", 2, OTHER)]);
        run(&t, true, runner())
    };
    let v = two(60 * MIB);
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(
        mkfs(&b, SEED),
        ["--device-uuid d1000000-0000-0000-0000-000000000000 /dev/vtc"]
    );
    assert_eq!(
        mkfs(&b, SPROUT),
        ["-d single -m dup --device-uuid d2000000-0000-0000-0000-000000000000 /dev/vtd"]
    );
    assert_eq!(
        one(&b.notes, OTHER),
        format!(
            "btrfs {OTHER} was built on the seed device vdc (btrfs {SEED}), which can't be one of its devices here: 2 filesystems are built on it; it's made as an ordinary btrfs on vde alone (its files are 60 MiB and it has 400 MiB); vdc is made a btrfs of its own, empty and no seed any more"
        )
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("WARNING: its btrfs")),
        "{:#?}",
        b.notes
    );

    let v = two(360 * MIB);
    let b = plan(&v, &[]);
    assert_eq!(b.problems.len(), 1, "{:#?}", b.problems);
    assert_eq!(
        one(&b.problems, OTHER),
        format!(
            "btrfs {OTHER} was built on the seed device vdc (btrfs {SEED}), which can't be one of its devices here: 2 filesystems are built on it; on vde alone its files won't fit: they take 360 MiB, need 441 MiB with room to spare, and it has 400 MiB; change that on the source, or add a device to it there (btrfs device add), and dump it again, or give a bigger disk"
        )
    );
    // On a bigger one they do.
    let b = plan(&v, &[("vde", 600 * MIB as u64)]);
    assert_eq!(b.problems, Vec::<String>::new());
}

/// A seed that fstab mounts by itself too (its line resolves to it) stays a
/// btrfs of its own.
#[test]
fn a_seed_that_fstab_mounts_too() {
    let t = sprouted(60 * MIB);
    let was = std::fs::read_to_string(t.root().join("etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        was + &format!("UUID={SEED} /golden btrfs ro,noauto 0 0\n"),
    );
    let v = run(&t, true, runner());
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(mkfs(&b, SEED).len(), 1);
    assert!(
        one(&b.notes, SPROUT).contains(
            "can't be one of its devices here: fstab's line for /golden mounts it by itself; "
        ),
        "{:#?}",
        b.notes
    );
}

/// The commands of B's boot stage that run `bko-holt rewrite`, from its
/// first option on.
fn rewrites(b: &Built) -> Vec<String> {
    b.stage(Stage::Boot)
        .iter()
        .filter(|c| c.argv.get(1).is_some_and(|a| a == "rewrite"))
        .map(|c| c.argv[4..].join(" "))
        .collect()
}

/// The mounts of B's mount stage at /srv.
fn at_srv(b: &Built) -> Vec<String> {
    b.stage(Stage::Mount)
        .iter()
        .map(commands::Cmd::shell)
        .filter(|c| c.contains("mount -t btrfs") && c.contains("/srv"))
        .collect()
}

/// `sprouted` with FSTAB for its line of /srv, and what comes after it.
fn named(used: usize, fstab: &str) -> Value {
    let t = sprouted(used);
    let was = std::fs::read_to_string(t.root().join("etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        was.replace("LABEL=seedy /srv btrfs defaults 0 0\n", fstab),
    )
    .symlink(&format!("/dev/disk/by-uuid/{SEED}"), "../../vdc");
    run(&t, true, runner())
}

/// fstab's line of the days before the device was added names the seed; the
/// source had the btrfs built on it mounted there, whose files the backup
/// has: one btrfs of both, and a line by the seed's UUID gets the one made.
#[test]
fn fstab_names_the_seed_where_the_new_btrfs_is_mounted() {
    for (spec, by_uuid) in [
        (format!("UUID={SEED}"), true),
        (format!("UUID=\"{SEED}\""), true),
        (format!("/dev/disk/by-uuid/{SEED}"), true),
        ("/dev/vdc".to_string(), false),
    ] {
        let v = named(360 * MIB, &format!("{spec} /srv btrfs defaults 0 0\n"));
        let line = arr(&v, &["storage", "fstab"])
            .iter()
            .find(|e| s(e, &["file"]) == "/srv")
            .unwrap();
        assert_eq!(s(line, &["resolves_to"]), "vdc", "{spec}");
        let b = plan(&v, &[]);
        assert_eq!(b.problems, Vec::<String>::new(), "{spec}");
        assert_eq!(
            mkfs(&b, SPROUT),
            ["-d single -m dup /dev/vtc /dev/vtd"],
            "{spec}"
        );
        assert_eq!(mkfs(&b, SEED), Vec::<String>::new(), "{spec}");
        assert_eq!(
            at_srv(&b),
            ["mount -t btrfs -o defaults /dev/vtd /mnt/bko-target/srv\n"],
            "{spec}"
        );
        let said: Vec<&String> = b
            .notes
            .iter()
            .filter(|n| n.starts_with("fstab's line"))
            .collect();
        if by_uuid {
            assert_eq!(
                rewrites(&b),
                [format!("--fstab-uuid {SEED}={SPROUT}")],
                "{spec}"
            );
            assert_eq!(
                said,
                [&format!(
                    "fstab's line for /srv names the seed {SEED}, where the source had btrfs {SPROUT} mounted: the boot stage gives the line that UUID"
                )],
                "{spec}"
            );
        } else {
            assert_eq!(rewrites(&b), Vec::<String>::new(), "{spec}");
            assert_eq!(said, Vec::<&String>::new(), "{spec}");
        }
    }
    // Two lines, two subvolumes of it: one note.  A line where something
    // else is mounted, or nothing, is the seed's own.
    let v = named(
        60 * MIB,
        &format!("UUID={SEED} /srv btrfs defaults 0 0\nUUID={SEED} /golden btrfs ro,noauto 0 0\n"),
    );
    let b = plan(&v, &[]);
    assert!(
        one(&b.notes, SPROUT).contains(": fstab's line for /golden mounts it by itself; "),
        "{:#?}",
        b.notes
    );
    assert_eq!(rewrites(&b), Vec::<String>::new());
}

/// NixOS writes its fstab from its own configuration, so a line that names
/// the seed there goes on naming it: it stays, and the files go to it.
#[test]
fn fstab_names_the_seed_and_the_system_writes_it() {
    let mut v = named(60 * MIB, &format!("UUID={SEED} /srv btrfs defaults 0 0\n"));
    set_at(&mut v, &["os", "id"], Value::from("nixos"));
    set_at(&mut v, &["os", "version_id"], Value::from("26.05"));
    let b = plan(&v, &[]);
    assert!(
        one(&b.notes, SPROUT).contains(": fstab's line for /srv names it, and NixOS writes fstab itself; fstab's line for /srv mounts vdc, so its files go there (they are 60 MiB and it has 400 MiB); vdd is made a btrfs of its own, empty; vdc is no seed any more"),
        "{:#?}",
        b.notes
    );
}

/// Where the seed stays by itself and fstab's line mounts it at the place
/// the source had the other: the files go to the seed's device, and are
/// counted against that one.
#[test]
fn files_that_go_to_the_seeds_own_device() {
    let fstab =
        format!("UUID={SEED} /srv btrfs defaults 0 0\nUUID={SEED} /golden btrfs ro,noauto 0 0\n");
    let v = named(60 * MIB, &fstab);
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(
        at_srv(&b),
        ["mount -t btrfs -o defaults /dev/vtc /mnt/bko-target/srv\n"]
    );
    assert_eq!(
        one(&b.notes, SPROUT),
        format!(
            "btrfs {SPROUT} was built on the seed device vdc (btrfs {SEED}), which can't be one of its devices here: fstab's line for /golden mounts it by itself; fstab's line for /srv mounts vdc, so its files go there (they are 60 MiB and it has 400 MiB); vdd is made a btrfs of its own, empty; vdc is no seed any more"
        )
    );
    let v = named(360 * MIB, &fstab);
    // (The other's own disk being bigger is no help.)
    let b = plan(&v, &[("vdd", 600 * MIB as u64)]);
    assert_eq!(b.problems.len(), 1, "{:#?}", b.problems);
    assert_eq!(
        one(&b.problems, SPROUT),
        format!(
            "btrfs {SPROUT} was built on the seed device vdc (btrfs {SEED}), which can't be one of its devices here: fstab's line for /golden mounts it by itself; fstab's line for /srv mounts vdc, so its files go there, and won't fit: they take 360 MiB, need 441 MiB with room to spare, and it has 400 MiB; give that line UUID={SPROUT} on the source and dump it again, or give a bigger disk"
        )
    );
    let b = plan(&v, &[("vdc", 600 * MIB as u64)]);
    assert_eq!(b.problems, Vec::<String>::new());
}

/// The root was a seed, and a device was added to it while it ran: the boot
/// configuration names the seed for it, which a restore doesn't make.
#[test]
fn the_boot_configuration_names_the_seed_for_the_root() {
    let root = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let with = |boot: &str| {
        let t = sprouted(60 * MIB);
        let edit = |f: &str, was: &str, new: &str| {
            let old = std::fs::read_to_string(t.root().join(&f[1..])).unwrap();
            assert!(old.contains(was), "{f}: {old}");
            t.file(f, old.replace(was, new));
        };
        edit("/etc/fstab", "LABEL=seedy /srv btrfs defaults 0 0\n", "");
        edit("/etc/fstab", root, SEED);
        edit("/proc/self/mountinfo", &mount("vdd", "/srv"), "");
        edit("/proc/self/mountinfo", "/dev/vda6", "/dev/vdd");
        edit("/proc/cmdline", root, boot);
        edit("/boot/grub/grub.cfg", root, boot);
        run(&t, true, runner())
    };
    // (--reformat makes no seed either.)
    let v = with(SEED);
    let r = reformatted(&v, "/", "ext4", &[]);
    assert!(
        r.problems[1].starts_with("--reformat /=ext4: fstab's line for / names the seed device"),
        "{:#?}",
        r.problems
    );
    let b = plan(&v, &[]);
    assert_eq!(b.problems.len(), 1, "{:#?}", b.problems);
    assert_eq!(
        one(&b.problems, SPROUT),
        format!(
            "btrfs {SPROUT}, mounted at /, was built on the seed device vdc (btrfs {SEED}), and the boot configuration names the seed for it: a restore makes no seed, and the restored system wouldn't start; on the source, put UUID={SPROUT} in place of the seed's in the boot configuration and fstab, start it once that way, then dump and back up again"
        )
    );
    assert_eq!(r.problems[..1], b.problems);
    let mut v = v;
    set_at(
        fstab_line(&mut v, "/"),
        &["spec"],
        format!("UUID={SPROUT}").into(),
    );
    set_at(fstab_line(&mut v, "/"), &["resolves_to"], "vdd".into());
    let r = reformatted(&v, "/", "ext4", &[]);
    assert_eq!(
        r.problems[1..],
        [format!(
            "--reformat /=ext4: the boot configuration names the seed device that btrfs {SPROUT} was built on, which a restore doesn't make"
        )]
    );
    let b = plan(&with(SPROUT), &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(mkfs(&b, SPROUT), ["-d single -m dup /dev/vtc /dev/vtd"]);
    assert_eq!(rewrites(&b), [format!("--fstab-uuid {SEED}={SPROUT}")]);
}

/// On LUKS or LVM the dump's warning and the plan's lines name a device by
/// its container or LV too: dm-0 is another one after a reboot.
#[test]
fn devices_on_luks_or_lvm_are_named() {
    let with = |size: usize, golden: &str| {
        let t = machine(
            &mount("mapper/vg-new", "/srv"),
            &format!("UUID={SPROUT} /srv btrfs defaults 0 0\n{golden}"),
        );
        disk(&t, "dm-0", DISK, &device(SEED, 1, 1, 40 * MIB, true));
        disk(
            &t,
            "dm-1",
            size,
            &device_of(size, SPROUT, 2, 2, 60 * MIB, false),
        );
        for (dm, name, uuid) in [
            ("dm-0", "seedc", "CRYPT-LUKS2-0123456789abcdef-seedc"),
            ("dm-1", "vg-new", "LVM-aaaabbbb"),
        ] {
            t.file(&format!("/sys/block/{dm}/dm/name"), format!("{name}\n"))
                .file(&format!("/sys/block/{dm}/dm/uuid"), format!("{uuid}\n"))
                .symlink(&format!("/dev/mapper/{name}"), &format!("../{dm}"));
        }
        in_sysfs(&t, SPROUT, &[("dm-0", 1, SEED), ("dm-1", 2, SPROUT)]);
        run(&t, true, runner())
    };
    let v = with(DISK, "");
    let said = |l: &[String]| -> Vec<String> {
        // (Not --reformat's own lines, of any filesystem.)
        let about = [SEED, SPROUT];
        l.iter()
            .filter(|n| about.iter().any(|u| n.contains(u)) && !n.starts_with("reformat "))
            .cloned()
            .collect()
    };
    let named = |l: Vec<String>| {
        assert!(!l.is_empty());
        for n in l {
            let bare = n.replace("dm-0 (seedc)", "").replace("dm-1 (vg-new)", "");
            assert!(bare.len() < n.len() && !bare.contains("dm-"), "{n}");
        }
    };
    let warned: Vec<String> = warnings(&v).iter().map(ToString::to_string).collect();
    named(
        said(&warned)
            .into_iter()
            .filter(|w| w.contains("is built on"))
            .collect(),
    );
    named(said(&plan(&v, &[]).notes));
    named(said(&reformatted(&v, "/srv", "ext4", &[]).notes));

    // Where the seed stays by itself: fits, doesn't, is too small.
    let golden = format!("UUID={SEED} /golden btrfs ro,noauto 0 0\n");
    named(said(&plan(&with(DISK, &golden), &[]).notes));
    named(said(&plan(&with(130 * MIB, &golden), &[]).problems));
    named(said(&plan(&with(90 * MIB, &golden), &[]).problems));
    // Its files go to the seed's device; an older dump.
    let mut v = with(DISK, &golden);
    fstab_line(&mut v, "/srv").put("resolves_to", "dm-0");
    named(said(&plan(&v, &[]).notes));
    let r = reformatted(&v, "/srv", "ext4", &[]);
    let r: Vec<String> = r
        .problems
        .into_iter()
        .filter(|p| p.contains("names the seed"))
        .collect();
    named(r);
    if let Value::Obj(kv) = entry_mut(&mut v, SPROUT) {
        kv.retain(|(k, _)| k != "seeds");
    }
    named(said(&plan(&v, &[]).notes));
}

/// A seed that nothing is built on comes back as a btrfs that Linux mounts
/// writable, which the plan says.
#[test]
fn a_seed_with_nothing_built_on_it() {
    let with = |seed: bool| {
        let t = machine(
            &mount("vdc", "/srv"),
            "LABEL=seedy /srv btrfs defaults 0 0\n",
        );
        disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, seed));
        in_sysfs(&t, SEED, &[("vdc", 1, SEED)]);
        let b = plan(&run(&t, true, runner()), &[]);
        assert_eq!(b.problems, Vec::<String>::new());
        assert_eq!(mkfs(&b, SEED).len(), 1);
        b.notes
            .into_iter()
            .filter(|n| n.contains("seed"))
            .collect::<Vec<_>>()
    };
    assert_eq!(with(false), Vec::<String>::new());
    assert_eq!(
        with(true),
        [format!(
            "btrfs {SEED} (vdc) was a seed device, which Linux mounts read-only: it's made as an ordinary btrfs, which it mounts writable unless fstab says ro (btrfstune -S 1, with it unmounted, makes it a seed again)"
        )]
    );
}

/// The boot configuration naming the seed's UUID keeps it by itself too.
#[test]
fn a_seed_the_boot_configuration_names() {
    let t = sprouted(60 * MIB);
    let was = std::fs::read_to_string(t.root().join("proc/cmdline")).unwrap();
    t.file(
        "/proc/cmdline",
        was.trim_end().to_string() + &format!(" backdrop=UUID={SEED}\n"),
    );
    let b = plan(&run(&t, true, runner()), &[]);
    assert_eq!(mkfs(&b, SEED).len(), 1);
    assert!(
        one(&b.notes, SPROUT).contains(": the boot configuration names it; "),
        "{:#?}",
        b.notes
    );
}

/// A seed under a seed (A, then B on it, then C on B, each a seed first),
/// and a seed of two devices: all one btrfs of them all.
#[test]
fn a_chain_of_seeds_and_a_seed_of_two_devices() {
    let t = machine(
        &mount("vde", "/srv"),
        &format!("UUID={OTHER} /srv btrfs defaults 0 0\n"),
    );
    disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, true));
    disk(&t, "vdd", DISK, &device(SPROUT, 2, 2, 60 * MIB, true));
    disk(&t, "vde", DISK, &device(OTHER, 3, 3, 360 * MIB, false));

    in_sysfs(
        &t,
        OTHER,
        &[("vdc", 1, SEED), ("vdd", 2, SPROUT), ("vde", 3, OTHER)],
    );
    let r = || {
        runner()
            .with(
                "btrfs inspect-internal dump-super /dev/vdd",
                "chunk_root\t\t248578048\ndev_item.devid\t\t2\n",
            )
            .with(
                "btrfs inspect-internal dump-tree --noscan --follow -b 248578048 /dev/vdd /dev/vde /dev/vdc /dev/vda6",
                TREE,
            )
    };
    let v = run(&t, true, r());
    let warned = warnings(&v);
    assert_eq!(
        warned.iter().filter(|w| w.contains("built on")).count(),
        1,
        "{warned:#?}"
    );
    assert!(
        !warned.iter().any(|w| w.contains("nothing had")),
        "{warned:#?}"
    );
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(
        mkfs(&b, OTHER),
        ["-d single -m dup /dev/vtc /dev/vtd /dev/vte"]
    );
    assert_eq!(mkfs(&b, SEED).len() + mkfs(&b, SPROUT).len(), 0);
    assert!(
        one(&b.notes, OTHER).contains(&format!(
            "the seed devices vdc (btrfs {SEED}), vdd (btrfs {SPROUT}): "
        )),
        "{:#?}",
        b.notes
    );

    let t = machine(
        &mount("vde", "/srv"),
        &format!("UUID={OTHER} /srv btrfs defaults 0 0\n"),
    );
    disk(&t, "vdc", DISK, &device(SEED, 1, 2, 40 * MIB, true));
    disk(&t, "vdd", DISK, &device(SEED, 2, 2, 40 * MIB, true));
    disk(&t, "vde", DISK, &device(OTHER, 3, 3, 360 * MIB, false));

    in_sysfs(
        &t,
        OTHER,
        &[("vdc", 1, SEED), ("vdd", 2, SEED), ("vde", 3, OTHER)],
    );
    let b = plan(&run(&t, true, runner()), &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(
        mkfs(&b, OTHER),
        ["-d single -m dup /dev/vtc /dev/vtd /dev/vte"]
    );
    assert_eq!(mkfs(&b, SEED).len(), 0);
}

/// A dump by a bko-holt that doesn't say what is built on what: the plan
/// tells of the devices it lacks and the other btrfs, guesses nothing, and
/// refuses what won't fit; one that grows there is made.
#[test]
fn an_older_dump_with_a_device_short() {
    let old = |used: usize| {
        let mut v = run(&sprouted(used), true, runner());
        if let Value::Obj(kv) = entry_mut(&mut v, SPROUT) {
            kv.retain(|(k, _)| k != "seeds");
        }
        v
    };
    let b = plan(&old(60 * MIB), &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(mkfs(&b, SEED).len(), 1);
    assert_eq!(mkfs(&b, SPROUT).len(), 1);
    assert_eq!(
        one(&b.notes, SPROUT),
        format!(
            "btrfs {SPROUT} counts 2 devices, and the dump has 1 of them (vdd): the rest was missing, or is a seed device it is built on, which an older bko-holt's dump doesn't say (another btrfs is on vda6, vdc); it's made as an ordinary btrfs on vdd alone (its files are 60 MiB and it has 400 MiB)"
        )
    );
    let b = plan(&old(360 * MIB), &[]);
    assert_eq!(b.problems.len(), 1, "{:#?}", b.problems);
    let p = one(&b.problems, SPROUT);
    assert!(p.contains("on vdd alone its files won't fit: they take 360 MiB, need 441 MiB with room to spare, and it has 400 MiB"), "{p}");
    assert!(
        p.ends_with("; dump the source again with this bko-holt, which says whether it is, or make room on the source, or add a device to it there (btrfs device add), and dump and back it up again, or give a bigger disk"),
        "{p}"
    );
    let b = plan(&old(360 * MIB), &[("vdd", 600 * MIB as u64)]);
    assert_eq!(b.problems, Vec::<String>::new());

    // It took the first with the label both have for fstab's: the files go
    // where they were mounted, not to the seed's disk.
    let mut v = old(60 * MIB);
    fstab_line(&mut v, "/srv").put("resolves_to", "vdc");
    let b = plan(&v, &[]);
    let mount: Vec<String> = b
        .stage(Stage::Mount)
        .iter()
        .map(commands::Cmd::shell)
        .filter(|c| c.contains("mount -t btrfs") && c.contains("/srv"))
        .collect();
    assert_eq!(
        mount,
        ["mount -t btrfs -o defaults /dev/vtd /mnt/bko-target/srv\n"]
    );
}

/// The corpus's Fedora on a btrfs mirror, as one of COUNT devices that has
/// USED bytes in it, two of them here, and these SNAPSHOTS, which no mount
/// shows.
fn degraded(count: i64, used: i64, snapshots: &[&str]) -> Value {
    let mut v = corpus_dump("fedora44-raid");
    crate::load::layout::for_each_device_mut(&mut v, |d| {
        if let Some(c) = d
            .get_mut("content")
            .filter(|c| c.get("num_devices").is_some())
        {
            c.put("num_devices", Value::Int(count));
            c.put("bytes_used", Value::Int(used));
        }
    });
    let Some(Value::Arr(all)) = v.at_mut(&["storage", "btrfs"]) else {
        panic!("no storage.btrfs")
    };
    all[0].put("seeds", Vec::<Value>::new());
    let Some(Value::Arr(subs)) = all[0].get_mut("subvolumes") else {
        panic!("no subvolumes")
    };
    for (i, path) in (0_i64..).zip(snapshots) {
        let mut one = subs[0].clone();
        one.put("id", Value::Int(300 + i));
        one.put("path", format!("<FS_TREE>/{path}"));
        one.put("uuid", format!("bc000000-0000-4000-8000-0000000003{i:02}"));
        one.put("readonly", true);
        subs.push(one);
    }
    v
}

/// A btrfs with a dead device, no seed: its `bytes_used` counts snapshots that
/// the backup leaves out, and what is left may well fit, so the numbers are a
/// warning; where the backup has it all, they refuse.  What to do needs no
/// dead disk.
#[test]
fn a_degraded_btrfs_whose_backup_leaves_snapshots_out() {
    const ROOT: &str = "bc000000-0000-4000-8000-000000000009";
    const USED: i64 = 14848 << 20;
    let v = degraded(3, USED, &["ts", "ts/1", "ts/2"]);
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    let about = |l: &[String]| -> Vec<String> {
        let of = format!("btrfs {ROOT} counts");
        l.iter().filter(|n| n.starts_with(&of)).cloned().collect()
    };
    assert_eq!(
        about(&b.notes),
        [format!(
            "btrfs {ROOT} counts 3 devices, and the dump has 2 of them (vda3, vdb3): the rest was missing; it's made as an ordinary btrfs on vda3, vdb3 alone; WARNING: the source's files take 14.5 GiB, need 15.2 GiB with room to spare, and it has 13.4 GiB; the backup leaves out 3 of its subvolumes, so whether the rest fits isn't known"
        )]
    );
    // Its list of subvolumes not in the dump: the same.
    let mut unread = v.clone();
    set_at(entry_mut(&mut unread, ROOT), &["subvolumes"], Value::Null);
    let b = plan(&unread, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(
        about(&b.notes)[0].ends_with("; the dump doesn't list its subvolumes, so whether the backup leaves some out, and the rest fits, isn't known"),
        "{:#?}",
        b.notes
    );

    let b = plan(&degraded(3, USED, &[]), &[]);
    assert_eq!(b.problems.len(), 1, "{:#?}", b.problems);
    assert_eq!(
        about(&b.problems),
        [format!(
            "btrfs {ROOT} counts 3 devices, and the dump has 2 of them (vda3, vdb3): the rest was missing; on vda3, vdb3 alone its files won't fit: they take 14.5 GiB, need 15.2 GiB with room to spare, and it has 13.4 GiB; make room on the source, or add a device to it there (btrfs device add), and dump and back it up again"
        )]
    );
    // Files that fit are only counted.
    let b = plan(&degraded(3, 5 << 30, &["ts"]), &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(
        about(&b.notes)[0].ends_with(" alone (its files are 5 GiB and it has 13.4 GiB)"),
        "{:#?}",
        b.notes
    );
}

/// One with a device missing that nothing had mounted: the backup has none
/// of its files, so none have to fit.  The dump says that it is on no seed
/// (its chunk tree does), and a data disk of its own only has to be bigger.
#[test]
fn an_unmounted_btrfs_with_a_device_missing() {
    let missing = TREE.replace(SEED, SPROUT);
    let dumped = |mounts: &str| {
        let t = machine(mounts, &format!("UUID={SPROUT} /srv btrfs noauto 0 0\n"));
        disk(&t, "vdd", DISK, &device(SPROUT, 2, 2, 360 * MIB, false));

        if !mounts.is_empty() {
            in_sysfs(&t, SPROUT, &[("vdd", 2, SPROUT)]);
            t.file(
                &format!("/sys/fs/btrfs/{SPROUT}/devinfo/1/fsid"),
                format!("{SPROUT}\n"),
            );
        }
        let r = runner()
            .with(
                "btrfs inspect-internal dump-super /dev/vdd",
                "chunk_root\t\t248578048\ndev_item.devid\t\t2\n",
            )
            .with(
                "btrfs inspect-internal dump-tree --noscan --follow -b 248578048 /dev/vdd /dev/vda6",
                &missing,
            );
        run(&t, true, r)
    };
    let v = dumped("");
    assert_eq!(seeds(&v, SPROUT), "[]");
    assert!(!warnings(&v).iter().any(|w| w.contains("seed device")));
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(
        b.notes.contains(&format!("btrfs {SPROUT} counts 2 devices, and the dump has 1 of them (vdd): the rest was missing; it's made as an ordinary btrfs on vdd alone (the backup has none of its files)")),
        "{:#?}",
        b.notes
    );

    let v = dumped(&mount("vdd", "/srv"));
    assert_eq!(seeds(&v, SPROUT), "[]");
    let b = plan(&v, &[]);
    let p = one(&b.problems, SPROUT);
    assert!(
        p.ends_with("; make room on the source, or add a device to it there (btrfs device add), and dump and back it up again, or give a bigger disk"),
        "{p}"
    );
}

/// The btrfs built on a seed on a partition: --fit and --reformat take a
/// btrfs on one device, and this is made on two.  Where its seed stays by
/// itself (fstab mounts it), --fit grows the partition, as the plan says
/// where the files don't fit it.
#[test]
fn a_btrfs_on_a_seed_fitted() {
    let on = |fstab: &str| {
        let t = machine(
            &mount("vdd1", "/srv"),
            &format!("UUID={SPROUT} /srv btrfs defaults 0 0\n{fstab}"),
        );
        let mut img = vec![0; 124 * MIB];
        let spec = GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000dddd",
            parts: vec![(
                LINUX,
                "11112222-3333-4444-5555-66667777dddd",
                2048,
                247_807,
                0,
                "",
            )],
        };
        write_gpt(&mut img, 512, &spec);
        put(
            &mut img,
            2048,
            &device_of(120 * MIB, SPROUT, 2, 2, 50 * MIB, false),
        );
        disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, true));
        t.disk("vdd", "254:48", &img, 512)
            .partition("vdd", "vdd1", "254:49", 1, 2048, 245_760, &img);
        in_sysfs(&t, SPROUT, &[("vdc", 1, SEED), ("vdd1", 2, SPROUT)]);
        run(&t, true, runner())
    };
    let fitted = |v: &Value| {
        let to = Target {
            disk: "vdd".into(),
            path: "/dev/vtd".into(),
            size_bytes: 300 * MIB as u64,
        };
        let l = Layout::from_json(v.clone()).unwrap();
        fit::fit_each(&l.v, &[(to, fit::By::Fill)])
    };
    let v = on("");
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(mkfs(&b, SPROUT), ["-d single -m dup /dev/vtc /dev/vtd1"]);
    let fit = fitted(&v);
    assert!(
        fit.v.is_none() && fit.problems[0].text.contains("2 devices"),
        "{:?}",
        fit.problems
    );

    let v = on(&format!("UUID={SEED} /golden btrfs ro,noauto 0 0\n"));
    let b = plan(&v, &[]);
    assert_eq!(b.problems.len(), 1, "{:#?}", b.problems);
    let p = one(&b.problems, SPROUT);
    assert!(
        p.contains("on vdd1 alone its files won't fit: they take 50 MiB,")
            && p.ends_with("or give a bigger disk and let vdd1 grow (--fit vdd=fill)"),
        "{p}"
    );
    let fit = fitted(&v);
    assert!(fit.problems.is_empty(), "{:?}", fit.problems);
    let b = plan(&fit.v.unwrap(), &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(
        one(&b.notes, SPROUT).contains("(its files are 50 MiB and it has 29"),
        "{:#?}",
        b.notes
    );
}

/// The format stage's commands of B that make a filesystem on DEV.
fn made_on(b: &Built, dev: &str) -> Vec<String> {
    let made = |c: &&commands::Cmd| c.argv.first().is_some_and(|a| a.starts_with("mk"));
    b.stage(Stage::Format)
        .iter()
        .filter(made)
        .filter(|c| c.argv.iter().any(|a| a == dev))
        .map(|c| c.argv[0].clone())
        .collect()
}

/// --reformat makes one that would have been one btrfs with its seed on its
/// own device alone, where its files fit that; the seed's is left empty,
/// and fstab's line that named the seed names the new one, whatever by.
#[test]
fn a_btrfs_on_a_seed_reformatted() {
    for (spec, was) in [
        ("LABEL=seedy".to_string(), None),
        (format!("UUID={SPROUT}"), None),
        (format!("UUID={SEED}"), Some(SEED)),
        ("/dev/vdc".to_string(), Some("/dev/vdc")),
    ] {
        let fstab = format!("{spec} /srv btrfs noatime,compress=zstd 0 0\n");
        let v = named(60 * MIB, &fstab);
        let b = reformatted(&v, "/srv", "ext4", &[]);
        assert_eq!(b.problems, Vec::<String>::new(), "{spec}");
        assert_eq!(made_on(&b, "/dev/vtd"), ["mke2fs"], "{spec}");
        assert_eq!(made_on(&b, "/dev/vtc"), Vec::<String>::new(), "{spec}");
        let mounts: Vec<String> = b
            .stage(Stage::Mount)
            .iter()
            .map(commands::Cmd::shell)
            .filter(|c| c.contains("/srv") && c.starts_with("mount"))
            .collect();
        assert_eq!(
            mounts,
            ["mount -t ext4 -o noatime /dev/vtd /mnt/bko-target/srv\n"],
            "{spec}"
        );
        let note = format!(
            "--reformat /srv=ext4: btrfs {SPROUT} was built on the seed device vdc (btrfs {SEED}): its files go to vdd alone (they are 60 MiB and it has 400 MiB); vdc is left empty, and what it had changed or deleted of the files there isn't in the backup"
        );
        assert!(b.notes.contains(&note), "{spec}: {:#?}", b.notes);

        // The boot stage's own look at the dump, as the layout has it.
        let d = crate::testutil::TempDir::new("holt-seed-reformat");
        let at = |f: &str| d.path().join(f).to_string_lossy().into_owned();
        std::fs::create_dir_all(at("t/etc")).unwrap();
        let mut dump = v.clone();
        set_at(
            &mut dump,
            &["boot", "packages", "e2fsprogs"],
            "1.47.2-3".into(),
        );
        std::fs::write(at("l.json"), dump.compact()).unwrap();
        std::fs::write(at("t/etc/fstab"), &fstab).unwrap();
        let mut args = vec![at("l.json"), at("t")];
        let given = was.map(|w| format!("--fstab-uuid {w}={SPROUT} "));
        let line = rewrites(&b).remove(0);
        assert_eq!(
            line,
            given.unwrap_or_default() + "--reformat /srv=ext4",
            "{spec}"
        );
        args.extend(line.split(' ').map(str::to_string));
        assert_eq!(rewrite::main(&args), 0, "{spec}");
        let now = std::fs::read_to_string(at("t/etc/fstab")).unwrap();
        let by = was.map_or(spec.clone(), |_| format!("UUID={SPROUT}"));
        assert_eq!(
            now.split_whitespace().collect::<Vec<_>>(),
            [by.as_str(), "/srv", "ext4", "noatime", "0", "2"],
            "{spec}"
        );
    }

    // Files that don't fit its own device.
    let v = named(
        390 * MIB,
        &format!("UUID={SPROUT} /srv btrfs defaults 0 0\n"),
    );
    let b = reformatted(&v, "/srv", "ext4", &[]);
    assert_eq!(
        b.problems,
        [format!(
            "--reformat /srv=ext4: btrfs {SPROUT} was built on the seed device vdc (btrfs {SEED}); on vdd alone its files won't fit: they take 390 MiB, need 426 MiB with room to spare, and it has 400 MiB; leave out --reformat, which makes it on all its devices, or make room on the source, or give a bigger disk"
        )]
    );
    let b = reformatted(&v, "/srv", "ext4", &[("vdd", 600 * MIB as u64)]);
    assert_eq!(b.problems, Vec::<String>::new());

    // One of several devices of its own.
    let mut v = named(
        60 * MIB,
        &format!("UUID={SPROUT} /srv btrfs defaults 0 0\n"),
    );
    entry_mut(&mut v, SPROUT).put("devices", vec!["vdd", "vda5"]);
    let b = reformatted(&v, "/srv", "ext4", &[]);
    assert!(
        b.problems.iter().any(|p| p.contains("is on 2 devices")),
        "{:#?}",
        b.problems
    );
}

/// The same where the seed stays by itself: the new one's own device gets
/// the files, and the seed's what it gets without --reformat.
#[test]
fn a_btrfs_on_a_seed_that_stays_reformatted() {
    let golden = format!("UUID={SEED} /golden btrfs ro,noauto 0 0\n");
    let v = named(
        60 * MIB,
        &format!("UUID={SPROUT} /srv btrfs defaults 0 0\n{golden}"),
    );
    let b = reformatted(&v, "/srv", "xfs", &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(made_on(&b, "/dev/vtd"), ["mkfs.xfs"]);
    assert_eq!(made_on(&b, "/dev/vtc"), ["mkfs.btrfs"]);
    let note = format!(
        "--reformat /srv=xfs: btrfs {SPROUT} was built on the seed device vdc (btrfs {SEED}), which can't be one of its devices here: fstab's line for /golden mounts it by itself: its files go to vdd alone (they are 60 MiB and it has 400 MiB); vdc is made a btrfs of its own, empty and no seed any more"
    );
    assert!(b.notes.contains(&note), "{:#?}", b.notes);

    // fstab's line names the seed's device, which isn't the new one's here.
    let v = named(
        60 * MIB,
        &format!("UUID={SEED} /srv btrfs defaults 0 0\n{golden}"),
    );
    let b = reformatted(&v, "/srv", "ext4", &[]);
    assert_eq!(
        b.problems,
        [format!(
            "--reformat /srv=ext4: fstab's line for /srv names the seed device vdc, where the source had btrfs {SPROUT} mounted, which is built on it; give that line UUID={SPROUT} on the source, then dump and back up again"
        )]
    );
}

/// A btrfs that had a device missing, no seed, is reformatted as before
/// where its files fit the one that is left, or nothing says they don't.
#[test]
fn a_degraded_btrfs_reformatted() {
    let with = |used: i64, snapshot: bool| {
        let mut v = corpus_dump("debian13");
        let root = s(&arr(&v, &["storage", "btrfs"])[0], &["uuid"]).to_string();
        crate::load::layout::for_each_device_mut(&mut v, |d| {
            if s(d, &["name"]) == "vda3" {
                set_at(d, &["content", "num_devices"], Value::Int(2));
                set_at(d, &["content", "bytes_used"], Value::Int(used << 20));
            }
        });
        let e = entry_mut(&mut v, &root);
        e.put("seeds", Vec::<Value>::new());
        let Some(Value::Arr(subs)) = e.get_mut("subvolumes") else {
            panic!("no subvolumes")
        };
        if snapshot {
            let mut one = subs[0].clone();
            one.put("id", Value::Int(300));
            one.put("path", "<FS_TREE>/old");
            subs.push(one);
        }
        (root, reformatted(&v, "/", "ext4", &[]))
    };
    let (root, b) = with(815, false);
    assert_eq!(b.problems, Vec::<String>::new());
    let head = format!(
        "--reformat /=ext4: btrfs {root} counts 2 devices, and the dump has 1 of them (vda3): the rest was missing"
    );
    let note = format!("{head}: its files go to vda3 alone (they are 815 MiB and it has 13.1 GiB)");
    assert!(b.notes.contains(&note), "{:#?}", b.notes);

    let (_, b) = with(13 << 10, false);
    assert_eq!(b.problems.len(), 1, "{:#?}", b.problems);
    assert!(
        b.problems[0].starts_with(&format!(
            "{head}; on vda3 alone its files won't fit: they take 13 GiB, need 13.7 GiB with room to spare, and it has 13.1 GiB; make room on the source,"
        )),
        "{:#?}",
        b.problems
    );
    // (What the backup leaves out may be what is too much.)
    let (_, b) = with(13 << 10, true);
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(
        b.notes.iter().any(|n| n.starts_with(&head)
            && n.contains("WARNING: the source's files take 13 GiB, need")
            && n.contains("the backup leaves out 1 of its subvolume,")),
        "{:#?}",
        b.notes
    );
}

/// The profiles of a btrfs that gets fewer devices than it had: one that
/// takes more is made as one device has it, which the plan says and counts
/// with; one that doesn't stays.
#[test]
fn profiles_with_fewer_devices() {
    let with = |data: &str, meta: &str| {
        let t = sprouted(60 * MIB);
        let was = std::fs::read_to_string(t.root().join("etc/fstab")).unwrap();
        t.file(
            "/etc/fstab",
            was + &format!("UUID={SEED} /golden btrfs ro,noauto 0 0\n"),
        );
        let mut v = run(&t, true, runner());
        for (k, p) in [("data", data), ("metadata", meta)] {
            let p = Value::from(p.split(' ').collect::<Vec<_>>());
            set_at(entry_mut(&mut v, SPROUT), &["allocation_profiles", k], p);
        }
        plan(&v, &[])
    };
    let made = |b: &Built| {
        mkfs(b, SPROUT)[0]
            .split(" --device")
            .next()
            .unwrap()
            .to_string()
    };
    let b = with("raid1", "raid1");
    assert_eq!(made(&b), "-d single -m dup");
    assert!(
        one(&b.notes, SPROUT).contains("; its data was raid1, which takes 2 devices, and is made single; its metadata was raid1, which takes 2 devices, and is made dup; "),
        "{:#?}",
        b.notes
    );
    let b = with("dup", "single");
    assert_eq!(made(&b), "-d dup -m single");
    // The source's own mix, the seed's chunks and what it writes since.
    let b = with("raid1 single", "dup raid1");
    assert_eq!(made(&b), "-d single -m dup");
}

/// What the sprout's files need of its own disk, which has SIZE here: that
/// data fits beside the first chunks mkfs.btrfs makes, and that metadata is
/// stored twice (dup) though the superblock's figure has it once.  The sizes
/// are of real files that were copied to an ordinary btrfs (2026-12-24).
#[test]
fn files_beside_the_metadata() {
    let t = sprouted(60 * MIB);
    let was = std::fs::read_to_string(t.root().join("etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        was + &format!("UUID={SEED} /golden btrfs ro,noauto 0 0\n"),
    )
    .file(
        &format!("/sys/fs/btrfs/{SPROUT}/allocation/metadata/bytes_used"),
        "1966080\n",
    );
    let v = run(&t, true, runner());
    let metadata = &["metadata", "bytes_used"];
    assert_eq!(u(entry(&v, SPROUT), metadata), 1_966_080);
    assert_eq!(entry(&v, SEED).get("metadata"), None);
    for (size, used, of_it, fits) in [
        (300, 215, 1, true),
        (300, 222, 1, false),
        (130, 45, 1, true),
        (130, 80, 1, false),
        (200, 98, 96, false),
        (400, 98, 96, true),
        (400, 300, 1, true),
    ] {
        let mut v = v.clone();
        crate::load::layout::for_each_device_mut(&mut v, |d| {
            if s(d, &["name"]) == "vdd" {
                set_at(d, &["content", "bytes_used"], Value::Int(used << 20));
            }
        });
        set_at(entry_mut(&mut v, SPROUT), metadata, Value::Int(of_it << 20));
        let b = plan(&v, &[("vdd", size << 20)]);
        assert_eq!(
            b.problems.is_empty(),
            fits,
            "{used} on {size}: {:#?}",
            b.problems
        );
    }
}

/// `btrfs device add` takes a device mkfs.btrfs doesn't: the plan says so
/// before the wipe, whether the btrfs is made on both or on its own.
#[test]
fn an_added_device_too_small_for_mkfs() {
    for (golden, on) in [
        (String::new(), "/dev/vtc /dev/vtd"),
        (
            format!("UUID={SEED} /golden btrfs ro,noauto 0 0\n"),
            "/dev/vtd",
        ),
    ] {
        let of = |mib: usize| {
            let t = machine(
                &mount("vdd", "/srv"),
                &format!("UUID={SPROUT} /srv btrfs defaults 0 0\n{golden}"),
            );
            disk(&t, "vdc", DISK, &device(SEED, 1, 1, 8 * MIB, true));
            let img = device_of(mib * MIB, SPROUT, 2, 2, 9 * MIB, false);
            disk(&t, "vdd", mib * MIB, &img);
            in_sysfs(&t, SPROUT, &[("vdc", 1, SEED), ("vdd", 2, SPROUT)]);
            run(&t, true, runner())
        };
        for mib in [48, 108] {
            let v = of(mib);
            let b = plan(&v, &[]);
            assert_eq!(b.problems.len(), 1, "{:#?}", b.problems);
            assert_eq!(
                one(&b.problems, SPROUT),
                format!(
                    "btrfs {SPROUT} can't be made on vdd ({mib} MiB): mkfs.btrfs takes no device under 109 MiB; give a bigger disk, or on the source, add a bigger one to it (btrfs device add), take the small one out (btrfs device remove), and dump and back it up again"
                )
            );
            let b = plan(&v, &[("vdd", DISK as u64)]);
            assert_eq!(b.problems, Vec::<String>::new());
        }
        let b = plan(&of(109), &[]);
        assert_eq!(b.problems, Vec::<String>::new());
        assert!(mkfs(&b, SPROUT)[0].ends_with(on), "{:?}", mkfs(&b, SPROUT));
    }
}

/// What the dump has of each device: the sprout's counts both, the seed's
/// says it is one.
#[test]
fn the_dumps_numbers_of_a_btrfs_on_a_seed() {
    let v = run(&sprouted(60 * MIB), true, runner());
    let disks = arr(&v, &["storage", "disks"]);
    let c = |n: &str| disks.iter().find(|d| s(d, &["name"]) == n).unwrap();
    assert_eq!(u(c("vdd"), &["content", "num_devices"]), 2);
    assert_eq!(u(c("vdd"), &["content", "device", "devid"]), 2);
    assert_eq!(c("vdd").at(&["content", "seeding"]), None);
    assert_eq!(
        c("vdc").at(&["content", "seeding"]),
        Some(&Value::Bool(true))
    );
}

/// Dump V planned on the machine T that it is of, booted from a rescue
/// stick: each disk goes to itself, with EXTRA.
fn in_place(v: &Value, t: &Tree, extra: &[&str]) -> Planned {
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    let _ = std::fs::remove_dir_all(t.p(&format!("/sys/fs/btrfs/{SPROUT}")));
    let mut args = ["/run/x/l.json", "--repo", "/srv/r"]
        .map(str::to_string)
        .to_vec();
    for d in ["vda", "vdc", "vdd"] {
        args.extend(["--map".to_string(), format!("{d}={d}")]);
    }
    args.extend(extra.iter().map(ToString::to_string));
    let o = match crate::load::parse_args(&args) {
        Ok(Parsed::Run(o)) => o,
        other => panic!("{other:?}"),
    };
    let mut v = v.clone();
    crate::load::seeds::merged(&mut v);
    let change = reformat::work_out(&v, &o.reformats);
    let v = reformat::apply(v, &change);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let p = crate::load::plan::check(&Layout::from_json(v).unwrap(), &o, &sys);
    let named = |x: &Problem| x.text.starts_with("--accept-empty ");
    assert!(!p.problems.iter().any(named), "{:?}", p.problems);
    p
}

const ERASE: [&str; 6] = [
    "--erase", "/dev/vda", "--erase", "/dev/vdc", "--erase", "/dev/vdd",
];

/// The devices of P's problems of CODE.
fn devs_of(p: &Planned, code: ProblemCode) -> Vec<&str> {
    let of = p.problems.iter().filter(|x| x.code == code);
    of.map(|x| x.str_field("dev").or(x.str_field("disk")).unwrap())
        .collect()
}

/// The seed on the source's own disk has what the btrfs built on it changed
/// or deleted since, which no backup has: a restore there asks before it
/// erases it, whether it makes one btrfs of both or the seed's again.  Not
/// where another disk, or a btrfs made since, is in its place.
#[test]
fn the_seed_on_the_sources_own_disk_is_not_erased_unasked() {
    let golden = format!("UUID={SEED} /golden btrfs ro,noauto 0 0\n");
    for more in ["", &golden] {
        let t = sprouted(60 * MIB);
        let was = std::fs::read_to_string(t.root().join("etc/fstab")).unwrap();
        t.file("/etc/fstab", was + more);
        let v = run(&t, true, runner());
        let asks = |extra: &[&str]| {
            let p = in_place(&v, &t, &[&ERASE[..], extra].concat());
            let mut of = p.problems.0.into_iter();
            of.find(|x| x.code == ProblemCode::OnlyCopy)
        };
        for extra in [&[][..], &["--through", "close"], &["--only", "format"]] {
            let Some(p) = asks(extra) else {
                panic!("{more:?} {extra:?}: erased unasked")
            };
            let line = if more.is_empty() {
                ""
            } else {
                " (fstab's line for /golden, noauto)"
            };
            assert_eq!(
                p.text,
                format!(
                    "vdc: its btrfs \"seedy\", the seed device that btrfs {SPROUT} is built on, is on /dev/vdc right now, as the dump found it{line}: the backup has the files as btrfs {SPROUT} shows them, not what that one has changed or deleted since, which is on the seed alone, and the restore would erase it; copy off what you need of it before restoring onto /dev/vdc, or give --accept-empty vdc to restore with the seed erased"
                )
            );
            let f = |k: &str| p.str_field(k);
            let at = if more.is_empty() { "" } else { "/golden" };
            assert_eq!(
                [f("dev"), f("target"), f("type"), f("mount"), f("seed_of")],
                ["vdc", "vdc", "btrfs", at, SPROUT].map(Some)
            );
        }
        for extra in [&["--accept-empty", "vdc"][..], &["--only", "mount"]] {
            assert!(asks(extra).is_none(), "{more:?} {extra:?}");
        }
        // As --reformat makes ext4 of the other, and the seed's stays empty.
        assert!(asks(&["--reformat", "/srv=ext4"]).is_some(), "{more:?}");
        // Another disk; a btrfs an earlier restore made there, still empty.
        let again = if more.is_empty() { SPROUT } else { SEED };
        for now in [vec![0; 1 << 20], device(again, 1, 1, MIB, false)] {
            disk(&t, "vdc", DISK, &now);
            assert!(asks(&[]).is_none(), "{more:?}");
        }
    }
}

/// Mounted nowhere, neither has its files in a backup: both are asked for,
/// each by its own device.
#[test]
fn an_unmounted_btrfs_on_a_seed_on_the_sources_own_disks() {
    let t = sprouted(60 * MIB);
    let mut v = run(&t, true, runner());
    // As a dump has it whose source hadn't mounted it.
    entry_mut(&mut v, SPROUT).put("mounted", false);
    for list in ["mounts", "backup_sources"] {
        let Some(Value::Arr(a)) = v.at_mut(&["storage", list]) else {
            panic!("no {list}")
        };
        a.retain(|x| s(x, &["device"]) != "vdd");
    }
    crate::load::layout::for_each_device_mut(&mut v, |d| {
        if s(d, &["name"]) == "vdd" {
            d.put("mounted_at", Vec::<Value>::new());
        }
    });
    let p = in_place(&v, &t, &ERASE);
    assert_eq!(devs_of(&p, ProblemCode::OnlyCopy), ["vdd", "vdc"]);
    for x in p
        .problems
        .iter()
        .filter(|x| x.code == ProblemCode::OnlyCopy)
    {
        assert!(
            x.text.contains("no backup of files has what is on it") && x.field("seed_of").is_none(),
            "{x:?}"
        );
    }
    for (one, left) in [("vdc", "vdd"), ("vdd", "vdc")] {
        let p = in_place(&v, &t, &[&ERASE[..], &["--accept-empty", one]].concat());
        assert_eq!(devs_of(&p, ProblemCode::OnlyCopy), [left]);
    }
}

/// The stages that make no table or filesystem take the source's own disks
/// as they are, the seed too, and mount the btrfs built on it by its own
/// device: the seed's would mount the seed.
#[test]
fn later_stages_on_the_sources_own_disks() {
    for spec in [
        format!("UUID={SPROUT}"),
        format!("UUID={SEED}"),
        "/dev/vdc".into(),
    ] {
        let t = sprouted(60 * MIB);
        let was = std::fs::read_to_string(t.root().join("etc/fstab")).unwrap();
        t.file("/etc/fstab", was.replace("LABEL=seedy", &spec));
        let v = run(&t, true, runner());
        for stage in ["mount", "open", "restore", "boot", "close"] {
            let p = in_place(&v, &t, &["--only", stage]);
            assert_eq!(
                devs_of(&p, ProblemCode::NotBlank),
                Vec::<&str>::new(),
                "{spec} {stage}: {:?}",
                p.problems
            );
            assert_eq!(
                at_srv(&p.built),
                ["mount -t btrfs -o defaults /dev/vdd /mnt/bko-target/srv\n"],
                "{spec}"
            );
        }
        // Not another btrfs there.
        disk(&t, "vdc", DISK, &device(OTHER, 1, 1, 40 * MIB, true));
        let p = in_place(&v, &t, &["--only", "mount"]);
        assert_eq!(devs_of(&p, ProblemCode::NotBlank), ["vdc"], "{spec}");
    }
}

/// Linux swaps on a file that is on one device only, and the restore may put
/// one of the merged btrfs on two: the note says so, and what to do.
#[test]
fn a_swap_file_on_a_btrfs_on_a_seed() {
    let line = "/srv/swap/file none swap sw 0 0\n";
    let with = |fstab: &str, on: bool| {
        let t = sprouted(60 * MIB);
        let more = |f: &str, l: &str| {
            let was = std::fs::read_to_string(t.root().join(&f[1..])).unwrap();
            t.file(f, was + l);
        };
        more("/etc/fstab", fstab);
        if on {
            more("/proc/swaps", "/srv/swap/file file 1048572 0 -3\n");
        }
        let b = plan(&run(&t, true, runner()), &[]);
        one(&b.notes, SPROUT).to_string()
    };
    let none = with("", false);
    assert!(!none.contains("swap"), "{none}");
    // (On another filesystem.)
    assert_eq!(with("/swapfile none swap sw 0 0\n", false), none);
    for (fstab, on) in [(line, false), ("", true), (line, true)] {
        assert_eq!(
            with(fstab, on),
            none.clone()
                + "; the swap file /srv/swap/file may come back on more than one of these devices, and Linux takes one that is on one device only: where swapon refuses it on the restored system, take vdc out of the btrfs (btrfs device remove), if the rest has room for its files, or put the swap on another filesystem"
        );
    }
}
