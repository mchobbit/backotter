//! Mounted snapshots (docs/design/btrfs-snapshots.md, "Mounted snapshots"):
//! what the plan makes of one, and what its scripts do.

use crate::json::{Value, parse};
use crate::load::Stage;
use crate::load::commands::{Built, Cmd, build};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;

const TS: &str = "timeshift-btrfs/snapshots/2026-11-15_10-00-01/@";
const TOP: &str = "/run/bko-holt/btrfs/b7b7b7b7-0000-4000-8000-000000000003";

/// A subvolume: its ID, its path, what it is a snapshot of (an ID, 0: of
/// nothing), and whether it is read-only.
type Sv<'a> = (u64, &'a str, u64, bool);

fn arr<'a>(v: &'a mut Value, path: &[&str]) -> &'a mut Vec<Value> {
    v.at_mut(path).unwrap().as_array_mut().unwrap()
}

/// A mount of the btrfs at AT, of its subvolume SV, and its backup source.
fn mounted(v: &mut Value, at: &str, sv: &str) {
    let m = format!(
        r#"{{"target": "{at}", "source": "/dev/vda3", "fstype": "btrfs", "device": "vda3", "root": "/{sv}", "options": "rw,relatime", "super_options": "rw,subvol=/{sv}"}}"#
    );
    arr(v, &["storage", "mounts"]).push(parse(&m).unwrap());
    let s = format!(
        r#"{{"path": "{at}", "from": "{at}", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/{sv}"}}"#
    );
    arr(v, &["storage", "backup_sources"]).push(parse(&s).unwrap());
}

/// A line of fstab for the btrfs.
fn line(v: &mut Value, file: &str, opts: &str) {
    let l = format!(
        r#"{{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "{file}", "type": "btrfs", "options": "{opts}", "freq": 0, "passno": 0, "resolves_to": "vda3"}}"#
    );
    arr(v, &["storage", "fstab"]).push(parse(&l).unwrap());
}

/// `bios_mbr`, its btrfs with @rootfs (ID 256) at / and SUBS, mounted
/// AT (a place, a subvolume), by lines of fstab with LINES' options.
fn layout(subs: &[Sv<'_>], at: &[(&str, &str)], lines: &[(&str, &str)]) -> Value {
    let mut v = parse(&sample::bios_mbr()).unwrap();
    let root = &mut arr(&mut v, &["storage", "btrfs", "0", "subvolumes"])[0];
    root.put("uuid", "u256");
    root.put("gen", 900u64);
    for (id, path, of, ro) in subs {
        let of = if *of == 0 {
            "null".into()
        } else {
            format!(r#""u{of}""#)
        };
        let sv = format!(
            r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{path}", "uuid": "u{id}", "parent_uuid": {of}, "readonly": {ro}}}"#
        );
        arr(&mut v, &["storage", "btrfs", "0", "subvolumes"]).push(parse(&sv).unwrap());
    }
    v.at_mut(&["storage"])
        .unwrap()
        .put("backup_sources", Value::Arr(vec![]));
    mounted(&mut v, "/", "@rootfs");
    let boot = r#"{"path": "/boot", "from": "/boot", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null}"#;
    arr(&mut v, &["storage", "backup_sources"]).push(parse(boot).unwrap());
    for (p, sv) in at {
        mounted(&mut v, p, sv);
    }
    for (file, opts) in lines {
        line(&mut v, file, opts);
    }
    v
}

fn plan(v: &Value, extra: &[&str]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let crate::load::Parsed::Run(o) = crate::load::parse_args(&a).unwrap() else {
        unreachable!()
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "vdb".into())],
        ..Mapping::default()
    };
    let b = build(&l, &o, &m);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    b
}

fn repo_plan(v: &Value) -> Built {
    plan(v, &["--repo", "/r"])
}

fn text(cmds: &[Cmd]) -> String {
    cmds.iter().map(Cmd::shell).collect()
}

/// (a): Timeshift's snapshot of @rootfs on a line of fstab.
fn timeshift() -> Value {
    layout(
        &[(257, "@home", 0, false), (258, TS, 256, false)],
        &[("/home", "@home"), ("/mnt/old", TS)],
        &[
            ("/home", "subvol=@home"),
            ("/mnt/old", &format!("subvol={TS}")),
        ],
    )
}

/// (b): a read-only snapshot of @home, mounted by hand.
fn by_hand() -> Value {
    layout(
        &[(257, "@home", 0, false), (258, "@home_old", 257, true)],
        &[("/home", "@home"), ("/mnt/old", "@home_old")],
        &[("/home", "subvol=@home")],
    )
}

/// A and B write the same, stage for stage.
fn same_plan(a: &Built, b: &Built) {
    for st in Stage::ALL {
        assert_eq!(text(a.stage(st)), text(b.stage(st)), "{st:?}");
    }
}

/// Two read-only snapshots of @home, below /mnt.
pub(crate) fn two_snapshots() -> Value {
    layout(
        &[
            (257, "@home", 0, false),
            (258, "@a", 257, true),
            (259, "@b", 257, true),
        ],
        &[("/home", "@home"), ("/mnt/a", "@a"), ("/mnt/b", "@b")],
        &[
            ("/home", "subvol=@home"),
            ("/mnt/a", "subvol=@a"),
            ("/mnt/b", "subvol=@b"),
        ],
    )
}

/// B's restore stage from the first step that has WHAT on.
fn from<'a>(b: &'a Built, what: &str) -> &'a [Cmd] {
    let r = b.stage(Stage::Restore);
    let at = r.iter().position(|c| c.shell().contains(what));
    &r[at.unwrap_or_else(|| panic!("no {what} in\n{}", text(r)))..]
}

