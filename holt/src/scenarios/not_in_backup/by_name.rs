// ---- what only udev has a name for, on an ordinary system ----
//
// The user, 2026-12-28: BitLocker, ReiserFS and the like, which no probe here
// knows and nothing had in use, are refused in a restore in place there too,
// until --accept-empty (load/apart.rs `by_name`).  Before, a note alone that
// something came back empty, without a word of what.

use super::in_place::warned;
use super::*;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
use crate::probe::{luks, md};

const DISKS: [(&str, &str); 2] = [("sda", "vdc"), ("sdk", "vdd")];
const ID: &str = "5d1e0000-0000-4000-8000-00000000abcd";
const SINCE: &str = "(or one that a restore has made there since: it doesn't show which)";
const NOWHERE: &str =
    "it was mounted nowhere when the dump was made, so no backup of files has what is on it";
const BASIC: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";

/// The start of a `BitLocker` volume, and of a `ReiserFS`.
fn bitlocker() -> Vec<u8> {
    let mut b = vec![0u8; 512];
    b[..11].copy_from_slice(b"\xeb\x58\x90-FVE-FS-");
    b[510..].copy_from_slice(&[0x55, 0xaa]);
    b
}

fn reiserfs() -> Vec<u8> {
    let mut b = vec![0u8; 0x1003d];
    b[0x10034..].copy_from_slice(b"ReIsEr2Fs");
    b
}

/// udev's record that the device of number NR holds TY.
fn udev(t: &Tree, nr: &str, ty: &str) {
    t.file(
        &format!("/run/udev/data/b{nr}"),
        format!("E:ID_FS_TYPE={ty}\n"),
    );
}

/// A LUKS container made by one luksFormat, told by its SALT.
fn container(salt: u8) -> Vec<u8> {
    let mut l = luks::sample::luks2(ID, "");
    l[104..168].fill(salt);
    luks::sample::seal(&mut l);
    l
}

fn member(made: u64) -> Vec<u8> {
    let mut m = md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0);
    m[4096 + 64..][..8].copy_from_slice(&made.to_le_bytes());
    m
}

/// ON, at the start of a device of 60 MiB.
fn sized(on: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; 60 * MIB];
    put(&mut b, 0, on);
    b
}

/// What it is on: on disk sdk, beside a system on sda.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum On {
    Part,
    Lv,
    Luks,
    LuksOnLv,
    Md,
    MdPart,
}
use On::{Luks, LuksOnLv, Lv, Md, MdPart, Part};

impl On {
    /// Disk sdk of T, with FS like that, and TY what udev calls it (empty: it
    /// has no name for it).  Its device's number and node.
    fn put(self, t: &Tree, fs: &[u8], ty: &str) -> (&'static str, &'static str) {
        let (nr, node) = match self {
            Part => {
                data_disk(t, "sdk", (8, 160), &mbr_disk(fs));
                ("8:161", "sdk1")
            }
            Lv => {
                lvm_disk(t, &[("old", 16, fs.to_vec())]);
                ("251:21", "mapper/nas-old")
            }
            Luks | LuksOnLv => {
                let on = if self == Luks { "sdk1" } else { "dm-21" };
                let luks = container(7);
                if self == Luks {
                    data_disk(t, "sdk", (8, 160), &mbr_disk(&luks));
                } else {
                    lvm_disk(t, &[("old", 16, luks)]);
                }
                let uuid = format!("CRYPT-LUKS2-{}-mine", ID.replace('-', ""));
                mapped(t, 42, ["mine", &uuid, on], &sized(fs));
                ("251:42", "mapper/mine")
            }
            Md | MdPart => {
                data_disk(t, "sdk", (8, 160), &mbr_disk(&member(1_762_300_000)));
                if self == Md {
                    array(t, "1.2", &["sdk1"], &sized(fs));
                    ("9:0", "md0")
                } else {
                    let mut img = mbr_disk(fs);
                    img.resize(72 * MIB, 0);
                    array(t, "1.2", &["sdk1"], &img);
                    t.partition("md0", "md0p1", "259:0", 1, START, SECTORS, &img);
                    ("259:0", "md0p1")
                }
            }
        };
        if !ty.is_empty() {
            udev(t, nr, ty);
        }
        (nr, node)
    }
}

