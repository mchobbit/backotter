//! Mounted snapshots (docs/design/btrfs-snapshots.md, "Mounted snapshots"):
//! what the plan makes of one, and what its scripts do.

use crate::json::{Value, parse};
use crate::load::Stage;
use crate::load::commands::{Built, Cmd, build};
use crate::load::late::{self, Kind};
use crate::load::layout::{Layout, sample};
use crate::load::snapshots;
use crate::load::target::Mapping;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const TS: &str = "timeshift-btrfs/snapshots/2026-11-15_10-00-01/@";
pub(crate) const TOP: &str = "/run/bko-holt/btrfs/b7b7b7b7-0000-4000-8000-000000000003";

/// Where the backup has the top level, if nothing mounted that.
pub(crate) const ROW: &str = "/.bko-holt/btrfs/b7b7b7b7-0000-4000-8000-000000000003";

/// A subvolume: its ID, its path, what it is a snapshot of (an ID, 0: of
/// nothing), and whether it is read-only.
pub(crate) type Sv<'a> = (u64, &'a str, u64, bool);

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
pub(crate) fn line(v: &mut Value, file: &str, opts: &str) {
    let l = format!(
        r#"{{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "{file}", "type": "btrfs", "options": "{opts}", "freq": 0, "passno": 0, "resolves_to": "vda3"}}"#
    );
    arr(v, &["storage", "fstab"]).push(parse(&l).unwrap());
}

/// `bios_mbr`, its btrfs with @rootfs (ID 256) at / and SUBS, mounted
/// AT (a place, a subvolume), by lines of fstab with LINES' options.
pub(crate) fn layout(subs: &[Sv<'_>], at: &[(&str, &str)], lines: &[(&str, &str)]) -> Value {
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

/// V, whose backup has the btrfs's top level in a row (load/toprow.rs), but for
/// @rootfs, @home and EXCLUDE.
pub(crate) fn with_row(mut v: Value, exclude: &[&str]) -> Value {
    let out = [&["@rootfs", "@home"], exclude].concat();
    let out: Vec<String> = out.iter().map(|p| format!(r#""/{p}""#)).collect();
    let row = format!(
        r#"{{"path": "{ROW}", "from": null, "fstype": "btrfs", "exclude": [{}]}}"#,
        out.join(", ")
    );
    arr(&mut v, &["storage", "backup_sources"]).push(parse(&row).unwrap());
    v
}

/// The steps that make the snapshots, and the restore's others: that stage's, then the
/// snapshots stage's.
pub(crate) fn steps(b: &Built) -> &'static [Cmd] {
    let all = [Stage::Restore, Stage::Snapshots].map(|s| b.stage(s));
    Box::leak(all.concat().into_boxed_slice())
}

fn text(cmds: &[Cmd]) -> String {
    cmds.iter().map(Cmd::shell).collect()
}

/// A live one that may have got a wrong file from what it clones is read back, as a
/// mounted one: nothing but the restore looks at it before the system starts.
#[test]
fn a_live_one_is_read_back() {
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@work", 257, false),
            (259, "@s/1", 257, true),
        ],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let b = repo_plan(&v);
    let is_read_back = |sv: &str| {
        let c = &steps(&b)[filled_at(&b, sv)];
        assert!(c.argv.iter().any(|a| a == "--clone-from"));
        c.argv.iter().any(|a| a == "--read-back")
    };
    // (The other one is made after boot: a file it clones may have been changed since.)
    assert!(is_read_back("@work") && is_read_back("@s/1"));
}

/// For who runs the steps by hand from the plan's text: what to do where one fails.
#[test]
fn the_text_says_how_to_go_on() {
    let b = repo_plan(&timeshift_on("nofail,"));
    let c = step(&b, &made(TS, "@rootfs"));
    let aside = undo(c).shell();
    let said = format!(
        "# if one of its steps fails, go on with the next one, and once all are made: {}",
        aside.trim_end()
    );
    assert!(c.shell().contains(&said), "{}", c.shell());
    assert_eq!(
        text(steps(&b))
            .matches(" btrfs-snapshot aside ")
            .count(),
        1
    );
}

/// No step works on what isn't the snapshot's btrfs, nor on a snapshot that has the
/// name that is its own while it isn't whole.
#[test]
fn a_step_is_sure_of_its_place() {
    let (plan, b) = (repo_plan(&by_hand()), Bench::new("sure"));
    b.write("next", "257");
    b.subvolume("@home");
    let steps: Vec<&Cmd> = { steps(&plan).iter() }
        .filter(|c| c.argv.get(1).is_some_and(|a| a == snapshots::VERB))
        .filter(|c| ["make", "fill", "place"].contains(&&*c.argv[2]))
        .collect();
    assert_eq!(steps.len(), 3);
    assert_eq!(b.run(step(&plan, " list-begin ")).0, Some(0));
    b.write("other-fs", "");
    for c in steps.iter().chain([&undo(steps[0])]) {
        let (code, out) = b.run(c);
        assert!(
            code == Some(1) && out.contains("isn't mounted there"),
            "{out}"
        );
    }
    std::fs::remove_file(b.path("other-fs")).unwrap();
    assert_eq!(b.names(), ["@home"]);
    // The source's old disk is mounted, with the same UUID: this is the right one.
    b.write("temp-fs", "");
    let (code, out) = b.run(steps[0]);
    assert_eq!((code, b.id(PART)), (Some(0), Some(258)), "{out}");
    std::fs::remove_file(b.path("temp-fs")).unwrap();
    let gone = ["btrfs", "subvolume", "delete", &format!("{TOP}/{PART}")];
    assert_eq!(b.run(&Cmd::new(&gone)).0, Some(0));
    b.subvolume(PART);
    for verb in ["make", "fill", "place", "aside"] {
        for path in [
            PART.to_string(),
            format!("{PART}/x"),
            format!("{PART}-copy"),
        ] {
            let (code, out) = b.run(&Cmd::new(&[
                "bko-holt",
                snapshots::VERB,
                verb,
                TOP,
                &path,
                "258",
            ]));
            assert!(
                code == Some(1) && out.contains("a name that load gives"),
                "{out}"
            );
        }
    }
    assert!(b.id(PART).is_some());
}

/// Where there was no room for a snapshot, no IDs are taken up for an empty subvolume,
/// unless something goes by its own.
#[test]
fn without_room_no_ids_are_taken_up() {
    let b = Bench::new("no-ids");
    for (by_id, id) in [(false, 10), (true, 258)] {
        b.write("next", "10");
        let mut a = vec![
            "bko-holt",
            snapshots::VERB,
            "aside",
            TOP,
            "@a",
            "258",
            "--stays",
        ];
        a.extend(Some("--by-id").filter(|_| by_id));
        let (code, out) = b.run(&with(&Cmd::new(&a), late::NO_ROOM));
        assert_eq!((code, b.id("@a")), (Some(0), Some(id)), "{out}");
        let gone = ["btrfs", "subvolume", "delete", &format!("{TOP}/@a")];
        assert_eq!(b.run(&Cmd::new(&gone)).0, Some(0));
    }
}

/// (a): Timeshift's snapshot of @rootfs on a line of fstab.
fn timeshift() -> Value {
    timeshift_on("")
}

fn timeshift_on(opts: &str) -> Value {
    layout(
        &[(257, "@home", 0, false), (258, TS, 256, false)],
        &[("/home", "@home"), ("/mnt/old", TS)],
        &[
            ("/home", "subvol=@home"),
            ("/mnt/old", &format!("{opts}subvol={TS}")),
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

/// Two read-only snapshots of @home, below /mnt, which the system starts without.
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
            ("/mnt/a", "nofail,subvol=@a"),
            ("/mnt/b", "nofail,subvol=@b"),
        ],
    )
}

/// `chain` in an older dump, without figures, of a btrfs that had more in use than fits
/// here beside what stays free.
pub(crate) fn short_chain() -> Value {
    short(chain())
}

pub(crate) fn short(mut v: Value) -> Value {
    let at = ["storage", "disks", "0", "partitions", "2", "content"];
    let c = v.at_mut(&at).unwrap();
    // (Its partition has 14.2 GB, and a tenth stays free.)
    c.put("bytes_used", 14_000_000_000u64);
    v
}

/// Three read-only snapshots of @home, each of the one before it, seen only
/// through the top level's mount.
pub(crate) fn chain() -> Value {
    layout(
        &[
            (257, "@home", 0, false),
            (258, "@s/1", 257, true),
            (259, "@s/2", 258, true),
            (260, "@s/3", 259, true),
        ],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    )
}

/// B's restore stage from the first step that has WHAT on.
fn from<'a>(b: &'a Built, what: &str) -> &'a [Cmd] {
    let r = steps(&b);
    let at = r.iter().position(|c| c.shell().contains(what));
    &r[at.unwrap_or_else(|| panic!("no {what} in\n{}", text(r)))..]
}

/// Which step of B's restore stage has WHAT, and that only one has.
fn at(b: &Built, what: &str) -> usize {
    let r = steps(&b).iter().enumerate();
    let mut its = r.filter(|(_, c)| c.shell().contains(what)).map(|(i, _)| i);
    let first = its.next();
    assert_eq!(its.next(), None, "{what} twice");
    first.unwrap_or_else(|| panic!("no {what} in\n{}", text(steps(&b))))
}

fn globs(b: &Built) -> Vec<String> {
    let file = steps(&b).iter();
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

/// What the step that fills SUB restores it from, and what it may clone from:
/// `PATH=SUBVOLUME`.
fn fill<'a>(b: &'a Built, sub: &str) -> (&'a str, String) {
    let a = &steps(&b)[filled_at(b, sub)].argv;
    assert_eq!(a[3], TOP);
    let of = |flag: &str| &*a[a.iter().position(|x| x == flag).unwrap() + 1];
    (
        of("--from"),
        format!("{}={}", of("--clone-at"), of("--clone-from")),
    )
}