/// Which step of B's restore stage has WHAT, and that only one has.
fn at(b: &Built, what: &str) -> usize {
    let r = b.stage(Stage::Restore).iter().enumerate();
    let mut its = r.filter(|(_, c)| c.shell().contains(what)).map(|(i, _)| i);
    let first = its.next();
    assert_eq!(its.next(), None, "{what} twice");
    first.unwrap_or_else(|| panic!("no {what} in\n{}", text(b.stage(Stage::Restore))))
}

fn globs(b: &Built) -> Vec<String> {
    let file = b.stage(Stage::Restore).iter();
    let mut file = file.filter(|c| {
        c.write
            .as_deref()
            .is_some_and(|w| w.ends_with("/restore.globs"))
    });
    let text = file
        .next()
        .and_then(|c| c.stdin.clone())
        .unwrap_or_default();
    text.lines().map(str::to_string).collect()
}

fn note<'a>(b: &'a Built, what: &str) -> &'a str {
    let n = b.notes.iter().find(|n| n.contains(what));
    n.unwrap_or_else(|| panic!("no {what} in {:?}", b.notes))
}

/// The arguments of the step that fills SUB (`FILL`): whether it always reads
/// back, --clone-from's value, the places it looks at first, below TOP, and the
/// archiver's.
fn fill<'a>(b: &'a Built, sub: &str) -> (&'a str, &'a str, Vec<String>, &'a [String]) {
    let its = |c: &&Cmd| c.argv.last() == Some(&format!("{TOP}/{sub}")) && c.archiver;
    let c = b.stage(Stage::Restore).iter().find(its).unwrap();
    let a = &c.argv[4..];
    let n: usize = a[5].parse().unwrap();
    let places = a[6..6 + n].iter().map(|p| p[TOP.len()..].to_string());
    assert_eq!(a[6 + n], "--run");
    (&a[1], &a[2], places.collect(), &a[7 + n..])
}

/// (a) `format` and `mount` leave it out, and so does the main restore, its
/// directory in the filesystem below with it; then it is made from what it is a
/// snapshot of, with its ID, filled, and mounted as fstab says.
#[test]
fn a_timeshift_snapshot_of_fstabs() {
    let b = repo_plan(&timeshift());
    assert!(!text(b.stage(Stage::Format)).contains("timeshift"));
    let m = text(b.stage(Stage::Mount));
    assert!(!m.contains("\nmount -t btrfs -o subvol=timeshift"), "{m}");
    assert!(
        m.contains("not made yet") && m.contains("mkdir -p /mnt/bko-target/mnt/old\n"),
        "{m}"
    );
    assert_eq!(globs(&b)[..2], ["!/mnt/old", "!/mnt/old/**"]);
    let snapshot = format!("sh {TOP}/{TS} {TOP}/@rootfs ");
    let mounted = "sh /mnt/bko-target/mnt/old --run mount -t btrfs -o";
    let order = [
        at(
            &b,
            "btrfs-read-back.b7b7b7b7-0000-4000-8000-000000000003 /dev/vdb3 ",
        ),
        at(&b, "restore.globs latest /mnt/bko-target"),
        at(&b, "mount -t btrfs -o subvolid=5,noatime /dev/vdb3 "),
        at(&b, &snapshot),
        at(&b, &format!("latest:/mnt/old {TOP}/{TS}")),
        at(&b, mounted),
        at(&b, "atimes.before.gz.part"),
    ];
    assert!(order.is_sorted(), "{order:?}");
    let c = &from(&b, &snapshot)[0];
    assert!(
        c.shell().contains("(ID 258, as on the source)"),
        "{}",
        c.shell()
    );
    let (always, clone_from, _, a) = fill(&b, TS);
    assert_eq!(
        (always, clone_from),
        ("", format!("/={TOP}/@rootfs").as_str())
    );
    assert!(a.contains(&"--exact".to_string()) && !a.contains(&"--target-metadata".to_string()));
    assert!(text(b.stage(Stage::Restore)).contains("no restore --exact"));
    assert!(!b.notes.iter().any(|n| n.contains(TS)), "{:?}", b.notes);
    assert_eq!(b.mounted_later, ["/mnt/bko-target/mnt/old"]);
    assert!(
        b.mount_points
            .contains(&"/mnt/bko-target/mnt/old".to_string())
    );
}

/// (b) Read-only, by hand, from @home: read-only again, once it is filled and
/// before it is mounted, and the boot stage has nothing to do for it.
#[test]
fn a_read_only_snapshot_by_hand() {
    let b = repo_plan(&by_hand());
    let ro = format!("btrfs property set -ts {TOP}/@home_old ro true");
    let order = [
        at(&b, &format!("sh {TOP}/@home_old {TOP}/@home ")),
        at(&b, &format!("latest:/mnt/old {TOP}/@home_old")),
        at(&b, &ro),
        at(&b, "sh /mnt/bko-target/mnt/old --run mount"),
    ];
    assert!(order.is_sorted(), "{order:?}");
    assert!(!text(b.stage(Stage::Boot)).contains("@home_old"));
    assert_eq!(fill(&b, "@home_old").1, format!("/home={TOP}/@home"));
    // An earlier attempt's is writable for the stage.
    assert!(at(&b, "@home_old; do if [ -d") < order[0]);
}