/// The dump of a system beside whose disk ON has FS, called TY.
fn dumped(on: On, fs: &[u8], ty: &str) -> (Tree, Value) {
    let t = machine("not-in-backup-by-name", "", "");
    on.put(&t, fs, ty);
    let v = run(&t, true, FakeRunner::default());
    (t, v)
}

/// The notes of V's plan that say that something of DEV comes back empty.
fn empties(v: &Value, dev: &str) -> Vec<String> {
    let mut n = planned(v).notes;
    n.retain(|n| n.starts_with(&format!("{dev}: ")) || n.starts_with(&format!("{dev} (")));
    n
}

/// A place, its device's name and each that `--accept-empty` takes, what becomes of it
/// (by the dump, by the plan's problem, once accepted), and what is known of it (empty: it
/// is the dump's).
type Case = (
    On,
    &'static str,
    &'static [&'static str],
    [&'static str; 3],
    &'static str,
);

fn places() -> [Case; 4] {
    const LEFT: [&str; 3] = [
        "a restore leaves its partition empty",
        "erase it and leave its partition EMPTY",
        "with its partition left empty",
    ];
    const SOME: [&str; 3] = [
        "a restore puts nothing of it back",
        "erase it, or some of it, and put nothing of it back",
        "without it",
    ];
    const LOCKED: [&str; 3] = [
        "a restore leaves its LUKS container empty",
        "erase it and leave its LUKS container EMPTY",
        "with its LUKS container left empty",
    ];
    [
        (Part, "sdk1", &["sdk1"], LEFT, ""),
        (Luks, "dm-42", &["dm-42", "mine"], LOCKED, ""),
        (LuksOnLv, "dm-42", &["dm-42", "mine"], LOCKED, " may"),
        (Md, "md0", &["md0"], SOME, ""),
    ]
}

/// An NTFS or exFAT that nothing had mounted (the user, 2026-12-28), wherever it can be:
/// refused in place, with no word of mounting it or making it anew, as load doesn't make
/// one.  Not on a blank disk, nor after an earlier restore, which left the place empty.
#[test]
fn an_idle_ntfs_or_exfat_is_refused_in_place_on_any_system() {
    for (on, name, names, [left, then, accepted], unsure) in places() {
        for (ty, mut fs) in [("ntfs", ntfs()), ("exfat", exfat())] {
            // (As small as each place is.)
            if ty == "ntfs" {
                fs[0x28..0x30].copy_from_slice(&81_919u64.to_le_bytes());
            } else {
                fs[72..80].copy_from_slice(&81_920u64.to_le_bytes());
            }
            let what = format!("{on:?} {ty}");
            let (t, v) = dumped(on, &fs, ty);
            let called = if name == "dm-42" {
                "dm-42 (mine)"
            } else {
                name
            };
            assert_eq!(
                warned(&v, called),
                [format!(
                    "{called} holds {ty} that nothing had mounted: no backup of files has what is on it, and {left}; if it holds data, back it up another way"
                )],
                "{what}"
            );
            let (it, args) = (itself(&t, &DISKS), in_place(&DISKS));
            let p = only_copies(&v, &it, &args, &[]);
            assert_eq!(p.len(), 1, "{what}: {p:?}");
            let copy = if unsure.is_empty() { "is" } else { "may be" };
            let says = format!(
                "but {NOWHERE}: this {copy} its only copy, and the restore would {then}; back it up another way (or copy off what it holds), then give --accept-empty {name} to restore onto /dev/vdd {accepted}"
            );
            assert!(p[0].text.ends_with(&says), "{what}: {}", p[0].text);
            assert!(p[0].text.contains(&format!("its {ty} is on ")), "{what}");
            let field = |k: &str| p[0].str_field(k).unwrap_or("none");
            assert_eq!(["dev", "type", "target"].map(field), [name, ty, "vdd"]);
            assert_eq!(why_and_way(&p[0]), ("unmounted", None), "{what}");
            assert_eq!(p[0].field("left_empty"), Some(&Value::Bool(true)));
            assert_eq!(p[0].field("unrecognised"), None);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            assert_eq!(load(&v, &it, &args).0, EXIT_PLAN_PROBLEMS, "{what}");
            let blank = rescue(&["vdc", "vdd"]);
            let on_blank = load(&v, &blank, &args);
            assert_eq!(on_blank.0, EXIT_OK, "{what}: {}", on_blank.1);
            // (By `mine` only where it is on LVM, as any filesystem.)
            for n in names.iter().filter(|n| on != Luks || **n == name) {
                let accept = [&args[..], &["--accept-empty", n]].concat();
                for t in [&it, &blank] {
                    let (code, text) = load(&v, t, &accept);
                    assert_eq!(code, EXIT_OK, "{what} {n}: {text}");
                }
            }
            // An older dump goes by its mounts.
            let mut old = v.clone();
            if let Some(Value::Obj(kv)) = old.at_mut(&["storage"]) {
                kv.retain(|(k, _)| k != "backup_sources");
            }
            let owned = in_place(&DISKS);
            assert_eq!(only_copies(&old, &it, &owned, &[]).len(), 1, "{what}");
            // (Which LVM it is can't be told, so that one is asked about again.)
            if on != LuksOnLv {
                let after = match on {
                    Part => vec![0u8; 64 * MIB],
                    Luks => container(8),
                    _ => member(1_800_000_000),
                };
                std::fs::write(it.p("/dev/vdd1"), after).unwrap();
                assert_eq!(only_copies(&v, &it, &owned, &[]).len(), 0, "{what}");
            }
        }
    }
}