/// What the note of the step that makes the snapshot SUB of OF begins with.
fn made(sub: &str, of: &str) -> String {
    format!("{sub}: a snapshot of {of} (ID ")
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
    let snapshot = made(TS, "@rootfs");
    let mounted = "sh /mnt/bko-target/mnt/old --run mount -t btrfs -o";
    let order = [
        at(&b, "restore.globs latest /mnt/bko-target"),
        at(&b, "mount -t btrfs -o subvolid=5,noatime /dev/vdb3 "),
        at(&b, &snapshot),
        filled_at(&b, TS),
        at(&b, &format!("{TS}: whole, so in its place")),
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
    let its = ("latest:/mnt/old", "/=@rootfs".to_string());
    assert_eq!(fill(&b, TS), its);
    assert!(text(steps(&b)).contains("no restore --exact"));
    assert!(!b.notes.iter().any(|n| n.contains(TS)), "{:?}", b.notes);
    assert_eq!(b.mounted_later, ["/mnt/bko-target/mnt/old"]);
    assert!(
        b.mount_points
            .contains(&"/mnt/bko-target/mnt/old".to_string())
    );
}

/// (b) Read-only, by hand, from @home: read-only again, once it is filled, and the boot
/// stage has nothing to do for it.
#[test]
fn a_read_only_snapshot_by_hand() {
    let b = repo_plan(&by_hand());
    let ro = format!("btrfs property set -ts {TOP}/@home_old ro true");
    let order = [
        at(&b, &made("@home_old", "@home")),
        filled_at(&b, "@home_old"),
        at(&b, &ro),
    ];
    assert!(order.is_sorted(), "{order:?}");
    // (The mount stage mounts it, if an earlier run made it.)
    assert!(!text(steps(&b)).contains(" --run mount"));
    assert!(!text(b.stage(Stage::Boot)).contains("@home_old"));
    assert_eq!(fill(&b, "@home_old").1, "/home=@home");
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
    assert!(!text(&[b.stage(Stage::Format), steps(&b)].concat()).contains(gone));
    at(&b, &made(TS, "@rootfs"));
    // The root is live, read-only or not.
    let mut v = timeshift();
    arr(&mut v, &["storage", "btrfs", "0", "subvolumes"])[0].put("readonly", true);
    at(&repo_plan(&v), &made(TS, "@rootfs"));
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
    at(&b, &made(TS, "@rootfs"));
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
        let r = text(steps(&b));
        assert!(
            !r.contains("btrfs subvolume snapshot") && r.contains("no restore --exact"),
            "{r}"
        );
        let g = globs(&b);
        assert!(
            g.contains(&"!/mnt/old/**".into()) && !g.contains(&"!/mnt/old".into()),
            "{g:?}"
        );
        assert_eq!(fill(&b, TS).1, "/=@rootfs");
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
    assert!(!text(steps(&b)).contains("btrfs quota enable"));
    let mut v = with(&by_path);
    arr(&mut v, &["storage", "fstab"]).retain(|l| l.get_str("file") != Some("/mnt/old"));
    filled(&v, "no line of fstab");
    // Read-only: boot makes it so, and a restore again takes that back first.
    arr(&mut v, &["storage", "btrfs", "0", "subvolumes"])[2].put("readonly", true);
    let b = repo_plan(&v);
    let r = steps(&b).iter().position(|c| {
        let t = c.shell();
        t.contains(&format!("for d in {TOP}/{TS};")) && t.contains("ro false")
    });
    assert!(
        r.is_some_and(|r| r < at(&b, " latest /mnt/bko-target")),
        "{}",
        text(steps(&b))
    );
    let boot = text(b.stage(Stage::Boot));
    let ro = format!("btrfs property set -ts {TOP}/{TS} ro true");
    let late = b.stage(Stage::Snapshots).iter().any(|c| c.shell().contains(&ro));
    assert!(boot.contains(&ro) != late, "{boot}");
    assert_eq!(late, steps(&b)[filled_at(&b, TS)].is_late());
}

/// A line that goes by the ID, which is kept: made as a snapshot.
#[test]
fn a_line_by_an_id_that_is_kept() {
    let mut v = timeshift();
    arr(&mut v, &["storage", "fstab"]).retain(|l| l.get_str("file") != Some("/mnt/old"));
    line(&mut v, "/mnt/old", "subvolid=258");
    let b = repo_plan(&v);
    at(&b, &made(TS, "@rootfs"));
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
    let second = made("@older", "@home_old");
    assert!(at(&b, &made("@home_old", "@home")) < at(&b, &second));
    let c = from(&b, &second)[0].shell();
    assert!(
        c.ends_with(" --base @home_old --base @home\n"),
        "{c}"
    );
    assert_eq!(fill(&b, "@older").1, "/mnt/old=@home_old");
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
    at(&repo_plan(&v), &made(TS, "@rootfs"));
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

/// Timeshift's file beside a mounted snapshot that failed is where the backup
/// shows the snapshot's own directory, not beside the mount point; and nowhere if
/// no mount shows that.
#[test]
fn where_the_files_beside_it_are() {
    let dir = TS.strip_suffix("/@").unwrap();
    let of = |at: &[(&str, &str)], lines: &[(&str, &str)]| {
        let v = layout(&[(257, TS, 256, true)], at, lines);
        let b = repo_plan(&v);
        let late = steps(&b)
            .iter()
            .filter_map(|c| c.late.clone());
        let makes = { late }.find(|l| l.kind == Kind::Makes).unwrap();
        (makes.at.unwrap(), makes.beside)
    };
    let old = ("/mnt/old", TS);
    let by_id = [("/mnt/old", "subvolid=257")];
    let by_name = [("/mnt/old", &*format!("subvol={TS}"))];
    for lines in [&by_name[..], &by_id] {
        let shown = of(&[old, ("/mnt/top", "")], lines);
        let its = vec![format!("/mnt/top/{dir}/info.json")];
        assert_eq!(shown, ("/mnt/old".to_string(), its));
        assert_eq!(of(&[old], lines), ("/mnt/old".to_string(), vec![]));
    }
}

/// A quota step is the snapshot's whose group it is, or whose nested subvolume's;
/// a live subvolume's has no name, and comes as late, as quotas go on after all of them.
#[test]
fn whose_quota_it_is() {
    let mut v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@/.snapshots/1/snapshot", 257, true),
            (259, "@/.snapshots/1/snapshot/etc", 0, true),
        ],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put("quota_enabled", Value::Bool(true));
    let groups = r#"[{"qgroupid": "0/257", "max_referenced": 7}, {"qgroupid": "0/258", "max_referenced": 8}, {"qgroupid": "0/259", "max_referenced": 9}]"#;
    fs.put("qgroups", parse(groups).unwrap());
    let b = repo_plan(&v);
    let limits = steps(&b).iter();
    let limits = limits.filter(|c| c.shell().contains("qgroup limit"));
    let whose = |c: &Cmd| c.late.as_ref().map(|l| (l.kind, l.name.clone()));
    let of = |name: Option<&str>| Some((Kind::Quota, name.map(String::from)));
    let its = of(Some("@/.snapshots/1/snapshot"));
    assert_eq!(
        limits.map(whose).collect::<Vec<_>>(),
        [of(None), its.clone(), its]
    );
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
    assert!(!text(steps(&b)).contains("--exact"));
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
    let its = (
        "1a2b3c4d:/data/mnt/o[l]d",
        "/data/home=@home".to_string(),
    );
    assert_eq!(fill(&b, "@old"), its);
}

/// A snapshot that is mounted where the system may need it is restored as the
/// live ones are: filled in place before any other, and its failure is the
/// stage's.  Not one below /mnt or /media, nor a read-only one on a line with
/// `nofail` or `noauto`.
#[test]
fn what_is_mounted_as_a_part_is_live() {
    let by = |place: &str, opts: Option<&str>, ro: bool| {
        let opts = opts.map(|o| format!("subvol=@b{o}"));
        let mut lines = vec![("/home", "subvol=@home"), ("/mnt/a", "nofail,subvol=@a")];
        lines.extend(opts.as_deref().map(|o| (place, o)));
        layout(
            &[
                (257, "@home", 0, false),
                (258, "@a", 257, true),
                (259, "@b", 257, ro),
            ],
            &[("/home", "@home"), ("/mnt/a", "@a"), (place, "@b")],
            &lines,
        )
    };
    let b = repo_plan(&by("/srv/www", Some(""), true));
    assert!(note(&b, "@b (at /srv/www)").contains("maybe as a working part"));
    let r = steps(&b);
    let (www, a) = (filled_at(&b, "@b"), filled_at(&b, "@a"));
    assert!(www < a, "it is filled in place, so before what is made");
    assert!(!r[www].is_late() && r[a].is_late());
    // By a unit, which the dump doesn't show.
    let b = repo_plan(&by("/srv/www", None, true));
    assert!(!steps(&b)[filled_at(&b, "@b")].is_late());
    for (place, opts) in [
        ("/media/b", Some(",nofail")),
        ("/mnt/b", None),
        ("/srv/www", Some(",nofail")),
        ("/srv/www", Some(",noauto")),
    ] {
        let b = repo_plan(&by(place, opts, true));
        assert!(
            steps(&b)[filled_at(&b, "@b")].is_late(),
            "{place}{opts:?}"
        );
        assert_eq!(b.mounted_later.len(), 2, "{place}{opts:?}");
    }
    // Where people look at an old state it is live too, if fstab needs it (the user,
    // 2026-12-26); but still a snapshot, made before those that aren't live.
    for place in ["/media/b", "/mnt/b", "/run/b"] {
        let b = repo_plan(&by(place, Some(""), true));
        let r = steps(&b);
        let (its, a) = (filled_at(&b, "@b"), filled_at(&b, "@a"));
        assert!(its < a && !r[its].is_late() && r[a].is_late(), "{place}");
        assert_eq!(b.mounted_later.len(), 2, "{place}");
        at(&b, &made("@b", "@home"));
    }
    // One of Timeshift's, writable, is as a read-only one.
    for (opts, is_live) in [(",nofail", false), ("", true)] {
        let v = layout(
            &[(258, TS, 256, false)],
            &[("/srv/old", TS)],
            &[("/srv/old", &format!("subvol={TS}{opts}"))],
        );
        let b = repo_plan(&v);
        let late = !steps(&b)[filled_at(&b, TS)].is_late();
        assert_eq!((late, b.mounted_later.is_empty()), (is_live, is_live));
    }
}

/// What goes by an ID that its snapshot can't have here is said: a line of fstab, or
/// a boot entry.
#[test]
fn an_id_that_cant_be_given_is_said() {
    // @s/b was written after @s/a, which has the higher ID: so that is made first.
    let subs = [
        (257, "@home", 0, false),
        (258, "@s/b", 257, true),
        (260, "@s/a", 257, true),
    ];
    let plan_with = |lines: &[(&str, &str)], entry: &str| {
        let lines = [&[("/home", "subvol=@home")], lines].concat();
        let mut v = layout(&subs, &[("/home", "@home"), ("/mnt/top", "")], &lines);
        for x in arr(&mut v, &["storage", "btrfs", "0", "subvolumes"]) {
            if x.get("id").and_then(Value::as_u64) == Some(258) {
                x.put("gen", 700u64);
            }
        }
        v.at_mut(&["boot"]).unwrap().put("extra", entry);
        repo_plan(&v)
    };
    let is_asked = |b: &Built| text(steps(&b)).contains(" btrfs-snapshot id ");
    let said = |b: &Built, what: &str| {
        let text = format!("{what} goes by the ID 258 of @s/b, which that can't have here");
        b.notes
            .iter()
            .any(|n| n.contains(&text) && n.contains("put subvol=@s/b "))
            && is_asked(b)
    };
    let entry = "root=UUID=x rootflags=subvolid=258 ro";
    let b = plan_with(&[("/mnt/b", "nofail,subvolid=258")], "");
    assert!(said(&b, "fstab's line for /mnt/b"), "{:?}", b.notes);
    // (Of two lines, the one that stops the start.)
    let two = [
        ("/mnt/b", "nofail,subvolid=258"),
        ("/mnt/c", "subvolid=258"),
        ("/mnt/a", "subvol=@s/a"),
    ];
    let b = plan_with(&two, "");
    assert!(said(&b, "fstab's line for /mnt/c"), "{:?}", b.notes);
    note(
        &b,
        "BEFORE you restart, put subvol=@s/b in place of subvolid=258 in /mnt/bko-target/etc/fstab",
    );
    let b = plan_with(&[], entry);
    assert!(said(&b, "a boot entry"), "{:?}", b.notes);
    // One that isn't live loses its ID to a newer one that is, which is made first.
    let lines = [
        ("/home", "subvol=@home"),
        ("/mnt/a", "subvol=@s/a"),
        ("/mnt/b", "nofail,subvolid=258"),
    ];
    let v = layout(&subs, &[("/home", "@home"), ("/mnt/top", "")], &lines);
    let b = repo_plan(&v);
    assert!(said(&b, "fstab's line for /mnt/b"), "{:?}", b.notes);
    for other in ["", "rootflags=subvolid=2580", "rootflags=subvolid=25"] {
        assert!(!said(&plan_with(&[], other), "a boot entry"));
    }
}

/// A bind mount without `nofail` whose source is in an old snapshot: the system needs
/// that one to start.
#[test]
fn a_bind_mount_needs_its_snapshot() {
    let slot = "@rootfs/.snapshots/1/snapshot";
    let is_late = |from: &str, opts: &str| {
        let mut v = layout(
            &[(257, "@home", 0, false), (258, slot, 256, true)],
            &[("/home", "@home")],
            &[("/home", "subvol=@home")],
        );
        let l = format!(
            r#"{{"spec": "{from}", "file": "/srv/old", "type": "none", "options": "{opts}", "freq": 0, "passno": 0, "resolves_to": null}}"#
        );
        arr(&mut v, &["storage", "fstab"]).push(parse(&l).unwrap());
        let b = repo_plan(&v);
        let c = &steps(&b)[filled_at(&b, slot)];
        let line = c.late.as_ref().and_then(|l| l.line.clone());
        assert_eq!(line.is_some(), !c.is_late());
        c.is_late()
    };
    let inside = "/.snapshots/1/snapshot/srv";
    assert!(!is_late(inside, "bind") && !is_late(inside, "defaults,rbind"));
    assert!(is_late(inside, "bind,nofail") && is_late(inside, "noauto,bind"));
    assert!(is_late("/home/x", "bind") && is_late("/.snapshots/1", "bind"));
}

/// The snapshots in the order they are filled: the live system's, then the others, each
/// in the source's order, but first those that keep their places, as others may be made
/// from them.
#[test]
fn in_which_order_they_are_made() {
    let order = |b: &Built| -> Vec<String> {
        let all = steps(&b).iter();
        let all = all.filter(|c| c.argv.get(2).is_some_and(|v| v == "fill"));
        all.map(|c| c.argv[4].clone()).collect()
    };
    let default = |v: &mut Value, id: u64| {
        let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
        let its = parse(&format!("{{\"id\": {id}}}")).unwrap();
        fs.put("default_subvolume", its);
    };
    let mut v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@old", 257, true),
            (262, "@var", 0, false),
            (264, "@s/9", 257, true),
        ],
        &[
            ("/home", "@home"),
            ("/srv/old", "@old"),
            ("/var", "@var"),
            ("/mnt/top", ""),
        ],
        &[
            ("/home", "subvol=@home"),
            ("/srv/old", "nofail,subvolid=258"),
            ("/var", "subvol=@var"),
        ],
    );
    default(&mut v, 264);
    let b = repo_plan(&v);
    assert_eq!(order(&b), ["@s/9", "@old"], "{:?}", b.notes);
    let mut v = chain();
    default(&mut v, 260);
    let b = repo_plan(&v);
    assert_eq!(order(&b), ["@s/3", "@s/1", "@s/2"]);
    // (Not from @s/2, which it is a copy of, as that isn't there yet; so the other way
    // round.)
    at(&b, &made("@s/3", "@home"));
    at(&b, &made("@s/2", "@s/3"));
    // Where not all may fit, the newest first.
    let b = repo_plan(&short_chain());
    assert_eq!(order(&b), ["@s/3", "@s/2", "@s/1"]);
    for (sub, base) in [("@s/3", "@home"), ("@s/2", "@s/3"), ("@s/1", "@s/2")] {
        at(&b, &made(sub, base));
    }
    // What something goes by the ID of keeps that then, and the live ones with it.
    for (line, is_mounted) in [("nofail", true), ("noauto", false)] {
        let mut at = vec![("/home", "@home"), ("/mnt/top", "")];
        at.extend(is_mounted.then_some(("/mnt/old", "@s/1")));
        let v = layout(
            &[
                (257, "@home", 0, false),
                (258, "@work", 257, false),
                (259, "@s/1", 257, true),
                (260, "@s/2", 257, true),
                (261, "@s/3", 257, true),
            ],
            &at,
            &[
                ("/home", "subvol=@home"),
                ("/srv", "subvolid=258,noauto"),
                ("/mnt/old", &format!("subvolid=259,{line}")),
            ],
        );
        for (v, all) in [
            (v.clone(), ["@work", "@s/1", "@s/2", "@s/3"]),
            (short(v), ["@work", "@s/1", "@s/3", "@s/2"]),
        ] {
            let b = repo_plan(&v);
            assert_eq!(order(&b), all, "{line}");
            let lost = |n: &&String| n.contains("finds nothing to mount");
            assert_eq!(b.notes.iter().find(lost), None, "{line}");
            assert!(!b.notes.iter().any(|n| n.contains("filled in place")));
        }
    }
    // A live copy of one that keeps its place is made before that is filled.
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@old", 257, true),
            (259, "@work", 258, false),
            (262, "@var", 0, false),
        ],
        &[
            ("/home", "@home"),
            ("/mnt/old", "@old"),
            ("/var", "@var"),
            ("/mnt/top", ""),
        ],
        &[
            ("/home", "subvol=@home"),
            ("/mnt/old", "nofail,subvolid=258"),
            ("/var", "subvol=@var"),
        ],
    );
    let b = repo_plan(&v);
    assert_eq!(order(&b), ["@work", "@old"], "{:?}", b.notes);
    at(&b, &made("@work", "@home"));
}

