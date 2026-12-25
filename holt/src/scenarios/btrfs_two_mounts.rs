//! A btrfs subvolume that was mounted at two places, one of them, or both,
//! with no line in fstab.  The dump has a backup source for each, so the backup
//! has its files twice; it is to come back as one subvolume, with its files
//! once.  Load mounts it at fstab's place, else at the first, and what the
//! backup has at the other is left out of the restore, or goes onto the same
//! subvolume (load/unlisted.rs `unlisted_btrfs`, `unlisted_twice`).
//!
//! A second mount of / itself, one of a snapshot that nothing else mounts, and
//! one of another filesystem are in load/unlisted/tests.rs.

use super::audit_probe::{SECTORS, START, ext4, mbr_disk, planned_with, uuid};
use super::{arr, bios_btrfs, bios_btrfs_runner, run, s};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::{Built, Cmd};

/// A mount: where, and what: a subvolume of the system's btrfs ("" is its top
/// level), only a directory of one ("@data//films"), or `DISK`.
type Mounted<'a> = (&'a str, &'a str);

/// The ext4 of a second disk.
const DISK: &str = "sdk1";

/// Whether PATH is below the directory DIR.
fn is_below(path: &str, dir: &str) -> bool {
    let rest = path.strip_prefix(dir.trim_end_matches('/'));
    rest.is_some_and(|r| r.len() > 1 && r.starts_with('/'))
}

/// The dump of `bios_btrfs` with SUBVOLUMES beside its @rootfs: what FSTAB has
/// is mounted, then what is mounted BY_HAND, in that order.
fn dumped(subvolumes: &[&str], fstab: &[Mounted<'_>], by_hand: &[Mounted<'_>]) -> Value {
    let t = bios_btrfs();
    if fstab.iter().any(|(_, what)| *what == DISK) {
        let img = mbr_disk(&ext4(0x33, "data"));
        t.disk("sdk", "8:160", &img, 512)
            .partition("sdk", DISK, "8:161", 1, START, SECTORS, &img);
    }
    let all = [&["@rootfs"], subvolumes].concat();
    let id = |sv: &str| all.iter().position(|x| *x == sv).map_or(5, |i| 256 + i);

    let mut lines = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    for (at, what) in fstab {
        lines += &if *what == DISK {
            format!("UUID={} {at} ext4 defaults 0 2\n", uuid(0x33))
        } else {
            format!("/dev/vda6 {at} btrfs defaults,subvol=/{what} 0 0\n")
        };
    }
    t.file("/etc/fstab", lines);

    let mut table = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    let mut mounted = vec![(26, "/")];
    for (n, (at, what)) in (30..).zip(fstab.iter().chain(by_hand)) {
        let on = mounted.iter().filter(|(_, dir)| is_below(at, dir));
        let (on, _) = on.max_by_key(|(_, dir)| dir.len()).unwrap();
        table += &if *what == DISK {
            format!("{n} {on} 8:161 / {at} rw,relatime - ext4 /dev/sdk1 rw\n")
        } else {
            // The kernel mounts no subvol= that is a plain directory.  Of a
            // bind of one it has the subvolume that it is in, and the
            // directory as the mount's root (as tests/corpus/guix15-luks has
            // /gnu/store).
            let (sv, root) = match what.split_once("//") {
                Some((sv, dir)) => (sv, format!("{sv}/{dir}")),
                None => (*what, (*what).to_string()),
            };
            format!(
                "{n} {on} 0:25 /{root} {at} rw,relatime - btrfs /dev/vda6 rw,space_cache=v2,subvolid={},subvol=/{sv}\n",
                id(sv)
            )
        };
        mounted.push((n, at));
    }
    t.file("/proc/self/mountinfo", table);

    let listed = |p: &&str| {
        let id = id(p);
        format!(
            "ID {id} gen 99 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000{id} path {p}\n"
        )
    };
    let list: String = all.iter().map(listed).collect();
    let runner = bios_btrfs_runner()
        .with("btrfs subvolume list -a -p -u -q /", &list)
        .with("btrfs property get -t s /mnt/top", "ro=false\n");
    run(&t, true, runner)
}