/// One on an LV is in the backup byte for byte; on a partition of an md array the array
/// is refused; under a partition type of an ESP it is no ESP; and what was mounted is as
/// it was: not refused, and a note says that its place comes back empty.
#[test]
fn an_ntfs_on_an_lv_or_an_arrays_partition_or_mounted() {
    let args = in_place(&DISKS);
    let of = |t: &Tree| {
        let v = run(t, true, FakeRunner::default());
        let p = only_copies(&v, &itself(t, &DISKS), &args, &[]);
        (v, p)
    };
    let new = || machine("not-in-backup-ntfs", "", "");
    let t = new();
    Lv.put(&t, &ntfs(), "ntfs");
    let (v, p) = of(&t);
    assert_eq!((p.len(), warned(&v, "nas/old").len()), (0, 0), "{p:?}");

    let t = new();
    MdPart.put(&t, &ntfs(), "ntfs");
    let (v, p) = of(&t);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(p[0].text.contains("md0p1 (ntfs)"), "{}", p[0].text);
    assert_eq!(
        warned(&v, "md0p1"),
        [
            "md0p1 holds ntfs that nothing had mounted: no backup of files has what is on it, and a restore puts nothing of it back; if it holds data, back it up another way"
        ]
    );

    let t = new();
    let mut esp = mbr_disk(&ntfs());
    esp[446 + 4] = 0xef;
    data_disk(&t, "sdk", (8, 160), &esp);
    assert_eq!(of(&t).1.len(), 1);

    // (ntfs-3g's mount has no device number of the disk's.)
    for mount in ["8:161 / /srv rw - ntfs3", "0:90 / /srv rw - fuseblk"] {
        let t = new();
        Part.put(&t, &ntfs(), "ntfs");
        mounted(&t, &format!("990 1 {mount} /dev/sdk1 rw"));
        let (v, p) = of(&t);
        assert_eq!((p.len(), warned(&v, "sdk1").len()), (0, 0), "{p:?}");
        let notes = planned(&v).notes;
        let says = "sdk1: ntfs isn't restored by BackOtter; the partition is left empty";
        assert!(notes.iter().any(|n| n.starts_with(says)), "{notes:?}");
    }
}

/// A mount of FUSE that names no device hides none on Linux, where an NTFS's names its own.
#[test]
fn a_plain_fuse_mount_hides_no_idle_ntfs_on_linux() {
    for at in ["/mnt/x", "/run/user/1000/doc"] {
        let t = machine("not-in-backup-fuse", "", "");
        Part.put(&t, &ntfs(), "ntfs");
        mounted(&t, &format!("990 1 0:90 / {at} rw - fuse /dev/fuse rw"));
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(warned(&v, "sdk1").len(), 1, "{at}");
        let (it, args) = (itself(&t, &DISKS), in_place(&DISKS));
        assert_eq!(only_copies(&v, &it, &args, &[]).len(), 1, "{at}");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        assert_eq!(load(&v, &it, &args).0, EXIT_PLAN_PROBLEMS, "{at}");
    }
}