/// (c) What the system starts from is no snapshot to make later, whatever its
/// record says: the root after a rollback, read-only as a transactional
/// system's slot, and /usr.
#[test]
fn what_the_system_starts_from_is_live() {
    let old = |v: &Value| plan(v, &["--repo", "/r", "--btrfs-snapshots", "copy"]);
    for ro in [false, true] {
        let mut v = layout(&[(257, "@old", 0, false)], &[("/mnt/old", "@old")], &[]);
        let root = &mut arr(&mut v, &["storage", "btrfs", "0", "subvolumes"])[0];
        root.put("parent_uuid", "u257");
        root.put("readonly", ro);
        same_plan(&repo_plan(&v), &old(&v));
    }
    let v = layout(
        &[(257, "@usr", 256, true)],
        &[("/usr", "@usr")],
        &[("/usr", "subvol=@usr")],
    );
    same_plan(&repo_plan(&v), &old(&v));
}

/// The root was put back from a Timeshift snapshot, itself taken of the @rootfs
/// before: the snapshot is what the live one was made from, not the other way
/// round, and one more step away through a snapshot that isn't made.
#[test]
fn the_live_one_may_be_made_from_the_snapshot() {
    let gone = "timeshift-btrfs/snapshots/2026-11-14_10-00-01/@";
    let mut v = layout(
        &[(257, TS, 0, false), (258, gone, 257, false)],
        &[("/mnt/old", TS)],
        &[("/mnt/old", &format!("subvol={TS}"))],
    );
    let root = &mut arr(&mut v, &["storage", "btrfs", "0", "subvolumes"])[0];
    root.put("parent_uuid", "u258");
    let b = repo_plan(&v);
    assert!(!text(&[b.stage(Stage::Format), b.stage(Stage::Restore)].concat()).contains(gone));
    at(&b, &format!("sh {TOP}/{TS} {TOP}/@rootfs "));
    // The root is live, read-only or not.
    let mut v = timeshift();
    arr(&mut v, &["storage", "btrfs", "0", "subvolumes"])[0].put("readonly", true);
    at(&repo_plan(&v), &format!("sh {TOP}/{TS} {TOP}/@rootfs "));
}

