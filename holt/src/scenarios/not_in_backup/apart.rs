// ---- what load makes nothing of beside an own tree (load/apart.rs) ----
//
// The fourth review of 2026-12-24: beside KDE Linux's, Tiny Hat's or Ubuntu
// Core's tree a partition that no probe knows (BitLocker, ReiserFS, HFS+), or
// a LUKS container that nothing had opened, was erased in place with exit 0,
// and the dump hadn't a word of it.

use super::in_place::{ID, warned};
use super::*;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
use crate::parttable::BIOS_BOOT;
use crate::probe::{luks, md, misc};

const BASIC: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
const HFS: &str = "48465300-0000-11aa-aa11-00306543ecac";
/// What the text says of one that is known by more than its place.
const FOUND: &str = ", as the dump found it";

/// The start of a `BitLocker` volume, of a `ReiserFS` and of an HFS+.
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

fn hfsplus() -> Vec<u8> {
    let mut b = vec![0u8; 1028];
    b[1024..].copy_from_slice(&[b'H', b'+', 0, 4]);
    b
}

/// udev's record that partition DEV of DISK holds TYPE.
fn udev_says(t: &Tree, disk: &str, dev: &str, ty: &str) {
    let nr = std::fs::read_to_string(t.p(&format!("/sys/block/{disk}/{dev}/dev"))).unwrap();
    let data = format!("/run/udev/data/b{}", nr.trim());
    t.file(&data, format!("E:ID_FS_TYPE={ty}\n"));
}

/// The entry of partition DEV in dump V.
fn entry<'v>(v: &'v Value, dev: &str) -> &'v Value {
    let mut parts = v.arr_at(&["storage", "disks"]).iter();
    parts
        .find_map(|d| {
            let mut parts = d.arr_at(&["partitions"]).iter();
            parts.find(|p| p.get_str("name") == Some(dev))
        })
        .unwrap()
}

/// The notes of `load` in plan B that are about DEV (its problems aside).
fn noted(v: &Value, on: &Tree, args: &[String], dev: &str) -> Vec<String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (_, text) = load(v, on, &args);
    let problem = |l: &str| l.contains("right now") || l.contains("load can make;");
    let of = |l: &&str| l.contains(&format!("- {dev}: ")) && !problem(l);
    let l = text.lines().filter(of);
    l.map(|l| l.trim_start_matches(['#', ' ', '-']).to_string())
        .collect()
}

/// The number of partition DEV of DISK.
fn number<'d>(dev: &'d str, disk: &str) -> &'d str {
    dev.trim_start_matches(disk).trim_start_matches('p')
}

/// The start of an ISO 9660.
fn iso9660() -> Vec<u8> {
    let mut b = vec![0u8; 0x9000];
    b[0x8000..0x8007].copy_from_slice(b"\x01CD001\x01");
    b[0x8028..0x802c].copy_from_slice(b"DISC");
    b
}

/// The plan's problems of V that name DEV.
fn about(v: &Value, on: &Tree, args: &[String], more: &[&str], dev: &str) -> Vec<Problem> {
    let mut p = problems(v, on, args, more);
    p.retain(|p| p.text.contains(dev));
    p
}