/// The other systems' dumps say too what was mounted; but not of which device a mount by
/// `FreeBSD`'s or OpenBSD's FUSE (ntfs-3g) is, so on OpenBSD it isn't known then.  (What a target
/// there has: other/load.rs `an_idle_ntfs_is_looked_for_off_linux`.)
#[test]
fn an_idle_ntfs_off_linux_is_one_too() {
    for name in ["freebsd15", "netbsd11", "openbsd8"] {
        let mut v = super::super::corpus_dump(name);
        let part = v.at_mut(&["storage", "disks", "0", "partitions", "0"]);
        let part = part.unwrap();
        let ntfs = r#"{"type": "ntfs", "uuid": "0123456789ABCDEF"}"#;
        part.put("content", crate::json::parse(ntfs).unwrap());
        // (Not where the disklabel has the system's own.)
        part.put("start_lba", 34u64);
        if let Some(n) = part.get_u64("sectors").filter(|_| part.get("end_lba").is_some()) {
            part.put("end_lba", 33 + n);
        }
        let dev = part.get_str("name").unwrap().to_string();
        // (A `FreeBSD` dump's are other/geom.rs `lost`'s, for `only_copy` too.)
        let lost = |v: &Value| {
            planned(v).unbacked.iter().any(|x| x.dev == dev)
                || crate::other::geom::lost(v).iter().any(|(x, ..)| x.dev == dev)
        };
        assert!(lost(&v), "{name} {dev}");
        for source in ["/dev/fuse", "fusefs"] {
            let mut v = v.clone();
            let fuse = format!(r#"{{"target": "/mnt/win", "source": "{source}"}}"#);
            let mounts = v.at_mut(&["storage", "mounts"]);
            let mounts = mounts.and_then(Value::as_array_mut).unwrap();
            mounts.push(crate::json::parse(&fuse).unwrap());
            // (`FreeBSD`'s rule asks all the same: the user, 2026-12-29.)
            assert_eq!(lost(&v), name == "freebsd15", "{name} {dev} {source}");
        }
    }
    // On `FreeBSD`, whose partitions have nodes: as on Linux.
    use crate::load::{commands, target, unbacked};
    let (t, v) = dumped(Part, &ntfs(), "ntfs");
    let restored = itself(&t, &DISKS);
    std::fs::write(restored.p("/dev/vdd1"), vec![0u8; 64 * MIB]).unwrap();
    let blank = rescue(&["vdc", "vdd"]);
    for (t, n) in [(itself(&t, &DISKS), 1), (restored, 0), (blank, 0)] {
        let args = [&["l.json".to_string()][..], &in_place(&DISKS)].concat();
        let Ok(Parsed::Run(o)) = parse_args(&args) else {
            unreachable!()
        };
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = Layout::from_json(v.clone()).unwrap();
        let p = target::prepare(&l, &o, &sys);
        let b = commands::build(&p.layout, &o, &p.mapping);
        let fam = Some(crate::other::Family::FreeBsd);
        let p = unbacked::only_copy_problems(fam, &p.layout, &o, &sys, &p.system, &p.mapping, &b);
        assert_eq!(p.len(), n, "{p:?}");
    }
}

/// Each kind of device: what the dump says, what the plan of a restore in place
/// refuses, by which names it goes on, and what isn't refused: another disk, a
/// blank one, what an earlier restore left, and a dump that has no name for it.
#[test]
fn what_only_udev_names_is_refused_in_place_on_any_system() {
    for (on, name, names, [left, then, accepted], unsure) in places() {
        for (ty, fs) in [("BitLocker", bitlocker()), ("reiserfs", reiserfs())] {
            // (On a volume its boot sector reads as a broken MBR, which load
            // refuses anywhere.)
            if ty == "BitLocker" && on != Part {
                continue;
            }
            let what = format!("{on:?} {ty}");
            let (t, v) = dumped(on, &fs, ty);
            let called = if name == "dm-42" {
                "dm-42 (mine)"
            } else {
                name
            };
            assert_eq!(
                warned(&v, called),
                [format!(
                    "{called} holds {ty}, which bko-holt doesn't recognise and nothing had mounted: no backup of files has what is on it, and {left}; if it holds data, back it up another way"
                )],
                "{what}"
            );
            let (it, args) = (itself(&t, &DISKS), in_place(&DISKS));
            let p = only_copies(&v, &it, &args, &[]);
            assert_eq!(p.len(), 1, "{what}: {p:?}");
            let copy = if unsure.is_empty() { "is" } else { "may be" };
            let is = match on {
                Md => format!(
                    "its {ty} is on md0, over the md array member sdk1 (UUID {}), which is on /dev/vdd1 right now, as the dump found it",
                    p[0].text
                        .split("(UUID ")
                        .nth(1)
                        .unwrap()
                        .split(')')
                        .next()
                        .unwrap()
                ),
                Luks => format!(
                    "its {ty} is on dm-42, over the LUKS container sdk1 (UUID {ID}), which is on /dev/vdd1 right now, as the dump found it"
                ),
                _ => {
                    let since = if on == LuksOnLv {
                        format!(", on LVM {SINCE}")
                    } else {
                        String::new()
                    };
                    format!(
                        "something that bko-holt doesn't recognise ({ty}, by the dump) is on /dev/vdd1 right now{since}"
                    )
                }
            };
            assert_eq!(
                p[0].text,
                format!(
                    "{name}: {is}, but {NOWHERE}: this {copy} its only copy, and the restore would {then}; back it up another way (or copy off what it holds), then give --accept-empty {name} to restore onto /dev/vdd {accepted}"
                )
            );
            let field = |k: &str| p[0].str_field(k).unwrap_or("none");
            assert_eq!(["dev", "type", "target"].map(field), [name, ty, "vdd"]);
            assert_eq!(why_and_way(&p[0]), ("unmounted", None), "{what}");
            assert_eq!(p[0].field("unrecognised"), Some(&Value::Bool(true)));
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            assert_eq!(load(&v, &it, &args).0, EXIT_PLAN_PROBLEMS, "{what}");
            for n in names {
                let (code, text) = load(&v, &it, &[&args[..], &["--accept-empty", n]].concat());
                assert_eq!(code, EXIT_OK, "{what} {n}: {text}");
            }

            // The note is the same wherever it goes, and says it once.
            let notes = empties(&v, called);
            assert_eq!(notes.len(), 1, "{what}: {notes:?}");
            let start = format!("{called}: WARNING: it held {ty}, and comes back ");
            assert!(notes[0].starts_with(&start), "{what}: {notes:?}");
            assert!(
                notes[0].contains("back it up another way before"),
                "{notes:?}"
            );

            // Another disk, and what an earlier restore leaves there.
            let map = ["--map", "sda=vdc", "--map", "sdk=vdd"];
            let blank = rescue(&["vdc", "vdd"]);
            for more in [&[][..], &["--accept-empty", name]] {
                let (code, text) = load(&v, &blank, &[&map[..], more].concat());
                assert_eq!(code, EXIT_OK, "{what}: {text}");
            }
            let owned = in_place(&DISKS);
            if on != LuksOnLv {
                let after = match on {
                    Part => vec![0u8; 64 * MIB],
                    Luks => container(8),
                    _ => member(1_800_000_000),
                };
                std::fs::write(it.p("/dev/vdd1"), after).unwrap();
                assert_eq!(only_copies(&v, &it, &owned, &[]).len(), 0, "{what}");
            }

            // An older dump has no name for it: nothing changes for that.
            let (t, old) = dumped(on, &fs, "");
            assert!(!old.compact().contains("unrecognised"), "{what}");
            let it = itself(&t, &DISKS);
            assert_eq!(only_copies(&old, &it, &owned, &[]).len(), 0, "{what}");
            let notes = empties(&old, name);
            // (Of what is in LUKS it had no note.)
            let said = |n: &String| n.contains("nothing bko-holt recognises");
            assert_eq!(notes.len(), usize::from(name != "dm-42"), "{what}");
            assert!(notes.iter().all(said), "{what}: {notes:?}");
        }
    }
}

/// On a partition of an md array, by the array, as any other filesystem there.
#[test]
fn what_only_udev_names_on_an_md_partition_is_refused_by_its_array() {
    let (t, v) = dumped(MdPart, &reiserfs(), "reiserfs");
    assert_eq!(
        warned(&v, "md0p1"),
        [
            "md0p1 holds reiserfs, which bko-holt doesn't recognise and nothing had mounted: no backup of files has what is on it, and a restore puts nothing of it back; if it holds data, back it up another way"
        ]
    );
    let (it, args) = (itself(&t, &DISKS), in_place(&DISKS));
    let p = only_copies(&v, &it, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].str_field("dev"), Some("md0"));
    assert!(p[0].text.contains("md0p1 (reiserfs)"), "{}", p[0].text);
    assert_eq!(
        only_copies(&v, &it, &args, &["--accept-empty", "md0"]).len(),
        0
    );
}