/// How many blocks B's snapshots take, where each has those that HAS gives it and a
/// new one starts with those of its base.
fn room(b: &Built, has: &dyn Fn(&str) -> BTreeSet<u32>) -> usize {
    let mut there: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut taken = 0;
    let mut base = BTreeSet::new();
    let steps = steps(&b).iter();
    for c in steps.filter(|c| c.argv.get(1).is_some_and(|a| a == snapshots::VERB)) {
        // (What isn't made here is there from the start.)
        let of = |flag: &str| {
            let at = c.argv.iter().position(|a| a == flag)?;
            let p = &c.argv[at + 1];
            Some(there.get(p).cloned().unwrap_or_else(|| has(p)))
        };
        if c.argv[2] == "make" {
            base = of("--base").unwrap();
        }
        if c.argv[2] != "fill" {
            continue;
        }
        let clones = of("--clone-from").unwrap_or_default();
        let name = c.argv[4].clone();
        let its = has(&name);
        taken += its
            .iter()
            .filter(|x| !base.contains(x) && !clones.contains(x))
            .count();
        there.insert(name, its);
    }
    taken
}

/// A live copy of an old snapshot is made before that, and that from the copy, so the two
/// share.  Two old ones and a writable copy of each, all with the same big file, need that
/// twice: 300 MiB.  (In the source's order it was once, and without the copies as bases
/// it would be three times.)
#[test]
fn a_live_copy_shares_with_the_old_one() {
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@s/1", 257, true),
            (259, "@s/2", 257, true),
            (260, "@w/1", 258, false),
            (261, "@w/2", 259, false),
        ],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let b = repo_plan(&v);
    let has = |p: &str| {
        if p.contains('/') {
            (0..150).collect()
        } else {
            BTreeSet::new()
        }
    };
    assert_eq!(room(&b, &has), 300);
    for (sub, base) in [
        ("@w/1", "@home"),
        ("@w/2", "@home"),
        ("@s/1", "@w/1"),
        ("@s/2", "@w/2"),
    ] {
        at(&b, &made(sub, base));
    }
    // A copy of an old slot whose own origin is gone: what the slot was to be made from.
    let slots = [3, 4].map(|n| format!("@rootfs/.snapshots/{n}/snapshot"));
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, &slots[0], 100, true),
            (259, &slots[1], 100, true),
            (260, "@work", 258, false),
        ],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    at(&repo_plan(&v), &made("@work", "@rootfs"));
    at(&repo_plan(&v), &made(&slots[0], "@work"));
}

