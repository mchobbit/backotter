//! A btrfs subvolume that was mounted at two places, one of them, or both,
//! with no line in fstab.  The dump has a backup source for each, so the backup
//! has its files twice; it is to come back as one subvolume, with its files
//! once.  Load mounts it at fstab's place, else at the first, and what the
//! backup has at the other is left out of the restore, or goes onto the same
//! subvolume (load/unlisted.rs `unlisted_btrfs`, `unlisted_twice`).
//!
//! And one whose name the kernel writes with an escape, by which it wasn't told
//! from a directory once.
//!
//! A second mount of a snapshot that nothing else mounts, and more of other
//! filesystems, are in load/unlisted/tests.rs.

use super::audit_probe::{SECTORS, START, ext4, mbr_disk, planned_with, uuid};
use super::not_in_backup::{reformat_tools, reformatted};
use super::{arr, bios_btrfs, bios_btrfs_runner, run, s};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::{Built, Cmd};
use crate::load::layout::Layout;
use crate::load::reformat;
use crate::load::shared::glob_literal;
use crate::mounts::last_value;
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

/// A mount: where, and what: a subvolume of the system's btrfs ("" is its top
/// level), or one of `OTHERS`; or only a directory of one ("@data//films").
type Mounted<'a> = (&'a str, &'a str);

/// The system's btrfs.
const UUID: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
/// The ext4 of a second disk.
const DISK: &str = "sdk1";
/// The system's own at /boot.
const BOOT: &str = "vda1";
/// A memory filesystem.
const MEMORY: &str = "tmpfs";
/// One that waits for its first use to mount another there.
const AUTO: &str = "autofs";
/// An overlay, one of whose layers is the directory that it is mounted on.
const OVERLAY: &str = "overlay";

/// Podman's or Docker's: its layers are elsewhere.
const MERGED: &str = "merged";
/// A share.
const SHARE: &str = "nfs4";

/// What isn't of the system's btrfs, each as mountinfo has it.
const OTHERS: [(&str, &str, &str); 10] = [
    (DISK, "8:161", "ext4 /dev/sdk1 rw"),
    (BOOT, "254:1", "ext4 /dev/vda1 rw"),
    (MEMORY, "0:90", "tmpfs tmpfs rw"),
    (AUTO, "0:91", "autofs systemd-1 rw"),
    ("devtmpfs", "0:5", "devtmpfs udev rw"),
    ("proc", "0:93", "proc proc rw"),
    ("sysfs", "0:94", "sysfs sysfs rw"),
    (
        OVERLAY,
        "0:92",
        "overlay overlay rw,upperdir=/run/u,lowerdir=",
    ),
    (
        MERGED,
        "0:95",
        "overlay overlay rw,upperdir=/opt/u,lowerdir=/opt/l",
    ),
    (SHARE, "0:96", "nfs4 nas:/x rw"),
];

/// S as fstab and the kernel write it.
fn escaped(s: &str) -> String {
    let s = s.replace('\\', "\\134").replace(' ', "\\040");
    s.replace('\t', "\\011").replace('\n', "\\012")
}

/// Whether PATH is below the directory DIR.
fn is_below(path: &str, dir: &str) -> bool {
    let rest = path.strip_prefix(dir.trim_end_matches('/'));
    rest.is_some_and(|r| r.len() > 1 && r.starts_with('/'))
}

/// The dump of `bios_btrfs` with SUBVOLUMES beside its @rootfs: what FSTAB has
/// is mounted, then what is mounted BY_HAND, in that order.
fn dumped(subvolumes: &[&str], fstab: &[Mounted<'_>], by_hand: &[Mounted<'_>]) -> Value {
    dumped_of(&bios_btrfs(), "\\054", subvolumes, fstab, by_hand)
}