/// Mounted, in the swap list, or with something open on it, it isn't lost, or
/// load refuses it for that on any disk.  Nor is a blank one, whose record in
/// udev is an old one.
#[test]
fn what_is_in_use_or_blank_is_not_said_to_be_lost() {
    for on in [Part, Luks, Md] {
        let t = machine("not-in-backup-by-name-up", "", "");
        let (nr, node) = on.put(&t, &reiserfs(), "reiserfs");
        mounted(
            &t,
            &format!("990 1 {nr} / /srv rw - reiserfs /dev/{node} rw"),
        );
        let v = run(&t, true, FakeRunner::default());
        let (it, args) = (itself(&t, &DISKS), in_place(&DISKS));
        assert_eq!(only_copies(&v, &it, &args, &[]).len(), 0, "{on:?}");
        let p = problems(&v, &it, &args, &[]);
        let codes: Vec<_> = p.iter().map(|p| p.code).collect();
        assert_eq!(codes, [ProblemCode::FsUnrecognised], "{on:?}: {p:?}");

        let (t, v) = dumped(on, &[], "reiserfs");
        assert!(!v.compact().contains("unrecognised"), "{on:?}");
        let it = itself(&t, &DISKS);
        assert_eq!(only_copies(&v, &it, &args, &[]).len(), 0, "{on:?}");
    }
    // An LV with nothing recognised on it is in the backup byte for byte.
    let (t, v) = dumped(Lv, &reiserfs(), "reiserfs");
    assert_eq!(warned(&v, "nas/old"), Vec::<String>::new());
    let raw = v.arr_at(&["storage", "backup_sources"]).iter();
    let raw = raw.filter(|s| s.get_str("fstype") == Some("raw"));
    assert_eq!(raw.count(), 2);
    let (it, args) = (itself(&t, &DISKS), in_place(&DISKS));
    assert_eq!(only_copies(&v, &it, &args, &[]).len(), 0);
    let (t, v) = dumped(Part, &reiserfs(), "isw_raid_member");
    assert_eq!(warned(&v, "sdk1"), Vec::<String>::new());
    let it = itself(&t, &DISKS);
    assert_eq!(only_copies(&v, &it, &args, &[]).len(), 0);
    let t = machine("not-in-backup-by-name-held", "", "");
    Part.put(&t, &reiserfs(), "drbd");
    t.file("/sys/block/sdk/sdk1/holders/drbd0", "");
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(warned(&v, "sdk1"), Vec::<String>::new());
    let (it, args) = (itself(&t, &DISKS), in_place(&DISKS));
    assert_eq!(only_copies(&v, &it, &args, &[]).len(), 0);
}