/// Where the step that fills SUB is.
fn filled_at(b: &Built, sub: &str) -> usize {
    let its = |c: &Cmd| c.argv.get(2).is_some_and(|v| v == "fill") && c.argv[4] == sub;
    steps(&b).iter().position(its).unwrap()
}

/// Whose failure ends the stage: that of the default subvolume, which the
/// restored system may start from, however it is filled; and a writable copy's
/// that no tool for snapshots made.  Not what those were made from.
#[test]
fn the_default_subvolume_is_live() {
    let v = |default: u64, ro: bool| {
        let mut v = layout(
            &[
                (258, "@s/1", 256, true),
                (259, "@s/2", 258, ro),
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
        let late = |n: &str| steps(&b)[filled_at(b, n)].is_late();
        ["@s/1", "@s/2", "@s/3"].map(late).to_vec()
    };
    assert_eq!(marked(&repo_plan(&v(5, true))), [true, true, true]);
    assert_eq!(marked(&repo_plan(&v(259, true))), [true, false, true]);
    assert_eq!(marked(&repo_plan(&v(5, false))), [true, false, true]);
    // Where the top level can't be mounted for a live one, the stage ends.
    let opens = |b: &Built, s: Stage| {
        let its = b.stage(s).iter().filter(|c| c.argv.first().is_some_and(|p| p == "mount"));
        let its = its.filter(|c| c.why.as_deref().is_some_and(|w| w.contains("its shared")));
        let kinds = its.map(|c| c.late.as_ref().map(|l| l.kind));
        kinds.collect::<Vec<_>>()
    };
    let b = repo_plan(&v(259, true));
    assert_eq!(opens(&b, Stage::Restore), [None]);
    assert_eq!(opens(&b, Stage::Snapshots), [Some(Kind::Opens)]);
    assert!(opens(&repo_plan(&v(5, true)), Stage::Restore).is_empty());
    // Mounted by hand, so filled in place, as `subvolid=` may name it.
    let mut v = layout(
        &[(258, "@old", 256, true), (262, "@var", 0, false)],
        &[("/mnt/old", "@old"), ("/var", "@var")],
        &[("/var", "subvol=@var")],
    );
    let late = |v: &Value| {
        let b = repo_plan(v);
        assert!(b.mounted_later.is_empty());
        steps(&b)[filled_at(&b, "@old")].is_late()
    };
    assert!(late(&v));
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put("default_subvolume", parse(r#"{"id": 258}"#).unwrap());
    assert!(!late(&v));
}

/// @data is mounted below the place of @s/1, a snapshot that isn't mounted: the
/// mount stage needs that place, so format makes the snapshot, as a full copy,
/// and a note says so.  @s/2 is shared, from the live one too.
#[test]
fn one_with_a_mount_below_is_a_full_copy() {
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
    assert!(note(&b, "@s/1: ").contains("/snaps/1/user is mounted below it"));
    let f = text(b.stage(Stage::Format));
    assert!(
        f.contains(&format!("snapshot {TOP}/@home {TOP}/@s/1\n")) && !f.contains("/@s/2"),
        "{f}"
    );
    let g = globs(&b);
    assert!(g[0] == "!/snaps/2/**" && !g.contains(&"!/snaps/1/**".into()));
    let r = text(steps(&b));
    assert!(!r.contains(&format!("{TOP}/@s/1")), "{r}");
    at(&b, &made("@s/2", "@home"));
}

/// The live ones of the systems with images or slots of their own: the slot
/// that runs, the next one and the one health-checker goes back to, and what
/// KDE Linux mounts without a line of fstab.
#[test]
fn which_slots_are_live() {
    let mstack = "etc.mstack.v/etc_202611270255.mstack";
    for (os, live, late) in [
        (
            "kdelinux",
            vec!["@system/.etc.1795820164", mstack],
            vec!["@system/home/tester/.snapshots/1/snapshot"],
        ),
        (
            "microos",
            vec!["@/.snapshots/7/snapshot"],
            vec![
                "@/.snapshots/1/snapshot",
                "@/.snapshots/2/snapshot",
                "@/.snapshots/4/snapshot",
                "@/.snapshots/5/snapshot",
                "@/.snapshots/6/snapshot",
            ],
        ),
        ("tumbleweed", vec![], vec!["@/.snapshots/2/snapshot"]),
    ] {
        let p = format!("{}/tests/corpus/{os}/src.json", env!("CARGO_MANIFEST_DIR"));
        let b = repo_plan(&parse(&std::fs::read_to_string(p).unwrap()).unwrap());
        let its = |is_late: bool| -> Vec<String> {
            let r = steps(&b).iter();
            let r = r.filter(|c| c.argv.get(2).is_some_and(|v| v == "fill"));
            r.filter(|c| c.is_late() == is_late)
                .map(|c| c.argv[4].clone())
                .collect()
        };
        assert_eq!(its(false), live, "{os}");
        assert_eq!(its(true), late, "{os}");
        // The live ones come first, and none is to be made from one that isn't there yet.
        let mut to_come = [live.clone(), late.clone()].concat();
        let r = steps(&b).iter();
        for c in r.filter(|c| c.argv.get(2).is_some_and(|v| v == "make")) {
            assert_eq!(c.argv[4], to_come[0], "{os}");
            let bases = c.argv.windows(2).filter(|w| w[0] == "--base");
            for w in bases {
                assert!(!to_come.contains(&&*w[1]), "{os}: {}", c.shell());
            }
            to_come.remove(0);
        }
        assert!(to_come.is_empty(), "{os}: {to_come:?}");
    }
    // The one health-checker goes back to.
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus/microos/src.json");
    let mut v = parse(&std::fs::read_to_string(p).unwrap()).unwrap();
    let hc = parse(r#"{"last_working_snapshot": "@/.snapshots/5/snapshot"}"#).unwrap();
    let tx = v.at_mut(&["boot", "transactional"]).unwrap();
    tx.put("health_check_state", hc);
    let b = repo_plan(&v);
    let late = [4, 5].map(|n| {
        let name = format!("@/.snapshots/{n}/snapshot");
        steps(&b)[filled_at(&b, &name)].is_late()
    });
    assert_eq!(late, [true, false]);
}

/// A writable copy that only the top level's mount shows is live: nothing says
/// that nobody works in it.  Not one of snapper's or Timeshift's, wherever they
/// keep them.
#[test]
fn a_tools_writable_snapshot_isnt_live() {
    let names = ["@snapshots/3/snapshot", TS, "@work"];
    let v = layout(
        &[
            (256, "@rootfs", 0, false),
            (258, names[0], 256, false),
            (259, names[1], 256, false),
            (260, names[2], 256, false),
        ],
        &[("/", "@rootfs"), ("/mnt/top", "")],
        &[("/", "subvol=@rootfs")],
    );
    let b = repo_plan(&v);
    let late = names.map(|n| steps(&b)[filled_at(&b, n)].is_late());
    assert_eq!(
        late,
        [true, true, false],
        "{}",
        text(steps(&b))
    );
}

// ---- the scripts ---------------------------------------------------------

/// A directory with a plan's paths below it, and programs that stand in for
/// the real ones: a subvolume is a directory whose inode `subvolumes` names.
pub(crate) struct Bench {
    dir: std::path::PathBuf,
    /// On real btrfs's, in place of the stand-ins.
    pub(crate) disks: Option<Disks>,
}

/// The real btrfs's of a bench (exec/tests/loop_tests.rs).
pub(crate) struct Disks {
    /// The plan's device of each, and its own.
    pub nodes: Vec<(String, String)>,
    /// What is done before each thing that may change them.
    pub before: Box<dyn Fn()>,
}

const STAND_INS: &[(&str, &str)] = &[
    ("mount", r#"echo "mount $*" >>"$B/log""#),
    ("umount", "exit 0"),
    ("mountpoint", r#"[ -e "$B/is-mounted" ]"#),
    // `stat -c %i PATH`: 256 for a subvolume.
    (
        "stat",
        r#"for p do :; done
n=$(/usr/bin/stat -c %i "$p") || exit
if grep -q "^$n " "$B/subvolumes"; then echo 256; else echo 9; fi"#,
    ),
    // A snapshot has an empty directory in each nested one's place.
    (
        "btrfs",
        r#"echo "btrfs $*" >>"$B/log"
id() { sed -n "s/^$(/usr/bin/stat -c %i "$1") //p" "$B/subvolumes"; }
new() { n=$(cat "$B/next"); echo $((n + 1)) >"$B/next"; echo "$(/usr/bin/stat -c %i "$1") $n" >>"$B/subvolumes"; }
inner() { find "$1" -mindepth 1 -type d | while IFS= read -r d; do [ -z "$(id "$d")" ] || echo "$d"; done; }
for p do :; done
case "$1 $2" in
"subvolume create")
  [ ! -e "$B/no-create" ] || { echo "ERROR: cannot create subvolume: No space left on device" >&2; exit 1; }
  mkdir "$p" && new "$p" ;;
"subvolume snapshot")
  ro=$3; [ "$ro" != -r ] || shift
  [ ! -e "$B/no-snapshot" ] && [ ! -e "$4" ] || { echo "ERROR: no snapshot" >&2; exit 1; }
  cp -a "$3" "$4" && new "$4"
  [ "$ro" != -r ] || /usr/bin/stat -c %i "$4" >>"$B/ro"
  inner "$3" | while IFS= read -r d; do d=$4${d#"$3"}; rm -rf "$d"; mkdir "$d"; done ;;
"subvolume delete")
  [ -n "$(id "$p")" ] && [ -z "$(inner "$p")" ] || { echo "ERROR: Directory not empty" >&2; exit 1; }
  n=$(/usr/bin/stat -c %i "$p"); sed -i "/^$n /d" "$B/subvolumes"; sed -i "/^$n$/d" "$B/ro"; rm -rf "$p" ;;
"subvolume show") printf '%s\n\tName: \t\t\tx\n\tUUID: \t\t\tu%s\n\tParent UUID: \t\t-\n' "$p" "$(id "$p")" ;;
"subvolume list") inner "$p" | while IFS= read -r d; do echo "ID $(id "$d") gen 9 top level 5 path ${d#"$B/$BTRFS/"}"; done ;;
"inspect-internal rootid") id "$p" ;;
"inspect-internal subvolid-resolve")
  n=$(sed -n "s/ $3$//p" "$B/subvolumes")
  [ -n "$n" ] || { echo "ERROR: No such file or directory" >&2; exit 1; }
  find "$4" -inum "$n" -printf '%P\n' ;;
"property set")
  n=$(/usr/bin/stat -c %i "$4"); sed -i "/^$n$/d" "$B/ro"
  [ "$6" != true ] || echo "$n" >>"$B/ro" ;;
"qgroup create" | "qgroup assign")
  ! grep -qxF -e "$*" "$B/groups" || { echo "ERROR: File exists" >&2; exit 1; }
  echo "$*" >>"$B/groups" ;;
esac"#,
    ),
    // The archiver: what `gone` names isn't in the backup, what `bad` names
    // can't be restored, for the reason in `why`.  What `full-with` names finds no
    // room while the subvolume named after it has files.  What it restores has a file
    // that says from where.  With `sticky`, it can't write below a directory that
    // has the sticky bit; with `makes-sticky`, it makes one.  A run with a file of globs
    // also fills the directories of `in-row`, but for those that the globs leave out.
    (
        "rustic-bko",
        r#"echo "restore $*" >>"$B/log"
is_in() { grep -qsxF -e "$1" "$B/$2"; }
for a do
  if is_in "${a%%=*}" gone || is_in "latest:${a%%=*}" gone; then
    echo "error: Node \`${a##*/}\` not found in tree" >&2; exit 1
  fi
done
for src do is_in "$src" bad && { cat "$B/why" >&2; exit 1; }; done
while read -r what with; do
  for src do
    [ "$src" = "$what" ] && [ -n "$(ls -A "$B/$BTRFS/$with" 2>/dev/null)" ] || continue
    echo "error: No space left on device" >&2; exit 1
  done
done <"$B/full-with"
case " $* " in
*" --help "*) echo "--exact --clone-from --target-metadata --verify-existing" ;;
*" restore "*)
  for d do :; done
  ! grep -qx "$(/usr/bin/stat -c %i "$d")" "$B/ro" || { echo "chmod $d: Read-only file system" >&2; exit 1; }
  [ ! -e "$B/sticky" ] || [ -z "$(find "$d" -perm -1000)" ] || { echo "error: Permission denied" >&2; exit 1; }
  for src do [ "$src" = "$d" ] || last=$src; done
  [ ! -f "$d" ] || { echo "$last" >"$d"; exit 0; }
  mkdir -p "$d"; echo "$last" >"$d/from"
  g=; for a do [ "$g" != - ] || g=$a; [ "$a" != --glob-file ] || g=-; done
  [ -z "$g" ] || while IFS= read -r p; do
    grep -qxF -e "!/$p" "$g" || [ ! -d "$d/$p" ] || echo "$last/$p" >"$d/$p/from"
  done <"$B/in-row"
  [ ! -e "$B/makes-sticky" ] || { mkdir -p "$d/tmp"; chmod 1777 "$d/tmp"; } ;; esac"#,
    ),
    ("bko-holt", "exit 0"),
];