/// Whatever load makes nothing of there: the dump warns of it, load refuses to
/// erase it where it is, `--accept-empty` goes on, and on another disk load
/// says that it comes back empty.  What it refuses for its type anywhere it
/// refuses there too, until `--accept-empty` names it.
#[test]
fn a_partition_that_load_leaves_empty_beside_an_own_tree_is_refused_in_place() {
    // What it is, by udev; the partition's type and what is on it.
    type Case<'a> = (&'a str, &'a str, Vec<u8>);
    // What the dump says it holds, what a target holds and what the note says
    // that it held; why nothing had read it.
    type Said<'a> = (&'a str, &'a str, &'a str, &'a str);
    const NOWHERE: &str = "it was mounted nowhere when the dump was made";
    let erofs = || misc::sample::erofs(16, 12, "e");
    let raid = || md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0);
    let named = |n: &str| {
        (
            format!("{n} that nothing had mounted"),
            format!("something that bko-holt doesn't recognise ({n}, by the dump) is on"),
        )
    };
    let (bl, hp) = (named("BitLocker"), named("hfsplus"));
    let cases: [(Case<'_>, Said<'_>); 7] = [
        (
            ("BitLocker", BASIC, bitlocker()),
            (&bl.0, &bl.1, "BitLocker", NOWHERE),
        ),
        (
            ("hfsplus", HFS, hfsplus()),
            (&hp.0, &hp.1, "hfsplus", NOWHERE),
        ),
        (
            ("", LINUX, reiserfs()),
            (
                "something that bko-holt doesn't recognise and that nothing had mounted",
                "something that bko-holt doesn't recognise is on",
                "something that bko-holt doesn't recognise",
                NOWHERE,
            ),
        ),
        (
            ("crypto_LUKS", LINUX, luks::sample::luks2(ID, "")),
            (
                "a LUKS container that wasn't open",
                "its LUKS container is on",
                "",
                "it wasn't open when the dump was made",
            ),
        ),
        (
            ("linux_raid_member", LINUX, raid()),
            (
                "a member of an md array that wasn't running",
                "its member of an md array is on",
                "a member of an md array",
                "its array wasn't running when the dump was made",
            ),
        ),
        (
            ("ufs", LINUX, ufs::sample::image("u")),
            (
                "ufs that nothing had mounted",
                "its ufs is on",
                "ufs",
                NOWHERE,
            ),
        ),
        (
            ("erofs", LINUX, erofs()),
            (
                "erofs that nothing had mounted",
                "its erofs is on",
                "erofs",
                NOWHERE,
            ),
        ),
    ];
    for ((what, ty, fs), (holds, there, held, why)) in cases {
        let unknown = there.starts_with("something");
        for (os, disk, t) in that_take_extra() {
            let dev = extra_of(&t, disk, None, [ty, ""], &fs);
            if !what.is_empty() {
                udev_says(&t, disk, &dev, what);
            }
            let v = dump_of_os(os, &t);
            assert_eq!(dump_refused(&v), None, "{os} {what}");
            let (_, tree) = crate::load::unbacked::own_tree(&v).unwrap();
            let own = format!("the backup of {os} is its own tree, {tree}");
            assert_eq!(
                warned(&v, &dev),
                [format!(
                    "{dev} holds {holds}: no backup of files has what is on it, and a restore leaves its partition empty; if it holds data, back it up another way ({own})"
                )]
            );
            let is = entry(&v, &dev).get("unrecognised");
            let is = is.map(|u| u.get_str("type").unwrap_or_default());
            assert_eq!(is, unknown.then_some(what), "{os}");

            let n = number(&dev, disk);
            let disks = [(disk, "vdc")];
            let (on, args) = (itself(&t, &disks), in_place(&disks));
            let p = only_copies(&v, &on, &args, &[]);
            assert_eq!(p.len(), 1, "{os} {what}: {p:?}");
            let is = if unknown { "" } else { FOUND };
            assert_eq!(
                p[0].text,
                format!(
                    "{dev}: {there} /dev/vdc{n} right now{is}, but {why}, and {own}, so no backup of files has what is on it: this is its only copy, and the restore would erase it and leave its partition EMPTY; back it up another way (or copy off what it holds), then give --accept-empty {dev} to restore onto /dev/vdc with its partition left empty"
                )
            );
            assert_eq!(why_and_way(&p[0]), ("unmounted", None), "{os} {what}");
            assert_eq!(p[0].str_field("type"), Some(what), "{os}");
            // (One problem, not its type's too.)
            assert_eq!(about(&v, &on, &args, &[], &dev).len(), 1, "{os} {what}");
            let accept = ["--accept-empty", dev.as_str()];
            let given = problems(&v, &on, &args, &accept);
            assert!(!given.iter().any(|p| p.text.contains(&dev)), "{given:?}");
            let by_type: Vec<String> = if ["ufs", "erofs"].contains(&what) {
                vec![format!(
                    "{dev}: {what} isn't a filesystem bko-holt load can make; if it holds data, back it up another way, then give --accept-empty {dev} to restore with its partition left empty"
                )]
            } else {
                Vec::new()
            };
            let refused = |on: &Tree, args: &[String]| {
                let p = about(&v, on, args, &[], &dev);
                for p in &p {
                    assert_eq!(p.code, ProblemCode::Unsupported, "{os} {what}");
                    let of = (p.str_field("what"), p.str_field("dev"));
                    assert_eq!(of, (Some(what), Some(dev.as_str())), "{os}");
                }
                p.into_iter().map(|p| p.text).collect::<Vec<_>>()
            };
            if os == "KDE Linux" {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                assert_eq!(load(&v, &on, &args).0, EXIT_PLAN_PROBLEMS, "{what}");
                let (code, text) = load(&v, &on, &[&args[..], &accept].concat());
                assert_eq!(code, EXIT_OK, "{what}: {text}");
            }

            // Another disk: the note alone, but for its type's refusal.
            let blank = rescue(&["vdc"]);
            let map = ["--map".to_string(), format!("{disk}=vdc")];
            assert_eq!(refused(&blank, &map), by_type, "{os} {what}");
            let given = problems(&v, &blank, &map, &accept);
            assert!(!given.iter().any(|p| p.text.contains(&dev)), "{given:?}");
            let notes = noted(&v, &blank, &map, &dev);
            if held.is_empty() {
                assert_eq!(notes.len(), 1, "{os}: {notes:?}");
                let todo = format!("; back it up another way ({own})");
                assert!(notes[0].ends_with(&todo), "{notes:?}");
            } else {
                assert_eq!(
                    notes,
                    [format!(
                        "{dev}: WARNING: it held {held}, and comes back EMPTY: {why}, and {own}, so no backup of files has what was on it, and whatever the target holds there is erased; if it holds data, back it up another way before restoring onto that disk"
                    )]
                );
            }

            // As a restore left it, or with something else made there since.
            if os != "KDE Linux" && !what.is_empty() {
                continue;
            }
            let at = on.p(&format!("/dev/vdc{n}"));
            for now in [vec![0u8; 64 * MIB], ext4(0x77, "since")] {
                std::fs::write(&at, now).unwrap();
                assert_eq!(refused(&on, &args), by_type, "{os} {what}");
                assert_eq!(about(&v, &on, &args, &accept, &dev).len(), 0, "{os}");
            }
        }
    }
}