fn planned(v: &Value) -> Built {
    let b = planned_with(v, &["--repo", "/r"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    b
}

fn text(b: &Built, stage: Stage) -> String {
    b.stage(stage).iter().map(Cmd::shell).collect()
}

/// The places of the backup sources of dump V.
fn sources(v: &Value) -> Vec<&str> {
    let all = arr(v, &["storage", "backup_sources"]).iter();
    all.map(|b| s(b, &["path"])).collect()
}

/// How often format makes the subvolume SV.
fn times_made(b: &Built, sv: &str) -> usize {
    let its = format!("/{sv}");
    let format = text(b, Stage::Format);
    let made = format
        .lines()
        .filter(|l| l.starts_with("btrfs subvolume create "));
    made.filter(|l| l.ends_with(&its)).count()
}

/// What the restore has mounted: where, and what: a subvolume, or a device.
fn mounts(b: &Built) -> Vec<(String, String)> {
    let of = |c: &Cmd| {
        let argv: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        let ["mount", "-t", ty, "-o", opts, dev, at] = argv[..] else {
            return None;
        };
        let at = at.strip_prefix("/mnt/bko-target")?;
        let at = if at.is_empty() { "/" } else { at };
        let what = if ty == "btrfs" {
            let subvol = opts.split(',').find_map(|o| o.strip_prefix("subvol="));
            assert!(subvol.is_some() || opts.contains("subvolid=5"), "{opts}");
            subvol.unwrap_or_default().trim_matches('/')
        } else {
            dev
        };
        Some((at.to_string(), what.to_string()))
    };
    b.stage(Stage::Mount).iter().filter_map(of).collect()
}

/// Where the restore puts what the backup has at PATH, by its globs and by what
/// is mounted: the path from the btrfs's top level, or from the device.  None:
/// it is left out.
fn goes(b: &Built, path: &str) -> Option<String> {
    let mut files = b.stage(Stage::Restore).iter();
    let globs = files.find(|c| {
        let to = c.write.as_deref();
        to.is_some_and(|f| f.ends_with("/restore.globs"))
    });
    let globs = globs.and_then(|c| c.stdin.as_deref()).unwrap_or_default();
    // (The last one that matches counts.)
    let last = globs.lines().rfind(|g| {
        let g = g.trim_start_matches('!');
        g == path || g.strip_suffix("**").is_some_and(|d| path.starts_with(d))
    });
    if last.is_some_and(|g| g.starts_with('!')) {
        return None;
    }
    let all = mounts(b);
    let above = all.iter().filter(|(at, _)| is_below(path, at));
    let (at, what) = above.max_by_key(|(at, _)| at.len()).unwrap();
    let rest = &path[at.trim_end_matches('/').len()..];
    Some(format!("/{what}{rest}").replace("//", "/"))
}

/// Of a subvolume mounted at FIRST and, by hand, at SECOND, one of BY_HAND, the
/// files come back at FIRST: the plan is the one of the same machine without
/// the second mount, but that what the backup has below that is left out, and
/// that a note says so.  The other notes that it has more, if any.
fn second_is_left_out(
    subvolumes: &[&str],
    fstab: &[Mounted<'_>],
    by_hand: &[Mounted<'_>],
    (first, second): (&str, &str),
) -> Vec<String> {
    let mut without = by_hand.to_vec();
    without.retain(|(at, _)| *at != second);
    let (_, sv) = by_hand.iter().find(|(at, _)| *at == second).unwrap();
    let v = dumped(subvolumes, fstab, by_hand);
    assert!(sources(&v).contains(&second), "{:?}", sources(&v));
    let one = dumped(subvolumes, fstab, &without);
    let (b, was) = (planned(&v), planned(&one));

    assert_eq!(times_made(&b, sv), 1, "{second}: {sv}");
    assert_eq!(mounts(&b), mounts(&was), "{second}");
    for stage in Stage::ALL.into_iter().filter(|x| *x != Stage::Restore) {
        assert_eq!(text(&b, stage), text(&was, stage), "{second}: {stage:?}");
    }

    let its = |dir: &str| format!("{dir}/f");
    assert_eq!(goes(&b, &its(first)), Some(format!("/{sv}/f")), "{first}");
    assert_eq!(goes(&b, &its(second)), None, "{second}");
    // The directory that it was mounted on stays, as do all the others' files.
    let place = goes(&b, second);
    assert!(place.is_some_and(|p| p != format!("/{sv}")), "{second}");
    for at in sources(&one) {
        let f = its(at.trim_end_matches('/'));
        assert_eq!(goes(&b, &f), goes(&was, &f), "{second}: {f}");
        assert!(goes(&b, &f).is_some(), "{second}: {f}");
    }

    let said = format!(
        "the btrfs on vda6 was mounted at {first} and at {second} when backed up: its files are restored at {first} only, {second} left an empty directory (the restored system mounts it again where it wants it)"
    );
    let (mut more, same): (Vec<_>, Vec<_>) =
        b.notes.into_iter().partition(|n| !was.notes.contains(n));
    assert_eq!(same, was.notes, "{second}");
    let its = more.iter().position(|n| *n == said);
    more.remove(its.unwrap_or_else(|| panic!("{second}: {more:?}")));
    more
}

/// fstab's place is the one, whichever of the two comes first by path, and
/// whatever the second is on.
#[test]
fn fstabs_place_is_the_one_that_gets_the_files() {
    let srv = ("/srv", DISK);
    for (first, second) in [
        ("/data", "/backup"),
        ("/data", "/mnt/b"),
        ("/data", "/srv/b"),
        ("/work", "/srv/b"),
    ] {
        let fstab = [(first, "@data"), srv];
        let by_hand = [(second, "@data")];
        let more = second_is_left_out(&["@data"], &fstab, &by_hand, (first, second));
        assert_eq!(more, [""; 0], "{second}");
    }
}

/// The second is inside another subvolume of the btrfs: @home, at its own place
/// or where the top level shows it again (which is left out, but for what was
/// mounted in there); the subvolume that the first is nested in, too.  Where the
/// top level shows @home again, what lies in @home's own directory, under the
/// second mount, is in the backup there alone: a warning says that this is left
/// out with the rest.
#[test]
fn a_second_place_inside_another_subvolume() {
    let (home, top) = (("/home", "@home"), ("/mnt/top", ""));
    let two = ["@data", "@home"];
    let under = "vda6: WARNING: its btrfs is made anew, but what the backup has of it under /mnt/top/@home/m/b (if anything) is left out of the restore; to have that on it again, restore it there by hand afterwards";
    for (first, second, line) in [
        ("/data", "/home/m/b", None),
        ("/work", "/home/m/b", None),
        ("/data", "/home/m/b", Some(top)),
        ("/data", "/mnt/top/b", Some(top)),
        ("/data", "/mnt/top/@home/m/b", Some(top)),
    ] {
        let mut fstab = vec![(first, "@data"), home];
        fstab.extend(line);
        let by_hand = [(second, "@data")];
        let more = second_is_left_out(&two, &fstab, &by_hand, (first, second));
        let is_shown_again = line.is_some() && second == "/home/m/b";
        let warned = if is_shown_again { &[under][..] } else { &[] };
        assert_eq!(more, warned, "{second}");
    }
    let vm = "@home/m/vm";
    let fstab = [home, ("/vm", vm)];
    let by_hand = [("/home/m/b", vm)];
    let more = second_is_left_out(&["@home", vm], &fstab, &by_hand, ("/vm", "/home/m/b"));
    assert_eq!(more, [""; 0]);
}

/// The second is the subvolume's own place in one that is mounted: it isn't
/// mounted there for the restore, as it shows there, and what the backup has
/// there goes onto the same subvolume as what it has at the first.
#[test]
fn a_second_place_where_another_mount_shows_it() {
    let vm = "@home/m/vm";
    for (subvolumes, fstab, first, second) in [
        (
            ["@home", vm],
            [("/home", "@home"), ("/vm", vm)],
            "/vm",
            "/home/m/vm",
        ),
        (
            ["@home", "@data"],
            [("/mnt/top", ""), ("/data", "@data")],
            "/data",
            "/mnt/top/@data",
        ),
    ] {
        let sv = fstab[1].1;
        let v = dumped(&subvolumes, &fstab, &[(second, sv)]);
        assert!(sources(&v).contains(&second), "{:?}", sources(&v));
        let (b, was) = (planned(&v), planned(&dumped(&subvolumes, &fstab, &[])));
        assert_eq!(times_made(&b, sv), 1, "{second}");
        assert_eq!(mounts(&b), mounts(&was), "{second}");
        for stage in Stage::ALL.into_iter().filter(|x| *x != Stage::Restore) {
            assert_eq!(text(&b, stage), text(&was, stage), "{second}: {stage:?}");
        }
        for at in [first, second] {
            let to = goes(&b, &format!("{at}/f"));
            assert_eq!(to, Some(format!("/{sv}/f")), "{at}");
        }
    }
}

/// A bind of only a directory of a subvolume that is mounted, or shown by one
/// that is: no backup source, so the backup has nothing there, and the plan is
/// as without it.  The directory may be a subvolume itself, and is mounted as
/// one then.
#[test]
fn a_bind_of_a_directory_is_no_second_source() {
    let (data, home) = (("/data", "@data"), ("/home", "@home"));
    let two = ["@data", "@home"];
    for (fstab, at, what, of) in [
        ([data, home], "/mnt/b", "@data//films", "/data"),
        ([data, home], "/backup", "@data//films", "/data"),
        ([data, home], "/home/m/b", "@data//films", "/data"),
        ([data, home], "/mnt/b", "@rootfs//var/films", "/"),
        (
            [("/mnt/top", ""), home],
            "/mnt/b",
            "@data//films",
            "/mnt/top",
        ),
    ] {
        let v = dumped(&two, &fstab, &[(at, what)]);
        let mut all = arr(&v, &["storage", "mounts"]).iter();
        let bind = all.find(|m| m.get_str("target") == Some(at)).unwrap();
        assert_eq!(bind.get_str("alias_of"), Some(of), "{at} {what}");
        assert!(!sources(&v).contains(&at), "{:?}", sources(&v));
        let (b, was) = (planned(&v), planned(&dumped(&two, &fstab, &[])));
        for stage in Stage::ALL {
            assert_eq!(text(&b, stage), text(&was, stage), "{at} {what}: {stage:?}");
        }
        assert_eq!(b.notes, was.notes, "{at} {what}");
        assert_eq!(times_made(&b, "@data"), 1, "{at} {what}");
    }
    let sub = "@data/films";
    let by_hand = [("/mnt/b", sub)];
    let places = ("/data/films", "/mnt/b");
    let more = second_is_left_out(&["@data", sub], &[data], &by_hand, places);
    assert_eq!(more, [""; 0]);
}

/// With no line for either, the first by path gets the files, whichever was
/// mounted first.
#[test]
fn two_places_by_hand() {
    let others = [("/srv", DISK), ("/home", "@home")];
    for (first, second) in [("/backup", "/mnt/b"), ("/home/m/b", "/srv/b")] {
        let mut by_hand = [(first, "@data"), (second, "@data")];
        for _ in 0..2 {
            let two = ["@data", "@home"];
            let more = second_is_left_out(&two, &others, &by_hand, (first, second));
            assert_eq!(more, [""; 0], "{second}");
            by_hand.reverse();
        }
    }
}