/// The same of T, a `bios_btrfs`, whose kernel writes a COMMA of a subvolume's
/// name so.
fn dumped_of(
    t: &Tree,
    comma: &str,
    subvolumes: &[&str],
    fstab: &[Mounted<'_>],
    by_hand: &[Mounted<'_>],
) -> Value {
    let runner = mounted(t, comma, subvolumes, fstab, by_hand);
    run(t, true, runner)
}

/// A `bios_btrfs` whose root is in the subvolume ROOT.
fn rooted_in(root: &str) -> Tree {
    let t = bios_btrfs();
    for file in [
        "/proc/self/mountinfo",
        "/proc/cmdline",
        "/etc/fstab",
        "/boot/grub/grub.cfg",
    ] {
        let text = std::fs::read_to_string(t.p(file)).unwrap();
        t.file(file, text.replace("@rootfs", root));
    }
    t
}

/// Makes T that machine: what its programs say.
fn mounted(
    t: &Tree,
    comma: &str,
    subvolumes: &[&str],
    fstab: &[Mounted<'_>],
    by_hand: &[Mounted<'_>],
) -> FakeRunner {
    if fstab.iter().chain(by_hand).any(|(_, what)| *what == DISK) {
        let img = mbr_disk(&ext4(0x33, "data"));
        t.disk("sdk", "8:160", &img, 512)
            .partition("sdk", DISK, "8:161", 1, START, SECTORS, &img);
    }
    let mut table = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    let root = table
        .lines()
        .find_map(|l| Some(l.split_once("subvol=/")?.1));
    let root = root.unwrap().to_string();
    let all = [&[&root[..]], subvolumes].concat();
    let id = |sv: &str| all.iter().position(|x| *x == sv).map_or(5, |i| 256 + i);

    let mut lines = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    for (at, what) in fstab {
        let at = escaped(at);
        lines += &if *what == DISK {
            format!("UUID={} {at} ext4 defaults 0 2\n", uuid(0x33))
        } else {
            let subvol = format!("/{}", escaped(what));
            let subvol = if what.contains(',') {
                format!("\"{subvol}\"")
            } else {
                subvol
            };
            format!("/dev/vda6 {at} btrfs defaults,subvol={subvol} 0 0\n")
        };
    }
    t.file("/etc/fstab", lines);

    let mut mounted: Vec<(usize, usize, &str)> = Vec::new();
    for (n, (at, what)) in (30..).zip(fstab.iter().chain(by_hand)) {
        // (It is on what is seen there: of two at one place, the later is on the
        // other.)
        let next = |on: &usize| {
            let its = mounted
                .iter()
                .filter(|(_, x, dir)| x == on && (dir == at || is_below(at, dir)));
            its.min_by_key(|(_, _, dir)| dir.len()).map(|(n, ..)| *n)
        };
        let on = std::iter::successors(Some(26), next).last().unwrap();
        let dir = escaped(at);
        let (other, bound) = what.split_once("//").unwrap_or((*what, ""));
        table += &if let Some((_, number, of)) = OTHERS.iter().find(|(x, ..)| *x == other) {
            let layer = if other == OVERLAY { &dir[..] } else { "" };
            format!("{n} {on} {number} /{bound} {dir} rw,relatime - {of}{layer}\n")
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
                "{n} {on} 0:25 /{} {dir} rw,relatime - btrfs /dev/vda6 rw,space_cache=v2,subvolid={},subvol=/{}\n",
                escaped(&root),
                id(sv),
                escaped(sv).replace(',', comma)
            )
        };
        mounted.push((n, on, *at));
    }
    // (The directory that one is on is there wherever another shows it.)
    let mounts = crate::mounts::parse_mountinfo(&table);
    let mut shown: Vec<String> = mounts.iter().map(|m| m.target.clone()).collect();
    for m in &mounts {
        let Some(on) = mounts.iter().find(|on| on.id == m.parent) else {
            continue;
        };
        let rest = |p: &str, dir: &str| {
            let rest = p.strip_prefix(dir.trim_end_matches('/'));
            rest.filter(|r| r.is_empty() || r.starts_with('/'))
                .map(str::to_string)
        };
        let dir = on.root.trim_end_matches('/').to_string() + &rest(&m.target, &on.target).unwrap();
        for x in mounts.iter().filter(|x| x.devno == on.devno) {
            let at = rest(&dir, &x.root).map(|rest| x.target.clone() + &rest);
            if let Some(at) = at.filter(|at| !t.p(at).exists()) {
                t.dir(&at);
                shown.push(at);
            }
        }
    }
    t.file("/proc/self/mountinfo", table);

    let listed = |p: &&str| {
        let above = all.iter().filter(|x| is_below(p, x));
        let on = above.max_by_key(|x| x.len()).map_or(5, |x| id(x));
        let id = id(p);
        format!(
            "ID {id} gen 99 parent {on} top level {on} parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000{id} path {p}\n"
        )
    };
    let list: String = all.iter().map(listed).collect();
    let runner = bios_btrfs_runner().with("btrfs subvolume list -a -p -u -q /", &list);
    shown.iter().fold(runner, |runner, at| {
        let runner = runner.with(&format!("btrfs property get -t s {at}"), "ro=false\n");
        runner.with(&format!("btrfs property get -t i {at}"), "")
    })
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
    let made = b.stage(Stage::Format).iter().filter(|c| {
        let argv: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        matches!(argv[..], ["btrfs", "subvolume", "create", p] if p.ends_with(&its))
    });
    made.count()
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
            let subvol = last_value(opts, "subvol=");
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
    let path_as_glob = glob_literal(path);
    let last = globs.lines().rfind(|g| {
        let g = g.trim_start_matches('!');
        g == path_as_glob
            || g.strip_suffix("**")
                .is_some_and(|d| path_as_glob.starts_with(d))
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
/// out with the rest, if the dump saw anything there.
#[test]
fn a_second_place_inside_another_subvolume() {
    let (home, top) = (("/home", "@home"), ("/mnt/top", ""));
    let two = ["@data", "@home"];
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
        assert_eq!(more, [""; 0], "{second}");
    }
    let t = bios_btrfs();
    t.file("/mnt/top/@home/m/b/f", "");
    let fstab = [("/data", "@data"), home, top];
    let b = planned(&dumped_of(&t, ",", &two, &fstab, &[("/home/m/b", "@data")]));
    let lost = lost_under("vda6", "/home/m/b", "/mnt/top/@home/m/b");
    assert_eq!(warnings(&b), [lost]);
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
        // (The top level shows the directory that it is on, which may have files.)
        let own = "/mnt/top/@rootfs/mnt/b";
        let may_miss = (of == "/mnt/top").then(|| may_be_lost_under("vda6", at, own));
        assert_eq!(warnings(&b), may_miss.as_slice());
        let others: Vec<&String> = b.notes.iter().filter(|n| !n.contains("WARNING")).collect();
        assert_eq!(others, was.notes.iter().collect::<Vec<_>>(), "{at} {what}");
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

/// Names that the kernel escapes: a space, a tab, a backslash, and one that is
/// itself such an escape; a comma, which older kernels don't; and what
/// `btrfs subvolume list` has as it is, two spaces.
const NAMES: [&str; 8] = [
    "my data",
    "my\tdata",
    "my\\data",
    "my\\040data",
    "my,data",
    "my  data",
    "@rootfs/my data",
    "my data/in",
];

/// The machine whose subvolume SV fstab mounts at /srv/d, and the top level at
/// /mnt/top.
fn with_top(comma: &str, sv: &str) -> Value {
    let fstab = [("/srv/d", sv), ("/mnt/top", "")];
    dumped_of(&bios_btrfs(), comma, &with_parent(sv), &fstab, &[])
}

/// SV, after the subvolume that it is in, if that is one of `NAMES` too.
fn with_parent(sv: &str) -> Vec<&str> {
    sv.strip_suffix("/in").into_iter().chain([sv]).collect()
}

/// A name as an older bko-holt read it in `btrfs subvolume list`.
fn shortened(sv: &str) -> String {
    sv.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Dump V as bko-holt made it before it read those escapes: a subvolume that has
/// one in its name, or a comma, was taken for a directory of a mount that shows
/// it too, what V says of any was cut at a comma, and the list has the white
/// space of each `shortened`.
fn older(mut v: Value) -> Value {
    let said = |e: &Value| {
        let of = e.get_str("super_options").unwrap_or_default();
        let sv = of.split(',').find_map(|o| o.strip_prefix("subvol="));
        sv.map(|sv| sv.trim_matches('/').to_string())
    };
    let root = |e: &Value| s(e, &["root"]).trim_matches('/').to_string();
    let all = arr(&v, &["storage", "mounts"]).clone();
    let of_btrfs = all.iter().filter(|e| e.get_str("fstype") == Some("btrfs"));
    let (whole, parts): (Vec<&Value>, Vec<&Value>) =
        of_btrfs.partition(|e| said(e) == Some(root(e)));
    let mut taken: Vec<(String, String)> = Vec::new();
    for e in &parts {
        let above = whole
            .iter()
            .filter(|x| is_below(s(e, &["root"]), s(x, &["root"])));
        if let Some(on) = above.max_by_key(|x| root(x).len()) {
            taken.push((s(e, &["target"]).into(), s(on, &["target"]).into()));
        }
    }
    let list = |v: &'_ mut Value, path: &[&str]| -> Vec<Value> {
        std::mem::take(v.at_mut(path).unwrap().as_array_mut().unwrap())
    };
    let cut = |e: &mut Value| {
        if let Some(sv) = e.get_str("subvol").map(str::to_string) {
            e.put("subvol", sv.split(',').next());
        }
    };
    let mut mounts = list(&mut v, &["storage", "mounts"]);
    for (at, on) in &taken {
        let its = |e: &&mut Value| e.get_str("target") == Some(at);
        mounts
            .iter_mut()
            .filter(its)
            .for_each(|e| e.put("alias_of", on.as_str()));
    }
    let mut sources = list(&mut v, &["storage", "backup_sources"]);
    sources.retain(|e| !taken.iter().any(|(at, _)| e.get_str("from") == Some(at)));
    sources.iter_mut().for_each(cut);
    let parts: Vec<&str> = parts.iter().map(|e| s(e, &["target"])).collect();
    let mut shown = list(&mut v, &["storage", "btrfs", "0", "mounted_subvolumes"]);
    shown.retain(|e| !parts.contains(&e.get_str("target").unwrap()));
    shown.iter_mut().for_each(cut);
    for x in v
        .at_mut(&["storage", "btrfs", "0", "subvolumes"])
        .and_then(Value::as_array_mut)
        .unwrap()
    {
        x.put("path", shortened(s(x, &["path"])));
    }
    let storage = v.at_mut(&["storage"]).unwrap();
    storage.put("mounts", mounts);
    storage.put("backup_sources", sources);
    v.at_mut(&["storage", "btrfs", "0"])
        .unwrap()
        .put("mounted_subvolumes", shown);
    v
}

/// A subvolume whose name the kernel writes with an escape is one like another:
/// a backup source where it is mounted, whatever else shows it, and its files
/// come back once, from there.
#[test]
fn a_name_that_the_kernel_escapes() {
    for (sv, comma) in NAMES.iter().flat_map(|sv| [(*sv, ","), (*sv, "\\054")]) {
        let v = with_top(comma, sv);
        assert!(sources(&v).contains(&"/srv/d"), "{sv}: {:?}", sources(&v));
        let b = planned(&v);
        assert_eq!(times_made(&b, sv), 1, "{sv}");
        let its = ("/srv/d".to_string(), sv.to_string());
        assert!(mounts(&b).contains(&its), "{sv}: {:?}", mounts(&b));
        assert_eq!(goes(&b, "/srv/d/f"), Some(format!("/{sv}/f")));
        assert_eq!(goes(&b, &format!("/mnt/top/{sv}/f")), None);
        let odd = |n: &&String| n.contains("/srv/d") || n.contains("WARNING");
        assert_eq!(b.notes.iter().find(odd), None, "{sv}");
    }
}

/// Such a one by hand at a second place too, or only by hand.
#[test]
fn such_a_name_by_hand() {
    for sv in NAMES {
        let (fstab, by_hand) = ([("/srv/d", sv)], [("/mnt/hand", sv)]);
        let all = with_parent(sv);
        let more = second_is_left_out(&all, &fstab, &by_hand, ("/srv/d", "/mnt/hand"));
        assert_eq!(more, [""; 0], "{sv}");

        if sv.starts_with("@rootfs/") {
            continue; // / shows it too: it is restored there
        }
        let b = planned(&dumped(&all, &[], &by_hand));
        let its = ("/mnt/hand".to_string(), sv.to_string());
        assert!(mounts(&b).contains(&its), "{sv}: {:?}", mounts(&b));
        assert_eq!(goes(&b, "/mnt/hand/f"), Some(format!("/{sv}/f")));
    }
}

/// The plan for a dump, with the subvolume SV, whose name nothing else has in
/// it, called "data".
fn with_sv_as_data(b: &Built, sv: &str) -> Vec<String> {
    let renamed = |s: &str| {
        let s = s.replace(&format!("\"/{sv}\""), &format!("/{sv}"));
        let s = s.replace(&glob_literal(sv), "data");
        s.replace(&escaped(sv), "data").replace(sv, "data")
    };
    let all = Stage::ALL.into_iter().flat_map(|st| b.stage(st));
    let words = all.flat_map(|c| c.argv.iter().chain(&c.stdin));
    words.chain(&b.notes).map(|s| renamed(s)).collect()
}

/// Wherever such a one is mounted, and whatever is mounted over it, the plan is
/// the one for a plain name.  An older dump's brings its files back from where
/// that one's backup has them, if anywhere ("?" at the start: nowhere).
#[test]
fn a_plan_for_any_name() {
    let one = "?";
    let machines: [(&[Mounted<'_>], &[Mounted<'_>], &str); 16] = [
        (&[("/srv/d", one)], &[], "/srv/d"),
        (
            &[("/srv/d", one), ("/mnt/top", "")],
            &[("/mnt/hand", one)],
            "/mnt/top/?",
        ),
        // Hidden at its place, and seen at another, or through the top level.
        (
            &[("/srv/d", one)],
            &[("/srv/d", DISK), ("/mnt/hand", one)],
            "/mnt/hand",
        ),
        (
            &[("/srv/d", one), ("/mnt/top", "")],
            &[("/srv/d", DISK)],
            "/mnt/top/?",
        ),
        (&[("/srv/d", one)], &[("/srv/d", DISK)], ""),
        (&[], &[("/srv/d", one), ("/srv/d", DISK)], ""),
        (
            &[("/srv/d", one), ("/mnt/top", "")],
            &[("/mnt/top", DISK)],
            "?",
        ),
        (&[], &[("/srv/d", one), ("/srv", DISK)], ""),
        (
            &[],
            &[("/srv/d", one), ("/srv", DISK), ("/mnt/x", one)],
            "/mnt/x",
        ),
        // It hides another, or itself.  (fstab's line for the first has that one
        // mounted there, with a warning.)
        (&[("/srv/d", DISK)], &[("/srv/d", one)], ""),
        (
            &[("/srv/d", DISK)],
            &[("/srv/d", one), ("/mnt/x", DISK)],
            "/srv/d",
        ),
        (&[("/srv/d", one)], &[("/srv/d", one)], "/srv/d"),
        (&[], &[("/backup", one), ("/mnt/b", one)], "/backup"),
        (&[("/srv/d", one)], &[("/mnt/top", "")], "/mnt/top/?"),
        (&[("/mnt/top", "")], &[("/mnt/hand", one)], "/mnt/top/?"),
        // Mounted again below itself.
        (
            &[],
            &[("/srv/d", one), ("/srv/d/in", one), ("/srv/d/in/x", DISK)],
            "/srv/d",
        ),
    ];
    for (fstab, by_hand, from) in machines {
        let of = |sv: &str, comma: &str| {
            let mut all = [fstab, by_hand].concat();
            for (_, what) in all.iter_mut().filter(|(_, what)| *what == one) {
                *what = sv;
            }
            let (fstab, by_hand) = all.split_at(fstab.len());
            dumped_of(&bios_btrfs(), comma, &[sv], fstab, by_hand)
        };
        let plain = with_sv_as_data(&planned(&of("plain", ",")), "plain");
        for sv in ["my data", "my\\040data", "my,data"] {
            let as_plain = |b: &Built| {
                let words = with_sv_as_data(b, sv);
                let odd = plain.iter().zip(&words).find(|(x, y)| x != y);
                assert_eq!(odd, None, "{sv}: {fstab:?} {by_hand:?}");
                assert_eq!(words.len(), plain.len(), "{sv}: {fstab:?} {by_hand:?}");
            };
            as_plain(&planned(&of(sv, "\\054")));
            let old = planned(&older(of(sv, ",")));
            if !from.contains(one) {
                as_plain(&old);
            }
            if from.starts_with('/') {
                let its = goes(&old, &format!("{}/f", from.replace(one, sv)));
                assert_eq!(its, Some(format!("/{sv}/f")), "{fstab:?} {by_hand:?}");
            }
        }
    }
}

/// A name that no quotes make mount read, as it has a quote itself: by its ID,
/// if format gives it that; else its files go into the directory, said.
#[test]
fn a_quote_in_the_name_of_one_mounted_by_hand() {
    let how = |sv: &str, id: Option<u64>| {
        let mut v = dumped_of(&bios_btrfs(), ",", &[sv], &[], &[("/mnt/hand", sv)]);
        if let Some(id) = id {
            let of = v
                .at_mut(&["storage", "btrfs", "0", "subvolumes", "1"])
                .unwrap();
            of.put("id", id);
        }
        let b = planned(&v);
        let mut all = b.stage(Stage::Mount).iter().map(|c| &c.argv[..]);
        let opts = all.find_map(|argv| match argv {
            [mount, .., o, _, at] if mount == "mount" && at.ends_with("/mnt/hand") => {
                Some(o.clone())
            }
            _ => None,
        });
        let of = "mount can't be given the name of its subvolume";
        let its = b.notes.iter().filter(|n| n.contains(sv));
        (opts, its.map(|n| n.contains(of)).collect::<Vec<_>>())
    };
    for (sv, opts) in [
        ("a,b", "subvol=\"/a,b\""),
        ("a,compress=lzo,b", "subvol=\"/a,compress=lzo,b\""),
        ("a\"b\"", "subvol=/a\"b\""),
        ("a\"b", "subvolid=257"),
        ("a\"b,c", "subvolid=257"),
    ] {
        assert_eq!(how(sv, None), (Some(opts.to_string()), vec![]), "{sv}");
    }
    // (That is all it says of it.)
    for sv in ["a\"b", "a\"b c"] {
        assert_eq!(how(sv, Some(5000)), (None, vec![true]), "{sv}");
    }
}

/// An older dump names no source at such a one's place, so the backup has its
/// files only where another mount shows it: they are restored through that.
#[test]
fn an_older_dump_has_such_a_name_through_another_mount_alone() {
    for (sv, comma) in NAMES.iter().flat_map(|sv| [(*sv, ","), (*sv, "\\054")]) {
        let v = older(with_top(comma, sv));
        assert!(!sources(&v).contains(&"/srv/d"), "{sv}: {:?}", sources(&v));
        let b = planned(&v);
        // The nearest that shows it.
        let from = match sv.strip_prefix("@rootfs/") {
            Some(rest) => format!("/{rest}"),
            None => format!("/mnt/top/{sv}"),
        };
        assert_eq!(goes(&b, &format!("{from}/f")), Some(format!("/{sv}/f")));
        assert_eq!(times_made(&b, sv), 1, "{sv}");
        let its = ("/srv/d".to_string(), sv.to_string());
        assert!(mounts(&b).contains(&its), "{sv}: {:?}", mounts(&b));
        // A backup of more than those sources has the files there as well.
        assert_eq!(goes(&b, "/srv/d/f"), Some(format!("/{sv}/f")));
        assert_eq!(goes(&b, "/srv/d"), None);
        let said = format!("its files are restored through {from}, where the backup has them");
        assert!(
            b.notes.iter().any(|n| n.contains(&said)),
            "{sv}: {:?}",
            b.notes
        );
        assert!(
            !b.notes.iter().any(|n| n.contains("WARNING")),
            "{sv}: {:?}",
            b.notes
        );
    }
}

/// Where the nearest mount that shows it had another over that place, it is let
/// through again where the next does, though that shows the nearest again.  At
/// its own place in the subvolume that it is in the backup has it all the same.
#[test]
fn an_older_dump_has_such_a_name_further_up() {
    let (a, sv, top) = (("/srv/a", "a"), "a/b c", ("/mnt/top", ""));
    let fstab = [a, ("/srv/d", sv), top, ("/srv/a/b c", DISK)];
    let b = planned(&older(dumped(&["a", sv], &fstab, &[])));
    assert_eq!(goes(&b, "/mnt/top/a/b c/f"), Some("/a/b c/f".into()));
    assert_eq!(goes(&b, "/mnt/top/a/f"), None);
    assert_eq!(goes(&b, "/srv/a/f"), Some("/a/f".into()));

    let fstab = [a, ("/srv/a/b c", sv), top];
    let v = dumped(&["a", sv], &fstab, &[]);
    let (b, was) = (planned(&older(v.clone())), planned(&v));
    for stage in Stage::ALL {
        assert_eq!(text(&b, stage), text(&was, stage), "{stage:?}");
    }
    assert_eq!(b.notes, was.notes);
}

/// Such a one that nothing shows where an older dump has the backup read, as
/// something is mounted over the other mount, or in it at that place: said.
#[test]
fn an_older_dump_has_such_a_name_nowhere() {
    let sv = "my data";
    for over in ["/mnt/top", "/mnt/top/my data"] {
        let v = dumped(&[sv], &[("/srv/d", sv), ("/mnt/top", "")], &[(over, DISK)]);
        let said = "WARNING: the dump, one of an older bko-holt, doesn't list /srv/d among what a backup reads";
        let is_said = |b: &Built| b.notes.iter().any(|n| n.contains(said));
        assert!(!is_said(&planned(&v)), "{over}");
        let b = planned(&older(v));
        assert!(is_said(&b), "{over}: {:?}", b.notes);
        assert_eq!(goes(&b, "/srv/d/f"), Some(format!("/{sv}/f")), "{over}");
    }
}

/// Dump V, whose root is a subvolume of that name, not @rootfs.
fn with_my_root(v: &Value) -> Value {
    let v = v
        .compact()
        .replace("subvol=/@rootfs", r"subvol=/my\\040root");
    let v = v.replace(r#""subvol":"/@rootfs""#, r#""subvol":"/my\\040root""#);
    crate::json::parse(&v.replace("@rootfs", "my root")).unwrap()
}

/// The root is such a one: an older dump names no source at / then.
#[test]
fn an_older_dump_whose_root_has_such_a_name() {
    let fstab = [("/home", "@home"), ("/mnt/top", "")];
    let v = older(with_my_root(&dumped(&["@home"], &fstab, &[])));
    assert_eq!(sources(&v), ["/boot", "/home", "/mnt/top"]);
    let b = planned(&v);
    let from = "/mnt/top/my root/etc/f";
    assert_eq!(goes(&b, from), Some("/my root/etc/f".into()));
    assert_eq!(goes(&b, "/etc/f"), Some("/my root/etc/f".into()));
    assert_eq!(goes(&b, "/mnt/top/@home/f"), None);
    let said = "its files are restored through /mnt/top/my root, where the backup has them";
    assert!(b.notes.iter().any(|n| n.contains(said)), "{:?}", b.notes);
}

/// A dump that couldn't read the list of the subvolumes, or which is the default:
/// the names of the mounts tell.
#[test]
fn such_a_name_where_the_dump_lacks_the_list_or_the_default() {
    let without = |v: &Value, k: &str| {
        let mut v = v.clone();
        let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
        fs.put("features", vec!["default_subvol"]);
        fs.put(k, Value::Null);
        v
    };
    let v = with_my_root(&dumped(&["my data"], &[("/srv/d", "my data")], &[]));
    let b = planned(&without(&v, "subvolumes"));
    let made = b.stage(Stage::Format).iter().map(|c| &c.argv[..]);
    let made =
        made.filter(|argv| argv.starts_with(&["btrfs", "subvolume", "create"].map(String::from)));
    let made: Vec<&str> = made
        .filter_map(|argv| argv.last()?.rsplit('/').next())
        .collect();
    assert_eq!(made, ["my data", "my root"]);

    let l = Layout::from_json(without(&v, "default_subvolume")).unwrap();
    let default =
        l.v.at(&["storage", "btrfs", "0", "default_subvolume"])
            .unwrap();
    assert_eq!(default.get_str("path"), Some("my root"));
}

/// With --reformat, where all of them become directories: they stay where the
/// backup has them, said.
#[test]
fn an_older_dump_with_such_a_name_reformatted() {
    let v = with_top("\\054", "my data");
    let to_ext4 = [("/".to_string(), "ext4".to_string())];
    let plan = |v: &Value| {
        let r = reformat::work_out(v, &to_ext4);
        let b = planned_with(&reformat::apply(v.clone(), &r), &["--repo", "/r"]);
        let mut others = b.problems.iter();
        assert!(
            others.all(|p| p.contains("have e2fsprogs installed")),
            "{:?}",
            b.problems
        );
        (b, r.notes.texts())
    };
    let (b, notes) = plan(&older(v.clone()));
    let from = "/mnt/top/my data";
    assert!(goes(&b, &format!("{from}/f")).is_some());
    let said = format!(
        "the backup has its files under {from}, and there they are restored; move them to /srv/d afterwards"
    );
    assert!(notes.iter().any(|n| n.ends_with(&said)), "{notes:?}");
    let (b, notes) = plan(&v);
    assert!(goes(&b, "/srv/d/f").is_some() && goes(&b, &format!("{from}/f")).is_none());
    let mut all = b.notes.iter().chain(&notes);
    assert!(!all.any(|n| n.contains(from)), "{notes:?} {:?}", b.notes);
}

/// The directory of such a one that a mount below it covered, as the top level
/// shows it, with a file in it: one that a line of fstab has for a mount point,
/// though that wasn't mounted, is empty as a rule, so nothing is said to be missed.
#[test]
fn a_mount_point_in_such_a_name() {
    for sv in ["plain", "my home"] {
        let plan = |lines: &str| {
            let t = bios_btrfs();
            let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap() + lines;
            t.file("/etc/fstab", fstab);
            t.file(&format!("/mnt/top/{sv}/var/lib/f"), "");
            let fstab = [("/data", "@data"), ("/srv/h", sv), ("/mnt/top", "")];
            let by_hand = [("/srv/h/var/lib", "@data")];
            planned(&dumped_of(&t, ",", &[sv, "@data"], &fstab, &by_hand))
        };
        let missed = |b: &Built| {
            let of = format!("The backup has them in /mnt/top/{sv}/var/lib. ");
            b.notes.iter().any(|n| n.contains(&of))
        };
        assert!(missed(&plan("")), "{sv} {:?}", plan("").notes);
        let lines = format!(
            "/dev/vda6 /opt btrfs noauto,subvol=/{} 0 0\n/dev/vda6 /opt/var/lib btrfs noauto,subvol=/@data 0 0\n",
            escaped(sv)
        );
        assert!(!missed(&plan(&lines)), "{sv}");
    }
}

/// A comma in quotes in the options of a line: the option after it counts.
#[test]
fn an_option_in_quotes_before_subvol() {
    let v = dumped(
        &["@old", "@data"],
        &[("/srv/d", "@old"), ("/data", "@data")],
        &[],
    );
    let plan = |opts: &str| {
        let v = v.compact().replace("defaults,subvol=/@old", opts);
        planned(&crate::json::parse(&v).unwrap())
    };
    let b = plan(r#"x-a=\"b,main\",subvol=@old"#);
    assert_eq!(mounts(&b), mounts(&planned(&v)));
    assert_eq!(goes(&b, "/srv/d/f"), Some("/@old/f".into()));
}

/// The warnings of plan B.
fn warnings(b: &Built) -> Vec<&str> {
    let all = b.notes.iter().map(String::as_str);
    all.filter(|n| n.contains("WARNING")).collect()
}

/// What puts the files back that the directory AT has under a mount, by the end of
/// a warning: from OWN in the backup.
fn by_hand_from(own: &str, at: &str) -> String {
    format!(
        "run this on the restored system, with nothing mounted at {at} or below it (REPOSITORY is the backup's, SNAPSHOT the ID of the backup you restored): `rustic-bko -r REPOSITORY restore --numeric-id --target-metadata SNAPSHOT:{own} {at}`"
    )
}

/// The warning that the files of the directory AT aren't restored, which the backup
/// has in OWN, where it shows the filesystem on DEVICE again.
pub(super) fn lost_under(device: &str, at: &str, own: &str) -> String {
    format!(
        "{device}: WARNING: the files, if any, that the directory {at} has under what was mounted there aren't restored there. The backup has them in {own}. To put them back, {}",
        by_hand_from(own, at)
    )
}

/// The same where they go to OWN.
fn misplaced(at: &str, own: &str) -> String {
    let there = format!("{own}, where the restore puts them. To");
    lost_under("vda6", at, own).replace(&format!("{own}. To"), &there)
}

/// The same where they are only if the backup has them at AT too.
pub(super) fn may_be_lost_under(device: &str, at: &str, own: &str) -> String {
    format!(
        "{device}: WARNING: the files, if any, that the directory {at} has under what was mounted there come back only if the backup has them in {at} too, as one that bko-backup made has. It has them in {own}. If they are missing after the restore, {}",
        by_hand_from(own, at)
    )
}

/// The dump of T with what FSTAB and `BY_HAND` mount, and the top level at /mnt/top if
/// `HAS_TOP`.  Of ONLY these disks, if any.
fn dumped_only(
    t: &Tree,
    only: &[&str],
    has_top: bool,
    fstab: &[Mounted<'_>],
    by_hand: &[Mounted<'_>],
) -> Value {
    let top = [("/data", "@data"), ("/mnt/top", "")];
    let fstab = [&top[..=usize::from(has_top)], fstab].concat();
    let runner = mounted(t, ",", &["@data"], &fstab, by_hand);
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let os = crate::osrel::read(&sys);
    let only: Vec<String> = only.iter().map(|d| (*d).to_string()).collect();
    crate::report::build_only(&sys, os.as_ref(), "2026-11-04T00:00:00Z", &only)
}

/// Files that a directory has under a drive that the dump leaves out, or under a
/// bind: the plan is as without that, so they come back from their own place in a
/// backup that has them there, all through one mount, a hard link's names too.  One
/// made by hand may have the drive's there: a warning says how to get them, if
/// another mount shows them.
#[test]
fn files_under_a_mount_that_is_no_source() {
    let vda = ["vda"];
    for at in ["/mnt/usb", "/media/m/USB", "/srv/usb", "/tmp/usb"] {
        let own = format!("/mnt/top/@rootfs{at}");
        for (what, is_line) in [(DISK, false), (DISK, true), ("@data//films", false)] {
            for has_top in [true, false] {
                let t = bios_btrfs();
                t.file(&format!("{own}/f"), "");
                let its = [(at, what)];
                let (fstab, by_hand) = its.split_at(usize::from(is_line));
                let b = planned(&dumped_only(&t, &vda, has_top, fstab, by_hand));
                let was = planned(&dumped_only(&bios_btrfs(), &vda, has_top, &[], &[]));
                let case = format!("{at} {what} {is_line} {has_top}");
                for stage in Stage::ALL {
                    // (But for the line's nofail.)
                    let is_boot = is_line && stage == Stage::Boot;
                    assert!(
                        is_boot || text(&b, stage) == text(&was, stage),
                        "{case}: {stage:?}"
                    );
                }
                assert_eq!(
                    goes(&b, &format!("{at}/f")),
                    Some(format!("/@rootfs{at}/f"))
                );
                let lost = has_top.then(|| may_be_lost_under("vda6", at, &own));
                let is_out = goes(&b, &format!("{own}/f")).is_none();
                assert_eq!(is_out, has_top, "{case}");
                assert_eq!(warnings(&b), lost.as_slice(), "{case}");
            }
        }
        // A drive that the restore mounts there again: they come back from there.
        let b = planned(&dumped_only(&bios_btrfs(), &[], true, &[], &[(at, DISK)]));
        let its = goes(&b, &format!("{own}/f"));
        assert_eq!(its, Some(format!("/@rootfs{at}/f")));
        assert_eq!(warnings(&b), [""; 0], "{at}");
    }
}

/// Files under a second mount aren't restored: a warning says so, unless the dump saw
/// none.  One says it too of those under a share, or under a drive with a filesystem
/// below it, or with --reformat, that they may not be.  But none of a drive in /run.
#[test]
fn files_under_a_mount_that_arent_restored() {
    let own = |at: &str| format!("/mnt/top/@rootfs{at}");
    for at in ["/mnt/b", "/media/b", "/srv/b"] {
        for has_files in [true, false] {
            let t = bios_btrfs();
            if has_files {
                t.file(&format!("{}/f", own(at)), "");
            }
            let b = planned(&dumped_only(&t, &[], true, &[], &[(at, "@data")]));
            assert_eq!(goes(&b, &format!("{}/f", own(at))), None);
            assert_eq!(goes(&b, &format!("{at}/f")), None);
            let lost = has_files.then(|| lost_under("vda6", at, &own(at)));
            assert_eq!(warnings(&b), lost.as_slice(), "{at}");
        }
    }
    let nas = [("/mnt/nas", SHARE)];
    for (fstab, by_hand) in [(&nas[..], &[][..]), (&[], &nas)] {
        let b = planned(&dumped_only(&bios_btrfs(), &[], true, fstab, by_hand));
        assert_eq!(goes(&b, "/mnt/nas/f"), Some("/@rootfs/mnt/nas/f".into()));
        let lost = may_be_lost_under("vda6", "/mnt/nas", &own("/mnt/nas"));
        assert_eq!(warnings(&b), [lost]);
    }

    let usb = [("/mnt/usb", DISK), ("/mnt/usb/in", BOOT)];
    let may_miss = may_be_lost_under("vda6", "/mnt/usb", &own("/mnt/usb"));
    for i in [0, 1] {
        for has_files in [true, false] {
            let t = bios_btrfs();
            if has_files {
                t.file(&format!("{}/f", own("/mnt/usb")), "");
            }
            let v = dumped_only(&t, &["vda"], true, &usb[..i], &usb[i..]);
            let lost = has_files.then_some(&may_miss[..]);
            assert_eq!(warnings(&planned(&v)), lost.as_slice(), "{i}");
        }
    }

    let t = bios_btrfs();
    reformat_tools(&t);
    let v = dumped_only(&t, &["vda"], true, &[], &usb[..1]);
    let b = planned(&reformatted(v, "/", "ext4"));
    assert!(warnings(&b).contains(&&may_miss[..]), "{:?}", b.notes);

    let at = "/run/media/m/USB";
    let b = planned(&dumped_only(
        &bios_btrfs(),
        &["vda"],
        true,
        &[],
        &[(at, DISK)],
    ));
    assert!(!b.notes.iter().any(|n| n.contains(at)), "{:?}", b.notes);
}

/// The dump of a system with what FSTAB and `BY_HAND` mount, where a look under each of
/// UNDER sees the directory /under with these FILES, and no other look sees any; and
/// what it warns of files hidden under a mount, and of others.
fn hidden(
    files: &[String],
    fstab: &[Mounted<'_>],
    by_hand: &[Mounted<'_>],
    under: &[&str],
) -> (Value, Vec<String>, Vec<String>) {
    let t = bios_btrfs();
    t.dir("/under/c/d");
    for f in files {
        t.file(&format!("/under/{f}"), "");
    }
    let runner = mounted(
        &t,
        ",",
        &["@data", "@home", "@/.snapshots", "@rootfs/srv/x"],
        fstab,
        by_hand,
    );
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let sys = under.iter().fold(sys, |s, at| s.with_beneath(at, "/under"));
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    let said = v.arr_at(&["warnings"]).iter().filter_map(Value::as_str);
    let said = said.map(String::from);
    let (its, others) = said.partition(|w| w.contains(" hidden under a mount"));
    (v, its, others)
}

/// The dump warns of the files under a second place of a subvolume: that is not
/// fstab's, or else the first by path.  A report has nothing of the files.
#[test]
fn a_dump_warns_of_files_under_a_second_mount() {
    let said = |at: &str, files: &str| {
        format!("{at} has {files} hidden under a mount. Unmount it and back up again.")
    };
    let files = ["secret.jpg", "a/secret.png", "a/b/secret.raw"].map(String::from);
    let at = "/home/quentin/photos";
    for (fstab, by_hand, second) in [
        (&["/data"][..], &["/mnt/photos"][..], "/mnt/photos"),
        (&["/srv/data"], &["/mnt/a"], "/mnt/a"),
        (&[], &["/mnt/a", "/mnt/b"], "/mnt/b"),
        (&[], &["/srv", "/srv/in/b"], "/srv/in/b"),
        (&["/data"], &[at], at),
    ] {
        let of = |all: &[&'static str]| all.iter().map(|at| (*at, "@data")).collect::<Vec<_>>();
        let (fstab, by_hand) = (of(fstab), of(by_hand));
        let all: Vec<&str> = fstab.iter().chain(&by_hand).map(|(at, _)| *at).collect();
        let (v, its, others) = hidden(&files, &fstab, &by_hand, &all);
        assert_eq!(its, [said(second, "3 files")]);
        let report = crate::redact::redact(&v).0.compact();
        assert!(report.contains("has 3 files hidden under a mount"));
        assert!(!report.contains("secret") && !report.contains("quentin"));
        // No view of it: nothing is said of that.
        let without = hidden(&files, &fstab, &by_hand, &[]);
        assert_eq!((without.1, without.2), (vec![], others));
    }

    let (fstab, by_hand) = ([("/data", "@data")], [("/mnt/b", "@data")]);
    for (n, how_many) in [
        (0, None),
        (1, Some("1 file")),
        (1000, Some("1000 files")),
        (1001, Some("1000 or more files")),
    ] {
        let files: Vec<String> = (0..n).map(|i| format!("a/{i}")).collect();
        let its = hidden(&files, &fstab, &by_hand, &["/mnt/b"]).1;
        assert_eq!(its, how_many.map(|f| said("/mnt/b", f)).as_slice());
    }
}

/// It says nothing in everyday cases, whatever is under the mounts: snapper's, and
/// Timeshift's (twice, as after a crash), a chroot's, a container's, a bind's, a USB
/// drive's, a memory filesystem's, or that of a subvolume which is there without it too.
/// Under what a chroot is on there is nothing.
#[test]
fn a_dump_is_quiet_of_everyday_mounts() {
    let home = ("/home", "@home");
    let data = ("/data", "@data");
    let docker = "/var/lib/docker/btrfs";
    let of_docker = format!("@rootfs/{docker}");
    let chroot = [
        ("/mnt/r", "@rootfs"),
        ("/mnt/r/boot", BOOT),
        ("/mnt/r/home", "@home"),
    ];
    for (fstab, by_hand) in [
        (vec![home, ("/.snapshots", "@/.snapshots")], &[][..]),
        (
            vec![home],
            &[(TIMESHIFT, ""), ("/run/timeshift/9/backup", "")],
        ),
        (vec![home], &chroot),
        (
            vec![("/data", "@rootfs/srv/x")],
            &[("/srv/x", "@rootfs/srv/x")],
        ),
        (
            vec![home],
            &[("/srv/x/merged", MERGED), (docker, &of_docker)],
        ),
        (
            vec![home, data],
            &[("/srv/a", "@data//films"), ("/srv/b", "@data//films")],
        ),
        (vec![home], &[("/media/m/USB", DISK), ("/mnt/usb", DISK)]),
        (
            vec![home],
            &[("/run", MEMORY), ("/tmp", MEMORY), ("/tmp/b", "@home")],
        ),
    ] {
        let all = fstab.iter().chain(by_hand).map(|(at, _)| *at);
        let under: Vec<&str> = all.filter(|at| *at != "/mnt/r").collect();
        let its = hidden(&["f".to_string()], &fstab, by_hand, &under).1;
        assert_eq!(its, [""; 0], "{by_hand:?}");
    }
}

/// The command names the snapshot that is restored, by its ID or not at all, and is
/// the archiver's own.
#[test]
fn the_command_for_files_under_a_mount() {
    let t = bios_btrfs();
    let v = dumped_only(&t, &["vda"], true, &[], &[("/mnt/usb", DISK)]);
    let own = "/mnt/top/@rootfs/mnt/usb";
    let ask = ", SNAPSHOT the ID of the backup you restored";
    let rustic = |of: &str| {
        format!(
            "rustic-bko -r REPOSITORY restore --numeric-id --target-metadata {of}{own} /mnt/usb"
        )
    };
    for (args, which, command) in [
        (&[][..], ask, rustic("SNAPSHOT:")),
        (
            &["--snapshot", "latest:/tree"],
            ask,
            rustic("SNAPSHOT:/tree"),
        ),
        (&["--snapshot", "0a1b2c3d"], "", rustic("0a1b2c3d:")),
        (
            &["--snapshot", "0a1b2c3d:/tree/"],
            "",
            rustic("0a1b2c3d:/tree"),
        ),
        (
            &["--snapshot", "0a1b2c3d", "--archiver", "/opt/restic-bko"],
            "",
            format!(
                "/opt/restic-bko -r REPOSITORY restore --target-metadata 0a1b2c3d:{own} --target /mnt/usb"
            ),
        ),
    ] {
        let b = planned_with(&v, &[&["--repo", "/r"], args].concat());
        let end = format!("(REPOSITORY is the backup's{which}): `{command}`");
        let [w] = warnings(&b)[..] else {
            panic!("{:?}", b.notes)
        };
        assert!(w.ends_with(&end), "{w}");
    }
}

/// The dump is silent where the restore puts the files back by itself: fstab has the
/// second place, and one that shows them too.  Not where one of the two is mounted by
/// hand, or where nothing shows them.
#[test]
fn a_dump_is_silent_of_files_that_come_back() {
    let (data, second, top) = (("/data", "@data"), ("/srv/d", "@data"), ("/mnt/top", ""));
    let own = "/mnt/top/@rootfs/srv/d/f";
    for (fstab, by_hand, is_said) in [
        (vec![data, second, top], vec![], false),
        (vec![data, second], vec![top], true),
        (vec![data, top], vec![second], true),
        (vec![data, second], vec![], true),
    ] {
        let t = bios_btrfs();
        t.file(own, "").file("/under/f", "");
        let sys = Sys::new(
            t.root(),
            Box::new(mounted(&t, ",", &["@data"], &fstab, &by_hand)),
            true,
        );
        let sys = sys.with_beneath("/srv/d", "/under");
        let os = crate::osrel::read(&sys);
        let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
        let said = v.arr_at(&["warnings"]).iter().filter_map(Value::as_str);
        let said = said
            .filter(|w| w.starts_with("/srv/d has 1 file hidden"))
            .count();
        assert_eq!(said == 1, is_said, "{by_hand:?}");
        let b = planned(&v);
        if !is_said {
            assert_eq!(goes(&b, own), Some("/@rootfs/srv/d/f".into()));
        }
    }
}

/// Of the filesystem that is mounted by hand at SECOND, the first of `BY_HAND`, too,
/// the backup's files there are left out of the restore, and NOTE says so; all
/// that it has elsewhere goes where it was.  T is a `bios_btrfs`.
fn left_out_around(
    t: &Tree,
    subvolumes: &[&str],
    fstab: &[Mounted<'_>],
    by_hand: &[Mounted<'_>],
    note: &str,
) -> Built {
    let v = dumped_of(t, ",", subvolumes, fstab, by_hand);
    let b = planned(&v);
    let second = by_hand[0].0;
    assert_eq!(goes(&b, &format!("{second}/f")), None, "{second}");
    assert!(goes(&b, second).is_some(), "{second}");
    for at in sources(&v) {
        if at != second && !is_below(at, second) {
            let its = format!("{}/f", at.trim_end_matches('/'));
            assert!(goes(&b, &its).is_some(), "{at}");
        }
    }
    assert!(b.notes.iter().any(|n| n == note), "{:?}", b.notes);
    b
}

/// `mount --rbind / /mnt/r`: all of it is in the backup at its own places, but
/// what that is mounted over.
#[test]
fn the_whole_system_mounted_again() {
    let (two, fstab) = (["@home"], [("/home", "@home")]);
    let by_hand = [
        ("/mnt/r", "@rootfs"),
        ("/mnt/r/boot", BOOT),
        ("/mnt/r/home", "@home"),
    ];
    let was = planned(&dumped(&two, &fstab, &[]));
    let its = "/mnt/r/mnt/r/f";
    for (has, but, to, warning) in [
        (
            its,
            "and what the backup has under /mnt/r is left out, but for the files, if any, that the directory /mnt/r has under that mount, which are in /mnt/r/mnt/r",
            Some(format!("/@rootfs{its}")),
            Some(misplaced("/mnt/r", "/mnt/r/mnt/r")),
        ),
        ("/f", "/mnt/r left an empty directory", None, None),
    ] {
        let note = format!(
            "the btrfs on vda6 was mounted at / and at /mnt/r when backed up: its files are restored at / only, {but} (the restored system mounts it again where it wants it)"
        );
        let t = bios_btrfs();
        t.file(has, "");
        let b = left_out_around(&t, &two, &fstab, &by_hand, &note);
        for stage in Stage::ALL.into_iter().filter(|x| *x != Stage::Restore) {
            assert_eq!(text(&b, stage), text(&was, stage), "{stage:?}");
        }
        for p in ["etc", "boot", "boot/f", "home", "home/f"] {
            assert_eq!(goes(&b, &format!("/mnt/r/{p}")), None, "{p}");
        }
        assert_eq!(goes(&b, its), to);
        assert_eq!(warnings(&b), warning.as_slice());
    }
}

/// A subvolume, and an ext4, at a second place with another mounted below: that
/// one's files alone are restored there, but not what is left out below it.
#[test]
fn a_second_place_with_something_mounted_below_it() {
    for (what, name, below) in [
        ("@data", "btrfs on vda6", DISK),
        (DISK, "ext4 on sdk1", "@data"),
    ] {
        let fstab = [("/data", what), ("/home", "@home")];
        let by_hand = [
            ("/srv/b", what),
            ("/srv/b/in/x", below),
            ("/srv/b/in/x/h", "@home"),
        ];
        let note = format!(
            "the {name} was mounted at /data and at /srv/b when backed up: its files are restored at /data only, and what the backup has under /srv/b is left out, but for what was mounted below it, at /srv/b/in/x (the restored system mounts it again where it wants it)"
        );
        let b = left_out_around(&bios_btrfs(), &["@data", "@home"], &fstab, &by_hand, &note);
        assert_eq!(warnings(&b), [""; 0]);
        let its = if below == DISK { "/dev/sdq1" } else { "/@data" };
        assert_eq!(goes(&b, "/srv/b/in/x/f"), Some(format!("{its}/f")));
        assert_eq!(goes(&b, "/srv/b/in/x/h/f"), None);
        assert_eq!(goes(&b, "/srv/b/in/f"), None);
        assert!(!text(&b, Stage::Mount).contains("/srv/b/in/x/h"));
    }
}

/// Files that only the second place shows aren't left out: what is mounted below
/// the first alone hides them there, or they are under a memory filesystem.  Nor
/// are any where the dump doesn't tell of such.
#[test]
fn files_that_only_a_second_place_shows_are_kept() {
    let two = ["@data", "@home"];
    let below = [("/srv/b", "@data"), ("/srv/b/x", "@home")];
    let in_first = |what| [below[0], below[1], ("/data/sub", what)].to_vec();
    let with = |has: &str, by_hand: &[Mounted<'_>]| {
        let t = bios_btrfs();
        if !has.is_empty() {
            t.file(has, "");
        }
        dumped_of(&t, ",", &two, &[("/data", "@data")], by_hand)
    };
    // (`only_seen_at` as an older dump has it: one that had none, and one that had
    // it, but not what `mounts` tells.)
    let with_only = |mut v: Value, only: Option<Vec<Value>>| {
        if let Some(Value::Obj(storage)) = v.at_mut(&["storage"]) {
            storage.retain(|(k, _)| k != crate::covered::ONLY_SEEN_AT);
        }
        if let Some(only) = only {
            v.at_mut(&["storage"])
                .unwrap()
                .put(crate::covered::ONLY_SEEN_AT, only);
        }
        v
    };
    let sub = "/srv/b/sub";
    for (v, places) in [
        (with("/srv/b/sub/f", &in_first(DISK)), sub),
        (with("/srv/b/sub/f", &in_first(MEMORY)), sub),
        (with_only(with("", &below), None), ""),
        (with_only(with("", &in_first(DISK)), Some(vec![])), sub),
    ] {
        let b = planned(&v);
        let kept = kept_for(places, "/data", "/srv/b");
        assert!(b.notes.iter().any(|n| n.ends_with(&kept)), "{:?}", b.notes);
        for p in ["/srv/b/f", "/srv/b/sub/f"] {
            assert_eq!(goes(&b, p), Some(format!("/@rootfs{p}")));
        }
    }
    // Nothing is in that directory.
    for what in [DISK, MEMORY] {
        let b = planned(&with("", &in_first(what)));
        assert_eq!(goes(&b, "/srv/b/sub/f"), None);
        let warns = |n: &&String| n.contains("WARNING") || n.contains("if anything");
        assert_eq!(b.notes.iter().find(warns), None);
    }
    // The first is on the second.
    let on_it = ("/srv/b/in", "@data");
    let plan = |by_hand: &[Mounted<'_>]| {
        let t = bios_btrfs();
        t.file("/srv/b/sub/f", "");
        let line = "/dev/vda6 /srv/b/in btrfs defaults,subvol=/@data 0 0\n";
        let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap() + line;
        t.file("/etc/fstab", fstab);
        planned(&dumped_of(&t, ",", &two, &[], by_hand))
    };
    let b = plan(&[below[0], on_it, ("/srv/b/in/sub", DISK)]);
    let to = goes(&b, "/srv/b/sub/f");
    assert_eq!(to, Some("/@rootfs/srv/b/sub/f".into()));
    let b = plan(&[below[0], on_it, below[1]]);
    assert_eq!(goes(&b, "/srv/b/sub/f"), None);
    assert_eq!(goes(&b, "/srv/b/in/sub/f"), Some("/@data/sub/f".into()));
    // The memory filesystem at both.
    let mut both = in_first(MEMORY);
    both.push(("/srv/b/sub", MEMORY));
    let b = planned(&dumped(&two, &[("/data", "@data")], &both));
    assert_eq!(goes(&b, "/srv/b/sub/f"), None);
}

/// Nor is anything left out where the second place shows a directory that the
/// first doesn't, or where that isn't sure: something else is mounted at the
/// first, or was at the second before that hid it, or is at the second alone.
#[test]
fn a_second_place_that_may_show_more_is_kept() {
    let (data, home) = (("/data", "@data"), ("/home", "@home"));
    let (b, x) = (("/srv/b", "@data"), ("/srv/b/x", "@home"));
    let (first, second) = ("/data/sub", "/srv/b/sub");
    let machines: [(&[Mounted<'_>], &[Mounted<'_>], &str); 12] = [
        // Hidden at the second.
        (&[data, (first, DISK)], &[(second, "@home"), b, x], "f"),
        (
            &[data, (first, DISK), home],
            &[(second, "@home//u"), b, x],
            "f",
        ),
        (&[data], &[b, x, (first, AUTO)], "f"),
        (&[data], &[b, x, (first, OVERLAY)], "f"),
        // Only directories.
        (&[data], &[b, x, (first, MEMORY)], "d/"),
        // At the second alone.
        (&[data], &[b, x, (second, MEMORY)], "f"),
        (&[data], &[b, x, (second, OVERLAY)], "f"),
        (&[data], &[b, x, (first, DISK), (second, MEMORY)], "f"),
        // The same, over a directory with nothing in it.
        (
            &[data],
            &[b, x, (second, MEMORY), ("/srv/b/sub/in", BOOT)],
            "f",
        ),
        // At a bind too, which a backup may not have.
        (
            &[data],
            &[b, x, ("/opt/o", "@data//sub"), (first, DISK)],
            "f",
        ),
        // A directory that a mount hides at its own place.
        (
            &[data, home, ("/home/u", DISK)],
            &[b, x, (second, "@home//u")],
            "f",
        ),
        (
            &[data, home],
            &[b, x, (second, "@home//u/v"), ("/home/u", MEMORY)],
            "f",
        ),
    ];
    let plan = |fstab: &[Mounted<'_>], by_hand: &[Mounted<'_>], has: &str| {
        let t = bios_btrfs();
        match has.strip_suffix('/') {
            Some(dir) => t.dir(&format!("{second}/{dir}")),
            None if has.is_empty() => &t,
            None => t.file(&format!("{second}/{has}"), ""),
        };
        planned(&dumped_of(&t, ",", &["@data", "@home"], fstab, by_hand))
    };
    for (fstab, by_hand, has) in machines {
        let b = plan(fstab, by_hand, has);
        let kept = kept_for(second, "/data", "/srv/b");
        let is_said = b.notes.iter().any(|n| n.ends_with(&kept));
        assert!(is_said, "{by_hand:?} {:?}", b.notes);
        for p in ["/srv/b/f", "/srv/b/sub/f"] {
            assert_eq!(goes(&b, p), Some(format!("/@rootfs{p}")), "{by_hand:?}");
        }
    }
    // The top level: what it has of / that /srv/b hides there is left out of the
    // first as another view of /.
    let top = [("/srv/b", ""), ("/srv/b/x", "@home")];
    let its = "/srv/b/@rootfs/srv/b/f";
    let its_plan = |has: &str| {
        let t = bios_btrfs();
        if !has.is_empty() {
            t.file(has, "");
        }
        planned(&dumped_of(&t, ",", &["@home"], &[("/data", "")], &top))
    };
    let b_of_top = its_plan(its);
    assert_eq!(goes(&b_of_top, its), Some(format!("/@rootfs{its}")));
    let kept = kept_for("/srv/b/@rootfs/srv/b", "/data", "/srv/b");
    let is_said = b_of_top.notes.iter().any(|n| n.ends_with(&kept));
    assert!(is_said, "{:?}", b_of_top.notes);
    assert_eq!(goes(&its_plan(""), its), None);
    // The directory there is empty, or it is at its own place as well; or another
    // view of the first is in what is mounted below it.
    let below = ("/srv/b/in", DISK);
    let machines: [(&[Mounted<'_>], &[Mounted<'_>]); 6] = [
        (&[data, (first, DISK)], &[(second, "@home"), b, x]),
        (
            &[data, home, ("/home/u", DISK)],
            &[b, x, (second, "@home//u")],
        ),
        (&[data, ("/data/top", "")], &[b, ("/srv/b/top", "")]),
        (&[data], &[b, x, (first, AUTO)]),
        (&[data], &[b, x, (second, MEMORY)]),
        (&[data, home], &[b, below, (second, "@home//u")]),
    ];
    for (fstab, by_hand) in machines {
        let b = plan(fstab, by_hand, "");
        assert_eq!(goes(&b, "/srv/b/sub/f"), None, "{by_hand:?}");
    }
}

/// The layouts that installers make, and Timeshift while it runs: the root's
/// subvolume, the others, and where those are mounted.
const TIMESHIFT: &str = "/run/timeshift/2311/backup";
type Usual = (
    &'static str,
    &'static [&'static str],
    &'static [Mounted<'static>],
);
const USUAL: [Usual; 6] = [
    // Fedora, as it is and with more.
    (
        "root",
        &["home", "root/var/lib/portables"],
        &[("/home", "home")],
    ),
    (
        "root",
        &["home", "root/var/lib/portables", "d", "x"],
        &[("/home", "home"), ("/srv/d", "d"), ("/srv/x", "x")],
    ),
    // openSUSE.
    (
        "@/.snapshots/1/snapshot",
        &[
            "@",
            "@/var",
            "@/usr/local",
            "@/srv",
            "@/root",
            "@/opt",
            "@/home",
            "@/.snapshots",
            "@/.snapshots/2/snapshot",
            "@/var/lib/machines",
        ],
        &[
            ("/.snapshots", "@/.snapshots"),
            ("/home", "@/home"),
            ("/opt", "@/opt"),
            ("/root", "@/root"),
            ("/srv", "@/srv"),
            ("/usr/local", "@/usr/local"),
            ("/var", "@/var"),
        ],
    ),
    // Ubuntu.
    ("@", &["@home"], &[("/home", "@home")]),
    // Arch.
    (
        "@",
        &[
            "@home",
            "@log",
            "@pkg",
            "@.snapshots",
            "@/var/lib/portables",
            "@/var/lib/machines",
        ],
        &[
            ("/home", "@home"),
            ("/var/log", "@log"),
            ("/var/cache/pacman/pkg", "@pkg"),
            ("/.snapshots", "@.snapshots"),
        ],
    ),
    // Timeshift.
    (
        "@",
        &[
            "@home",
            "timeshift-btrfs/snapshots/2026-12-01_00-00-01/@",
            "timeshift-btrfs/snapshots/2026-12-01_00-00-01/@home",
        ],
        &[("/home", "@home"), (TIMESHIFT, "")],
    ),
];

/// What /mnt/r has of / after `mount --rbind / /mnt/r`, or for a chroot with binds,
/// with some of what is mounted on / in it too, or all.
fn again_at_mnt_r(root: &'static str, on_root: &[Mounted<'_>]) -> [Vec<(String, String)>; 4] {
    let own = |(at, what): &Mounted<'_>| (format!("/mnt/r{at}"), (*what).to_string());
    let boot = [("/boot", BOOT)];
    let chroot = [("/dev", "devtmpfs"), ("/proc", "proc"), ("/sys", "sysfs")];
    let of = |all: &[&[Mounted<'_>]]| {
        let its = all.concat();
        let bind = [("/mnt/r".to_string(), root.to_string())].into_iter();
        bind.chain(its.iter().map(own)).collect()
    };
    [
        of(&[&boot, &chroot[..1], on_root]),
        of(&[&chroot]),
        of(&[&chroot, &boot]),
        of(&[&chroot, &boot, &on_root[..1]]),
    ]
}

/// A usual system whose / was mounted again when backed up, as `mount --rbind` does
/// or for a chroot, has the files of / once in the backup's plan: nothing is in what
/// is hidden there, but for a directory in the disk's own /run.  Another disk (the
/// one that has the backup) makes no difference, whether the dump leaves it out or
/// not, nor does it in /run.
#[test]
fn a_usual_system_mounted_again_comes_back_once() {
    for (root, subvolumes, fstab) in USUAL {
        for (disk, at) in [
            ("", ""),
            ("in", "/mnt/repo"),
            ("out", "/mnt/repo"),
            ("in", "/run/media/m/USB"),
            ("out", "/run/media/m/USB"),
            ("in", "/run/timeshift/1/backup"),
        ] {
            let repo = [("/run", MEMORY), (at, DISK)];
            let more = if disk.is_empty() {
                &repo[..1]
            } else {
                &repo[..]
            };
            let mut on_root = [fstab, more].concat();
            on_root.sort_unstable();
            for again in again_at_mnt_r(root, &on_root) {
                let again: Vec<Mounted<'_>> = again.iter().map(|(p, x)| (&p[..], &x[..])).collect();
                let (own, by_tool): (Vec<_>, Vec<_>) =
                    fstab.iter().partition(|(at, _)| *at != TIMESHIFT);
                let by_hand = [more, &by_tool, &again[..]].concat();
                let t = rooted_in(root);
                t.dir("/mnt/r/run/lock");
                let mut runner = mounted(&t, ",", subvolumes, &own, &by_hand);
                for (at, _) in fstab {
                    runner = runner
                        .with(&format!("btrfs property get -t i {at}"), "")
                        .with(&format!("btrfs property get -t s {at}"), "ro=false\n")
                        .with(&format!("btrfs property get -t s /mnt/r{at}"), "ro=false\n");
                }
                let sys = Sys::new(t.root(), Box::new(runner), true);
                let os = crate::osrel::read(&sys);
                let only = if disk == "out" { "vda" } else { "" };
                let only: Vec<String> = only.split_terminator(' ').map(String::from).collect();
                let v = crate::report::build_only(&sys, os.as_ref(), "2026-11-04T00:00:00Z", &only);
                let b = planned(&v);
                let what = format!("{root} {disk} {by_hand:?} {:#?}", b.notes);
                assert_eq!(goes(&b, "/etc/f"), Some(format!("/{root}/etc/f")), "{what}");
                assert_eq!(goes(&b, "/mnt/r/etc/f"), None, "{what}");
                for (at, sv) in fstab {
                    let to = [at.to_string(), format!("/mnt/r{at}")];
                    let to = to.iter().filter_map(|at| goes(&b, &format!("{at}/f")));
                    let its = format!("/{sv}/f").replace("//", "/");
                    assert_eq!(to.collect::<Vec<_>>(), [its], "{what}");
                }
                let is_kept = |n: &&String| {
                    n.contains("go into the filesystem below it") || n.contains("WARNING")
                };
                assert_eq!(b.notes.iter().find(is_kept), None, "{what}");
            }
        }
    }
}

/// What the disk's own /run or /tmp has under a memory filesystem is no reason to
/// keep a second place, whatever is mounted on that, and whatever a chroot has there.
/// But other files below /run or /tmp are: what is under a disk alone, or bound
/// there, or on a filesystem whose first place that is.
#[test]
fn only_what_memory_hides_in_run_or_tmp_is_stale() {
    let run = ("/run", MEMORY);
    let (usb, in_tmp) = ("/run/media/m/USB", ("/tmp/usb", DISK));
    let of_root = |more: &[Mounted<'static>]| {
        let again = [("/mnt/r", "@rootfs"), ("/mnt/r/boot", BOOT), run];
        [&again[..], more].concat()
    };
    let plan = |fstab: &[Mounted<'_>], by_hand: &[Mounted<'_>], file: &str| {
        let t = bios_btrfs();
        t.dir("/mnt/r/run/lock").file(file, "");
        let all = ["@home", "@data", "@tmp"];
        planned(&dumped_of(&t, ",", &all, fstab, by_hand))
    };
    for (by_hand, stale) in [
        (of_root(&[("/run/d", "@data")]), "/run"),
        (of_root(&[(usb, DISK), ("/mnt/r/run", MERGED)]), "/run"),
        (of_root(&[("/tmp", MEMORY), in_tmp]), "/run and /tmp"),
    ] {
        let b = plan(&[], &by_hand, "/mnt/r/tmp/a/f");
        assert_eq!(goes(&b, "/mnt/r/etc/f"), None, "{by_hand:?}");
        let seen = format!(" {stale}").replace(" /", " /mnt/r/");
        let more = left_out_with_it(seen.trim_start(), stale);
        let is_said = b.notes.iter().any(|n| n.ends_with(&more));
        assert!(is_said, "{by_hand:?} {:?}", b.notes);
    }

    let (data, bound) = (("/data", "@data"), ("/mnt/r/run/y", "@data//sub"));
    let at_two = |a: Mounted<'static>, more: &[Mounted<'static>]| {
        let both = [run, a, ("/srv/b", a.1), ("/srv/b/x", "@home")];
        [&both[..], more].concat()
    };
    let machines: [(&[Mounted<'_>], Vec<Mounted<'_>>, &str, &str); 6] = [
        (&[], of_root(&[in_tmp]), "/", "/mnt/r/tmp/usb"),
        (&[], of_root(&[("/tmp", DISK)]), "/", "/mnt/r/tmp"),
        (&[("/tmp", "@tmp")], of_root(&[in_tmp]), "/", "/mnt/r/tmp"),
        (
            &[data],
            of_root(&[bound, ("/data", DISK)]),
            "/",
            "/mnt/r/run/y",
        ),
        (
            &[],
            at_two((usb, DISK), &[("/run/media/m/USB/sub", MEMORY)]),
            usb,
            "/srv/b/sub",
        ),
        (
            &[],
            at_two(("/run/d", "@data"), &[("/run/d/sub", DISK)]),
            "/run/d",
            "/srv/b/sub",
        ),
    ];
    for (fstab, by_hand, first, place) in machines {
        let own = format!("{place}/f");
        let b = plan(fstab, &by_hand, &own);
        let second = if first == "/" { "/mnt/r" } else { "/srv/b" };
        let kept = kept_for(place, first, second);
        let is_said = b.notes.iter().any(|n| n.ends_with(&kept));
        assert!(is_said, "{by_hand:?} {:?}", b.notes);
        let to = goes(&b, &own);
        assert_eq!(to, Some(format!("/@rootfs{own}")), "{by_hand:?}");
    }
}

/// A directory bound below the second place, whose filesystem another hides at its
/// own place now, or that directory of it: its files may be in the backup there
/// alone.
#[test]
fn a_bind_below_a_second_place_whose_own_place_shows_another() {
    let (home, data) = (("/home", "@home"), ("/data", "@data"));
    let (b, x) = (("/srv/b", "@home"), ("/srv/b/x", "@x"));
    let (of_data, of_disk) = (("/srv/b/y", "@data//sub"), ("/srv/b/y", "sdk1//sub"));
    let disk = ("/data", DISK);
    let machines: [(&[Mounted<'_>], &[Mounted<'_>]); 5] = [
        (&[home, data], &[b, x, of_data, disk]),
        // Two at one place, and the directory of the upper one hidden.
        (&[home], &[b, x, disk, data, of_data, ("/data/sub", BOOT)]),
        (&[home, disk], &[b, x, of_disk, ("/data", BOOT)]),
        (&[home], &[disk, b, x, of_disk, ("/data", BOOT)]),
        (&[home, data], &[b, x, of_data, ("/data/sub", MEMORY)]),
    ];
    let plan = |fstab: &[Mounted<'_>], by_hand: &[Mounted<'_>]| {
        let t = bios_btrfs();
        t.file("/srv/b/y/f", "").file("/srv/b/y/deep/f", "");
        planned(&dumped_of(
            &t,
            ",",
            &["@home", "@data", "@x"],
            fstab,
            by_hand,
        ))
    };
    for (fstab, by_hand) in machines {
        let b = plan(fstab, by_hand);
        let to = goes(&b, "/srv/b/y/f");
        assert_eq!(to, Some("/@rootfs/srv/b/y/f".into()), "{by_hand:?}");
        let kept = kept_for("/srv/b/y", "/home", "/srv/b");
        let is_said = b.notes.iter().any(|n| n.ends_with(&kept));
        assert!(is_said, "{by_hand:?} {:?}", b.notes);
    }
    let known = plan(&[home], &[b, x, data, of_data]);
    assert_eq!(goes(&known, "/srv/b/y/f"), None);
    // Another bind of it hides a part.
    let other = [("/srv/a", "@data//sub"), ("/srv/a/deep", MEMORY)];
    let b = plan(&[home, data], &[b, x, other[0], of_data, other[1], disk]);
    let kept = kept_for("/srv/b/y/deep", "/home", "/srv/b");
    let is_said = b.notes.iter().any(|n| n.ends_with(&kept));
    assert!(is_said, "{:?}", b.notes);
}

const PODMAN: &str = "/var/lib/containers/storage/overlay";
const IN_PODMAN: &str = "/var/lib/containers/storage/overlay/a/merged";

/// A machine whose / was mounted again at /mnt/r: the lines of fstab but for / and
/// /boot, what else is mounted, what of all that is below /mnt/r too, and the places
/// where only /mnt/r shows what is there.
type Machine<'a> = (
    &'a [Mounted<'a>],
    &'a [Mounted<'a>],
    &'a [Mounted<'a>],
    &'a str,
);

/// Common machines whose / was mounted again: the files that are at both places come
/// back once, and those that only the second shows are named.  A bind of a directory,
/// on another or on itself, hides nothing that the other place shows, nor has a file
/// of /run any that are missed.
#[test]
fn common_machines_with_a_second_place_come_back_once() {
    let (boot, home, var, top) = (
        ("/boot", BOOT),
        ("/home", "@home"),
        ("/var", "@var"),
        ("/mnt/top", ""),
    );
    let (run, tmp, share) = (
        ("/run", MEMORY),
        ("/tmp", MEMORY),
        ("/srv/share", "@home//share"),
    );
    let of_run = ("/etc/resolv.conf", "tmpfs//resolv.conf");
    let of_etc = ("/etc/resolv.conf", "@rootfs//etc/resolv.conf");
    let on_itself = (PODMAN, "@rootfs//var/lib/containers/storage/overlay");
    let podman = (IN_PODMAN, MERGED);
    let machines: [Machine<'_>; 11] = [
        // `mount --rbind / /mnt/r`: as it is, with a bind, with Podman, with the top level.
        (&[home], &[], &[boot, home], ""),
        (&[home], &[share], &[boot, home, share], ""),
        (
            &[home],
            &[on_itself, podman, tmp],
            &[boot, home, on_itself, podman, tmp],
            "",
        ),
        (&[home, var, top], &[tmp], &[boot, home, var, top, tmp], ""),
        // A chroot.
        (&[home], &[run, tmp], &[boot, home], "/run and /tmp"),
        (&[home], &[run, tmp], &[boot, home, of_etc], "/run and /tmp"),
        (&[home], &[run, tmp], &[boot, home, run, of_run], "/tmp"),
        (&[home], &[], &[boot, home, of_run], ""),
        (&[home], &[on_itself], &[boot, home], ""),
        (
            &[home],
            &[on_itself, tmp],
            &[],
            "/boot, /home, /mnt/r and /tmp",
        ),
        (&[home, var, top], &[], &[boot, home, var, top], ""),
    ];
    for (fstab, others, again, only) in machines {
        let again = again.iter().map(|(p, x)| (format!("/mnt/r{p}"), *x));
        let again: Vec<(String, &str)> = again.collect();
        let mut all = others.to_vec();
        all.push(("/mnt/r", "@rootfs"));
        all.extend(again.iter().map(|(p, x)| (&p[..], *x)));
        let t = bios_btrfs();
        let places = [
            "/boot",
            "/home",
            "/mnt/r",
            "/run",
            "/tmp",
            PODMAN,
            IN_PODMAN,
            "/srv/share",
        ];
        for at in places {
            t.file(&format!("{at}/f"), "")
                .file(&format!("/mnt/r{at}/f"), "");
        }
        t.file("/etc/resolv.conf", "")
            .file("/mnt/r/etc/resolv.conf", "");
        let b = planned(&dumped_of(&t, ",", &["@home", "@var"], fstab, &all));
        let what = format!("{fstab:?} {all:?} {:#?}", b.notes);
        for at in places
            .iter()
            .filter(|p| **p != "/mnt/r")
            .chain(&["", "/etc"])
        {
            assert_eq!(goes(&b, &format!("/mnt/r{at}/f")), None, "{at} {what}");
            assert!(goes(&b, &format!("{at}/f")).is_some(), "{at} {what}");
        }
        // (What is under the mount at /mnt/r: let through, or named.)
        let own = goes(&b, "/mnt/r/mnt/r/f");
        assert_eq!(own.is_none(), only.contains("/mnt/r"), "{what}");
        let is_its = |n: &&String| n.contains("was mounted at / and at /mnt/r when");
        let note = b
            .notes
            .iter()
            .find(is_its)
            .unwrap_or_else(|| panic!("{what}"));
        let more = if only.is_empty() {
            "(the restored system mounts it again where it wants it)".to_string()
        } else {
            let seen = format!(" {only}").replace(" /", " /mnt/r/");
            left_out_with_it(seen.trim_start(), only)
        };
        assert!(note.ends_with(&more), "{what}");
    }
}

/// The top level of the btrfs mounted beside its subvolumes: by hand, with Docker,
/// and as Timeshift does.
#[test]
fn a_top_level_beside_its_subvolumes_comes_back_once() {
    let all = ["@home", "@var", "@snapshots"];
    let fstab = [
        ("/home", "@home"),
        ("/var", "@var"),
        ("/.snapshots", "@snapshots"),
    ];
    let docker = "/var/lib/docker/overlay2/a/merged";
    let its = "/mnt/top/@var/lib/docker/overlay2/a/merged";
    let t = bios_btrfs();
    t.file(&format!("{its}/f"), "");
    let b = planned(&dumped_of(
        &t,
        ",",
        &all,
        &fstab,
        &[("/mnt/top", ""), (docker, MERGED)],
    ));
    assert_eq!(goes(&b, "/mnt/top/@var/f"), None);
    assert_eq!(goes(&b, "/mnt/top/f"), Some("/f".into()));
    let said = format!("WARNING: the disk's own files in {docker} were under an overlay");
    let is_it = |n: &&String| n.starts_with(&said) && n.contains(its);
    assert_eq!(b.notes.iter().filter(is_it).count(), 1, "{:?}", b.notes);

    let [home, var, snapshots] = fstab;
    let b = planned(&dumped(
        &all,
        &[home, var, snapshots, ("/mnt/top", "")],
        &[(TIMESHIFT, "")],
    ));
    assert_eq!(goes(&b, "/mnt/top/f"), Some("/f".into()));
    for p in [&format!("{TIMESHIFT}/f"), "/mnt/top/@home/f"] {
        assert_eq!(goes(&b, p), None);
    }
    let warns = |n: &&String| n.contains("if anything") || n.contains("may not have");
    assert_eq!(b.notes.iter().find(warns), None);
}

/// Nor where the dump got no answer from the second place.
#[test]
fn a_second_place_that_doesnt_answer_is_kept() {
    let t = bios_btrfs();
    t.dir("/srv/b/sub");
    let by_hand = [
        ("/srv/b", "@data"),
        ("/srv/b/x", "@home"),
        ("/data/sub", MEMORY),
    ];
    let runner = mounted(
        &t,
        ",",
        &["@data", "@home"],
        &[("/data", "@data")],
        &by_hand,
    );
    let sys = Sys::new(t.root(), Box::new(runner), true).with_hung("/srv/b/sub");
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    let to = goes(&planned(&v), "/srv/b/sub/f");
    assert_eq!(to, Some("/@rootfs/srv/b/sub/f".into()));
}

/// The end of the note of a filesystem at FIRST and SECOND whose files at SECOND are
/// kept, for those at PLACES.
fn kept_for(places: &str, first: &str, second: &str) -> String {
    let doubt = if places.is_empty() {
        "the dump, one of an older bko-holt, doesn't tell".to_string()
    } else {
        format!("what was seen at {places} may not be there")
    };
    format!(
        "restored at {first}, and its files at {second} go into the filesystem below it as well, since {first} may not have all of them: {doubt}. That copy takes space on the target, but it may have files that are nowhere else"
    )
}

/// Of a filesystem at SECOND, at FIRST as well: what follows in its note of the
/// files that are seen at PLACES only, and not at the same ones of FIRST.
fn left_out_with_it(places: &str, of_first: &str) -> String {
    format!(
        ". What was seen at {places}, but not at {of_first} (if anything), is left out as well; to have that, restore it by hand afterwards"
    )
}

/// `mount --rbind / /mnt/r`, twice: the second has another copy in it, which is
/// as sure to have all of / as any, but for the files in /mnt/r itself.
#[test]
fn the_whole_system_mounted_again_in_itself() {
    let fstab = [("/home", "@home")];
    let by_hand = [
        ("/mnt/r", "@rootfs"),
        ("/mnt/r/boot", BOOT),
        ("/mnt/r/home", "@home"),
        ("/mnt/r/mnt/r", "@rootfs"),
        ("/mnt/r/mnt/r/boot", BOOT),
        ("/mnt/r/mnt/r/home", "@home"),
    ];
    let its = "/mnt/r/mnt/r/mnt/r/f";
    let t = bios_btrfs();
    t.file(its, "");
    let b = planned(&dumped_of(&t, ",", &["@home"], &fstab, &by_hand));
    for p in [
        "f",
        "boot/f",
        "home/f",
        "mnt/f",
        "mnt/r/boot/f",
        "mnt/r/home/f",
    ] {
        assert_eq!(goes(&b, &format!("/mnt/r/{p}")), None, "{p}");
    }
    assert_eq!(goes(&b, its), Some(format!("/@rootfs{its}")));
    let own = |n: &&String| n.contains("which are in /mnt/r/mnt/r ");
    assert_eq!(b.notes.iter().find(own), None);
    let lost = misplaced("/mnt/r", "/mnt/r/mnt/r/mnt/r");
    assert_eq!(warnings(&b), [lost]);
    let said = "the btrfs on vda6 was mounted at / and at /mnt/r when backed up: its files are restored at / only, and what the backup has under /mnt/r is left out, but for what was mounted below it, at /mnt/r/mnt/r (the restored system mounts it again where it wants it)";
    assert!(b.notes.iter().any(|n| n == said), "{:?}", b.notes);

    // A disk, with nothing else below.
    let by_hand = [("/data/in", DISK), ("/data/in/in", DISK)];
    let t = bios_btrfs();
    t.file("/data/in/in/in/f", "");
    let b = planned(&dumped_of(&t, ",", &[], &[("/data", DISK)], &by_hand));
    for p in ["/data/in/f", "/data/in/in/f", "/data/in/in/in/f"] {
        assert_eq!(goes(&b, p), None, "{p}");
    }
    let said = |at: &str| {
        format!(
            "the ext4 on sdk1 was mounted at /data and at {at} when backed up: its files are restored at /data only, {at} left an empty directory (the restored system mounts it again where it wants it)"
        )
    };
    let second = said("/data/in/in") + &left_out_with_it("/data/in/in/in", "/data/in");
    for n in [said("/data/in"), second] {
        assert!(b.notes.contains(&n), "{:?}", b.notes);
    }
}

/// A bind of / alone shows the directories that other mounts are over: what is in
/// those is left out with the rest, said.  So is what a memory filesystem on /tmp
/// hides, where all else is mounted below as well.
#[test]
fn what_is_left_out_with_a_second_place_is_said() {
    let fstab = [("/home", "@home")];
    let root = ("/mnt/r", "@rootfs");
    let note = "the btrfs on vda6 was mounted at / and at /mnt/r when backed up: its files are restored at / only, /mnt/r left an empty directory (the restored system mounts it again where it wants it)";
    let b = planned(&dumped(&["@home"], &fstab, &[root]));
    assert!(b.notes.iter().any(|n| n == note), "{:?}", b.notes);
    let t = bios_btrfs();
    for at in ["/mnt/r/boot/f", "/mnt/r/home/f", "/mnt/r/mnt/r/f"] {
        t.file(at, "");
    }
    let b = planned(&dumped_of(&t, ",", &["@home"], &fstab, &[root]));
    assert_eq!(goes(&b, "/mnt/r/home/f"), None);
    let more = left_out_with_it(
        "/mnt/r/boot, /mnt/r/home and /mnt/r/mnt/r",
        "/boot, /home and /mnt/r",
    );
    assert!(
        b.notes.contains(&(note.to_string() + &more)),
        "{:?}",
        b.notes
    );

    let t = bios_btrfs();
    for at in ["/mnt/r/tmp/f", "/mnt/r/var/tmp/a/f", "/mnt/r/mnt/r/f"] {
        t.file(at, "");
    }
    // (Empty, it isn't worth a word.)
    t.dir("/mnt/r/run");
    let by_hand = [
        root,
        ("/mnt/r/boot", BOOT),
        ("/mnt/r/home", "@home"),
        ("/tmp", MEMORY),
        ("/var/tmp", MEMORY),
        ("/run", MEMORY),
    ];
    let b = planned(&dumped_of(&t, ",", &["@home"], &fstab, &by_hand));
    assert_eq!(goes(&b, "/mnt/r/tmp/f"), None);
    let its = "which are in /mnt/r/mnt/r (the restored system mounts it again where it wants it)";
    let more = left_out_with_it("/mnt/r/tmp and /mnt/r/var/tmp", "/tmp and /var/tmp");
    let is_said = b.notes.iter().any(|n| n.ends_with(&format!("{its}{more}")));
    assert!(is_said, "{:?}", b.notes);

    // (What a WARNING tells of isn't said again.)
    let t = bios_btrfs();
    t.file("/srv/b/sub/f", "");
    let by_hand = [("/srv/b", "@data"), ("/data/sub", MEMORY)];
    let b = planned(&dumped_of(
        &t,
        ",",
        &["@data"],
        &[("/data", "@data")],
        &by_hand,
    ));
    let its = b.notes.iter().filter(|n| n.contains("/srv/b/sub"));
    let its: Vec<&String> = its.collect();
    assert!(its.len() == 1 && its[0].starts_with("WARNING"), "{its:?}");
}

/// The dump's list of the files that a memory filesystem hides is of those that a
/// backup has at another place: not of a bind of their directory, nor of what is
/// mounted on such a bind.
#[test]
fn a_bind_is_no_place_of_hidden_files() {
    let t = bios_btrfs();
    for at in ["/data/sub/deep/f", "/srv/b/sub/deep/f", "/opt/o/deep/f"] {
        t.file(at, "");
    }
    let bind = ("/opt/o", "@data//sub");
    let over = [("/opt/o/deep", MEMORY), ("/data/sub", MEMORY)];
    let by_hand = [("/srv/b", "@data"), bind, over[0], over[1]];
    let v = dumped_of(&t, ",", &["@data"], &[("/data", "@data")], &by_hand);
    let all = arr(&v, &["storage", crate::covered::MOUNTED_OVER]).iter();
    let all: Vec<_> = all.map(crate::covered::over).collect();
    let its = ("/data/sub", "a tmpfs".to_string(), vec!["/srv/b/sub"]);
    assert_eq!(all, [its]);
}

/// The top level, mounted by hand too, was hidden by a directory of another
/// subvolume: it doesn't show one mounted elsewhere, whose files come back there.
#[test]
fn a_top_level_that_is_hidden_shows_nothing() {
    for sv in ["@data", "my data"] {
        let by_hand = [("/data", ""), ("/mnt/x", sv), ("/data", "@rootfs//home")];
        let b = planned(&dumped(&["@home", sv], &[], &by_hand));
        assert_eq!(goes(&b, "/mnt/x/f"), Some(format!("/{sv}/f")));
        let its = format!("subvolume {sv} of its btrfs");
        assert!(!b.notes.iter().any(|n| n.contains(&its)), "{:?}", b.notes);
    }
}

/// An older dump has two names that differ only in their white space as one: they
/// are told apart by their IDs.  With none, load refuses.  A subvolume in such a
/// one, or that such a one is in, has its name corrected as well.
#[test]
fn an_older_dumps_list_has_the_names_of_the_mounts() {
    let plan = |subvolumes: &[&str], at: &[Mounted<'_>], has_ids: bool| {
        let v = older(dumped(subvolumes, at, &[])).compact();
        let v = if has_ids {
            v
        } else {
            v.replace("subvolid=", "x=")
        };
        planned_with(&crate::json::parse(&v).unwrap(), &["--repo", "/r"])
    };
    let made = |b: &Built, all: &[&str]| {
        for sv in all {
            assert_eq!(times_made(b, sv), 1, "{sv:?}");
        }
        assert!(b.problems.is_empty(), "{:?}", b.problems);
    };
    let two = ["my data", "my  data", "my\tdata", "my\u{a0}data "];
    let at = [("/srv/a", two[1]), ("/srv/b", two[2]), ("/srv/c", two[3])];
    made(&plan(&two, &at, true), &two);
    made(
        &plan(&two, &[("/srv/d", two[0]), at[0], at[1], at[2]], true),
        &two,
    );
    made(&plan(&two[1..2], &at[..1], false), &two[1..2]);
    for n in [1, 2] {
        let b = plan(&two[..2], &[("/srv/d", two[0]), at[0]][2 - n..], false);
        let said = format!(
            "btrfs {UUID}: the dump, one of an older bko-holt, has the white space in the names of its subvolumes shortened, and doesn't tell which of them is \"my  data\", which was mounted: load can't make it by its name; dump and back up again"
        );
        assert!(b.problems.contains(&said), "{:?}", b.problems);
    }
    let nested = ["my  data", "my  data/in", "my  data/x/in  it"];
    for n in 0..nested.len() {
        let b = plan(&nested, &[("/srv/d", nested[n])], true);
        made(&b, &nested[..2]);
        assert_eq!(times_made(&b, "my  data/x/in  it"), usize::from(n == 2));
    }
    // The default subvolume.
    let mut v = older(dumped(&two[1..2], &at[..1], &[]));
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    let its = |x: &&Value| x.get_str("path") == Some(two[0]);
    let listed = arr(fs, &["subvolumes"]).iter().find(its).cloned();
    fs.put("default_subvolume", listed.unwrap());
    let l = Layout::from_json(v).unwrap();
    let default = ["storage", "btrfs", "0", "default_subvolume", "path"];
    assert_eq!(l.v.str_at(&default), Some(two[1]));
}

/// No list of the restore's files can have a newline in a name, nor does `btrfs
/// subvolume list` tell where such a name ends: refused, before the erase, where
/// fstab has it mounted.  One mounted by hand alone isn't mounted, said; nor is one
/// whose name an older dump leaves open.
#[test]
fn a_newline_in_the_name_of_a_subvolume() {
    let b = |v: &Value| planned_with(v, &["--repo", "/r"]).problems;
    let v = dumped(&["my\ndata"], &[("/srv/d", "my\ndata")], &[]);
    let said = format!(
        "btrfs {UUID}: its subvolume \"my\\ndata\" has a newline in its name: load can't restore it; rename it on the source, then dump and back up again"
    );
    assert_eq!(b(&v), [&said[..]]);
    assert_eq!(b(&older(v.clone())), [&said[..]]);
    let warnings = arr(&v, &["warnings"]).iter().filter_map(Value::as_str);
    assert!(
        warnings
            .into_iter()
            .any(|w| w.contains("has a newline in its name"))
    );

    let by_id = v
        .compact()
        .replace("defaults,subvol=/my\\\\012data", "subvolid=257");
    assert_ne!(by_id, v.compact());
    assert_eq!(b(&crate::json::parse(&by_id).unwrap()), [&said[..]]);
    // (/ is mounted without a line too.)
    let t = rooted_in("my\\012data");
    t.file("/etc/fstab", "");
    assert!(b(&dumped_of(&t, ",", &[], &[], &[])).contains(&said));

    let two = ["my data", "my  data"];
    let by_hand = |sv: &str| dumped(&[&[sv][..], &two].concat(), &[], &[("/srv/d", sv)]);
    let v = by_hand("my\ndata");
    let warnings = arr(&v, &["warnings"]).iter().filter_map(Value::as_str);
    assert_eq!(warnings.filter(|w| w.contains("newline")).count(), 0);
    let unclear = older(by_hand(two[1])).compact().replace("subvolid=", "x=");
    let unclear = crate::json::parse(&unclear).unwrap();
    for (v, name) in [
        (&v, "my\\ndata"),
        (&older(v.clone()), "my\\ndata"),
        (&unclear, two[1]),
    ] {
        let b = planned(v);
        let said = format!(
            "its subvolume {name} isn't one the dump lists for the filesystem; what the backup has under /srv/d goes into the filesystem below it"
        );
        assert!(b.notes.iter().any(|n| n.ends_with(&said)), "{:?}", b.notes);
        assert_eq!(goes(&b, "/srv/d/f"), Some("/@rootfs/srv/d/f".into()));
        assert!(!text(&b, Stage::Mount).contains("/srv/d"));
    }
}

/// A snapshot: its path, and what it is one of.
type Of<'a> = (&'a str, &'a str);

/// `dumped`, where SNAPSHOTS, each of a subvolume before it, are read-only ones.
fn with_snapshots(
    live: &[&str],
    snapshots: &[Of<'_>],
    fstab: &[Mounted<'_>],
    by_hand: &[Mounted<'_>],
) -> Value {
    let all: Vec<&str> = { live.iter().copied() }
        .chain(snapshots.iter().map(|x| x.0))
        .collect();
    let mut v = dumped(&all, fstab, by_hand);
    let subs = v.at_mut(&["storage", "btrfs", "0", "subvolumes"]).unwrap();
    let subs = subs.as_array_mut().unwrap();
    let is = |s: &Value, path: &str| {
        let its = s.get_str("path").unwrap();
        its.strip_prefix("<FS_TREE>/").unwrap_or(its) == path
    };
    for (path, of) in snapshots {
        let of = subs.iter().find(|s| is(s, of)).unwrap();
        let of = of.get_str("uuid").unwrap().to_string();
        let s = subs.iter_mut().find(|s| is(s, path)).unwrap();
        s.put("parent_uuid", of);
        s.put("readonly", true);
    }
    v
}

/// What B's snapshot steps make: of what, and fill from where in the backup.
fn snapshots_made(b: &Built) -> Vec<(String, String, String)> {
    let steps = |verb: &str| {
        let both = [Stage::Restore, Stage::Snapshots].into_iter();
        let its = both.flat_map(|s| b.stage(s)).map(|c| &c.argv);
        let its = its.filter(|a| a.len() > 5 && a[1] == "btrfs-snapshot" && a[2] == verb);
        its.cloned().collect::<Vec<_>>()
    };
    let of = |a: &[String], flag: &str| {
        let at = a.iter().position(|x| x == flag);
        at.map(|i| a[i + 1].clone()).unwrap_or_default()
    };
    let bases = steps("make");
    let fills = steps("fill").into_iter();
    let one = |a: Vec<String>| {
        let base = bases.iter().find(|m| m[4] == a[4]);
        let from = of(&a, "--from").replace("latest:", "");
        (
            a[4].clone(),
            base.map_or(String::new(), |m| of(m, "--base")),
            from,
        )
    };
    fills.map(one).collect()
}

fn made(all: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
    let own = |x: &(&str, &str, &str)| (x.0.to_string(), x.1.to_string(), x.2.to_string());
    all.iter().map(own).collect()
}

/// A snapshot that is made as one, and was mounted at two places: filled once, from
/// fstab's place, else the first; what the backup has at the other is left out.
#[test]
fn a_snapshot_at_two_places_is_made_once() {
    let snap = ["@old", "@old, of may"];
    for name in snap {
        let of = [(name, "@data")];
        for fstab in [
            &[("/data", "@data"), ("/mnt/old", name)][..],
            &[("/data", "@data"), ("/media/x", name)],
            &[("/data", "@data")],
        ] {
            let hand = [("/mnt/a", name), ("/mnt/z", name)];
            let by_hand = if fstab.len() == 1 {
                &hand[..]
            } else {
                &hand[1..]
            };
            let first = fstab.get(1).map_or("/mnt/a", |x| x.0);
            let b = planned(&with_snapshots(&["@data"], &of, fstab, by_hand));
            assert_eq!(
                snapshots_made(&b),
                made(&[(name, "@data", first)]),
                "{first}"
            );
            for at in [first, "/mnt/z"] {
                assert_eq!(goes(&b, &format!("{at}/f")), None, "{at}");
            }
            assert_eq!(goes(&b, "/data/f"), Some("/@data/f".into()));
            assert_eq!(times_made(&b, name), 0);
        }
    }
}

/// Of a chain the one that fstab needs is made first, of the live subvolume, and the one
/// that it is a copy of from that; and each is filled from its own place, whatever is in
/// the names.
#[test]
fn a_chain_of_names_with_spaces_and_commas() {
    let (one, two, three) = ("@s/a, b", "@s/a", "@s/a b,ro");
    let v = with_snapshots(
        &["@da ta,x", "@s"],
        &[(one, "@da ta,x"), (two, one), (three, two)],
        &[("/data", "@da ta,x"), ("/mnt/th ree", three)],
        &[("/mnt/top", "")],
    );
    let b = planned(&v);
    let its = [
        (three, "@da ta,x", "/mnt/th ree"),
        (one, "@da ta,x", "/mnt/top/@s/a, b"),
        (two, three, "/mnt/top/@s/a"),
    ];
    let mut got = snapshots_made(&b);
    got.sort();
    let mut its = made(&its);
    its.sort();
    assert_eq!(got, its);
    assert_eq!(goes(&b, "/data/f"), Some("/@da ta,x/f".into()));
    for at in ["/mnt/th ree/f", "/mnt/top/@s/a/f", "/mnt/top/@da ta,x/f"] {
        assert_eq!(goes(&b, at), None, "{at}");
    }
}

/// A drive that was mounted in a snapshot gets its files.  In the first place the
/// snapshot is a full copy, as the restore has to have it before the drive; in a
/// second one that is left out, it is a snapshot all the same.
#[test]
fn a_drive_mounted_in_a_snapshot() {
    let (data, old) = (("/data", "@data"), ("/mnt/old", "@old"));
    let plan = |by_hand: &[Mounted<'_>]| {
        planned(&with_snapshots(
            &["@data"],
            &[("@old", "@data")],
            &[data, old],
            by_hand,
        ))
    };
    let b = plan(&[("/mnt/old/usb", DISK)]);
    assert_eq!(snapshots_made(&b), []);
    assert_eq!(goes(&b, "/mnt/old/f"), Some("/@old/f".into()));
    assert_eq!(goes(&b, "/mnt/old/usb/f"), Some("/dev/sdq1/f".into()));
    let b = plan(&[("/srv/b", "@old"), ("/srv/b/usb", DISK)]);
    assert_eq!(snapshots_made(&b), made(&[("@old", "@data", "/mnt/old")]));
    assert_eq!(goes(&b, "/srv/b/f"), None);
    assert_eq!(goes(&b, "/srv/b/usb/f"), Some("/dev/sdq1/f".into()));
}