/// The same in LUKS there, by any name that `--accept-empty` takes; mounted or
/// not, as nothing of it is in the backup either way.
#[test]
fn what_load_cannot_make_in_luks_beside_an_own_tree_is_refused_on_any_disk() {
    for at in [None, Some("/media/mine")] {
        for (os, disk, t) in that_take_extra() {
            let dev = extra_of(&t, disk, None, [LINUX, ""], &luks::sample::luks2(ID, ""));
            let dm = format!("CRYPT-LUKS2-{}-mine", ID.replace('-', ""));
            let mut inside = vec![0u8; 48 * MIB];
            put(&mut inside, 0, &iso9660());
            mapped(&t, 40, ["mine", &dm, &dev], &inside);
            t.file(&format!("/sys/block/{disk}/{dev}/holders/dm-40"), "");
            if let Some(at) = at {
                let line = format!("980 1 251:40 / {at} rw - iso9660 /dev/mapper/mine rw");
                mounted(&t, &line);
            }
            let v = dump_of_os(os, &t);
            let (blank, disks) = (rescue(&["vdc"]), [(disk, "vdc")]);
            let map = ["--map".to_string(), format!("{disk}=vdc")];
            let p = about(&v, &blank, &map, &[], "dm-40");
            let p: Vec<_> = p.iter().map(|p| (p.code, p.text.as_str())).collect();
            assert_eq!(
                p,
                [(
                    ProblemCode::Unsupported,
                    "dm-40: iso9660 isn't a filesystem bko-holt load can make; if it holds data, back it up another way, then give --accept-empty dm-40 to restore with its LUKS container left empty"
                )],
                "{os}"
            );
            let (on, args) = (itself(&t, &disks), in_place(&disks));
            let p = about(&v, &on, &args, &[], "dm-40");
            let p: Vec<_> = p.iter().map(|p| p.code).collect();
            assert_eq!(p, [ProblemCode::OnlyCopy], "{os}");
            for name in ["dm-40", "mine", dev.as_str()] {
                let accept = ["--accept-empty", name];
                for (on, args) in [(&blank, &map[..]), (&on, &args[..])] {
                    let p = about(&v, on, args, &accept, "dm-40");
                    assert_eq!(p.len(), 0, "{os} {name}: {p:?}");
                }
            }
        }
    }
}

/// One that was mounted has its warning as left out of the tree, and load says
/// where.
#[test]
fn a_mounted_partition_of_an_unknown_type_beside_an_own_tree_is_refused_in_place() {
    for (os, disk, t) in that_take_extra() {
        let at = Some("/media/mine");
        let dev = extra_of(&t, disk, at, [LINUX, "hfsplus"], &hfsplus());
        let v = dump_of_os(os, &t);
        let said = warned(&v, &dev);
        assert!(
            said.len() == 1 && said[0].contains("/media/mine"),
            "{os}: {said:?}"
        );
        let (_, tree) = crate::load::unbacked::own_tree(&v).unwrap();
        let own = format!("the backup of {os} is its own tree, {tree}");
        let n = number(&dev, disk);
        let disks = [(disk, "vdc")];
        let (on, args) = (itself(&t, &disks), in_place(&disks));
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 1, "{os}: {p:?}");
        assert_eq!(
            p[0].text,
            format!(
                "{dev}: something that bko-holt doesn't recognise (hfsplus, by the dump) is on /dev/vdc{n} right now, but {own}, so no backup of files has what is on it, though it was mounted at /media/mine when the dump was made: this is its only copy, and the restore would erase it and leave its partition EMPTY; back it up another way (or copy off what it holds), then give --accept-empty {dev} to restore onto /dev/vdc with its partition left empty"
            )
        );
        assert_eq!(why_and_way(&p[0]), ("own_tree", None), "{os}");
        let accept = ["--accept-empty", dev.as_str()];
        let given = problems(&v, &on, &args, &accept);
        assert!(!given.iter().any(|p| p.text.contains(&dev)), "{given:?}");
        let map = ["--map".to_string(), format!("{disk}=vdc")];
        assert_eq!(
            noted(&v, &rescue(&["vdc"]), &map, &dev),
            [format!(
                "{dev}: WARNING: it held hfsplus, and comes back EMPTY: it was mounted at /media/mine when the dump was made, but {own}, so no backup of files has what was on it, and whatever the target holds there is erased; if it holds data, back it up another way before restoring onto that disk"
            )]
        );
    }
}

/// A dump from before it said what no probe knows: load looks at the target,
/// so it is refused in place all the same; onto another disk nothing tells it
/// from a blank one.
#[test]
fn an_older_dumps_unknown_partition_is_seen_on_the_target() {
    for (os, disk, t) in that_take_extra() {
        let dev = extra_of(&t, disk, None, [BASIC, ""], &bitlocker());
        let mut v = dump_of_os(os, &t);
        let all = v.compact();
        let old = all.replace(r#","unrecognised":{"type":null}"#, "");
        assert_ne!(old, all, "{os}");
        v = crate::json::parse(&old).unwrap();
        let disks = [(disk, "vdc")];
        let (on, args) = (itself(&t, &disks), in_place(&disks));
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 1, "{os}: {p:?}");
        let n = number(&dev, disk);
        let start =
            format!("{dev}: something that bko-holt doesn't recognise is on /dev/vdc{n} right now");
        assert!(p[0].text.starts_with(&start), "{os}: {p:?}");
        let accept = ["--accept-empty", dev.as_str()];
        let given = problems(&v, &on, &args, &accept);
        assert!(!given.iter().any(|p| p.text.contains(&dev)), "{given:?}");
        let map = ["--map".to_string(), format!("{disk}=vdc")];
        let blank = rescue(&["vdc"]);
        let given = problems(&v, &blank, &map, &[]);
        assert!(!given.iter().any(|p| p.text.contains(&dev)), "{given:?}");
        assert_eq!(noted(&v, &blank, &map, &dev), Vec::<String>::new());
    }
}