/// @var is made by format, after which 258 is taken: another ID, said, where
/// nothing goes by it.  Where something does, it is filled in place, made and
/// mounted as any subvolume, before the snapshots, and that is said.
#[test]
fn an_id_that_cant_be_kept() {
    let with = |opts: &str| {
        layout(
            &[
                (257, "@home", 0, false),
                (258, TS, 256, false),
                (262, "@var", 0, false),
            ],
            &[("/home", "@home"), ("/mnt/old", TS), ("/var", "@var")],
            &[
                ("/home", "subvol=@home"),
                ("/mnt/old", opts),
                ("/var", "subvol=@var"),
            ],
        )
    };
    let by_path = format!("subvol={TS}");
    let b = repo_plan(&with(&by_path));
    assert!(
        note(&b, TS).contains("ID 258 on the source, 263 here"),
        "{:?}",
        b.notes
    );
    at(&b, &format!("sh {TOP}/{TS} {TOP}/@rootfs "));
    let filled = |v: &Value, why: &str| {
        let b = repo_plan(v);
        assert!(note(&b, "filled in place").contains(why), "{:?}", b.notes);
        // (The landing check has it on its own filesystem.)
        assert!(
            !b.notes.iter().any(|n| n.contains("WARNING")),
            "{:?}",
            b.notes
        );
        let format = text(b.stage(Stage::Format));
        assert!(
            format.contains(&format!("snapshot {TOP}/@rootfs {TOP}/{TS}")),
            "{format}"
        );
        let m = text(b.stage(Stage::Mount));
        assert!(m.contains(" /dev/vdb3 /mnt/bko-target/mnt/old\n") && !m.contains("not made yet"));
        let r = text(b.stage(Stage::Restore));
        assert!(
            !r.contains("btrfs subvolume snapshot") && r.contains("no restore --exact"),
            "{r}"
        );
        let g = globs(&b);
        assert!(
            g.contains(&"!/mnt/old/**".into()) && !g.contains(&"!/mnt/old".into()),
            "{g:?}"
        );
        assert_eq!(fill(&b, TS).1, format!("/={TOP}/@rootfs"));
        assert!(b.mounted_later.is_empty());
    };
    filled(
        &with("subvolid=258"),
        "fstab's line for /mnt/old goes by that",
    );
    let mut v = with(&by_path);
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put("default_subvolume", parse(r#"{"id": 258}"#).unwrap());
    filled(&v, "it is the default subvolume");
    let mut v = with(&by_path);
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put("quota_enabled", true);
    fs.put(
        "qgroups",
        parse(r#"[{"qgroupid": "0/258", "parents": [], "max_referenced": 1000}]"#).unwrap(),
    );
    filled(&v, "its qgroup 0/258 has a limit");
    // (Format has quotas on then, as nothing takes an ID after it.)
    let b = repo_plan(&v);
    assert!(text(b.stage(Stage::Format)).contains("btrfs quota enable"));
    assert!(!text(b.stage(Stage::Restore)).contains("btrfs quota enable"));
    let mut v = with(&by_path);
    arr(&mut v, &["storage", "fstab"]).retain(|l| l.get_str("file") != Some("/mnt/old"));
    filled(&v, "no line of fstab");
    // Read-only: boot makes it so, and a restore again takes that back first.
    arr(&mut v, &["storage", "btrfs", "0", "subvolumes"])[2].put("readonly", true);
    let b = repo_plan(&v);
    let r = b.stage(Stage::Restore).iter().position(|c| {
        let t = c.shell();
        t.contains(&format!("for d in {TOP}/{TS};")) && t.contains("ro false")
    });
    assert!(
        r.is_some_and(|r| r < at(&b, " latest /mnt/bko-target")),
        "{}",
        text(b.stage(Stage::Restore))
    );
    let boot = text(b.stage(Stage::Boot));
    assert!(
        boot.contains(&format!("btrfs property set -ts {TOP}/{TS} ro true")),
        "{boot}"
    );
}

/// A line that goes by the ID, which is kept: made as a snapshot.
#[test]
fn a_line_by_an_id_that_is_kept() {
    let mut v = timeshift();
    arr(&mut v, &["storage", "fstab"]).retain(|l| l.get_str("file") != Some("/mnt/old"));
    line(&mut v, "/mnt/old", "subvolid=258");
    let b = repo_plan(&v);
    at(&b, &format!("sh {TOP}/{TS} {TOP}/@rootfs "));
    assert_eq!(b.mounted_later.len(), 1);
}

/// A snapshot that isn't mounted, of the mounted one: after it, from it.
#[test]
fn a_snapshot_of_the_mounted_snapshot() {
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@home_old", 257, true),
            (259, "@older", 258, true),
        ],
        &[
            ("/home", "@home"),
            ("/mnt/old", "@home_old"),
            ("/mnt/top", ""),
        ],
        &[("/home", "subvol=@home")],
    );
    let b = repo_plan(&v);
    let second = format!("btrfs subvolume snapshot {TOP}/@home_old ");
    assert!(at(&b, &format!("sh {TOP}/@home_old {TOP}/@home ")) < at(&b, &second));
    assert!(
        from(&b, &second)[0]
            .shell()
            .contains(&format!("--clone-from /mnt/old={TOP}/@home_old"))
    );
}

/// What can't be shared is restored in full, by the same commands as with
/// `--btrfs-snapshots copy`, and each time the reason is said, once.
#[test]
fn in_doubt_a_full_copy() {
    let same = |v: &Value, why: &str| {
        let (b, old) = (
            repo_plan(v),
            plan(v, &["--repo", "/r", "--btrfs-snapshots", "copy"]),
        );
        for st in [Stage::Format, Stage::Mount, Stage::Boot] {
            assert_eq!(text(b.stage(st)), text(old.stage(st)), "{why}: {st:?}");
        }
        let its: Vec<_> = b.notes.iter().filter(|n| n.contains("full copy")).collect();
        assert!(
            its.len() == 1 && its[0].contains(why),
            "{why}: {:?}",
            b.notes
        );
    };
    // Mounted at a second place too, by another line.  (By hand, that one is
    // left out of the restore.)
    let mut v = timeshift();
    mounted(&mut v, "/mnt/again", TS);
    at(&repo_plan(&v), &format!("sh {TOP}/{TS} {TOP}/@rootfs "));
    line(&mut v, "/mnt/again", &format!("subvol={TS}"));
    same(&v, "mounted at /mnt/again too");
    // Another subvolume nested in it; a mount below it.
    let inner = format!("{TS}/var");
    let v = layout(
        &[(258, TS, 256, false), (259, &inner, 0, false)],
        &[("/mnt/old", TS)],
        &[("/mnt/old", &format!("subvol={TS}"))],
    );
    same(&v, "/var is nested in it");
    let mut v = timeshift();
    let disk = r#"{"target": "/mnt/old/usb", "source": "/dev/sdz1", "fstype": "ext4", "device": null, "root": "/", "options": "rw", "super_options": "rw"}"#;
    arr(&mut v, &["storage", "mounts"]).push(parse(disk).unwrap());
    let source = r#"{"path": "/mnt/old/usb", "from": null, "device": null, "fstype": "ext4", "source": "/dev/sdz1", "subvol": null}"#;
    arr(&mut v, &["storage", "backup_sources"]).push(parse(source).unwrap());
    same(&v, "/mnt/old/usb is mounted below it");
    // Not read by the backup, or as something else.
    let mut v = timeshift();
    arr(&mut v, &["storage", "backup_sources"]).retain(|s| s.get_str("path") != Some("/mnt/old"));
    same(&v, "doesn't say that the backup read it there");
    let mut v = timeshift();
    arr(&mut v, &["storage", "backup_sources"])[3].put("subvol", "/@other");
    same(&v, "doesn't say that the backup read it there");
    // Which of two is what it was taken of can't be told.
    let mut v = timeshift();
    arr(&mut v, &["storage", "btrfs", "0", "subvolumes"])[1].put("uuid", "u256");
    same(&v, "subvolumes have one UUID");
    // Nothing live that it is linked to: what it was taken of is no more, or
    // is mounted nowhere.
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@a", 299, true),
            (259, "@b", 299, true),
        ],
        &[("/home", "@home"), ("/mnt/a", "@a"), ("/mnt/b", "@b")],
        &[("/home", "subvol=@home")],
    );
    let b = repo_plan(&v);
    assert_eq!(
        b.notes
            .iter()
            .filter(|n| n.contains("no live subvolume"))
            .count(),
        2,
        "{:?}",
        b.notes
    );
}

/// A writable subvolume with a parent may be somebody's working copy, and a
/// read-only one that is linked to nothing no snapshot: as before, unsaid.
#[test]
fn a_writable_copy_is_live() {
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@work", 257, false),
            (259, "@iso", 0, true),
        ],
        &[
            ("/home", "@home"),
            ("/mnt/work", "@work"),
            ("/mnt/iso", "@iso"),
        ],
        &[("/home", "subvol=@home"), ("/mnt/work", "subvol=@work")],
    );
    let (b, old) = (
        repo_plan(&v),
        plan(&v, &["--repo", "/r", "--btrfs-snapshots", "copy"]),
    );
    same_plan(&b, &old);
    assert_eq!(b.notes, old.notes);
}