impl Bench {
    pub(crate) fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("bko-mounted-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self::at(dir)
    }

    /// A bench in DIR, which may be there.
    pub(crate) fn at(dir: std::path::PathBuf) -> Self {
        let b = Self { dir, disks: None };
        for (p, body) in STAND_INS {
            b.write(&format!("bin/{p}"), &format!("#!/bin/sh\n{body}\n"));
            crate::testutil::executable(b.path(&format!("bin/{p}")));
        }
        for f in [
            "log",
            "subvolumes",
            "ro",
            "groups",
            "gone",
            "bad",
            "full-with",
            "in-row",
        ] {
            b.write(f, "");
        }
        b.write("next", "258");
        b.write("why", "error: connection lost");
        std::fs::create_dir_all(b.path(TOP)).unwrap();
        std::fs::create_dir_all(b.path("mnt/bko-target/mnt/old")).unwrap();
        b
    }

    pub(crate) fn path(&self, p: &str) -> std::path::PathBuf {
        self.dir.join(p.trim_start_matches('/'))
    }

    /// The top level's P.
    pub(crate) fn top(&self, p: &str) -> std::path::PathBuf {
        self.path(TOP).join(p)
    }

    pub(crate) fn write(&self, p: &str, text: &str) {
        let p = self.path(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    pub(crate) fn read(&self, p: &str) -> String {
        std::fs::read_to_string(self.path(p)).unwrap_or_default()
    }

    /// The subvolume PATH of the top level, as the live ones are there once the
    /// format stage has run.
    pub(crate) fn subvolume(&self, path: &str) {
        let at = self.top(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let c = Cmd::new(&["btrfs", "subvolume", "create", &format!("{TOP}/{path}")]);
        assert!(self.run(&c).0 == Some(0) && at.exists());
        self.log("");
    }

    /// The ID of the subvolume PATH.
    pub(crate) fn id(&self, path: &str) -> Option<u64> {
        let at = format!("{TOP}/{path}");
        let c = Cmd::new(&["btrfs", "inspect-internal", "rootid", &at]);
        let id = self.top(path).exists().then(|| self.run(&c).1);
        id.and_then(|x| x.trim().parse().ok())
    }

    /// Whether the subvolume PATH is read-only.
    pub(crate) fn is_ro(&self, path: &str) -> bool {
        self.lists("ro", &self.top(path))
    }

    /// Where the backup had what is at PATH now, as the archiver restored it.
    pub(crate) fn from(&self, path: &str) -> String {
        self.read(&format!("{TOP}/{path}/from")).trim().to_string()
    }

    /// What is in the top level, but for load's own list.
    pub(crate) fn names(&self) -> Vec<String> {
        let all = std::fs::read_dir(self.path(TOP)).unwrap();
        let mut all: Vec<_> = all
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n != crate::load::state::NAME)
            .collect();
        all.sort();
        all
    }

    /// Runs C on the bench: its exit status, and what it printed.
    pub(crate) fn run(&self, c: &Cmd) -> (Option<i32>, String) {
        if let Some(p) = &c.write {
            self.write(p, c.stdin.as_deref().unwrap_or_default());
        }
        if c.argv.is_empty() {
            return (Some(0), String::new());
        }
        let exe = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let here = self.dir.to_string_lossy().into_owned();
        let at_home = |a: &String| {
            a.replace(&exe, "bko-holt")
                .replace("/usr/sbin/rustic-bko", "rustic-bko")
                .replace("/run/bko-holt", &format!("{here}/run/bko-holt"))
                .replace("/mnt/bko-target", &format!("{here}/mnt/bko-target"))
        };
        let on_disk = |a: String| {
            let all = self.disks.iter().flat_map(|d| &d.nodes);
            all.fold(a, |a, (plans, own)| a.replace(plans, own))
        };
        let argv: Vec<String> = c.argv.iter().map(at_home).map(on_disk).collect();
        if argv[..2] == ["bko-holt", snapshots::VERB] {
            let on = On {
                b: self,
                env: &c.env,
                out: RefCell::default(),
            };
            let code = snapshots::run(&argv[2..], &on);
            return (Some(code.into()), on.out.take());
        }
        self.output(&argv, &c.env)
    }

    /// The same for the program ARGV, with ENV.
    fn output<T: AsRef<str>>(&self, argv: &[T], env: &[(String, String)]) -> (Option<i32>, String) {
        // (To look changes nothing.)
        if !argv.iter().any(|a| ["show", "rootid"].contains(&a.as_ref())) {
            self.disks.iter().for_each(|d| (d.before)());
        }
        let o = self.command(argv, env).output().unwrap();
        (
            o.status.code(),
            String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned(),
        )
    }

    fn command<T: AsRef<str>>(
        &self,
        argv: &[T],
        env: &[(String, String)],
    ) -> std::process::Command {
        let path = format!(
            "{}/bin:{}",
            self.dir.display(),
            std::env::var("PATH").unwrap()
        );
        let mut c = std::process::Command::new("sh");
        c.args(["-c", "exec \"$@\"", "sh"])
            .args(argv.iter().map(AsRef::as_ref))
            .env("PATH", path)
            .env("B", &self.dir)
            .env("BTRFS", TOP.trim_start_matches('/'))
            .envs(env.iter().map(|(k, v)| (k, v)));
        c
    }

    /// Whether the file LIST has the inode of P.
    fn lists(&self, list: &str, p: &std::path::Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let ino = std::fs::symlink_metadata(p).map(|m| m.ino().to_string());
        let its = |l: &str| l.split(' ').next().map(str::to_string) == ino.as_ref().ok().cloned();
        self.read(list).lines().any(its)
    }

    /// What was run since the last time, a line for each of PROGRAM's.
    pub(crate) fn log(&self, program: &str) -> Vec<String> {
        let text = self.read("log");
        self.write("log", "");
        let its = text.lines().filter(|l| l.starts_with(program));
        its.map(str::to_string).collect()
    }
}

/// A run of load/snapshots.rs on the bench B: what it says, with what its programs
/// print.
struct On<'a> {
    b: &'a Bench,
    env: &'a [(String, String)],
    out: RefCell<String>,
}

impl snapshots::Host for On<'_> {
    fn run(&self, argv: &[&str]) -> Result<u8, String> {
        let (code, said) = self.b.output(argv, self.env);
        *self.out.borrow_mut() += &said;
        Ok(code.unwrap().try_into().unwrap())
    }