/// A partition that is blank, or there for something else, is as it was: no
/// word of it in the dump or the plan.
#[test]
fn a_blank_or_reserved_partition_beside_an_own_tree_is_not_said() {
    let junk = vec![0x5au8; 64 << 10];
    let erased = vec![0xffu8; usize::try_from(SECTORS).unwrap() * 512];
    let cases: [(&str, &str, &[u8]); 9] = [
        ("blank", LINUX, &[]),
        ("erased flash", LINUX, &erased),
        ("blank basic data", BASIC, &[]),
        (
            "Microsoft reserved",
            "e3c9e316-0b5c-4db8-817d-f92df00215ae",
            &junk,
        ),
        ("BIOS boot", BIOS_BOOT, &junk),
        ("PReP", "9e1a2d38-c612-4316-aa26-8b49521e5a8b", &junk),
        ("swap", "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f", &junk),
        ("verity", "2c7357ed-ebd2-46d9-aec1-23d437ec2bf5", &junk),
        (
            "verity signature",
            "e7bb33fb-06cf-4e81-8273-e543b413e2e2",
            &junk,
        ),
    ];
    for (what, ty, on) in cases {
        for (os, disk, t) in that_take_extra() {
            // (An MBR has none of those types.)
            if os == "Tiny Hat" && on.len() == junk.len() {
                continue;
            }
            let dev = extra_of(&t, disk, None, [ty, ""], on);
            let v = dump_of_os(os, &t);
            assert_eq!(warned(&v, &dev), Vec::<String>::new(), "{os} {what}");
            assert!(!v.compact().contains("unrecognised"), "{os} {what}");
            let disks = [(disk, "vdc")];
            let (it, args) = (itself(&t, &disks), in_place(&disks));
            let given = problems(&v, &it, &args, &[]);
            assert!(!given.iter().any(|p| p.text.contains(&dev)), "{given:?}");
            assert_eq!(noted(&v, &it, &args, &dev), Vec::<String>::new());
        }
    }
}

/// One of swap's type isn't blank for that: what was swap once and is LUKS now
/// (`cryptsetup` leaves the type as it is), a member of an md array or what only
/// udev has a name for is refused in place like any other.
#[test]
fn a_swap_partition_that_holds_something_else_beside_an_own_tree_is_refused_in_place() {
    let raid = md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0);
    for (what, on, holds) in [
        ("", luks::sample::luks2(ID, ""), "a LUKS container"),
        ("", raid, "a member of an md array"),
        ("reiserfs", reiserfs(), "reiserfs"),
        ("BitLocker", bitlocker(), "BitLocker"),
    ] {
        for (os, disk, t) in that_take_extra() {
            let dev = extra_of(&t, disk, None, [SWAP, ""], &on);
            if !what.is_empty() {
                udev_says(&t, disk, &dev, what);
            }
            // (A line of crypttab's for data says nothing of swap.)
            t.file("/etc/crypttab", format!("mine UUID={ID} none luks\n"));
            let v = dump_of_os(os, &t);
            let w = warned(&v, &dev);
            let start = format!("{dev} holds {holds} that ");
            assert!(w.len() == 1 && w[0].starts_with(&start), "{os}: {w:?}");
            let disks = [(disk, "vdc")];
            let (it, args) = (itself(&t, &disks), in_place(&disks));
            let p = only_copies(&v, &it, &args, &[]);
            assert_eq!(p.len(), 1, "{os} {holds}: {p:?}");
            assert!(p[0].text.starts_with(&format!("{dev}: ")), "{p:?}");
            let accept = ["--accept-empty", dev.as_str()];
            assert_eq!(only_copies(&v, &it, &args, &accept).len(), 0, "{os}");
            let map = ["--map".to_string(), format!("{disk}=vdc")];
            let notes = noted(&v, &rescue(&["vdc"]), &map, &dev);
            assert_eq!(notes.len(), 1, "{os} {holds}: {notes:?}");
        }
    }
}

/// Swap itself is quiet, in LUKS too: open, or closed and named by crypttab
/// with its `swap` option, or for fstab's swap line by the name it has open or
/// by a tag that only what is in it has.  (In place load refuses a LUKS
/// container that was closed for itself, whatever is in it, here as on any
/// other system: `closed_problems`.)
#[test]
fn swap_beside_an_own_tree_is_not_said_in_luks_either() {
    let named = |options: &str, spec: &str| {
        let key = if options == "swap" {
            "/dev/urandom"
        } else {
            "none"
        };
        (
            format!("cswap UUID={ID} {key} {options}\n"),
            format!("{spec} none swap sw 0 0\n"),
        )
    };
    let none = || (String::new(), String::new());
    let id = "UUID=77777777-1111-4222-8333-444455556666";
    let luks = || luks::sample::luks2(ID, "");
    // What it is; whether it is open; what is on it; crypttab's line and fstab's.
    type Case<'a> = (&'a str, bool, Vec<u8>, (String, String));
    let cases: [Case<'_>; 6] = [
        ("swap", false, misc::sample::swap(16384, ""), none()),
        ("open", true, luks(), none()),
        ("its option", false, luks(), named("luks,swap", "#")),
        (
            "its name",
            false,
            luks(),
            named("luks", "/dev/mapper/cswap"),
        ),
        ("its tag", false, luks(), named("luks", id)),
        (
            "random key",
            false,
            vec![0x5a; 4096],
            named("swap", "/dev/mapper/cswap"),
        ),
    ];
    for (what, open, on, (tab, line)) in cases {
        for (os, disk, t) in that_take_extra() {
            let dev = extra_of(&t, disk, None, [SWAP, ""], &on);
            if open {
                let (id, swap) = (ID.replace('-', ""), misc::sample::swap(4096, ""));
                let id = format!("CRYPT-LUKS2-{id}-swap");
                mapped(&t, 40, ["swap", &id, &dev], &swap);
                t.file(&format!("/sys/block/{disk}/{dev}/holders/dm-40"), "");
            }
            t.file("/etc/crypttab", tab.as_str());
            let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap_or_default();
            t.file("/etc/fstab", format!("{fstab}{line}"));
            let v = dump_of_os(os, &t);
            assert_eq!(warned(&v, &dev), Vec::<String>::new(), "{os} {what}");
            assert!(!v.compact().contains("unrecognised"), "{os} {what}");
            // (So too with crypttab's options as its line has them.)
            let mut as_line = v.clone();
            if let Some(e) = as_line.at_mut(&["storage", "crypttab", "0"]) {
                e.put("options", tab.split_whitespace().last().unwrap());
            }
            let apart = |v: &Value| crate::load::apart::all(&Layout::from_json(v.clone()).unwrap());
            assert_eq!(apart(&as_line), apart(&v), "{os} {what}");
            let disks = [(disk, "vdc")];
            let (it, args) = (itself(&t, &disks), in_place(&disks));
            let p = only_copies(&v, &it, &args, &[]);
            let closed = !open && on == luks();
            assert_eq!(p.len(), usize::from(closed), "{os} {what}: {p:?}");
            for p in &p {
                let starts = format!("{dev}: it holds a LUKS container");
                assert!(p.text.starts_with(&starts), "{os} {what}: {}", p.text);
                let given = only_copies(&v, &it, &args, &["--accept-empty", &dev]);
                assert_eq!(given.len(), 0, "{os} {what}: {given:?}");
            }
        }
    }
}

