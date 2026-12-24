//! A btrfs built on seed devices (load/seeds.rs), with what a real one has:
//! `mkfs.btrfs -L seedy A`, `btrfstune -S 1 A`, A mounted, `btrfs device add
//! B`, on Linux 7.2 with btrfs-progs 7.3 (2026-12-24, two loop devices).

use super::{MIB, arr, bios_btrfs, bios_btrfs_runner, corpus_dump, run, s, set_at, u};
use crate::json::Value;
use crate::load::codes::{NoteCode, ProblemCode};
use crate::load::commands::{self, Built};
use crate::load::layout::Layout;
use crate::load::plan::Planned;
use crate::load::target::Mapping;
use crate::load::{Options, Parsed, Stage, reformat};
use crate::probe::btrfs;
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

/// The seed's UUID, and that of the btrfs built on it (the sprout).
pub(super) const SEED: &str = "2b26e02d-a977-465f-a82e-3a8bd167787b";
pub(super) const SPROUT: &str = "aa85a81f-bb6b-4fdb-84eb-b84cab324975";
/// A second sprout, or one on the first.
pub(super) const OTHER: &str = "5d1f3c62-0b7a-4a1e-9f0e-6c2d9b1a7e44";

/// What each disk of these machines has, but where a test says otherwise.
const DISK: usize = 400 * MIB;

