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
use super::{arr, bios_btrfs, bios_btrfs_runner, run, s};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::{Built, Cmd};
use crate::load::layout::Layout;
use crate::load::reformat;
use crate::load::shared::glob_literal;
use crate::mounts::last_value;
use crate::testutil::Tree;

/// A mount: where, and what: a subvolume of the system's btrfs ("" is its top
/// level), only a directory of one ("@data//films"), or one of `OTHERS`.
type Mounted<'a> = (&'a str, &'a str);

/// The ext4 of a second disk.
const DISK: &str = "sdk1";
/// The system's own at /boot.
const BOOT: &str = "vda1";
/// A memory filesystem.
const MEMORY: &str = "tmpfs";

/// What isn't of the system's btrfs, each as mountinfo has it.
const OTHERS: [(&str, &str, &str); 3] = [
    (DISK, "8:161", "ext4 /dev/sdk1"),
    (BOOT, "254:1", "ext4 /dev/vda1"),
    (MEMORY, "0:90", "tmpfs tmpfs"),
];

/// S as fstab and the kernel write it.
fn escaped(s: &str) -> String {
    let s = s.replace('\\', "\\134").replace(' ', "\\040");
    s.replace('\t', "\\011")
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
    if fstab.iter().chain(by_hand).any(|(_, what)| *what == DISK) {
        let img = mbr_disk(&ext4(0x33, "data"));
        t.disk("sdk", "8:160", &img, 512)
            .partition("sdk", DISK, "8:161", 1, START, SECTORS, &img);
    }
    let all = [&["@rootfs"], subvolumes].concat();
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

    let mut table = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    let mut mounted = vec![(26, "/")];
    for (n, (at, what)) in (30..).zip(fstab.iter().chain(by_hand)) {
        // (Of two at one place, the later is on the other.)
        let on = mounted.iter();
        let on = on.filter(|(_, dir)| dir == at || is_below(at, dir));
        let (on, _) = on.max_by_key(|(_, dir)| dir.len()).unwrap();
        let dir = escaped(at);
        table += &if let Some((_, number, of)) = OTHERS.iter().find(|(x, ..)| x == what) {
            format!("{n} {on} {number} / {dir} rw,relatime - {of} rw\n")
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
    run(t, true, runner)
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

/// Dump V as bko-holt made it before it read those escapes: a subvolume that has
/// one in its name, or a comma, was taken for a directory of a mount that shows
/// it too, and what V says of any was cut at a comma.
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
/// shows it: one that a line of fstab has for a mount point, though that wasn't
/// mounted, is empty as a rule, so nothing is said to be missed.
#[test]
fn a_mount_point_in_such_a_name() {
    for sv in ["plain", "my home"] {
        let plan = |lines: &str| {
            let t = bios_btrfs();
            let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap() + lines;
            t.file("/etc/fstab", fstab);
            let fstab = [("/data", "@data"), ("/srv/h", sv), ("/mnt/top", "")];
            let by_hand = [("/srv/h/var/lib", "@data")];
            planned(&dumped_of(&t, ",", &[sv, "@data"], &fstab, &by_hand))
        };
        let missed = |b: &Built| {
            let of = format!("under /mnt/top/{sv}/var/lib (if anything) is left out");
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

/// Of the filesystem that is mounted by hand at SECOND, the first of `BY_HAND`, too,
/// the backup's files there are left out of the restore, and NOTE says so; all
/// that it has elsewhere goes where it was.
fn left_out_around(
    subvolumes: &[&str],
    fstab: &[Mounted<'_>],
    by_hand: &[Mounted<'_>],
    note: &str,
) -> Built {
    let v = dumped(subvolumes, fstab, by_hand);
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
    assert!(
        !b.notes.iter().any(|n| n.contains("WARNING")),
        "{:?}",
        b.notes
    );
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
    let note = "the btrfs on vda6 was mounted at / and at /mnt/r when backed up: its files are restored at / only, and what the backup has under /mnt/r is left out, but for the files, if any, that the directory /mnt/r has under that mount, which are in /mnt/r/mnt/r (the restored system mounts it again where it wants it)";
    let b = left_out_around(&two, &fstab, &by_hand, note);
    let was = planned(&dumped(&two, &fstab, &[]));
    for stage in Stage::ALL.into_iter().filter(|x| *x != Stage::Restore) {
        assert_eq!(text(&b, stage), text(&was, stage), "{stage:?}");
    }
    for p in ["etc", "boot", "boot/f", "home", "home/f"] {
        assert_eq!(goes(&b, &format!("/mnt/r/{p}")), None, "{p}");
    }
    let under = goes(&b, "/mnt/r/mnt/r/f");
    assert_eq!(under, Some("/@rootfs/mnt/r/mnt/r/f".into()));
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
        let b = left_out_around(&["@data", "@home"], &fstab, &by_hand, &note);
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
    let kept = "restored at /data, and its files at /srv/b go into the filesystem below it as well, since /srv/b/x is mounted below it";
    let below = [("/srv/b", "@data"), ("/srv/b/x", "@home")];
    let in_first = |what| [below[0], below[1], ("/data/sub", what)].to_vec();
    let t = bios_btrfs();
    t.file("/srv/b/sub/f", "");
    let mut old = dumped(&two, &[("/data", "@data")], &below);
    if let Some(Value::Obj(storage)) = old.at_mut(&["storage"]) {
        storage.retain(|(k, _)| k != crate::covered::RECORDED);
    }
    for v in [
        dumped(&two, &[("/data", "@data")], &in_first(DISK)),
        dumped_of(&t, ",", &two, &[("/data", "@data")], &in_first(MEMORY)),
        old,
    ] {
        let b = planned(&v);
        assert!(b.notes.iter().any(|n| n.ends_with(kept)), "{:?}", b.notes);
        for p in ["/srv/b/f", "/srv/b/sub/f"] {
            assert_eq!(goes(&b, p), Some(format!("/@rootfs{p}")));
        }
    }
    // The memory filesystem at both.
    let mut both = in_first(MEMORY);
    both.push(("/srv/b/sub", MEMORY));
    let b = planned(&dumped(&two, &[("/data", "@data")], &both));
    assert_eq!(goes(&b, "/srv/b/sub/f"), None);
}