/// `copy` as before this: format makes it, from what it is a snapshot of, it is
/// mounted, and the main restore fills it.
#[test]
fn copy_has_format_make_it() {
    let b = plan(&timeshift(), &["--repo", "/r", "--btrfs-snapshots", "copy"]);
    let f = text(b.stage(Stage::Format));
    assert!(
        f.contains(&format!(
            "btrfs subvolume snapshot {TOP}/@rootfs {TOP}/{TS}\n"
        )),
        "{f}"
    );
    assert!(text(b.stage(Stage::Mount)).contains(" /dev/vdb3 /mnt/bko-target/mnt/old\n"));
    assert!(globs(&b).is_empty() && b.mounted_later.is_empty());
    assert!(!text(b.stage(Stage::Restore)).contains("--exact"));
}

/// Without --repo somebody else restores: the note names it, as any shared
/// snapshot, and says what to do.
#[test]
fn without_a_repository() {
    let b = plan(&timeshift(), &[]);
    let n = note(&b, "--btrfs-snapshots copy");
    assert!(n.contains(TS), "{n}");
}

/// A subdirectory of the snapshot as the backup's root, and a mount point with
/// a pattern's characters.
#[test]
fn a_path_in_the_backup_and_a_pattern_in_a_name() {
    let v = layout(
        &[(257, "@home", 0, false), (258, "@old", 257, true)],
        &[("/home", "@home"), ("/mnt/o[l]d", "@old")],
        &[("/home", "subvol=@home")],
    );
    let b = plan(&v, &["--repo", "/r", "--snapshot", "1a2b3c4d:/data"]);
    assert_eq!(globs(&b)[..2], [r"!/mnt/o\[l\]d", r"!/mnt/o\[l\]d/**"]);
    let (_, clone_from, _, a) = fill(&b, "@old");
    assert_eq!(clone_from, format!("/data/home={TOP}/@home"));
    assert!(a.contains(&"1a2b3c4d:/data/mnt/o[l]d".to_string()), "{a:?}");
}

/// A snapshot that fstab mounts as what may be a working part of the system is
/// restored as the live ones are: filled in place before any snapshot, and its
/// failure is the stage's.  One of Timeshift's or snapper's, or below /mnt,
/// isn't, nor a read-only one on a line with `nofail` or `noauto`.
#[test]
fn what_fstab_mounts_as_a_part_is_live() {
    let by = |place: &str, opts: &str| {
        layout(
            &[
                (257, "@home", 0, false),
                (258, "@a", 257, true),
                (259, "@b", 257, true),
            ],
            &[("/home", "@home"), ("/mnt/a", "@a"), (place, "@b")],
            &[
                ("/home", "subvol=@home"),
                ("/mnt/a", "subvol=@a"),
                (place, &format!("subvol=@b{opts}")),
            ],
        )
    };
    let b = repo_plan(&by("/srv/www", ""));
    assert!(note(&b, "@b (at /srv/www)").contains("maybe as a working part"));
    let r = b.stage(Stage::Restore);
    let (www, a) = (filled_at(&b, "@b"), filled_at(&b, "@a"));
    assert!(www < a && r[www].late.is_none() && r[a].late.is_some());
    for (place, opts) in [
        ("/media/b", ""),
        ("/srv/www", ",nofail"),
        ("/srv/www", ",noauto"),
    ] {
        let b = repo_plan(&by(place, opts));
        assert!(
            b.stage(Stage::Restore)[filled_at(&b, "@b")].late.is_some(),
            "{place}{opts}"
        );
        assert_eq!(b.mounted_later.len(), 2, "{place}{opts}");
    }
    // (Timeshift's, writable, wherever the line has it.)
    let v = layout(
        &[(258, TS, 256, false)],
        &[("/srv/old", TS)],
        &[("/srv/old", &format!("subvol={TS}"))],
    );
    let b = repo_plan(&v);
    assert_eq!(b.mounted_later.len(), 1);
    assert!(b.stage(Stage::Restore)[filled_at(&b, TS)].late.is_some());
}

/// Where the step that fills SUB is.
fn filled_at(b: &Built, sub: &str) -> usize {
    let its = |c: &Cmd| c.archiver && c.argv.last() == Some(&format!("{TOP}/{sub}"));
    b.stage(Stage::Restore).iter().position(its).unwrap()
}

/// Whose failure ends the stage: that of what the restored system may start
/// from, the default subvolume and what it is made from, not another
/// snapshot's.
#[test]
fn the_default_subvolume_is_live() {
    let v = |default: u64| {
        let mut v = layout(
            &[
                (258, "@s/1", 256, true),
                (259, "@s/2", 258, true),
                (260, "@s/3", 256, true),
            ],
            &[("/mnt/top", "")],
            &[],
        );
        let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
        fs.put(
            "default_subvolume",
            parse(&format!(r#"{{"id": {default}}}"#)).unwrap(),
        );
        v
    };
    let marked = |b: &Built| -> Vec<bool> {
        let its = |n: &str| at(b, &format!("d={TOP}/@s/{n};"));
        ["1", "2", "3"]
            .map(|n| b.stage(Stage::Restore)[its(n)].late.is_some())
            .to_vec()
    };
    assert_eq!(marked(&repo_plan(&v(5))), [true, true, true]);
    assert_eq!(marked(&repo_plan(&v(259))), [false, false, true]);
    // The top level's mount is for a live one too then.
    let opens = |b: &Built| {
        let mut its = b
            .stage(Stage::Restore)
            .iter()
            .filter(|c| c.argv.first().is_some_and(|p| p == "mount"));
        its.next().unwrap().late.is_some()
    };
    assert!(opens(&repo_plan(&v(5))) && !opens(&repo_plan(&v(259))));
}

/// @data is mounted below the place of @s/1, a snapshot that isn't mounted: its
/// files come back with the snapshot's only.  The live system isn't whole
/// without them, so a failure of that one ends the stage.
#[test]
fn one_with_a_mount_below_is_live() {
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@s", 0, false),
            (259, "@s/1", 257, true),
            (260, "@s/2", 257, true),
            (261, "@data", 0, false),
        ],
        &[
            ("/home", "@home"),
            ("/snaps", "@s"),
            ("/snaps/1/user", "@data"),
        ],
        &[
            ("/home", "subvol=@home"),
            ("/snaps", "subvol=@s"),
            ("/snaps/1/user", "subvol=@data"),
        ],
    );
    let b = repo_plan(&v);
    let is_late = |n: &str| {
        let its = at(&b, &format!("d={TOP}/@s/{n};"));
        b.stage(Stage::Restore)[its].late.is_some()
    };
    assert!(!is_late("1") && is_late("2"));
}