/// The partitions that installers make for something else than files, with
/// what is on them: nothing has a name for it, so nothing is refused, nor said
/// by the dump.
#[test]
fn a_partition_with_no_named_type_is_not_refused() {
    // Microsoft reserved, BIOS boot, PReP, FreeBSD's boot code, ChromeOS's
    // kernel, Windows' recovery, a vendor's (Lenovo's), Linux reserved, Apple's
    // boot; and one for data.
    let types = [
        "e3c9e316-0b5c-4db8-817d-f92df00215ae",
        crate::parttable::BIOS_BOOT,
        "9e1a2d38-c612-4316-aa26-8b49521e5a8b",
        "83bd6b9d-7f41-11dc-be0b-001560b84f0f",
        "fe3a2a5d-4f32-41a7-b725-accc3285a309",
        "de94bba4-06d1-4d40-a16a-bfd50179d6ac",
        "bfbfafe7-a34f-448a-9a5b-6213eb736c22",
        "8da63339-0007-60c0-c436-083ac8230908",
        "426f6f74-0000-11aa-aa11-00306543ecac",
        BASIC,
    ];
    let t = machine("not-in-backup-by-name-quiet", "", "");
    let mut img = vec![0u8; 32 * MIB];
    let ids: Vec<String> = (0..types.len())
        .map(|i| format!("7a7a7a7a-1111-4222-8333-0000000000{i:02}"))
        .collect();
    let at = |i: usize| 2048 + 4096 * i as u64;
    let parts = types.iter().zip(&ids).enumerate();
    let parts = parts
        .map(|(i, (ty, id))| (*ty, id.as_str(), at(i), at(i) + 4095, 0, ""))
        .collect();
    let disk_guid = "7a7a7a7a-1111-4222-8333-0123456789ab";
    write_gpt(&mut img, 512, &GptSpec { disk_guid, parts });
    for i in 0..types.len() {
        put(
            &mut img,
            usize::try_from(at(i)).unwrap(),
            b"\xeb\x3csome code",
        );
    }
    t.disk("sdk", "8:160", &img, 512);
    for i in 0..types.len() {
        let n = u32::try_from(i + 1).unwrap();
        let (dev, nr) = (format!("sdk{n}"), format!("8:{}", 160 + n));
        t.partition("sdk", &dev, &nr, n, at(i), 4096, &img);
    }
    let v = run(&t, true, FakeRunner::default());
    assert!(!v.compact().contains("unrecognised"));
    assert_eq!(warned(&v, "sdk"), Vec::<String>::new());
    let (it, args) = (itself(&t, &DISKS), in_place(&DISKS));
    assert_eq!(problems(&v, &it, &args, &[]).len(), 0);
    // The same, once udev has a name for one of them.
    udev(&t, "8:170", "BitLocker");
    let v = run(&t, true, FakeRunner::default());
    let p = problems(&v, &it, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].str_field("dev"), Some("sdk10"));
}