/// The recorded machines of these systems have no such partition: nothing new
/// is said of them, their BIOS boot partition with its code included.
#[test]
fn no_recorded_own_tree_machine_has_a_partition_load_leaves_empty() {
    let mut n = 0;
    for name in recorded() {
        let layout = Layout::from_json(crate::scenarios::corpus_dump(&name)).unwrap();
        assert_eq!(crate::load::apart::all(&layout), [], "{name}");
        let over = ["md_arrays", "dm_devices"].into_iter();
        for d in over.flat_map(|k| layout.arr(&["storage", k])) {
            let its = crate::load::unbacked::extra_at(&layout, d.get_str("name").unwrap());
            assert_eq!(its, None, "{name}: {}", d.compact());
        }
        n += usize::from(crate::load::unbacked::has_extra(&layout.v).is_some());
    }
    assert!(n >= 5, "{n}");
}

/// What is in an open LUKS container there, and isn't known either, is known on
/// a target by the container.
#[test]
fn an_unknown_filesystem_in_luks_beside_an_own_tree_is_refused_by_its_container() {
    for (os, disk, t) in that_take_extra() {
        let dev = extra_of(&t, disk, None, [LINUX, ""], &luks::sample::luks2(ID, ""));
        let dm = format!("CRYPT-LUKS2-{}-mine", ID.replace('-', ""));
        let mut inside = vec![0u8; 48 * MIB];
        put(&mut inside, 0, &reiserfs());
        mapped(&t, 40, ["mine", &dm, &dev], &inside);
        t.file(&format!("/sys/block/{disk}/{dev}/holders/dm-40"), "");
        let v = dump_of_os(os, &t);
        let (_, tree) = crate::load::unbacked::own_tree(&v).unwrap();
        let own = format!("the backup of {os} is its own tree, {tree}");
        assert_eq!(
            warned(&v, "dm-40"),
            [format!(
                "dm-40 (mine) holds something that bko-holt doesn't recognise and that nothing had mounted: no backup of files has what is on it, and a restore leaves its LUKS container empty; if it holds data, back it up another way ({own})"
            )]
        );
        let disks = [(disk, "vdc")];
        let (on, args) = (itself(&t, &disks), in_place(&disks));
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 1, "{os}: {p:?}");
        let n = number(&dev, disk);
        let start = format!(
            "dm-40: something that bko-holt doesn't recognise is on /dev/vdc{n} right now, in LUKS (or one that a restore has made there since: it doesn't show which), but it was mounted nowhere"
        );
        assert!(p[0].text.starts_with(&start), "{os}: {p:?}");
        let given = problems(&v, &on, &args, &["--accept-empty", "dm-40"]);
        assert!(!given.iter().any(|p| p.text.contains("dm-40")), "{given:?}");
        let blank = rescue(&["vdc"]);
        assert_eq!(only_copies(&v, &blank, &args, &[]).len(), 0, "{os}");
    }
}

/// An array that udev has begun with the one member that is here, but that
/// isn't running, reads as little as none.  Where it runs, what is on it is
/// refused, not the member.
#[test]
fn a_member_of_an_md_array_that_did_not_start_is_not_held() {
    let raid = md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0);
    // (One that didn't start has no size.)
    let running = ext4(0x55, "raid");
    for (state, size, idle) in [("inactive", 0, true), ("clean", running.len(), false)] {
        for (os, disk, t) in that_take_extra() {
            let dev = extra_of(&t, disk, None, [LINUX, ""], &raid);
            array(&t, "1.2", &[], &running[..size]);
            t.file("/sys/block/md0/md/array_state", format!("{state}\n"))
                .file(&format!("/sys/block/md0/md/dev-{dev}/slot"), "0\n")
                .file(&format!("/sys/block/md0/slaves/{dev}"), "")
                .file(&format!("/sys/block/{disk}/{dev}/holders/md0"), "");
            let v = dump_of_os(os, &t);
            let n = warned(&v, "holds a member of an md array that wasn't running");
            assert_eq!(n.len(), usize::from(idle), "{os} {state}: {n:?}");
            let disks = [(disk, "vdc")];
            let p = only_copies(&v, &itself(&t, &disks), &in_place(&disks), &[]);
            assert_eq!(p.len(), 1, "{os} {state}: {p:?}");
            let refused = if idle { &dev } else { "md0" };
            assert_eq!(p[0].str_field("dev"), Some(refused), "{os} {state}");
        }
    }
}