/// Where the system goes by images or slots of its own, no snapshot is known
/// not to be one: a failure ends the stage, as before.
#[test]
fn any_may_be_a_slot() {
    for (os, is_late) in [("kdelinux", false), ("tumbleweed", true)] {
        let p = format!("{}/tests/corpus/{os}/src.json", env!("CARGO_MANIFEST_DIR"));
        let b = repo_plan(&parse(&std::fs::read_to_string(p).unwrap()).unwrap());
        let r = b.stage(Stage::Restore);
        assert!(text(r).contains("--clone-from"), "{os}");
        assert_eq!(r.iter().any(|c| c.late.is_some()), is_late, "{os}");
    }
}

/// Where a live subvolume may hold what the backup hasn't at that path: below
/// other mounts and what the main restore leaves out; not where the very
/// subvolume that lies there is mounted.  Written from two places: always.
#[test]
fn where_a_wrong_file_could_be_cloned() {
    let b = repo_plan(&timeshift());
    let r = |p: &str| format!("/@rootfs/{p}");
    assert_eq!(
        fill(&b, TS).2,
        [r(".bko-holt"), r("boot"), r("home"), r("mnt/old")]
    );
    // The top level too, where every subvolume shows again: the mount points
    // below an alias are let through, so what /home hides in the root is
    // restored there.
    let mut v = timeshift();
    mounted(&mut v, "/mnt/top", "");
    let b = repo_plan(&v);
    let (always, _, places, _) = fill(&b, TS);
    assert_eq!(always, "");
    assert!(
        places.contains(&r("home")) && places.contains(&r("mnt/top")),
        "{places:?}"
    );
    // @rootfs/srv is mounted at /srv, its own place: the backup has it there.
    let mut v = layout(
        &[(257, "@rootfs/srv", 0, false), (258, TS, 256, false)],
        &[("/srv", "@rootfs/srv"), ("/mnt/old", TS)],
        &[
            ("/srv", "subvol=@rootfs/srv"),
            ("/mnt/old", &format!("subvol={TS}")),
        ],
    );
    let b = repo_plan(&v);
    let (always, _, places, _) = fill(&b, TS);
    assert_eq!(
        (always, places),
        ("", vec![r(".bko-holt"), r("boot"), r("mnt/old")])
    );
    // By two lines of fstab: written from two places.
    mounted(&mut v, "/mnt/srv", "@rootfs/srv");
    line(&mut v, "/mnt/srv", "subvol=@rootfs/srv");
    let b = repo_plan(&v);
    let (always, _, places, _) = fill(&b, TS);
    assert_eq!((always, places.len()), ("always", 0));
}

/// The same, asked directly, for what those layouts don't have.
#[test]
fn what_is_sure_to_be_the_backups() {
    use super::{Mount, Own, Plan, Shared};
    let live = ("/srv/w".to_string(), "@w".to_string());
    let own = |readonly| Own {
        path: "@w/old".into(),
        id: Some(300),
        at: "/mnt/old".into(),
        live: live.clone(),
        readonly,
        is_part: false,
    };
    let mounts = vec![Mount {
        target: "/srv/w".into(),
        subvol: "@w".into(),
    }];
    let plan = Plan {
        mounts,
        ..Plan::default()
    };
    let ask = |p: &Plan, globs: &[&str]| {
        let globs: Vec<String> = globs.iter().map(ToString::to_string).collect();
        p.unsure_places(&live, "@old", &["/srv/w/in".to_string()], &globs)
    };
    let places = |p: &[&str]| Some(p.iter().map(ToString::to_string).collect::<Vec<_>>());
    assert_eq!(ask(&plan, &[]), places(&["@w/in"]));
    assert_eq!(
        ask(&plan, &["!/srv/w/x/**", "!/home/**", "/srv/w/x/y"]),
        places(&["@w/in", "@w/x"])
    );
    // The live subvolume isn't written from its own place: by an alias that is
    // let through, or not at all, or that can't be told.
    assert_eq!(
        ask(
            &Plan {
                written_twice: true,
                ..plan.clone()
            },
            &[]
        ),
        None
    );
    for g in ["!/srv/w", "!/srv/**", "!/s*"] {
        assert_eq!(ask(&plan, &[g]), None, "{g}");
    }
    // Another mounted snapshot lies in it, and is left out there: what the
    // backup has of it is from its own mount, a moment later if it is
    // writable.
    for readonly in [true, false] {
        let its = if readonly {
            places(&["@w/in"])
        } else {
            places(&["@w/in", "@w/old"])
        };
        let shared = vec![Shared {
            mounted: true,
            ..super::of_own(&own(readonly))
        }];
        let p = Plan {
            shared,
            ..plan.clone()
        };
        assert_eq!(ask(&p, &["!/srv/w/old/**"]), its, "{readonly}");
        let p = Plan {
            filled: vec![own(readonly)],
            ..plan.clone()
        };
        assert_eq!(ask(&p, &["!/srv/w/old/**"]), its, "{readonly}");
    }
}