/// The start of a btrfs device of SIZE: the one numbered ID of the COUNT of
/// the btrfs FSID, which holds USED.
pub(super) fn device_of(
    size: usize,
    fsid: &str,
    id: u64,
    count: u64,
    used: usize,
    seed: bool,
) -> Vec<u8> {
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
/// /srv2, nor a property on its top level.
fn runner() -> FakeRunner {
    ["/srv", "/srv2"].iter().fold(bios_btrfs_runner(), |r, at| {
        r.with(&format!("btrfs subvolume list -a -p -u -q {at}"), "")
            .with(&format!("btrfs subvolume list -a -r {at}"), "")
            .with(
                &format!("btrfs subvolume get-default {at}"),
                "ID 5 (FS_TREE)\n",
            )
            .with(&format!("btrfs property get -t s {at}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {at}"), "")
    })
}

/// The btrfs FSID on DEVS as sysfs has it while it is mounted.
fn in_sysfs(t: &Tree, fsid: &str, devs: &[&str]) {
    let fs = format!("/sys/fs/btrfs/{fsid}");
    for name in devs {
        t.dir(&format!("{fs}/devices/{name}"));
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

    in_sysfs(&t, SPROUT, &["vdc", "vdd"]);
    t
}

/// The layout V planned for disks here with names of their own, of BYTES
/// (a source disk's name, its target's size) where given, with ARGS.
fn plan_with(v: &Value, bytes: &[(&str, u64)], args: &[&str]) -> Built {
    let a: Vec<String> = args
        .iter()
        .chain(&["l.json"])
        .map(ToString::to_string)
        .collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    plan_as(v.clone(), bytes, &o)
}

fn plan(v: &Value, bytes: &[(&str, u64)]) -> Built {
    plan_with(v, bytes, &[])
}

/// `plan` with the yes for the seed device vdc.
fn yes(v: &Value, bytes: &[(&str, u64)]) -> Built {
    plan_with(v, bytes, &["--accept-empty", "vdc"])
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

/// The mounts of B's mount stage at /srv.
fn at_srv(b: &Built) -> Vec<String> {
    b.stage(Stage::Mount)
        .iter()
        .map(commands::Cmd::shell)
        .filter(|c| c.contains("mount -t btrfs") && c.contains("/srv"))
        .collect()
}

/// The reported machine: the dump says what is built on what, that a backup
/// has the files, and how to be rid of the seed.  The plan stops at it on
/// any target, with the numbers; a yes puts all the files on the added
/// drive, and the seed's comes back empty, without the label both have.
#[test]
fn a_btrfs_on_a_seed_stops_the_restore() {
    let v = run(&sprouted(60 * MIB), true, runner());
    assert_eq!(
        seeds(&v, SPROUT),
        format!(r#"[{{"uuid":"{SEED}","device":"vdc"}}]"#)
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
        [&format!("btrfs {SPROUT}, mounted at /srv, is built on the seed device vdc (btrfs {SEED}): a backup has its files, but a restore doesn't make that again, and stops before it wipes anything; to avoid that, take the seed out (btrfs device remove /dev/vdc /srv) and back up again").as_str()]
    );
    // The label both have is the mounted one's.
    let mut v = v;
    assert_eq!(s(fstab_line(&mut v, "/srv"), &["resolves_to"]), "vdd");

    let numbers = "the source's files take 60 MiB (copies not counted), and it has 400 MiB";
    let b = plan(&v, &[]);
    assert_eq!(
        b.problems,
        [format!(
            "btrfs {SPROUT} (vdd) is built on the seed device vdc (btrfs {SEED}), which a restore doesn't make again: all its files would go to vdd alone ({numbers}), vdc would come back EMPTY, without its label, and what was changed or deleted since vdc became a seed is on vdc alone, which a restore onto the source's own disk erases; on the source, take the seed out (btrfs device remove, on the mounted btrfs), then dump and back up again, or give --accept-empty vdc to restore it so"
        )]
    );
    let p = b.coded_problems().iter().next().unwrap().clone();
    assert_eq!(p.code, ProblemCode::OnlyCopy);
    assert_eq!(
        ["dev", "type", "seed_of"].map(|k| p.str_field(k)),
        ["vdc", "btrfs", SPROUT].map(Some)
    );
    // What makes no filesystem erases none.
    assert_eq!(
        plan_with(&v, &[], &["--only", "mount"]).problems,
        Vec::<String>::new()
    );

    let b = yes(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    let of = |n: u8| format!("--device-uuid d{n}000000-0000-0000-0000-000000000000");
    assert_eq!(
        mkfs(&b, SPROUT),
        [format!("-d single -m dup {} /dev/vtd", of(2))]
    );
    assert_eq!(mkfs(&b, SEED), [format!("{} /dev/vtc", of(1))]);
    let labelled = |fsid: &str| {
        let has = |c: &commands::Cmd, x: &str| c.argv.iter().any(|a| a == x);
        let all = b.stage(Stage::Format);
        let made = all.iter().find(|c| has(c, "mkfs.btrfs") && has(c, fsid));
        has(made.unwrap(), "seedy")
    };
    assert!(labelled(SPROUT) && !labelled(SEED));
    let about: Vec<&String> = b
        .notes
        .iter()
        .filter(|n| n.contains("WARNING") && n.contains("vdc"))
        .collect();
    assert_eq!(
        about,
        [&format!(
            "btrfs {SPROUT}: WARNING: it was built on the seed device vdc, which comes back EMPTY, without its label; all the files go to vdd alone: {numbers}"
        )]
    );
    assert_eq!(
        at_srv(&b),
        ["mount -t btrfs -o defaults /dev/vtd /mnt/bko-target/srv\n"]
    );
    // Too little room there is no refusal, but the numbers say so.
    let b = yes(&run(&sprouted(500 * MIB), true, runner()), &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(
        one(&b.notes, SPROUT).contains("take 500 MiB (copies not counted), and it has 400 MiB")
    );
    // Another filesystem would have the seed's files nowhere to come from.
    let r = reformat::work_out(&v, &[("/srv".into(), "ext4".into())]);
    assert_eq!(r.problems.len(), 1);
    assert!(
        r.problems
            .iter()
            .all(|p| p.text.contains("is on 2 devices"))
    );
}

/// The dump V planned on the machine T that it is of, booted from a rescue
/// stick: each disk goes to itself, with ARGS.
fn in_place(v: &Value, t: &Tree, args: &[&str]) -> Planned {
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    let _ = std::fs::remove_dir_all(t.p(&format!("/sys/fs/btrfs/{SPROUT}")));
    let mut all = vec!["l.json", "--repo", "/srv/r"];
    for d in ["vda=vda", "vdc=vdc", "vdd=vdd"] {
        all.extend(["--map", d]);
    }
    for d in ["/dev/vda", "/dev/vdc", "/dev/vdd"] {
        all.extend(["--erase", d]);
    }
    all.extend(args);
    let all: Vec<String> = all.iter().map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&all) else {
        unreachable!()
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    crate::load::plan::check(&Layout::from_json(v.clone()).unwrap(), &o, &sys)
}

/// On the source's own disks nothing is erased unasked: one question for the
/// seed of a mounted btrfs, and where neither was mounted, so that no backup
/// has the files of either, one for each device.
#[test]
fn a_seed_on_the_sources_own_disk_is_not_erased_unasked() {
    let asked = |v: &Value, t: &Tree, args: &[&str]| -> Vec<String> {
        let p = in_place(v, t, args).problems;
        let of = p.iter().filter(|p| p.code == ProblemCode::OnlyCopy);
        of.map(|p| {
            let seed = p.str_field("seed_of").map_or("", |_| " of a sprout");
            p.str_field("dev").unwrap().to_string() + seed
        })
        .collect()
    };
    let t = sprouted(60 * MIB);
    let v = run(&t, true, runner());
    assert_eq!(asked(&v, &t, &[]), ["vdc of a sprout"]);
    assert_eq!(
        asked(&v, &t, &["--accept-empty", "vdc"]),
        Vec::<String>::new()
    );

    let t = machine("", "LABEL=seedy /srv btrfs noauto 0 0\n");
    disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, true));
    disk(&t, "vdd", DISK, &device(SPROUT, 2, 2, 60 * MIB, false));
    let v = run(&t, true, runner());
    assert_eq!(asked(&v, &t, &[]), ["vdc", "vdd"]);
    assert_eq!(asked(&v, &t, &["--accept-empty", "vdd"]), ["vdc"]);
}

/// Another mount hid the btrfs that is built on a seed: a backup has none of
/// its files, so neither the dump nor the plan says that it has them, or that
/// they go to the added drive.  Each of the two devices is asked about once,
/// and the hidden one keeps its own note beside the seed's.
#[test]
fn a_hidden_btrfs_on_a_seed_is_in_no_backup() {
    let t = sprouted(60 * MIB);
    let was = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        was + "90 44 0:90 / /srv rw,relatime shared:90 - tmpfs tmpfs rw,size=1024k\n",
    );
    let v = run(&t, true, runner());
    let w = warnings(&v);
    let line: Vec<&&str> = w.iter().filter(|w| w.contains("seed device")).collect();
    assert_eq!(
        line,
        [&format!("btrfs {SPROUT}, mounted at /srv, is built on the seed device vdc (btrfs {SEED}): a restore doesn't make that again, and stops before it wipes anything; to avoid that, unmount what hides it and take the seed out (btrfs device remove /dev/vdc /srv) and back up again").as_str()]
    );
    let hides = |w: &&&str| w.starts_with("vdd holds btrfs \"seedy\" that is mounted at /srv but");
    assert_eq!(w.iter().filter(hides).count(), 1, "{w:#?}");

    let why = "it was hidden when the dump was made, mounted at /srv, with a tmpfs mounted over it, so no backup of files has what is on it";
    let asked = |args: &[&str]| -> Vec<(String, bool)> {
        let p = in_place(&v, &t, args).problems;
        let of = p.iter().filter(|p| p.code == ProblemCode::OnlyCopy);
        of.map(|p| {
            assert_eq!(p.str_field("why"), Some("hidden"), "{}", p.text);
            assert_eq!(p.str_field("way"), Some("unmount what hides it"));
            assert!(p.text.contains(why), "{}", p.text);
            assert!(!p.text.contains("all its files would go"), "{}", p.text);
            let dev = p.str_field("dev").unwrap().to_string();
            (dev, p.str_field("seed_of") == Some(SPROUT))
        })
        .collect()
    };
    let (seed, sprout) = (("vdc".to_string(), true), ("vdd".to_string(), false));
    assert_eq!(asked(&[]), [seed.clone(), sprout.clone()]);
    assert_eq!(asked(&["--accept-empty", "vdc"]), [sprout]);
    assert_eq!(asked(&["--accept-empty", "vdd"]), [seed]);

    let b = yes(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    let of = |dev: &str| -> Vec<(Option<&str>, &str)> {
        let its = b.note_codes.iter();
        let its = its.filter(|n| n.str_field("device") == Some(dev));
        its.map(|n| (n.str_field("what"), n.text.as_str()))
            .collect()
    };
    assert_eq!(
        of("vdc"),
        [(
            Some("btrfs_seed"),
            format!("btrfs {SPROUT}: WARNING: it was built on the seed device vdc, which comes back EMPTY, without its label; this one is made on vdd alone; its files: {why}: the source's files take 60 MiB (copies not counted), and it has 400 MiB").as_str()
        )]
    );
    let its: Vec<_> = of("vdd").iter().map(|n| n.0).collect();
    assert_eq!(its, [Some("covered")]);
}

/// A btrfs that is a seed itself, with nothing built on it, and that another
/// mount hid: that it is made as an ordinary btrfs doesn't stand for what is
/// said, and refused, of one that no backup has.
#[test]
fn a_hidden_seed_is_asked_about_as_any_filesystem() {
    let t = machine(
        &(mount("vdc", "/srv")
            + "90 44 0:90 / /srv rw,relatime shared:90 - tmpfs tmpfs rw,size=1024k\n"),
        "LABEL=seedy /srv btrfs defaults 0 0\n",
    );
    disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, true));
    disk(&t, "vdd", DISK, &[]);
    in_sysfs(&t, SEED, &["vdc"]);
    let v = run(&t, true, runner());
    let b = plan(&v, &[]);
    let of = b.note_codes.iter();
    let of = of.filter(|n| n.str_field("device") == Some("vdc"));
    let of: Vec<_> = of.map(|n| n.str_field("what").unwrap()).collect();
    assert_eq!(of, ["btrfs_seed", "covered"], "{:#?}", b.notes);
    let p = in_place(&v, &t, &[]).problems;
    let p: Vec<_> = p
        .iter()
        .filter(|p| p.code == ProblemCode::OnlyCopy)
        .collect();
    assert_eq!(p.len(), 1, "{p:#?}");
    assert_eq!(p[0].str_field("dev"), Some("vdc"));
    assert_eq!(p[0].str_field("why"), Some("hidden"));
}

/// The files of a btrfs on a seed go back onto it, at the place where it was
/// mounted: the last look at the plan has nothing to say of either device.
/// Without fstab's line they go to another place, which is said.
#[test]
fn the_files_of_a_btrfs_on_a_seed_are_not_said_to_be_astray() {
    let v = run(&sprouted(60 * MIB), true, runner());
    let b = yes(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    let of = b.note_codes.iter();
    let of: Vec<_> = of
        .filter(|n| n.code == NoteCode::NotRestored)
        .map(|n| (n.str_field("device"), n.str_field("what")))
        .collect();
    assert_eq!(of, [(Some("vdc"), Some("btrfs_seed"))], "{:#?}", b.notes);
    // Without fstab's line it isn't mounted, and its files go to /'s own.
    let t = sprouted(60 * MIB);
    let was = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    t.file("/etc/fstab", was.replace("LABEL=seedy", "#"));
    let b = yes(&run(&t, true, runner()), &[]);
    assert_eq!(at_srv(&b).len(), 1, "{:#?}", b.notes);
}

/// Where something of the source needs the seed with its files, it can't
/// come back empty: no yes.
#[test]
fn a_seed_that_something_names_is_refused() {
    let dumped = |t: &Tree| run(t, true, runner());
    let check = |v: &Value, why: &str| {
        for b in [plan(v, &[]), yes(v, &[])] {
            let p = b.coded_problems();
            let l: Vec<_> = p
                .iter()
                .filter(|p| p.text.contains("seed device"))
                .collect();
            assert_eq!(l.len(), 1, "{:#?}", b.problems);
            assert_eq!(
                (l[0].code, l[0].str_field("what")),
                (ProblemCode::Unsupported, Some("btrfs_seed"))
            );
            assert!(
                l[0].text.contains(&format!(
                    ", and which can't come back empty: {why}; on the source, change that"
                )),
                "{why}: {}",
                l[0].text
            );
        }
    };
    for spec in [format!("UUID={SEED}"), "/dev/vdc".into()] {
        let t = sprouted(60 * MIB);
        let was = std::fs::read_to_string(t.root().join("etc/fstab")).unwrap();
        t.file(
            "/etc/fstab",
            was + &format!("{spec} /golden btrfs ro,noauto 0 0\n"),
        );
        check(&dumped(&t), "fstab's line for /golden names it");
    }
    let v = dumped(&sprouted(60 * MIB));
    for cmdline in [
        format!("ro root=UUID={}", SEED.to_uppercase()),
        "ro root=/dev/vdc rw".into(),
        "ro root=/dev/vdc".into(),
    ] {
        let mut v = v.clone();
        set_at(&mut v, &["boot", "cmdline"], cmdline.as_str().into());
        check(&v, "the boot configuration names it");
    }
    // The root's line from before the device was added: refused for the seed,
    // not as a dump that misread the disks' numbers.
    let mut root = v.clone();
    let line = fstab_line(&mut root, "/");
    line.put("spec", "/dev/vdc");
    line.put("resolves_to", "vdc");
    let Some(Value::Arr(a)) = root.at_mut(&["storage", "mounts"]) else {
        panic!("no mounts")
    };
    a.retain(|m| s(m, &["target"]) != "/");
    let srv = a.iter_mut().find(|m| s(m, &["target"]) == "/srv");
    srv.unwrap().put("target", "/");
    check(&root, "fstab's line for / names it");
    assert!(
        !plan(&root, &[])
            .coded_problems()
            .iter()
            .any(|p| p.code == ProblemCode::DumpMisread)
    );
    // Its first partition is another device.
    let mut other = v.clone();
    set_at(&mut other, &["boot", "cmdline"], "ro root=/dev/vdc1".into());
    assert_eq!(yes(&other, &[]).problems, Vec::<String>::new());
    let mut v = v;
    entry_mut(&mut v, SEED).put("mounted", true);
    check(&v, "the source had it mounted by itself");
}

/// Two btrfs on the seed vdc, mounted at /srv and /srv2, with MOUNTS more.
fn two_sprouts(mounts: &str) -> Tree {
    let t = machine(
        &(mount("vdd", "/srv") + &mount("vde", "/srv2") + mounts),
        &format!("UUID={SPROUT} /srv btrfs defaults 0 0\nUUID={OTHER} /srv2 btrfs defaults 0 0\n"),
    );
    disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, true));
    disk(&t, "vdd", DISK, &device(SPROUT, 2, 2, 60 * MIB, false));
    disk(&t, "vde", DISK, &device(OTHER, 2, 2, 70 * MIB, false));
    in_sysfs(&t, SPROUT, &["vdc", "vdd"]);
    in_sysfs(&t, OTHER, &["vdc", "vde"]);
    t
}

/// The one yes for a seed device is for all that is built on it, so there is
/// one question, which names each of them, and says of each whose files no
/// backup has that they are in none: whichever it is.
#[test]
fn one_question_for_a_seed_of_several() {
    let over = |n: u32, at: &str| {
        format!(
            "{n} {} 0:{n} / {at} rw,relatime shared:{n} - tmpfs tmpfs rw,size=1024k\n",
            40 + at.len()
        )
    };
    let numbers = |mib: u32| {
        format!("the source's files take {mib} MiB (copies not counted), and it has 400 MiB")
    };
    let gone = |at: &str| {
        format!(
            "it was hidden when the dump was made, mounted at {at}, with a tmpfs mounted over it, so no backup of files has what is on it (on the source, unmount what hides it)"
        )
    };
    let has =
        |on: &str, mib: u32| format!("all its files would go to {on} alone ({})", numbers(mib));
    for (mounts, first, second) in [
        (String::new(), has("vdd", 60), has("vde", 70)),
        (over(90, "/srv"), gone("/srv"), has("vde", 70)),
        (over(90, "/srv2"), has("vdd", 60), gone("/srv2")),
        (
            over(90, "/srv") + &over(91, "/srv2"),
            gone("/srv"),
            gone("/srv2"),
        ),
    ] {
        let v = run(&two_sprouts(&mounts), true, runner());
        let b = plan(&v, &[]);
        let coded = b.coded_problems();
        let all: Vec<_> = coded.iter().collect();
        assert_eq!(all.len(), 1, "{:#?}", b.problems);
        let p = all[0];
        let mut each = [(SPROUT, "vdd", first), (OTHER, "vde", second)];
        each.sort_by_key(|x| p.text.find(x.0));
        let [(a, a_on, a_is), (b_id, b_on, b_is)] = &each;
        assert_eq!(
            p.text,
            format!(
                "btrfs {a} ({a_on}) and btrfs {b_id} ({b_on}) are built on the seed device vdc (btrfs {SEED}), which a restore doesn't make again; {a}: {a_is}; {b_id}: {b_is}; vdc would come back EMPTY, without its label, and a restore onto the source's own disk erases what is on it, also what was changed or deleted since it became a seed; on the source, take the seed out (btrfs device remove, on each mounted btrfs), then dump and back up again, or give --accept-empty vdc to restore it so"
            )
        );
        assert_eq!(p.code, ProblemCode::OnlyCopy);
        assert_eq!(p.str_field("dev"), Some("vdc"));
        assert_eq!(p.str_field("seed_of"), Some(format!("{a} {b_id}").as_str()));
        let hidden = !mounts.is_empty();
        assert_eq!(p.str_field("why"), hidden.then_some("hidden"));
        assert_eq!(
            p.str_field("way"),
            hidden.then_some("unmount what hides it")
        );
        assert_eq!(yes(&v, &[]).problems, Vec::<String>::new());
    }
}

/// Two btrfs on one seed are one question, one on a seed of two is one for
/// each device: a yes for each device.
#[test]
fn several_btrfs_on_seeds() {
    let v = run(&two_sprouts(""), true, runner());
    assert_eq!(plan(&v, &[]).problems.len(), 1);
    let b = yes(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(mkfs(&b, SPROUT)[0].ends_with(" /dev/vtd"));
    assert!(mkfs(&b, OTHER)[0].ends_with(" /dev/vte"));
    assert_eq!(mkfs(&b, SEED).len(), 1);

    let t = machine(&mount("vde", "/srv"), "");
    disk(&t, "vdc", DISK, &device(SEED, 1, 2, 40 * MIB, true));
    disk(&t, "vdd", DISK, &device(SEED, 2, 2, 40 * MIB, true));
    disk(&t, "vde", DISK, &device(SPROUT, 3, 3, 60 * MIB, false));
    in_sysfs(&t, SPROUT, &["vdc", "vdd", "vde"]);
    let v = run(&t, true, runner());
    assert_eq!(plan(&v, &[]).problems.len(), 2);
    assert_eq!(yes(&v, &[]).problems.len(), 1);
    let both = ["--accept-empty", "vdc", "--accept-empty", "vdd"];
    let b = plan_with(&v, &[], &both);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(mkfs(&b, SPROUT).len(), 1);
}

/// Mounted nowhere, or in an older dump, nothing says that it is built on a
/// seed: it counts a device that isn't here, which the plan says.
#[test]
fn a_btrfs_on_a_seed_that_the_dump_does_not_tell() {
    let had = format!(
        "btrfs {SPROUT}: WARNING: it had 2 devices, and the dump has 1 of them (vdd): the rest was missing, or is a seed device, which an older bko-holt's dump doesn't say; it's made on what is here alone: the source's files take 60 MiB (copies not counted), and it has 400 MiB"
    );
    let t = machine("", "LABEL=seedy /srv btrfs noauto 0 0\n");
    disk(&t, "vdc", DISK, &device(SEED, 1, 1, 40 * MIB, true));
    disk(&t, "vdd", DISK, &device(SPROUT, 2, 2, 60 * MIB, false));
    let v = run(&t, true, runner());
    assert_eq!(seeds(&v, SPROUT), "");
    assert!(
        warnings(&v)
            .iter()
            .any(|w| w.contains("nothing had mounted"))
    );
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(one(&b.notes, SPROUT), had);

    let mut v = run(&sprouted(60 * MIB), true, runner());
    if let Value::Obj(kv) = entry_mut(&mut v, SPROUT) {
        kv.retain(|(k, _)| k != "seeds");
    }
    // It took the first with the label both have for fstab's: the files go
    // where they were mounted, not to the seed's disk.
    fstab_line(&mut v, "/srv").put("resolves_to", "vdc");
    let b = plan(&v, &[]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(one(&b.notes, SPROUT), had);
    assert_eq!(
        at_srv(&b),
        ["mount -t btrfs -o defaults /dev/vtd /mnt/bko-target/srv\n"]
    );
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
        in_sysfs(&t, SEED, &["vdc"]);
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

const MIRROR: &str = "bc000000-0000-4000-8000-000000000009";

/// The corpus's Fedora on a btrfs mirror, as one of COUNT devices that has
/// USED bytes in it, two of them here, with these PROFILES.
fn degraded(count: i64, used: i64, profiles: &[(&str, &[&str])]) -> Value {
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
    for (kind, p) in profiles {
        let e = entry_mut(&mut v, MIRROR);
        set_at(e, &["allocation_profiles", kind], Value::from(p.to_vec()));
    }
    v
}

/// A mirror with a dead disk, no seed: made on the disks that are here, a
/// profile that takes more of them as one device has it, and always with a
/// warning and the numbers.
#[test]
fn a_btrfs_with_a_dead_disk_is_made_on_what_it_has() {
    let made = |b: &Built| {
        let m = &mkfs(b, MIRROR)[0];
        m[..m.find(" /dev/").unwrap()].to_string()
    };
    let b = plan(
        &degraded(
            3,
            14848 << 20,
            &[("data", &["raid1c3"]), ("metadata", &["raid1c4"])],
        ),
        &[],
    );
    assert_eq!(b.problems, Vec::<String>::new());
    assert_eq!(made(&b), "-d single -m dup");
    assert_eq!(
        one(&b.notes, MIRROR),
        format!(
            "btrfs {MIRROR}: WARNING: it had 3 devices, and the dump has 2 of them (vda3, vdb3): the rest was missing, or is a seed device, which an older bko-holt's dump doesn't say; it's made on what is here alone: the source's files take 14.5 GiB (copies not counted), and it has 26.8 GiB; its data was raid1c3, which takes 3 devices, and is made single; its metadata was raid1c4, which takes 4 devices, and is made dup"
        )
    );
    // What they allow stays, whichever the source has of several.
    let b = plan(
        &degraded(
            3,
            1 << 30,
            &[
                ("data", &["raid5", "single"]),
                ("metadata", &["raid1c3", "raid1"]),
            ],
        ),
        &[],
    );
    assert_eq!(made(&b), "-d raid5 -m raid1");
    assert!(!one(&b.notes, MIRROR).contains("its data"));
    // One that has all its devices is as it was.
    let b = plan(&degraded(2, 14848 << 20, &[("data", &["raid1"])]), &[]);
    assert_eq!(made(&b), "-d raid1 -m raid1");
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains(MIRROR) && n.contains("WARNING"))
    );
}

/// `btrfs device add` takes a device mkfs.btrfs doesn't: refused before the
/// wipe.
#[test]
fn an_added_device_too_small_for_mkfs() {
    let of = |mib: usize| {
        let t = sprouted(9 * MIB);
        disk(
            &t,
            "vdd",
            mib * MIB,
            &device_of(mib * MIB, SPROUT, 2, 2, 9 * MIB, false),
        );
        run(&t, true, runner())
    };
    let v = of(108);
    assert_eq!(
        yes(&v, &[]).problems,
        [format!(
            "btrfs {SPROUT} (vdd): it's made on fewer devices than it had, and mkfs.btrfs takes none of 108 MiB, under 109 MiB: restore onto a bigger one (--fit), or take the device out on the source and back up again"
        )]
    );
    assert_eq!(
        yes(&v, &[("vdd", DISK as u64)]).problems,
        Vec::<String>::new()
    );
    assert_eq!(yes(&of(109), &[]).problems, Vec::<String>::new());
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