/// Such an array has one warning: beside an own tree that of its member, which
/// doesn't say to start it, as that gets it into no backup; on another disk, as
/// on any other system, that it wasn't started.
#[test]
fn an_array_that_did_not_start_beside_an_own_tree_is_said_once() {
    for os in ["KDE Linux", "SteamOS", "Tiny Hat", "Ubuntu Core"] {
        for is_beside in [true, false] {
            let t = own_machine(os);
            let raid = md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0);
            let (disk, dev) = if is_beside {
                let disk = sysdisk(os);
                (disk, extra_of(&t, disk, None, [LINUX, ""], &raid))
            } else {
                data_disk(&t, "sdk", (8, 160), &mbr_disk(&raid));
                ("sdk", "sdk1".to_string())
            };
            array(&t, "1.2", &[], &[]);
            t.file("/sys/block/md0/md/array_state", "inactive\n")
                .file(&format!("/sys/block/md0/md/dev-{dev}/slot"), "0\n")
                .file(&format!("/sys/block/md0/slaves/{dev}"), "")
                .file(&format!("/sys/block/{disk}/{dev}/holders/md0"), "");
            let v = own_dump(os, &t, &[]).unwrap();
            let start = if is_beside {
                format!("{dev} holds a member of an md array that wasn't running")
            } else {
                format!("md0: an md array that is assembled but not started (on {dev})")
            };
            let mut w = warning_texts(&v);
            w.retain(|w| w.contains(&dev) || w.contains("md0"));
            assert!(w.len() == 1 && w[0].starts_with(&start), "{os}: {w:?}");
        }
    }
}

/// `SteamOS` has its warnings for any of them, and no refusal of its own (the
/// user's call); they don't say to mount it, which gets it into no backup.  (In
/// place load refuses a LUKS container that was closed, and a member of an md
/// array that wasn't running, for itself, here as on any other system:
/// `closed_problems`; and one of a type that it can't make anywhere: the next
/// test.)
#[test]
fn a_partition_beside_steamos_is_warned_of_whatever_it_holds() {
    let own = "the backup of SteamOS is its own tree, the eight SteamOS partitions only";
    let cases: [(&str, Vec<u8>, &str, &str); 5] = [
        (
            "BitLocker",
            bitlocker(),
            "BitLocker that nothing had mounted",
            "a restore leaves its partition empty",
        ),
        (
            "crypto_LUKS",
            luks::sample::luks2(ID, ""),
            "a LUKS container that wasn't open",
            "a restore leaves its partition empty",
        ),
        (
            "linux_raid_member",
            md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0),
            "a member of an md array that wasn't running",
            "a restore leaves its partition empty",
        ),
        (
            "ntfs",
            ntfs(),
            "ntfs that nothing had mounted",
            "a restore leaves its partition empty",
        ),
        (
            "ext4",
            ext4(0x66, "mine"),
            "ext4 \"mine\" that nothing had mounted",
            "a restore makes it anew, empty",
        ),
    ];
    for (what, fs, holds, then) in cases {
        let t = own_machine("SteamOS");
        let dev = extra_of(&t, "vda", None, [LINUX, ""], &fs);
        udev_says(&t, "vda", &dev, what);
        let v = own_dump("SteamOS", &t, &[]).unwrap();
        assert_eq!(
            warned(&v, &dev),
            [format!(
                "{dev} holds {holds}: no backup of files has what is on it, and {then}; if it holds data, back it up another way ({own})"
            )]
        );
        let disks = [("vda", "vdc")];
        let (on, args) = (itself(&t, &disks), in_place(&disks));
        let given = problems(&v, &on, &args, &[]);
        let of: Vec<&str> = given
            .iter()
            .map(|p| p.text.as_str())
            .filter(|t| t.contains(&dev))
            .collect();
        let closed = match what {
            "crypto_LUKS" => Some("it holds a LUKS container"),
            "linux_raid_member" => Some("it is a member of an md array"),
            _ => None,
        };
        let closed = closed.map(|c| format!("{dev}: {c}"));
        assert_eq!(of.len(), usize::from(closed.is_some()), "{of:?}");
        let starts = |t: &&str| closed.as_ref().is_some_and(|c| t.starts_with(c.as_str()));
        assert!(of.iter().all(starts), "{of:?}");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (_, text) = load(&v, &on, &args);
        let back = if what == "ext4" {
            "made anew and EMPTY on the target"
        } else {
            "load makes nothing on it, so its partition comes back EMPTY"
        };
        let note = format!(
            "SteamOS: WARNING: {dev} ({what}) of the system's disk is not in the backup, which is the eight SteamOS partitions only: {back}, and whatever the target holds there is erased"
        );
        assert!(text.contains(&note), "{what}: {text}");
        assert_eq!(
            text.contains("cryptsetup open"),
            what == "crypto_LUKS",
            "{what}: {text}"
        );
    }
    // Several, each with what becomes of it.
    let t = own_machine("SteamOS");
    let of = [ext4(0x66, "mine"), bitlocker(), ntfs()].map(|fs| {
        let ty = if fs == bitlocker() { "BitLocker" } else { "" };
        let dev = extra_of(&t, "vda", None, [LINUX, ""], &fs);
        udev_says(&t, "vda", &dev, ty);
        dev
    });
    let mut notes = planned(&own_dump("SteamOS", &t, &[]).unwrap()).notes;
    notes.retain(|n| n.starts_with("SteamOS: WARNING: "));
    let only = "not in the backup, which is the eight SteamOS partitions only";
    let erased = "and whatever the target holds there is erased";
    let [anew, unknown, ntfs] = of;
    assert_eq!(
        notes,
        [
            format!(
                "SteamOS: WARNING: {anew} (ext4) of the system's disk is {only}: made anew and EMPTY on the target, {erased}"
            ),
            format!(
                "SteamOS: WARNING: {unknown} (BitLocker), {ntfs} (ntfs) of the system's disk are {only}: load makes nothing on them, so their partitions come back EMPTY, {erased}"
            )
        ]
    );
    // A blank one is as it was.
    let t = own_machine("SteamOS");
    let dev = extra_of(&t, "vda", None, [LINUX, ""], &[]);
    let v = own_dump("SteamOS", &t, &[]).unwrap();
    assert_eq!(warned(&v, &dev), Vec::<String>::new());
    assert!(!v.compact().contains("unrecognised"));
}