    fn run_watched(
        &self,
        argv: &[&str],
        is_low: snapshots::IsLow<'_>,
    ) -> Result<Option<u8>, String> {
        if let Some(d) = &self.b.disks {
            (d.before)();
            let said = std::fs::File::create(self.b.path("said")).unwrap();
            let mut c = self.b.command(argv, self.env);
            c.stdout(said.try_clone().unwrap()).stderr(said);
            let code = snapshots::watched(&mut c, is_low);
            *self.out.borrow_mut() += &self.b.read("said");
            return code;
        }
        let code = self.run(argv)?;
        let low = is_low(false)?;
        Ok(Some(code).filter(|_| !low))
    }

    /// What is free by the next line of the file `free`.
    fn room(&self, top: &std::path::Path) -> Option<snapshots::Room> {
        if self.b.disks.is_some() {
            return snapshots::Room::of(top, &self.fs_uuids(top).ok()?[0]);
        }
        let all = self.b.read("free");
        let (free, rest) = all.split_once('\n')?;
        self.b.write("free", rest);
        let (free, unwritten) = (free.parse().unwrap(), 0);
        Some(snapshots::Room { free, unwritten })
    }

    fn ask(&self, argv: &[&str]) -> Result<(bool, String), String> {
        let (code, said) = self.b.output(argv, self.env);
        Ok((code == Some(0), said))
    }

    fn is_sub(&self, p: &std::path::Path) -> bool {
        if self.b.disks.is_some() {
            return snapshots::Real.is_sub(p);
        }
        self.b.lists("subvolumes", p)
    }

    /// A read-only subvolume stays in its directory.
    fn rename(&self, from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        if let Some(d) = &self.b.disks {
            (d.before)();
            return snapshots::Real.rename(from, to);
        }
        if let Ok(how) = std::fs::read_to_string(self.b.path("no-move")) {
            if how == "once" {
                std::fs::remove_file(self.b.path("no-move")).unwrap();
            }
            return Err(std::io::Error::from_raw_os_error(28));
        }
        if from.parent() != to.parent() && self.b.lists("ro", from) {
            return Err(std::io::Error::from_raw_os_error(30));
        }
        std::fs::rename(from, to)
    }

    /// The btrfs that TOP is named after; or another, with `other-fs`; or, with
    /// `temp-fs`, that one while another with its UUID is mounted.
    fn fs_uuids(&self, p: &std::path::Path) -> std::io::Result<[String; 2]> {
        if self.b.disks.is_some() {
            return snapshots::Real.fs_uuids(p);
        }
        assert!(p.starts_with(self.b.path(TOP)));
        let is = |f: &str| self.b.path(f).exists();
        let (other, its) = (
            "00000000-0000-4000-8000-000000000001",
            TOP.rsplit('/').next().unwrap(),
        );
        let now = if is("other-fs") || is("temp-fs") {
            other
        } else {
            its
        };
        let on_disk = if is("other-fs") { other } else { its };
        Ok([now, on_disk].map(String::from))
    }

    fn sync(&self, p: &std::path::Path) -> std::io::Result<()> {
        if let Some(d) = &self.b.disks {
            (d.before)();
            return snapshots::Real.sync(p);
        }
        if self.b.path("no-sync").exists() {
            return Err(std::io::Error::from_raw_os_error(5));
        }
        Ok(())
    }

    fn run_dir(&self) -> std::path::PathBuf {
        self.b.path("run/bko-holt")
    }

    fn backup(&self) -> Option<String> {
        let mut env = self.env.iter();
        let its = env.find(|(k, _)| k == crate::load::state::BACKUP);
        its.map(|(_, v)| v.clone())
    }

    fn state(&self) -> Option<String> {
        let mut env = self.env.iter();
        env.find(|(k, _)| k == late::STATE).map(|(_, v)| v.clone())
    }

    fn say(&self, text: &str) {
        *self.out.borrow_mut() += &format!("{text}\n");
    }

    fn warn(&self, text: &str) {
        self.say(text);
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn step<'a>(b: &'a Built, what: &str) -> &'a Cmd {
    &steps(&b)[at(b, what)]
}

/// C with `late::STATE` set to STATE.
fn with(c: &Cmd, state: &str) -> Cmd {
    let mut c = c.clone();
    c.env.push((late::STATE.into(), state.into()));
    c
}

/// C as it is for a live one: that goes by what is in `RUN_DIR`, not by the list on the
/// btrfs.
fn as_live(c: &Cmd) -> Cmd {
    let mut c = c.clone();
    c.argv.retain(|a| a != "--late");
    if let Some(u) = c.late.as_mut().and_then(|l| l.undo.as_mut()) {
        **u = as_live(u);
    }
    c
}

fn undo(c: &Cmd) -> &Cmd {
    c.late.as_ref().and_then(|l| l.undo.as_deref()).unwrap()
}

/// @home_old (ID 258), and where it is made: an empty place, as the main
/// restore left it.
const PART: &str = ".bko-holt-unfinished-258";

/// Of a snapshot that the system starts without, the archiver is stopped where less than
/// the plan says is left, and what it made then isn't whole.  Nor is it if that shows only
/// once it has ended.
#[test]
fn some_space_stays_free_for_the_system() {
    let (plan, b) = (repo_plan(&by_hand()), Bench::new("low"));
    let c = &steps(&plan)[filled_at(&plan, "@home_old")];
    // (A tenth of the partition.)
    let keep = 27_693_056_u64 * 512 / 10;
    let said = c.argv.windows(2).find(|w| w[0] == "--keep-free");
    assert_eq!(said.unwrap()[1], keep.to_string());
    b.subvolume(PART);
    b.write("run/bko-holt/restore.help", "compared");
    assert_eq!(b.run(step(&plan, " list-begin ")).0, Some(0));
    let (enough, low) = (keep.to_string(), (keep - 1).to_string());
    for (free, code) in [
        ([&*low, &*low], 29),
        ([&*enough, &*low], 29),
        ([&*enough, &*enough], 0),
    ] {
        b.write("free", &format!("{}\n", free.join("\n")));
        let (got, out) = b.run(c);
        assert_eq!(got, Some(code), "{free:?}: {out}");
        assert_eq!(b.log("restore").len(), 1, "{free:?}");
        let is_told = out.contains("stopped, as less than 1.3 GiB was left free");
        assert_eq!(is_told, code == 29, "{free:?}: {out}");
        let list = b.read(&format!("{TOP}/{}", crate::load::state::NAME));
        assert_eq!(list.contains("@home_old"), code == 0, "{free:?}: {list}");
    }
    // The live system needs all of its own.
    let plan = repo_plan(&timeshift());
    assert!(!text(steps(&plan)).contains("--keep-free"));
}

/// What is written but not on the disk yet counts, though it may use half of what stays
/// free: compressed it is less.
#[test]
fn when_a_btrfs_is_low() {
    for (free, unwritten, is_low) in [
        (100, 0, false),
        (99, 0, true),
        (500, 450, false),
        (500, 451, true),
        (500, 501, true),
    ] {
        let room = snapshots::Room { free, unwritten };
        assert_eq!(room.is_low(100), is_low, "{room:?}");
    }
    let (free, unwritten) = (0, 9);
    assert!(!snapshots::Room { free, unwritten }.is_low(0));
}

/// Where only what isn't on the disk yet makes it low, the archiver waits until that is
/// there.  It goes on if there is room then, and is killed if not.
#[cfg(target_os = "linux")]
#[test]
fn an_archiver_waits_until_the_room_is_known() {
    let b = Bench::new("waits");
    let pid = b.path("pid");
    for (last, code) in [
        (Ok(false), Ok(Some(7))),
        (Ok(true), Ok(None)),
        (Err("no".to_string()), Err("no".into())),
    ] {
        b.write("pid", "");
        let mut c = std::process::Command::new("sh");
        c.args(["-c", "echo $$ >\"$0\"; sleep 1; exit 7"]).arg(&pid);
        let stat = |pid: &str| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
            stat.map(|s| s.rsplit(") ").next().unwrap()[..1].to_string())
        };
        let synced = std::cell::Cell::new(0);
        let is_low = |syncs: bool| {
            let pid = b.read("pid");
            if !syncs {
                return Ok(pid.ends_with('\n') && synced.get() == 0);
            }
            synced.set(synced.get() + 1);
            // (The signal may take a moment.)
            let mut tries = 0..100;
            let is_stopped = tries.any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                stat(pid.trim()).unwrap() == "T"
            });
            assert!(is_stopped);
            last.clone()
        };
        assert_eq!(snapshots::watched(&mut c, &is_low), code);
        assert_eq!(synced.get(), 1);
        assert!(stat(b.read("pid").trim()).is_err(), "it is gone");
    }
}

/// Set, to where its archiver writes its PID, in `a_helper_that_ends`'s process.
#[cfg(target_os = "linux")]
const HELPER: &str = "BKO_HOLT_TEST_HELPER";

/// The step's process, which gets load's SIGTERM while its archiver waits.
#[cfg(target_os = "linux")]
#[test]
fn a_helper_that_ends() {
    let Some(pid) = std::env::var_os(HELPER) else {
        return;
    };
    let mut c = std::process::Command::new("sh");
    c.args(["-c", "echo $$ >\"$0\"; exec sleep 60"]).arg(&pid);
    let _ = snapshots::watched(&mut c, &|syncs| {
        if syncs {
            let own = i32::try_from(std::process::id()).unwrap();
            crate::sys::send_signal(own, crate::sys::SIGTERM);
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        Ok(std::fs::read_to_string(&pid).is_ok_and(|p| p.ends_with('\n')))
    });
    unreachable!("the signal ends it");
}

/// Load stops the step's process alone: an archiver that waits doesn't stay behind.
#[cfg(target_os = "linux")]
#[test]
fn no_archiver_stays_when_its_step_is_stopped() {
    use std::os::unix::process::ExitStatusExt;
    let b = Bench::new("stays");
    let mut c = std::process::Command::new(std::env::current_exe().unwrap());
    let name = "load::shared::mounted_tests::a_helper_that_ends";
    c.args(["--exact", name]).env(HELPER, b.path("pid"));
    // (Not its output: an archiver that stayed would hold that open.)
    let null = std::process::Stdio::null;
    let ended = c.stdout(null()).stderr(null()).status().unwrap();
    assert_eq!(ended.signal(), Some(crate::sys::SIGTERM));
    let pid = b.read("pid").trim().to_string();
    let stat = format!("/proc/{pid}/stat");
    // (It may be there as a zombie until its new parent has waited for it.)
    let is_gone = (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::read_to_string(&stat).map_or(true, |s| s.contains(") Z "))
    });
    let now = std::fs::read_to_string(&stat);
    if !is_gone {
        crate::sys::send_signal(pid.parse().unwrap(), crate::sys::SIGKILL);
    }
    assert!(is_gone, "{now:?}");
}