/// A whole disk needs no target, so it is erased only as another disk's: by
/// its identity, or, where it has none, one as big that holds something
/// unknown still.
#[test]
fn a_whole_disk_that_only_udev_names_is_refused_as_another_disks_target() {
    let wwid = |t: &Tree, d: &str, id: &str| {
        t.file(&format!("/sys/block/{d}/device/wwid"), format!("{id}\n"));
    };
    let mut img = vec![0u8; 200 * MIB];
    put(&mut img, 0, &reiserfs());
    for (its, now, refused) in [
        ("", "", Some("may be")),
        ("naa.5000c500a1b2c3d4", "naa.5000c500a1b2c3d4", Some("is")),
        ("naa.5000c500a1b2c3d4", "", Some("may be")),
        ("naa.5000c500a1b2c3d4", "naa.5000c500a1b2c3d5", None),
    ] {
        let t = machine("not-in-backup-by-name-whole", "", "");
        t.disk("sdk", "8:160", &img, 512);
        udev(&t, "8:160", "reiserfs");
        if !its.is_empty() {
            wwid(&t, "sdk", its);
        }
        let v = run(&t, true, FakeRunner::default());
        let it = itself(&t, &DISKS);
        if !now.is_empty() {
            wwid(&it, "vdd", now);
        }
        // Onto its own disk alone nothing of it is erased.
        let own = in_place(&DISKS[..1]);
        assert_eq!(problems(&v, &it, &own, &[]).len(), 0, "{its} {now}");
        let args = in_place(&[("sda", "vdd")]);
        let p = only_copies(&v, &it, &args, &[]);
        let want = refused.map(|copy| {
            format!(
                "sdk: something that bko-holt doesn't recognise (reiserfs, by the dump) is on /dev/vdd right now, but {NOWHERE}: this {copy} its only copy, and the restore would erase it, for another disk of the backup; back it up another way (or copy off what it holds), then give --accept-empty sdk to restore onto /dev/vdd without it"
            )
        });
        let got: Vec<&str> = p.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(got, want.as_deref().into_iter().collect::<Vec<_>>());
        let sure = refused != Some("may be");
        assert!(p.iter().all(|p| p.field("undated").is_none() == sure));
        let accept = ["--accept-empty", "sdk"];
        assert_eq!(problems(&v, &it, &args, &accept).len(), 0, "{its} {now}");
        std::fs::write(it.p("/dev/vdd"), vec![0u8; 200 * MIB]).unwrap();
        assert_eq!(only_copies(&v, &it, &args, &[]).len(), 0, "{its} {now}");
    }
}