// ---- the scripts ---------------------------------------------------------

/// A directory with a plan's paths below it, and programs that stand in for
/// the real ones: a subvolume is a directory that `subvolumes` names.
struct Bench {
    dir: std::path::PathBuf,
}

const STAND_INS: &[(&str, &str)] = &[
    (
        "mount",
        r#"[ ! -e "$B/no-mount" ] || exit 32
echo "mount $*" >>"$B/log""#,
    ),
    ("umount", "exit 0"),
    ("mountpoint", r#"[ -e "$B/is-mounted" ]"#),
    // `stat -c %i PATH`: 256 for a subvolume.
    (
        "stat",
        r#"for p do :; done; if grep -qxF "$p" "$B/subvolumes"; then echo 256; else echo 9; fi"#,
    ),
    (
        "btrfs",
        r#"echo "btrfs $1 $2" >>"$B/log"
id() { n=$(cat "$B/next"); echo $((n + 1)) >"$B/next"; echo "$n $1" >>"$B/ids"; echo "$1" >>"$B/subvolumes"; }
case "$1 $2" in
"subvolume create") mkdir "$3" && id "$3" ;;
"subvolume snapshot") [ ! -e "$B/no-snapshot" ] || exit 1; cp -a "$3" "$4" && id "$4" ;;
"subvolume delete") for p do :; done; rm -rf "$p"; grep -vxF "$p" "$B/subvolumes" >"$B/s"; mv "$B/s" "$B/subvolumes" ;;
"inspect-internal rootid") awk -v p="$3" '$2 == p { n = $1 } END { print n }' "$B/ids" ;;
esac"#,
    ),
    // The archiver, and bko-holt.
    (
        "rustic-bko",
        r#"echo "restore $*" >>"$B/log"; [ ! -e "$B/no-restore" ]"#,
    ),
    ("bko-holt", "exit 0"),
];