/// The archiver runs a second time, cloning nothing, as a wrong file may have
/// been cloned: not one that compares what it clones, which its help says, nor
/// after one that failed.
#[test]
fn what_may_be_wrong_is_read_back() {
    let (plan, b) = (repo_plan(&by_hand()), Bench::new("fill"));
    let c = &as_live(&steps(&plan)[filled_at(&plan, "@home_old")]);
    let runs = |b: &Bench| {
        b.write("run/bko-holt/btrfs.whole", "");
        assert_eq!(b.run(c).0, Some(0));
        let log = b.log("restore");
        let its = |l: &String| l.contains(" restore --numeric-id --exact ");
        assert!(log.iter().all(its), "{log:?}");
        log.iter()
            .map(|l| l.contains(" --clone-from /home="))
            .collect::<Vec<_>>()
    };
    b.subvolume(PART);
    assert_eq!(runs(&b), [true, false]);
    let help = "run/bko-holt/restore.help";
    b.write(
        help,
        "--clone-from <PATH=DIR>  With --exact: files are cloned from there",
    );
    assert_eq!(runs(&b), [true, false]);
    b.write(help, "are cloned from there, their contents compared first");
    assert_eq!(runs(&b), [true]);
    // Whole: not restored again.
    let (code, out) = b.run(c);
    assert!(code == Some(0) && out.contains("whole already"), "{out}");
    assert!(b.log("restore").is_empty());
    std::fs::remove_file(b.path(help)).unwrap();
    b.write("run/bko-holt/btrfs.whole", "");
    b.write("bad", "latest:/mnt/old\n");
    assert_eq!(b.run(c).0, Some(1));
    assert_eq!(b.log("restore").len(), 4, "the restore, and what it asks");
    assert_eq!(b.read("run/bko-holt/btrfs.whole"), "");
}

/// What the backup hasn't got, as it was left out of it.  Without the live
/// subvolume nothing is cloned.  Without the snapshot's own files the snapshot
/// isn't made, and that is no failure; a live one is left empty, and that is
/// said.  Any other failure is one.
#[test]
fn what_the_backup_hasnt_got() {
    let (plan, b) = (repo_plan(&by_hand()), Bench::new("gone"));
    let c = &as_live(&steps(&plan)[filled_at(&plan, "@home_old")]);
    b.subvolume(PART);
    b.write("gone", "latest:/home\n");
    let (code, out) = b.run(c);
    assert!(
        code == Some(0) && out.contains("restored without cloning"),
        "{out}"
    );
    assert_eq!(b.from(PART), "latest:/mnt/old");
    b.write("run/bko-holt/btrfs.whole", "");
    b.write("gone", "latest:/mnt/old\n");
    assert_eq!(b.run(c).0, Some(late::EXIT_NOT_THERE));
    // (An archiver that can't open the repository says something else.)
    b.write("gone", "");
    b.write("bad", "latest:/mnt/old\n");
    assert_eq!(b.run(c).0, Some(1));
    b.write("bad", "");
    b.write("gone", "latest:/srv/www\n");
    let v = layout(
        &[(257, "@home", 0, false), (258, "@www", 257, true)],
        &[("/home", "@home"), ("/srv/www", "@www")],
        &[("/home", "subvol=@home"), ("/srv/www", "subvol=@www")],
    );
    let plan = repo_plan(&v);
    let c = &steps(&plan)[filled_at(&plan, "@www")];
    b.subvolume("@www");
    b.write(&format!("{TOP}/@www/a"), "cloned");
    // (Found there with files: they stay.)
    let left_empty = || {
        assert_eq!(b.run(c).0, Some(late::EXIT_NOT_THERE));
        assert_eq!(b.run(&with(undo(c), late::NOT_THERE)).0, Some(0));
        let left = snapshots::Left::read(&b.read("run/bko-holt/btrfs.left")).unwrap();
        assert!(left.is_empty != left.is_old && left.wrong.is_empty());
        left.is_empty
    };
    assert!(!left_empty() && b.top("@www/a").exists());
    std::fs::remove_file(b.top("@www/a")).unwrap();
    assert!(left_empty());
    // Begun when it was empty, and stopped: so load's.
    b.write(&format!("{TOP}/@www/a"), "cloned");
    assert!(left_empty() && !b.top("@www/a").exists());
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
    std::fs::create_dir_all(b.top(TS)).unwrap();
    assert!(b.run(c).1.contains("not made yet"));
    assert_eq!(its(&b), 0);
    std::fs::remove_dir(b.top(TS)).unwrap();
    // Nor what a failure left there, which gives way to the snapshot.
    b.subvolume(TS);
    assert_eq!((b.run(c).0, its(&b)), (Some(0), 0));
    b.write(&format!("{TOP}/{TS}/a"), "");
    assert_eq!((b.run(c).0, its(&b)), (Some(0), 1));
    let c = step(&plan, "sh /mnt/bko-target/mnt/old --run mount");
    assert_eq!((b.run(c).0, its(&b)), (Some(0), 1));
    b.write("is-mounted", "");
    assert_eq!((b.run(c).0, its(&b)), (Some(0), 0));
}

/// The snapshot is made of the live one under a temporary name, with its ID,
/// also where one before it took none, and only then put in its place, also where
/// a failure left an empty one.  One that is there but isn't known to be whole is
/// made exact there.  The directory it is in keeps its times.
#[test]
fn it_is_made_and_put_in_its_place() {
    let plan = repo_plan(&timeshift());
    let make = step(&plan, &made(TS, "@rootfs"));
    let fills = &steps(&plan)[filled_at(&plan, TS)];
    let place = step(&plan, "whole, so in its place");
    let b = Bench::new("make");
    b.write("next", "255");
    b.subvolume("@rootfs");
    b.write(&format!("{TOP}/@rootfs/a"), "live");
    let at = b.top(TS);
    let above = at.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&at).unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let age = || {
        let d = std::fs::File::open(&above).unwrap();
        d.set_modified(old).unwrap();
    };
    let kept = || std::fs::metadata(&above).unwrap().modified().unwrap() == old;
    age();
    let (code, out) = b.run(make);
    assert!(code == Some(0) && b.id(PART) == Some(258), "{out}");
    assert!(b.top(PART).join("a").exists() && b.id(TS).is_none());
    assert_eq!(b.log("btrfs subvolume snapshot").len(), 3);
    assert!(!out.contains("in the plan"), "{out}");
    // Not before it is whole.
    let (code, out) = b.run(place);
    assert!(
        code == Some(1) && out.contains("isn't whole") && b.id(TS).is_none(),
        "{out}"
    );
    assert_eq!((b.run(fills).0, b.run(place).0), (Some(0), Some(0)));
    assert!(b.id(TS) == Some(258) && !b.top(PART).exists() && kept());
    // Whole: left as it is, by every step.
    b.log("");
    for c in [make, fills, place] {
        assert_eq!(b.run(c).0, Some(0));
    }
    assert!(b.log("btrfs subvolume snapshot").is_empty() && b.id(TS) == Some(258));
    // Not known to be: made exact again, as the same subvolume.
    b.write("run/bko-holt/btrfs.whole", "");
    let (code, out) = b.run(make);
    let said = "there from an earlier restore, so made exact in its place";
    assert!(code == Some(0) && out.contains(said), "{out}");
    assert!(b.id(TS) == Some(258) && !b.top(PART).exists() && kept());
    assert_eq!((b.run(fills).0, b.run(place).0), (Some(0), Some(0)));
    assert!(b.id(TS) == Some(258) && b.from(TS) == "latest:/mnt/old" && kept());
    // An empty one is in its place.
    let delete = ["btrfs", "subvolume", "delete", &format!("{TOP}/{TS}")];
    assert_eq!(b.run(&Cmd::new(&delete)).0, Some(0));
    b.subvolume(TS);
    age();
    for c in [make, fills, place] {
        assert_eq!(b.run(c).0, Some(0));
    }
    assert!(b.from(TS) == "latest:/mnt/old" && !b.top(PART).exists() && kept());
    // One with files doesn't give way.
    b.subvolume(PART);
    let whole = format!("u{}\n", b.id(PART).unwrap());
    b.write("run/bko-holt/btrfs.whole", &whole);
    let (code, out) = b.run(place);
    assert!(code == Some(1) && out.contains("has files"), "{out}");
    assert_eq!(b.from(TS), "latest:/mnt/old");
}

/// One that something names by its ID: the empty one left in its place has that,
/// so the second try makes the snapshot of that one.
#[test]
fn an_id_that_is_needed_stays() {
    let mut v = timeshift();
    arr(&mut v, &["storage", "fstab"]).retain(|l| l.get_str("file") != Some("/mnt/old"));
    line(&mut v, "/mnt/old", "subvolid=258");
    let plan = repo_plan(&v);
    let make = step(&plan, &made(TS, "@rootfs"));
    let fills = &steps(&plan)[filled_at(&plan, TS)];
    let place = step(&plan, "whole, so in its place");
    let b = Bench::new("needed-id");
    b.write("next", "257");
    b.subvolume("@rootfs");
    b.write("no-snapshot", "");
    assert_eq!((b.run(make).0, b.run(undo(make)).0), (Some(1), Some(0)));
    assert_eq!(b.id(TS), Some(258));
    std::fs::remove_file(b.path("no-snapshot")).unwrap();
    let (code, out) = b.run(make);
    assert!(
        code == Some(0) && out.contains("its ID 258 is needed"),
        "{out}"
    );
    assert_eq!((b.run(fills).0, b.run(place).0), (Some(0), Some(0)));
    assert!(b.id(TS) == Some(258) && b.from(TS) == "latest:/mnt/old");
    assert_eq!(b.names(), ["@rootfs", "timeshift-btrfs"]);
}