/// A partition there of a type that load can't make refuses the plan, as on any
/// other system, whatever the target, and `--accept-empty` isn't for it: load
/// makes nothing of it, and would erase it.
#[test]
fn a_type_that_load_cannot_make_beside_steamos_is_refused() {
    let own = "the backup of SteamOS is its own tree, the eight SteamOS partitions only";
    let types = [
        ("ufs", ufs::sample::image("u")),
        ("iso9660", iso9660()),
        ("erofs", misc::sample::erofs(16, 12, "e")),
    ];
    for (what, fs) in types {
        for at in [None, Some("/media/mine")] {
            let t = own_machine("SteamOS");
            let dev = extra_of(&t, "vda", at, [LINUX, what], &fs);
            let v = own_dump("SteamOS", &t, &[]).unwrap();
            if at.is_none() {
                assert_eq!(
                    warned(&v, &dev),
                    [format!(
                        "{dev} holds {what} that nothing had mounted: no backup of files has what is on it, and bko-holt load can't make {what}, so it refuses this dump; if it holds data, back it up another way ({own})"
                    )]
                );
            }
            let disks = [("vda", "vdc")];
            let here = (itself(&t, &disks), in_place(&disks));
            let map = vec!["--map".to_string(), "vda=vdc".to_string()];
            for (on, args) in [here, (rescue(&["vdc"]), map)] {
                for more in [&[][..], &["--accept-empty", dev.as_str()]] {
                    let mut p = about(&v, &on, &args, more, &dev);
                    p.retain(|p| p.code != ProblemCode::Other);
                    assert_eq!(p.len(), 1, "{what} {at:?} {more:?}: {p:?}");
                    let said = format!("{dev}: {what} isn't a filesystem bko-holt load can make");
                    assert_eq!((p[0].code, &p[0].text), (ProblemCode::Unsupported, &said));
                }
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                assert_eq!(load(&v, &on, &args).0, EXIT_PLAN_PROBLEMS, "{what}");
            }
        }
    }
}

/// Elsewhere all is as it was: the dump has no word on one that no probe knows,
/// and load's note is the one it had.
#[test]
fn an_unknown_partition_of_an_ordinary_system_is_said_as_before() {
    for (named, fs, said) in [
        (
            false,
            bitlocker(),
            "sdk1: nothing bko-holt recognises is on it and nothing the dump ties to it mounts it: it comes back as an empty partition",
        ),
        (
            true,
            luks::sample::luks2(ID, ""),
            "; open it (cryptsetup open), then dump and back up again, or back it up another way",
        ),
    ] {
        let t = machine("not-in-backup-apart", "", "");
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&fs));
        if named {
            udev_says(&t, "sdk", "sdk1", "BitLocker");
        }
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(warned(&v, "sdk1"), Vec::<String>::new());
        assert!(!v.compact().contains("unrecognised"));
        let disks = [("sda", "vdc"), ("sdk", "vdd")];
        let (on, args) = (itself(&t, &disks), in_place(&disks));
        let notes = noted(&v, &on, &args, "sdk1");
        assert!(notes.len() == 1 && notes[0].ends_with(said), "{notes:?}");
    }
}

/// A second disk of an ordinary system with something on it as a whole that
/// only udev has a name for: the dump says that no backup has it, and load that
/// it needs no target, not that it holds nothing.  Nothing refuses it.
#[test]
fn an_unknown_filesystem_on_a_whole_disk_is_said_by_the_dump() {
    let img = |fs: &[u8]| {
        let mut img = fs.to_vec();
        img.resize(100 * MIB, 0);
        img
    };
    let note = |v: &Value| {
        let (code, text) = load(v, &rescue(&["vdc"]), &["--map", "sda=vdc"]);
        assert_eq!(code, EXIT_OK, "{text}");
        let l = text.lines().find(|l| l.contains("source disk sdk"));
        l.unwrap().trim_start_matches(['#', ' ', '-']).to_string()
    };
    let made = |on: &[u8], ty: &str| {
        let t = machine("not-in-backup-whole", "", "");
        t.disk("sdk", "8:160", &img(on), 512);
        t.file("/run/udev/data/b8:160", format!("E:ID_FS_TYPE={ty}\n"));
        t
    };
    for (on, ty) in [(reiserfs(), "reiserfs"), (hfsplus(), "hfsplus")] {
        let t = made(&on, ty);
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(
            warned(&v, "sdk"),
            [format!(
                "sdk holds {ty}, which bko-holt doesn't recognise and nothing had mounted: no backup of files has what is on it, and a restore puts nothing of it back; if it holds data, back it up another way"
            )]
        );
        let n = note(&v);
        assert!(
            n.starts_with("source disk sdk (100 MiB")
                && n.ends_with(&format!(
                    " holds {ty}, which bko-holt doesn't recognise, and a restore makes nothing of it; it needs no target"
                )),
            "{n}"
        );
        assert_eq!(planned(&v).problems, Vec::<String>::new());

        // Mounted, it is said and refused as it was; what holds it has it.
        mounted(&t, &format!("24 22 8:160 / /srv rw - {ty} /dev/sdk rw"));
        let v = run(&t, true, FakeRunner::default());
        let w = warned(&v, "sdk");
        assert!(
            w.iter().all(|w| !w.contains("nothing had mounted")),
            "{w:?}"
        );
        assert!(w.iter().any(|w| w.contains("/srv")), "{w:?}");
        let t = made(&on, ty);
        t.file("/sys/block/sdk/holders/drbd0", "");
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(warned(&v, "sdk"), Vec::<String>::new());
    }

    // Blank, or swap to udev: as it was.
    for ty in ["", "swap"] {
        let t = made(&[], ty);
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(warned(&v, "sdk"), Vec::<String>::new());
        assert!(!v.compact().contains("unrecognised"));
        assert!(note(&v).ends_with(" holds nothing; it needs no target"));
    }
}