impl Bench {
    fn new(name: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("bko-mounted-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["bin", "run/btrfs", "t/mnt/old"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for (p, body) in STAND_INS {
            let p = dir.join("bin").join(p);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let b = Self { dir };
        for (f, text) in [
            ("log", ""),
            ("ids", ""),
            ("subvolumes", ""),
            ("next", "258"),
        ] {
            b.write(f, text);
        }
        b
    }

    fn path(&self, p: &str) -> std::path::PathBuf {
        self.dir.join(p.trim_start_matches('/'))
    }

    fn write(&self, p: &str, text: &str) {
        let p = self.path(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// Runs C on the bench: whether it succeeded, and what it printed.
    fn run(&self, c: &Cmd) -> (bool, String) {
        let exe = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let here = self.dir.to_string_lossy().into_owned();
        let argv: Vec<String> = c
            .argv
            .iter()
            .map(|a| {
                a.replace(&exe, "bko-holt")
                    .replace("/run/bko-holt", &format!("{here}/run"))
                    .replace("/mnt/bko-target", &format!("{here}/t"))
            })
            .collect();
        let path = format!("{here}/bin:{}", std::env::var("PATH").unwrap());
        let o = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .env("PATH", path)
            .env("B", &self.dir)
            .output()
            .unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        )
    }

    /// What was run since the last time, a line for each of PROGRAM's.
    fn log(&self, program: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.path("log")).unwrap();
        self.write("log", "");
        let its = text.lines().filter(|l| l.starts_with(program));
        its.map(str::to_string).collect()
    }

    /// The top level's file or directory P.
    fn top(p: &str) -> String {
        format!("{}/{p}", TOP.replace("/run/bko-holt", "run"))
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn step<'a>(b: &'a Built, what: &str) -> &'a Cmd {
    &b.stage(Stage::Restore)[at(b, what)]
}

/// The archiver runs a second time, cloning nothing, where a wrong file may
/// have been cloned, and only there; not one that compares what it clones,
/// which its help says.
#[test]
fn what_may_be_wrong_is_read_back() {
    let plan = repo_plan(&timeshift());
    let c = step(&plan, &format!("latest:/mnt/old {TOP}/{TS}"));
    let b = Bench::new("fill");
    let runs = |b: &Bench| {
        assert!(b.run(c).0);
        let log = b.log("restore");
        let first = log[0].ends_with(&format!(
            "--clone-from /={}/@rootfs",
            b.path(&Bench::top(""))
                .display()
                .to_string()
                .trim_end_matches('/')
        ));
        assert!(
            first && log.iter().skip(1).all(|l| !l.contains("--clone-from")),
            "{log:?}"
        );
        log.len()
    };
    // Directories alone hold nothing to clone; nor is a place that isn't one.
    std::fs::create_dir_all(b.path(&Bench::top("@rootfs/home/me"))).unwrap();
    b.write(
        &Bench::top("@rootfs/etc/fstab"),
        "a file that isn't at risk",
    );
    assert_eq!(runs(&b), 1);
    b.write(&Bench::top("@rootfs/home/me/x"), "hidden by /home");
    assert_eq!(runs(&b), 2);
    std::fs::remove_file(b.path(&Bench::top("@rootfs/home/me/x"))).unwrap();
    std::os::unix::fs::symlink("/", b.path(&Bench::top("@rootfs/home/me/x"))).unwrap();
    assert_eq!(runs(&b), 2);
    std::fs::remove_file(b.path(&Bench::top("@rootfs/home/me/x"))).unwrap();
    // The mark: the live one held files before the main restore.
    let mark = "run/btrfs-read-back.b7b7b7b7-0000-4000-8000-000000000003";
    b.write(mark, "");
    assert_eq!(runs(&b), 2);
    let help = "run/restore.help";
    b.write(
        help,
        "--clone-from <PATH=DIR>  With --exact: files are cloned from there",
    );
    assert_eq!(runs(&b), 2);
    b.write(help, "are cloned from there, their contents compared first");
    assert_eq!(runs(&b), 1);
    std::fs::remove_file(b.path(help)).unwrap();
    std::fs::remove_file(b.path(mark)).unwrap();
    assert_eq!(runs(&b), 1);
    // Nothing more once the archiver failed.
    b.write(mark, "");
    b.write("no-restore", "");
    assert!(!b.run(c).0);
    assert_eq!(b.log("restore").len(), 1);
}

/// The mark is there unless the live subvolume was seen to hold nothing.
#[test]
fn whether_the_live_one_was_empty() {
    let plan = repo_plan(&timeshift());
    let c = step(
        &plan,
        "btrfs-read-back.b7b7b7b7-0000-4000-8000-000000000003 /dev/vdb3 ",
    );
    let b = Bench::new("empty");
    let mark = b.path("run/btrfs-read-back.b7b7b7b7-0000-4000-8000-000000000003");
    let marked = || {
        assert!(b.run(c).0);
        mark.exists()
    };
    // (The live subvolume isn't there: in doubt.)
    assert!(marked());
    std::fs::create_dir_all(b.path(&Bench::top("@rootfs/mnt/old"))).unwrap();
    assert!(!marked());
    b.write(&Bench::top("@rootfs/etc/fstab"), "the boot stage's");
    assert!(marked());
    std::fs::remove_file(b.path(&Bench::top("@rootfs/etc/fstab"))).unwrap();
    assert!(!marked());
    b.write("no-mount", "");
    assert!(marked());
}

/// The mount stage mounts it only where an earlier restore stage made it, and
/// the restore stage's own mount not twice.
#[test]
fn it_is_mounted_once_it_is_there() {
    let plan = repo_plan(&timeshift());
    let mounts = plan.stage(Stage::Mount);
    let c = mounts
        .iter()
        .find(|c| c.shell().contains("not made yet"))
        .unwrap();
    let b = Bench::new("mount");
    let its = |b: &Bench| {
        b.log("mount")
            .iter()
            .filter(|l| l.contains("subvol="))
            .count()
    };
    assert!(b.run(c).1.contains("not made yet"));
    std::fs::create_dir_all(b.path(&Bench::top(TS))).unwrap();
    assert!(b.run(c).1.contains("not made yet"));
    assert_eq!(its(&b), 0);
    b.write(
        "subvolumes",
        &format!("{}\n", b.path(&Bench::top(TS)).display()),
    );
    assert!(b.run(c).0);
    assert_eq!(its(&b), 1);
    let c = step(&plan, "sh /mnt/bko-target/mnt/old --run mount");
    assert!(b.run(c).0);
    assert_eq!(its(&b), 1);
    b.write("is-mounted", "");
    assert!(b.run(c).0);
    assert_eq!(its(&b), 0);
}

/// The snapshot is made of the live one with its ID, also where one before it
/// took none; an earlier attempt's is kept; one that failed is left empty, with
/// its ID.  The directory it is in keeps its times.
#[test]
fn it_is_made_and_emptied() {
    let plan = repo_plan(&timeshift());
    let make = step(&plan, &format!("sh {TOP}/{TS} {TOP}/@rootfs "));
    let undo = make.late.as_ref().and_then(|l| l.undo.as_deref()).unwrap();
    let b = Bench::new("make");
    b.write("next", "256");
    b.write(&Bench::top("@rootfs/a"), "live");
    let at = b.path(&Bench::top(TS));
    let above = at.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&at).unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    std::fs::File::open(&above)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let kept = || std::fs::metadata(&above).unwrap().modified().unwrap() == old;
    let id = || {
        let ids = std::fs::read_to_string(b.path("ids")).unwrap();
        ids.lines().last().map(str::to_string).unwrap()
    };
    let (ok, out) = b.run(make);
    assert!(ok && at.join("a").exists() && kept(), "{out}");
    assert_eq!(id(), format!("258 {}", at.display()));
    assert!(!out.contains("in the plan"), "{out}");
    let (ok, out) = b.run(make);
    assert!(ok && out.contains("an earlier attempt's"), "{out}");
    assert_eq!(b.log("btrfs subvolume snapshot").len(), 3);
    // Failed: emptied, and its ID stays.
    assert!(b.run(undo).0 && kept());
    assert!(at.exists() && !at.join("a").exists());
    assert_eq!(id(), format!("258 {}", at.display()));
    // Not made at all: an empty one, with the ID.
    std::fs::remove_dir(&at).unwrap();
    b.write("subvolumes", "");
    b.write("next", "257");
    b.write("no-snapshot", "");
    assert!(!b.run(make).0);
    assert!(b.run(undo).0 && at.exists());
    assert_eq!(id(), format!("258 {}", at.display()));
}

/// An unmounted one that failed is taken away, with what was made in it.
#[test]
fn an_unmounted_one_is_taken_away() {
    let v = layout(&[(258, "@s/1", 256, true)], &[("/mnt/top", "")], &[]);
    let plan = repo_plan(&v);
    let c = step(&plan, &format!("d={TOP}/@s/1;"));
    let undo = c.late.as_ref().and_then(|l| l.undo.as_deref()).unwrap();
    let b = Bench::new("away");
    let at = b.path(&Bench::top("@s/1"));
    std::fs::create_dir_all(at.join("x")).unwrap();
    // A directory that isn't a subvolume stays.
    assert!(b.run(undo).0 && at.exists());
    b.write("subvolumes", &format!("{}\n", at.display()));
    assert!(b.run(undo).0 && !at.exists() && at.parent().unwrap().exists());
}