/// One that was filled in its place takes what an earlier try had kept of it away.
/// If that can't be deleted, the snapshot is whole all the same, and stays so.
#[test]
fn what_an_earlier_try_kept_goes() {
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@www", 257, true),
            (262, "@var", 0, false),
        ],
        &[("/home", "@home"), ("/srv/www", "@www"), ("/var", "@var")],
        &[
            ("/home", "subvol=@home"),
            ("/srv/www", "nofail,subvolid=258"),
            ("/var", "subvol=@var"),
        ],
    );
    let plan = repo_plan(&v);
    let c = &as_live(&steps(&plan)[filled_at(&plan, "@www")]);
    let b = Bench::new("earlier");
    for p in ["@www", PART] {
        b.subvolume(p);
    }
    assert_eq!(b.run(c).0, Some(0));
    assert!(b.from("@www") == "latest:/srv/www" && !b.top(PART).exists());
    let inner = format!("{PART}/x");
    for p in [PART, &inner] {
        b.subvolume(p);
    }
    let whole = format!("u{}\n", b.id(&inner).unwrap());
    b.write("run/bko-holt/btrfs.whole", &whole);
    let (code, out) = b.run(c);
    assert!(
        code == Some(0) && out.contains("is left of an earlier try and couldn't be deleted"),
        "{out}"
    );
    assert_eq!(b.run(undo(c)).0, Some(0));
    assert_eq!(b.from("@www"), "latest:/srv/www");
}

/// Made from the nearest one it may be made from that is there and has files: one
/// left empty for its mount is of no use.
#[test]
fn an_empty_base_is_passed_over() {
    let plan = repo_plan(&chain());
    let make = step(&plan, &made("@s/3", "@s/2"));
    let b = Bench::new("base");
    b.write("next", "259");
    for p in ["@home", "@s/2"] {
        b.subvolume(p);
    }
    b.write(&format!("{TOP}/@home/a"), "live");
    assert_eq!(b.run(step(&plan, " list-begin ")).0, Some(0));
    let (code, out) = b.run(make);
    assert!(code == Some(0) && out.contains("@s/3: made from "), "{out}");
    let new = b.top(".bko-holt-unfinished-260");
    assert!(new.join("a").exists(), "{out}");
}

/// One with a mount that failed: an empty subvolume is in its place, with its
/// ID, for fstab's line; what could be restored is kept under the temporary
/// name.  Timeshift's record of it goes, and the directories keep their times.
#[test]
fn one_that_failed_is_put_aside() {
    let plan = repo_plan(&timeshift());
    let make = step(&plan, &made(TS, "@rootfs"));
    let b = Bench::new("aside");
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let above = b.top(TS).parent().unwrap().to_path_buf();
    let snapshots = above.parent().unwrap().to_path_buf();
    b.write("next", "257");
    b.subvolume("@rootfs");
    b.write(&format!("{TOP}/@rootfs/a"), "live");
    let since_then = || {
        for d in [&above, &snapshots] {
            let d = std::fs::File::open(d).unwrap();
            d.set_modified(old).unwrap();
        }
    };
    let begin = || {
        std::fs::create_dir_all(b.top(TS)).unwrap();
        std::fs::write(above.join("info.json"), "{}").unwrap();
        since_then();
        assert_eq!(b.run(make).0, Some(0));
    };
    let is_aside = || {
        let empty = std::fs::read_dir(b.top(TS)).unwrap().next().is_none();
        let time = |d: &std::path::Path| std::fs::metadata(d).unwrap().modified().unwrap();
        assert!(empty && b.id(TS).is_some());
        assert!(!above.join("info.json").exists());
        assert!(time(&above) == old && time(&snapshots) == old);
    };
    begin();
    let (code, out) = b.run(undo(make));
    assert_eq!(code, Some(0), "{out}");
    is_aside();
    assert_eq!(b.id(TS), Some(258));
    assert!(b.id(PART).is_some() && b.top(PART).join("a").exists());
    // Once more: it goes on with that one, the empty one in its place.
    begin();
    assert!(b.top(PART).join("a").exists() && !b.is_ro(PART));
    assert_eq!(b.run(undo(make)).0, Some(0));
    is_aside();
    assert!(b.top(PART).join("a").exists() && b.is_ro(PART));
    // For want of room nothing is kept.
    begin();
    assert_eq!(b.run(&with(undo(make), late::NO_ROOM)).0, Some(0));
    is_aside();
    assert!(!b.top(PART).exists());
    // Not made at all: an empty one, with the next ID, as nothing goes by its own.
    let gone = ["btrfs", "subvolume", "delete", &format!("{TOP}/{TS}")];
    assert_eq!(b.run(&Cmd::new(&gone)).0, Some(0));
    since_then();
    b.write("next", "257");
    b.write("no-snapshot", "");
    assert_eq!(b.run(make).0, Some(1));
    std::fs::remove_file(b.path("no-snapshot")).unwrap();
    assert_eq!(b.run(undo(make)).0, Some(0));
    is_aside();
    assert_eq!(b.id(TS), Some(257));
    // What could be restored can't be kept: that is said.
    assert_eq!(b.run(&Cmd::new(&gone)).0, Some(0));
    begin();
    b.write("no-snapshot", "");
    let (_, out) = b.run(undo(make));
    assert!(
        out.contains("couldn't be kept") && !b.top(PART).exists(),
        "{out}"
    );
    is_aside();
}

/// An unmounted one that failed is in nobody's way: what could be restored is
/// under the temporary name, and nothing in its place.  Without room it goes
/// too, with what is nested in it, whatever that is called.  Nothing else does.
#[test]
fn an_unmounted_one_is_put_aside() {
    let of_snapper = "@s/.snapshots/7/snapshot";
    let nested = "etc/a path victim";
    let inner = format!("{of_snapper}/{nested}");
    let v = layout(
        &[(258, of_snapper, 256, true), (259, &inner, 0, false)],
        &[("/mnt/top", "")],
        &[],
    );
    let plan = repo_plan(&v);
    let c = &as_live(step(&plan, &made(of_snapper, "@rootfs")));
    let nests = &as_live(step(&plan, "nested in it before the restore"));
    let b = Bench::new("unmounted");
    b.write("next", "256");
    for p in ["@rootfs", "victim"] {
        b.subvolume(p);
    }
    let begin = || {
        std::fs::create_dir_all(b.top(of_snapper)).unwrap();
        b.write(&format!("{TOP}/@s/.snapshots/7/info.xml"), "<snapshot/>");
        assert_eq!((b.run(c).0, b.run(nests).0), (Some(0), Some(0)));
    };
    begin();
    assert_eq!(b.run(undo(c)).0, Some(0));
    assert!(b.id(PART).is_some() && b.id(&format!("{PART}/{nested}")).is_some());
    let dir = b.top("@s/.snapshots/7");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    let l = c.late.as_ref().unwrap();
    let place = "/mnt/top/@s/.snapshots/7";
    assert_eq!(l.at, Some(format!("{place}/snapshot")));
    assert_eq!(l.beside[0], format!("{place}/info.xml"));
    assert_eq!(l.kept_at, Some(format!("/mnt/top/{PART}")));
    let full = with(undo(c), late::NO_ROOM);
    assert_eq!(b.run(&full).0, Some(0));
    assert_eq!(b.names(), ["@rootfs", "@s", "victim"]);
    // With what another plan nested in it; but not a snapshot of its own, whole.
    let inner = format!("{PART}/etc/x");
    begin();
    b.subvolume(&inner);
    assert_eq!(b.run(&full).0, Some(0));
    assert_eq!(b.names(), ["@rootfs", "@s", "victim"]);
    begin();
    b.subvolume(&inner);
    b.write(
        "run/bko-holt/btrfs.whole",
        &format!("u{}\n", b.id(&inner).unwrap()),
    );
    let (_, out) = b.run(&full);
    let kept = format!("must be deleted (keep {inner}, in it: that is whole)");
    assert!(out.contains(&kept), "{out}");
    assert!(b.id(&inner).is_some() && b.id("victim").is_some());
    b.subvolume(of_snapper);
    assert_eq!(b.run(&full).0, Some(0));
    assert!(b.id(of_snapper).is_some());
}

/// A try that stopped part-way left directories with a sticky bit, and flags,
/// where the archiver can't write then: each fill takes them off first, in the
/// place of a mounted one too, and before it reads back.
#[test]
fn each_fill_clears_the_way() {
    use std::os::unix::fs::PermissionsExt;
    let b = Bench::new("sticky");
    b.write("sticky", "");
    let v = layout(
        &[(257, "@home", 0, false), (258, "@www", 257, true)],
        &[("/home", "@home"), ("/srv/www", "@www")],
        &[("/home", "subvol=@home"), ("/srv/www", "subvol=@www")],
    );
    let plans = [
        (repo_plan(&v), "@www"),
        (repo_plan(&by_hand()), "@home_old"),
    ];
    for (plan, name) in &plans {
        let at = if *name == "@www" { name } else { PART };
        b.write("next", "258");
        b.write("run/bko-holt/btrfs.whole", "");
        b.subvolume(at);
        let c = &as_live(&steps(plan)[filled_at(plan, name)]);
        if at == PART {
            let make = &as_live(step(plan, &made(name, "@home")));
            std::fs::create_dir(b.top(at).join("tmp")).unwrap();
            let all = std::fs::Permissions::from_mode(0o1777);
            std::fs::set_permissions(b.top(at).join("tmp"), all).unwrap();
            assert_eq!(b.run(make).0, Some(0));
        } else {
            std::fs::create_dir(b.top(at).join("tmp")).unwrap();
            let all = std::fs::Permissions::from_mode(0o1777);
            std::fs::set_permissions(b.top(at).join("tmp"), all).unwrap();
        }
        // (The first restore gives them theirs.)
        b.write("makes-sticky", "");
        let (code, out) = b.run(c);
        assert_eq!(code, Some(0), "{name}: {out}");
        assert_eq!(
            b.log("restore")
                .iter()
                .filter(|l| l.contains(" restore "))
                .count(),
            2
        );
        std::fs::remove_file(b.path("makes-sticky")).unwrap();
    }
}