/// The same under an older GPT, which is all that the dump has of that disk
/// then; but not a disk of firmware RAID, whose GPT is the array's.
#[test]
fn an_unknown_filesystem_over_an_old_gpt_is_said_by_the_dump() {
    let of = |ty: &str| {
        let t = machine("not-in-backup-whole-gpt", "", "");
        let mut img = vec![0u8; 100 * MIB];
        let disk_guid = "5a5a5a5a-1111-4222-8333-0123456789ab";
        let parts = Vec::new();
        write_gpt(&mut img, 512, &GptSpec { disk_guid, parts });
        put(&mut img, 128, &reiserfs()[64 << 10..]);
        t.disk("sdk", "8:160", &img, 512);
        t.file("/run/udev/data/b8:160", format!("E:ID_FS_TYPE={ty}\n"));
        warned(&run(&t, true, FakeRunner::default()), "sdk")
    };
    assert_eq!(
        of("reiserfs"),
        [
            "sdk: reiserfs, which bko-holt doesn't recognise, is on the disk itself (not mounted), over a GPT with no partition here, an older one's remains most likely: this dump has only that table, so a restore can't bring back what is on the disk; if it holds data, back it up another way"
        ]
    );
    for ty in ["isw_raid_member", "ext4", "swap"] {
        assert_eq!(of(ty), Vec::<String>::new(), "{ty}");
    }
}

/// Beside an own tree too: that disk isn't erased, so load doesn't refuse it.
#[test]
fn an_unknown_filesystem_on_a_whole_disk_beside_an_own_tree_is_said() {
    for os in ["KDE Linux", "SteamOS", "Tiny Hat", "Ubuntu Core"] {
        let t = own_machine(os);
        let mut img = reiserfs();
        img.resize(100 * MIB, 0);
        t.disk("sdk", "8:160", &img, 512);
        t.file("/run/udev/data/b8:160", "E:ID_FS_TYPE=reiserfs\n");
        let v = own_dump(os, &t, &[]).unwrap();
        let w = warned(&v, "sdk");
        let start = "sdk holds reiserfs, which bko-holt doesn't recognise and nothing had mounted";
        assert!(w.len() == 1 && w[0].starts_with(start), "{os}: {w:?}");
        let map = ["--map".to_string(), format!("{}=vdc", sysdisk(os))];
        let p = problems(&v, &rescue(&["vdc"]), &map, &[]);
        assert!(!p.iter().any(|p| p.text.contains("sdk")), "{os}: {p:?}");
    }
}

/// The system's disk of OS's tree.
fn sysdisk(os: &str) -> &'static str {
    if os == "KDE Linux" { "nvme0n1" } else { "vda" }
}

/// A btrfs built on a seed device, both on partitions of the user's own beside
/// the tree: no backup has its files, so neither the dump nor the plan says that
/// one has, or that they go to the added partition.  Each of the two is asked
/// about once, the seed's on any target.
#[test]
fn a_btrfs_on_a_seed_beside_the_tree_is_in_no_backup() {
    use crate::scenarios::btrfs_seed::{SEED, SPROUT, device_of};
    // (Tiny Hat's table here has no room for two more.)
    for (os, disk, t) in that_take_extra().into_iter().filter(|x| x.0 != "Tiny Hat") {
        let part = usize::try_from(SECTORS * 512).unwrap();
        let of = |fsid, n, seed| device_of(part, fsid, n, n, 9 << 20, seed);
        let btrfs = [LINUX, "btrfs"];
        let on = extra_of(&t, disk, None, btrfs, &of(SEED, 1, true));
        let added = extra_of(&t, disk, Some("/srv/x"), btrfs, &of(SPROUT, 2, false));
        for d in [&on, &added] {
            t.dir(&format!("/sys/fs/btrfs/{SPROUT}/devices/{d}"));
        }
        let v = dump_of_os(os, &t);
        let warnings = v.arr_at(&["warnings"]).iter().filter_map(Value::as_str);
        let its: Vec<&str> = warnings.filter(|w| w.contains(&on)).collect();
        let is_on = format!("is built on the seed device {on} (btrfs {SEED}): a restore doesn't");
        assert!(its.len() == 1 && its[0].contains(&is_on), "{os}: {its:#?}");

        let asked = |t: &Tree, more: &[&str]| -> Vec<(String, bool, String)> {
            let p = only_copies(&v, t, &in_place(&[(disk, "vdc")]), more);
            let of = |p: &Problem| {
                let says = "is its own tree, ";
                let none = ", so no backup of files has what is on it";
                assert!(p.text.contains(says) && p.text.contains(none), "{}", p.text);
                assert!(!p.text.contains("all its files would go"), "{}", p.text);
                let (dev, why) = (p.str_field("dev").unwrap(), why_and_way(p).0);
                (dev.into(), p.str_field("seed_of").is_some(), why.into())
            };
            p.iter().map(of).collect()
        };
        let seed = (on.clone(), true, "own_tree".to_string());
        let sprout = (added.clone(), false, "own_tree".to_string());
        let own = itself(&t, &[(disk, "vdc")]);
        assert_eq!(asked(&own, &[]), [seed.clone(), sprout.clone()], "{os}");
        assert_eq!(asked(&own, &["--accept-empty", &on]), [sprout], "{os}");
        assert_eq!(
            asked(&own, &["--accept-empty", &added]),
            [seed.clone()],
            "{os}"
        );
        assert_eq!(asked(&rescue(&["vdc"]), &[]), [seed], "{os}");
    }
}
