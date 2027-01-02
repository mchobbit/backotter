//! load's space check (load/space.rs): the corpus's Fedora and its Debian on
//! ZFS, with figures as a dump records them.

use super::{arr, corpus_dump, run, s, set_at, u};
use crate::btrfs_sizes::Trees;
use crate::btrfs_sizes::fake::{Fake, X};
use crate::json::{Obj, Value};
use crate::load::codes::{Note, NoteCode, Notes, Problem, ProblemCode};
use crate::load::commands::{self, Built};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{Options, Parsed, space};
use crate::report::human;
use crate::sys::{Runner, Sys};
use crate::testutil::Tree;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

fn text(v: &Value, pairs: &[(&str, &str)]) -> Value {
    let t = pairs.iter().fold(v.compact(), |t, (a, b)| t.replace(a, b));
    crate::json::parse(&t).unwrap()
}

/// The corpus's Fedora, / and /home on one btrfs, with nothing compressed.
fn fedora() -> Value {
    text(
        &corpus_dump("fedora44"),
        &[(",compress=zstd:1", ""), ("compress_zstd", "extended_iref")],
    )
}

/// The size of its btrfs's partition.
fn size(v: &Value) -> u64 {
    let l = Layout::from_json(v.clone()).unwrap();
    let p = l.disks[0].parts.iter().find(|p| p.name == "vda3").unwrap();
    p.sectors * 512
}

fn btrfs(v: &mut Value) -> &mut Value {
    let l = v.get_mut("storage").unwrap().get_mut("btrfs").unwrap();
    &mut l.as_array_mut().unwrap()[0]
}

/// The figures of the live system: its files, what they take compressed, and
/// the least of them.
fn live(v: &mut Value, bytes: u64, disk: u64, sure: u64) {
    let o = Obj::new()
        .set("live_bytes", bytes)
        .set("live_disk_bytes", disk)
        .set("live_sure_bytes", sure)
        .set("live_compressed", false)
        .set("metadata_bytes", 100 * MIB)
        .set("why", Value::Null);
    set_at(btrfs(v), &["space"], o.build());
}

/// Snapshots of /, the oldest first, each a directory's of the root, with
/// the least and the most that each adds.
fn snapshots(v: &mut Value, l: &[(&str, u64, u64)]) {
    let subs = btrfs(v)
        .get_mut("subvolumes")
        .unwrap()
        .as_array_mut()
        .unwrap();
    for (i, (path, least, most)) in l.iter().enumerate() {
        let o = Obj::new()
            .set("live", false)
            .set("seen", true)
            .set("full_bytes", 8 * GIB)
            .set("full_disk_bytes", 4 * GIB)
            .set("adds_bytes", *least)
            .set("adds_disk_bytes", *least / 2)
            .set("adds_most_bytes", *most)
            .set("adds_most_disk_bytes", *most / 2);
        subs.push(
            Obj::new()
                .set("id", 300 + i as u64)
                .set("gen", 90 + i as u64)
                .set("parent", 257u64)
                .set("top_level", 257u64)
                .set("parent_uuid", "bc000000-0000-4000-8000-000000000008")
                .set("uuid", format!("bc000000-0000-4000-8000-0000000001{i:02}"))
                .set("path", format!("<FS_TREE>/root/{path}"))
                .set("readonly", true)
                .set("space", o.build())
                .build(),
        );
    }
}

/// The snapshots that B fills after the boot stage, in order.
fn order(b: &Built) -> Vec<&str> {
    let all = b.stage(crate::load::Stage::Snapshots).iter();
    let all = all.filter(|c| c.argv.get(2).is_some_and(|v| v == "fill"));
    all.map(|c| &*c.argv[4]).collect()
}

/// Those that the note N names in its field.
fn named(n: &Note) -> Vec<&str> {
    let (_, f) = n.fields.iter().find(|(k, _)| *k == "snapshots").unwrap();
    let all = f.as_array().unwrap().iter();
    all.filter_map(Value::as_str).collect()
}

fn opts(args: &[&str]) -> Options {
    let mut a: Vec<String> = vec!["l.json".into()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        panic!("{args:?}")
    };
    *Box::new(o)
}

fn built(v: &Value, args: &[&str]) -> Built {
    built_on(v, args, vec![])
}

/// The same, where the targets of some disks have so many bytes.
fn built_on(v: &Value, args: &[&str], target_bytes: Vec<(String, u64)>) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let to = |d: &str| (d.to_string(), d.replace("vd", "vt"));
    let m = Mapping {
        pairs: l.disks.iter().map(|d| to(&d.name)).collect(),
        target_bytes,
        ..Mapping::default()
    };
    commands::build(&l, &opts(args), &m)
}

fn notes(b: &Built, code: NoteCode) -> Vec<Note> {
    b.coded_notes()
        .into_iter()
        .filter(|n| n.code == code)
        .collect()
}

/// An archiver that lists OUT, in pieces, and keeps what it was asked.
struct Lists(Result<String, String>, Rc<RefCell<Vec<String>>>);

impl Runner for Lists {
    fn run(&self, _: &str, args: &[&str]) -> Option<String> {
        (args == ["--version"]).then(|| "rustic 0.11+backotter.1".into())
    }

    fn read_archiver(
        &self,
        path: &str,
        args: &[&str],
        _: &[(String, String)],
        asks: bool,
        to: &mut dyn FnMut(&[u8]),
    ) -> Result<(), String> {
        assert!(!asks);
        self.1
            .borrow_mut()
            .push(format!("{path} {}", args.join(" ")));
        self.0.clone().map(|o| o.as_bytes().chunks(7).for_each(to))
    }
}

const REPO: [&str; 4] = ["--repo", "/r", "--password-file", "/pw"];

/// What the plan of V says, with ARGS and the archiver's answer OUT: its
/// problems, its notes, and what the archiver was asked.
fn asked(
    v: &Value,
    args: &[&str],
    out: Result<String, String>,
) -> (Vec<Problem>, Notes, Vec<String>) {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let runner = Lists(out, Rc::clone(&calls));
    let sys = Sys::new(Tree::new("scn-space").root(), Box::new(runner), true);
    let o = opts(args);
    let b = built(v, args);
    let (mut p, mut n) = (Vec::new(), Notes::new());
    for _ in 0..2 {
        // Twice, as --json plans: asked once all the same.
        (p, n) = (Vec::new(), Notes::new());
        space::confirm(
            &sys,
            &o,
            Some("/usr/bin/rustic-bko"),
            &b,
            true,
            &mut p,
            &mut n,
        );
    }
    let calls = calls.borrow().clone();
    (p, n, calls)
}

/// A file of the listing: PATH, its SIZE, and MORE fields.
fn file(path: &str, size: u64, more: &str) -> String {
    format!(r#"{{"path":"{path}","name":"a \"}}\" ]","type":"file","size":{size}{more}}}"#)
}

fn listing(l: &[String]) -> Result<String, String> {
    Ok(format!("[{}]\n", l.join(",")))
}

#[test]
fn a_live_system_that_cant_fit_is_refused_when_the_backup_says_so_too() {
    let mut v = fedora();
    let size = size(&v);
    live(&mut v, size + 3 * GIB, size + 3 * GIB, size + 2 * GIB);
    let a = [&REPO[..], &["--snapshot", "1a2b"]].concat();
    let half = size / 2;
    let both = listing(&[file("/usr/a", half, ""), file("home/b", half + GIB, "")]);
    let (p, n, calls) = asked(&v, &a, both.clone());
    assert_eq!((p.len(), n.0.len()), (1, 0));
    assert_eq!(p[0].code, ProblemCode::LiveWontFit);
    // The lower of the two figures.
    let (need, most) = space::figures(size + GIB, size);
    assert_eq!(
        p[0].text,
        format!(
            "Nothing was written. The live system needs at least {need}, but this disk can hold only {most}. Restore to a bigger disk. If you're sure this is wrong, use `--no-space-check`. Details: btrfs bc000000-0000-4000-8000-000000000004 (/, /home); no compression on the new disk.",
        )
    );
    assert_eq!(calls.len(), 1);
    assert!(
        calls[0].contains(" ls --json --long --recursive "),
        "{calls:?}"
    );
    // What the restore leaves out isn't counted: the same exclusions.
    assert!(
        calls[0].contains(" --glob !") && calls[0].ends_with(" 1a2b"),
        "{calls:?}"
    );

    // --no-space-check: a warning, and nothing is asked.
    let (p, n, calls) = asked(&v, &[&a[..], &["--no-space-check"]].concat(), both.clone());
    assert!(p.is_empty() && calls.is_empty(), "{p:?} {calls:?}");
    assert_eq!(n.0.len(), 1);
    assert_eq!(n.0[0].code, NoteCode::LiveMayNotFit);
    // Once the disk is partitioned, "nothing was written" isn't so.
    let (p, ..) = asked(&v, &[&a[..], &["--only", "format"]].concat(), both.clone());
    assert!(p[0].text.starts_with("The live system needs"), "{p:?}");
    // Nor for a stage that runs on disks erased already.
    let (p, n, calls) = asked(&v, &[&a[..], &["--only", "restore"]].concat(), both);
    assert!(p.is_empty() && n.0.is_empty() && calls.is_empty());

    // The backup has less: it fits, so it goes on.
    let (p, n, _) = asked(&v, &a, listing(&[file("/usr/a", half, "")]));
    assert!(p.is_empty(), "{p:?}");
    assert!(n.0[0].text.contains("the restore goes on"), "{n:?}");
}

#[test]
fn where_the_backup_cant_be_asked_nothing_is_refused() {
    let mut v = fedora();
    let size = size(&v);
    live(&mut v, 2 * size, 2 * size, 2 * size);
    let full = file("/a", 2 * size, "");
    let cases: Vec<(Vec<&str>, Result<String, String>, &str)> = vec![
        (vec![], listing(&[full.clone()]), "no --repo"),
        (vec!["--repo", "/r"], listing(&[full.clone()]), "ask for the password"),
        ([&REPO[..], &["--archiver", "restic-bko"]].concat(), listing(&[full.clone()]), "restic"),
        (REPO.to_vec(), Err("no route".into()), "no route"),
        // Cut short, or no listing.
        (REPO.to_vec(), Ok(format!("[{full},")), "can read"),
        (REPO.to_vec(), Ok(format!("[{full}}}]")), "can read"),
        // Marked for compression, the restore's files are too.
        (
            REPO.to_vec(),
            listing(&[full.clone(), r#"{"path":"/b","type":"dir","generic_attributes":{"linux.inode_flags":4}}"#.into()]),
            "marked for compression",
        ),
        (
            REPO.to_vec(),
            listing(&[full.clone(), r#"{"path":"/b","type":"dir","extended_attributes":[{"name":"btrfs.compression","value":"enN0ZA=="}]}"#.into()]),
            "marked for compression",
        ),
    ];
    for (args, out, why) in cases {
        let (p, n, calls) = asked(&v, &args, out);
        // (Not once more after a failure, which may have taken 2 minutes.)
        assert!(p.is_empty() && calls.len() < 2, "{why}: {p:?} {calls:?}");
        assert_eq!(n.0.len(), 1, "{why}");
        assert!(n.0[0].text.contains(why), "{why}: {}", n.0[0].text);
    }
}

#[test]
fn the_backups_sum_is_a_lower_bound() {
    let mut v = fedora();
    let size = size(&v);
    live(&mut v, 2 * size, 2 * size, 2 * size);
    let part = size - 10 * MIB;
    let refused = |more: &[String]| {
        let l = [&[file("/a", part, "")], more].concat();
        !asked(&v, &REPO, listing(&l)).0.is_empty()
    };
    let links = |n: u64| format!(r#","links":2,"inode":{n},"device_id":7"#);
    assert!(refused(&[file("/b", 20 * MIB, "")]));
    // One with holes, a small one, a directory.
    assert!(!refused(&[file(
        "/b",
        20 * MIB,
        r#","generic_attributes":{"unix.sparse":true}"#
    )]));
    assert!(!refused(&vec![file("/b", 64 << 10, ""); 1000]));
    assert!(!refused(&[
        file("/b", 20 * MIB, "").replace("\"file\"", "\"dir\"")
    ]));
    // Names of one file count once, and one without its number not at all.
    assert!(!refused(&[
        file("/b", 9 * MIB, &links(3)),
        file("/c", 9 * MIB, &links(3))
    ]));
    assert!(refused(&[
        file("/b", 9 * MIB, &links(3)),
        file("/c", 9 * MIB, &links(4))
    ]));
    assert!(!refused(&[file("/b", 20 * MIB, r#","links":2"#)]));
    // What goes onto another file system.
    assert!(!refused(&[file("/boot/b", 20 * MIB, "")]));
    assert!(refused(&[file("/bootb/b", 20 * MIB, "")]));
}

#[test]
fn whats_compressed_or_unknown_is_never_in_doubt() {
    let mut v = fedora();
    let size = size(&v);
    live(&mut v, 3 * size, 2 * size, 2 * size);
    let doubts = |v: &Value| built(v, &[]).space.len();
    assert_eq!(doubts(&v), 1);
    // The new disk compresses: by fstab, by a property, or as something did.
    let zstd = text(&v, &[("subvol=root", "subvol=root,compress=zstd:1")]);
    let mut prop = v.clone();
    let of = Obj::new().set("compression", "zstd").build();
    let subs = btrfs(&mut prop)
        .get_mut("subvolumes")
        .unwrap()
        .as_array_mut()
        .unwrap();
    set_at(&mut subs[0], &["properties"], of);
    let unsaid = text(&v, &[("\"no_holes\"", "\"no_holes\",\"compress_zstd\"")]);
    // Or a file of it is marked.
    let mut marked = v.clone();
    set_at(
        btrfs(&mut marked),
        &["space", "live_compressed"],
        Value::Bool(true),
    );
    for (v, how) in [
        (&zstd, "fstab"),
        (&prop, "property"),
        (&unsaid, "feature"),
        (&marked, "marked"),
    ] {
        assert_eq!(doubts(v), 0, "{how}");
        let n = notes(&built(v, &[]), NoteCode::LiveMayNotFit);
        assert_eq!(n.len(), 1, "{how}");
        let took = if how == "marked" { 3 * size } else { 2 * size };
        assert!(n[0].text.contains(&human(took)), "{how}: {}", n[0].text);
    }
    // A btrfs on the whole disk, of any size here.
    let whole = text(&v, &[("\"devices\":[\"vda3\"]", "\"devices\":[\"vda\"]")]);
    assert_eq!(doubts(&whole), 0);
    // An older dump.
    assert_eq!(doubts(&fedora()), 0);
    let old = built(&fedora(), &[]).coded_notes();
    assert!(
        old.iter().all(|n| n.code != NoteCode::LiveMayNotFit),
        "{old:?}"
    );
    // One whose time ran out before all of the live system was measured, but
    // what it came to is too much already.
    let mut part = v.clone();
    set_at(btrfs(&mut part), &["space", "live_bytes"], Value::Null);
    set_at(btrfs(&mut part), &["space", "why"], Value::from("late"));
    assert_eq!(doubts(&part), 1);
}

#[test]
fn a_profile_with_copies_holds_less() {
    let mut v = fedora();
    let size = size(&v);
    live(&mut v, size, size, size / 2 + GIB);
    assert!(built(&v, &[]).space.is_empty());
    let dup = text(&v, &[("\"data\":[\"single\"]", "\"data\":[\"dup\"]")]);
    let d = built(&dup, &[]).space;
    assert_eq!((d.len(), d[0].most), (1, size / 2));
    // By how it is made, not by how it was: with one device left of three,
    // its data has no copies.
    let one_left = text(
        &v,
        &[
            ("\"data\":[\"single\"]", "\"data\":[\"raid1c3\"]"),
            ("\"num_devices\":1", "\"num_devices\":3"),
        ],
    );
    assert!(built(&one_left, &[]).space.is_empty());
}

#[test]
fn a_tenth_stays_free_but_never_more_than_half_of_what_was() {
    let with = |bytes: u64, was_free: Option<u64>| {
        let mut v = fedora();
        let size = size(&v);
        live(&mut v, bytes, bytes, 0);
        let mut t = v.compact();
        if let Some(free) = was_free {
            // The superblock's figures.
            let re = |t: &str, k: &str, n: u64| {
                let at = t.find(&format!("\"{k}\":")).unwrap() + k.len() + 3;
                let end = at + t[at..].find([',', '}']).unwrap();
                format!("{}{n}{}", &t[..at], &t[end..])
            };
            t = re(&t, "bytes_used", size - free);
            // (Its device's.)
            let device = t.find("\"device\":{\"devid\"").unwrap();
            t = t[..device].to_string() + &re(&t[device..], "total_bytes", size);
        }
        let v = crate::json::parse(&t).unwrap();
        notes(&built(&v, &[]), NoteCode::LiveMayNotFit).len()
    };
    let size = size(&fedora());
    // Metadata: 100 MiB, twice.
    let meta = 200 * MIB;
    let plenty = Some(size);
    assert_eq!(with(size / 10 * 9 - meta - MIB, plenty), 0);
    assert_eq!(with(size / 10 * 9 - meta + 2 * MIB, plenty), 1);
    // The source had 1 GiB free: half of it is kept on as big a disk.
    assert_eq!(with(size - meta - 513 * MIB, Some(GIB)), 0);
    assert_eq!(with(size - meta - 511 * MIB, Some(GIB)), 1);
}

#[test]
fn snapshots_that_dont_fit_are_named() {
    let mut v = fedora();
    let size = size(&v);
    let meta = 200 * MIB;
    live(&mut v, size / 10 * 9 - meta - 3 * GIB, 0, 0);
    snapshots(
        &mut v,
        &[
            ("old", GIB / 2, GIB),
            ("big", 9 * GIB, 9 * GIB),
            ("new", 2 * GIB, 3 * GIB),
        ],
    );
    let b = built(&v, &REPO);
    assert!(b.space.is_empty(), "{:?}", b.space);
    assert_eq!(order(&b), ["root/new", "root/big", "root/old"]);
    let n = notes(&b, NoteCode::SnapshotsMayNotFit);
    assert_eq!(n.len(), 1, "{:?}", b.coded_notes());
    let t = &n[0].text;
    // The newest first, which may have what the dump counted for the others: up to all
    // that it holds.
    assert!(
        t.contains("root/new (up to 8 GiB), root/big (up to 9 GiB), root/old (up to 1 GiB)."),
        "{t}"
    );
    assert!(t.contains("ends with exit status 7"), "{t}");
    assert!(!t.contains("before the system can start"), "{t}");
    assert_eq!(named(&n[0]), ["root/new", "root/big", "root/old"]);
    // (The sum has each file once.)
    let mut all = n[0].fields.iter();
    let (_, all) = all.find(|(k, _)| *k == "needed_bytes").unwrap();
    assert_eq!(all.as_u64(), Some(size / 10 * 9 + 10 * GIB));
    // A file that all three have, and only the oldest was counted with.
    let mut v = fedora();
    live(&mut v, size / 10 * 9 - meta - 3 * GIB, 0, 0);
    snapshots(&mut v, &[("1", 7 * GIB, 7 * GIB), ("2", 0, 0), ("3", 0, 0)]);
    let n = notes(&built(&v, &REPO), NoteCode::SnapshotsMayNotFit);
    assert_eq!(named(&n[0]), ["root/3", "root/2", "root/1"]);
    // Those of another subvolume that come first, and fit.
    let subs = btrfs(&mut v).get_mut("subvolumes").unwrap();
    for s in subs.as_array_mut().unwrap() {
        if s.get_str("path").is_some_and(|p| p.ends_with("/3")) {
            s.put("parent_uuid", "bc000000-0000-4000-8000-000000000007");
        }
    }
    let n = notes(&built(&v, &REPO), NoteCode::SnapshotsMayNotFit);
    assert_eq!(named(&n[0]), ["root/2", "root/1"]);

    // They fit: no warning.
    let mut v = fedora();
    live(&mut v, GIB, GIB, 0);
    snapshots(&mut v, &[("older", MIB, MIB), ("old", MIB, MIB)]);
    let b = built(&v, &REPO);
    assert!(notes(&b, NoteCode::SnapshotsMayNotFit).is_empty());
    assert_eq!(order(&b), ["root/older", "root/old"]);
    let mut v = fedora();
    snapshots(&mut v, &[("old", MIB, MIB)]);
    // As copies each takes all that it holds, and the live system with them.
    live(&mut v, size / 10 * 9 - meta - 7 * GIB, 0, 0);
    assert!(notes(&built(&v, &[]), NoteCode::SnapshotsMayNotFit).is_empty());
    let n = notes(
        &built(&v, &["--btrfs-snapshots", "copy"]),
        NoteCode::LiveMayNotFit,
    );
    let said = format!("restored with it {} more", human(8 * GIB));
    assert!(n[0].text.contains(&said), "{n:?}");
    // One that no mount shows isn't in the backup: not a word of it.
    let mut out = v.clone();
    let subs = btrfs(&mut out)
        .get_mut("subvolumes")
        .unwrap()
        .as_array_mut()
        .unwrap();
    let last = subs.last_mut().unwrap();
    set_at(last, &["path"], Value::from("<FS_TREE>/elsewhere"));
    set_at(last, &["parent"], Value::from(5u64));
    set_at(last, &["space", "seen"], Value::Bool(false));
    for how in ["shared", "copy"] {
        let b = built(&out, &["--btrfs-snapshots", how]);
        let mut n = notes(&b, NoteCode::SnapshotsMayNotFit);
        n.extend(notes(&b, NoteCode::LiveMayNotFit));
        assert!(n.is_empty(), "{how}: {n:?}");
    }
    // One that wasn't measured: it says so.
    let subs = btrfs(&mut v)
        .get_mut("subvolumes")
        .unwrap()
        .as_array_mut()
        .unwrap();
    if let Some(Value::Obj(o)) = subs.last_mut() {
        o.retain(|(k, _)| k != "space");
    }
    let all = built(&v, &[]).coded_notes();
    assert!(
        all.iter().any(|n| n
            .text
            .contains("how much 1 of its snapshots hold isn't known")),
        "{all:?}"
    );
}

/// Where the live system was measured and not all snapshots were, and the source had more
/// in use than fits, there is the same warning, with the names of those known.
#[test]
fn snapshots_that_werent_measured_may_not_fit() {
    let mut v = fedora();
    let size = size(&v);
    live(&mut v, GIB, GIB, 0);
    snapshots(&mut v, &[("1", MIB, MIB), ("2", MIB, MIB)]);
    let subs = btrfs(&mut v).get_mut("subvolumes").unwrap();
    for s in subs.as_array_mut().unwrap() {
        if s.get_u64("id") >= Some(300) {
            set_at(s, &["space"], Value::Null);
        }
    }
    let of = |used: u64| {
        let re = |k: &str| {
            let t = v.compact();
            let at = t.find(&format!("\"{k}\":")).unwrap() + k.len() + 3;
            let end = at + t[at..].find([',', '}']).unwrap();
            format!("{}{used}{}", &t[..at], &t[end..])
        };
        let b = built(&crate::json::parse(&re("bytes_used")).unwrap(), &REPO);
        let n = notes(&b, NoteCode::SnapshotsMayNotFit);
        (order(&b).join(" "), n)
    };
    let (order, n) = of(size);
    assert_eq!((&*order, n.len()), ("root/2 root/1", 1));
    assert!(named(&n[0]).is_empty(), "{n:?}");
    let t = &n[0].text;
    for said in [
        "Which will be missing isn't known",
        "how much 2 of its snapshots hold isn't known",
    ] {
        assert!(t.contains(said), "{t}");
    }
    let (order, n) = of(GIB);
    assert_eq!((&*order, n.len()), ("root/1 root/2", 0));
}

/// Where the live system leaves less than what stays free, every other snapshot is named.
#[test]
fn a_live_system_that_takes_all_leaves_no_room_for_snapshots() {
    let mut v = fedora();
    let size = size(&v);
    live(&mut v, size / 10 * 9, 0, 0);
    let b = built(&v, &REPO);
    assert_eq!(notes(&b, NoteCode::LiveMayNotFit).len(), 1);
    assert!(notes(&b, NoteCode::SnapshotsMayNotFit).is_empty());
    snapshots(&mut v, &[("1", MIB, MIB), ("2", MIB, MIB)]);
    let b = built(&v, &REPO);
    assert_eq!(notes(&b, NoteCode::LiveMayNotFit).len(), 1);
    let n = notes(&b, NoteCode::SnapshotsMayNotFit);
    assert_eq!(named(&n[0]), ["root/2", "root/1"]);
    let said = "there is no room for any of them: root/2, root/1.";
    assert!(n[0].text.contains(said), "{n:?}");
}

/// `mounted_tests::layout`'s btrfs, with what the dump says of it: the live
/// system's LIVE bytes, and of each subvolume of SUBS its path, whether it is
/// live, all that it holds, and the least and the most that it adds.
#[cfg(target_os = "linux")]
fn held(mut v: Value, bytes: u64, sure: u64, subs: &[(&str, bool, u64, u64, u64)]) -> Value {
    live(&mut v, bytes, bytes, sure);
    let all = btrfs(&mut v).get_mut("subvolumes").unwrap();
    // (@rootfs is compressed there.)
    all.as_array_mut().unwrap()[0].put("properties", Obj::new().build());
    for (path, is_live, full, least, most) in subs {
        let mut its = all.as_array_mut().unwrap().iter_mut();
        let its = its.find(|s| s.get_str("path").is_some_and(|p| p.ends_with(path)));
        let o = Obj::new()
            .set("live", *is_live)
            .set("seen", true)
            .set("full_bytes", *full)
            .set("adds_bytes", *least)
            .set("adds_most_bytes", *most);
        set_at(its.unwrap(), &["space"], o.build());
    }
    v
}

/// A mounted snapshot is made as one: it counts by what it adds.  One that the
/// live system needs counts with that, any other may be missing.
#[cfg(target_os = "linux")]
#[test]
fn a_mounted_snapshot_counts_by_what_it_adds() {
    use crate::load::shared::mounted_tests::layout;
    let of = |opts: &str| {
        let line = format!("subvol=@old{opts}");
        layout(
            &[(257, "@home", 0, false), (258, "@old", 257, true)],
            &[("/home", "@home"), ("/mnt/old", "@old")],
            &[("/home", "subvol=@home"), ("/mnt/old", &line)],
        )
    };
    let size = size(&of(""));
    let codes = |v: &Value, args: &[&str]| {
        let b = built(v, &[&REPO[..], args].concat());
        let n = |c| notes(&b, c).len();
        (
            n(NoteCode::LiveMayNotFit),
            n(NoteCode::SnapshotsMayNotFit),
            b.space.len(),
        )
    };
    let with = |opts: &str, adds: u64| {
        let old = ("@old", false, size, adds, adds);
        held(of(opts), size / 2, size / 2, &[old])
    };
    // It holds as much as the disk, but adds next to nothing.
    for opts in ["", ",nofail"] {
        assert_eq!(codes(&with(opts, MIB), &[]), (0, 0, 0), "{opts}");
    }
    assert_eq!(codes(&with("", size / 2), &[]), (1, 0, 0));
    assert_eq!(codes(&with(",nofail", size / 2), &[]), (0, 1, 0));
    // In full after all.
    let copy = ["--btrfs-snapshots", "copy"];
    assert_eq!(codes(&with(",nofail", MIB), &copy), (1, 0, 0));
    // The backup's files of it are no part of the live system's sum.
    let v = held(of(""), 2 * size, 2 * size, &[("@old", false, size, 0, 0)]);
    let d = built(&v, &REPO).space;
    assert!(d[0].globs.contains(&"!/mnt/old/**".to_string()), "{d:?}");
}

/// What the live system needs is made before an older snapshot: so that is what may be
/// missing, and is named.
#[cfg(target_os = "linux")]
#[test]
fn an_old_snapshot_takes_no_live_ones_room() {
    use crate::load::shared::mounted_tests::layout;
    let v = |old: u64, work: u64| {
        let v = layout(
            &[
                (257, "@home", 0, false),
                (258, "@s/1", 257, true),
                (259, "@work", 256, false),
                (260, "@s/2", 257, true),
            ],
            &[("/home", "@home"), ("/mnt/top", "")],
            &[("/home", "subvol=@home")],
        );
        let size = size(&v);
        // (A tenth stays free, and the metadata.)
        let left = size - size / 10 - 200 * MIB;
        let subs = [
            ("@s/1", false, size, old, old),
            ("@work", false, size, work, work),
            ("@s/2", false, size, MIB, MIB),
        ];
        held(v, left - 3 * GIB, 0, &subs)
    };
    let said = |v: &Value| {
        let b = built(v, &REPO);
        assert!(notes(&b, NoteCode::LiveMayNotFit).is_empty());
        notes(&b, NoteCode::SnapshotsMayNotFit)
    };
    assert!(said(&v(GIB / 2, 2 * GIB)).is_empty());
    let n = said(&v(5 * GIB / 2, 2 * GIB));
    let t = &n[0].text;
    let is_named = ["@s/1", "@s/2", "@work"].map(|s| t.contains(&format!("{s} (")));
    // (The newest old one may have what was counted for the other.)
    assert_eq!(is_named, [true, true, false], "{t}");
    // The live one alone is too much: no other can help.
    let b = built(&v(0, 4 * GIB), &REPO);
    assert_eq!(notes(&b, NoteCode::LiveMayNotFit).len(), 1);
}

/// The plan tells the step that fills a snapshot how much stays free.
#[cfg(target_os = "linux")]
#[test]
fn a_late_snapshots_step_has_what_stays_free() {
    use crate::load::shared::mounted_tests::layout;
    let v = layout(
        &[(257, "@home", 0, false), (258, "@s/1", 257, true)],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let size = size(&v);
    let keep = |used: Option<u64>, available: Option<u64>| {
        let mut v = v.clone();
        if let Some(used) = used {
            let at = ["storage", "disks", "0", "partitions", "2", "content"];
            let sb = v.at_mut(&at).unwrap();
            set_at(sb, &["bytes_used"], Value::from(used));
            set_at(sb, &["total_bytes"], Value::from(size));
        }
        let mounts = v.at_mut(&["storage", "mounts"]).unwrap();
        for m in mounts.as_array_mut().unwrap() {
            match available {
                Some(n) => set_at(m, &["available_bytes"], Value::from(n)),
                None => set_at(m, &["available_bytes"], Value::Null),
            }
        }
        let b = built(&v, &REPO);
        let all = b.stage(crate::load::Stage::Snapshots).iter();
        let mut all = all.flat_map(|c| c.argv.windows(2));
        let said = all.find(|w| w[0] == "--keep-free");
        said.map(|w| w[1].parse::<u64>().unwrap())
    };
    let tenth = Some(size / 10);
    assert_eq!(keep(Some(0), None), tenth);
    assert_eq!(keep(Some(0), Some(size / 2)), tenth);
    // Half of what was free on the source, by whichever figure is less.
    assert_eq!(keep(Some(size - GIB), None), Some(GIB / 2));
    assert_eq!(keep(Some(size - GIB), Some(GIB / 2)), Some(GIB / 4));
    assert_eq!(keep(Some(size - GIB), Some(2 * GIB)), Some(GIB / 2));
    // But never so little that the watch comes too late.
    for free in [0, 9, GIB / 2] {
        assert_eq!(keep(Some(size - GIB), Some(free)), Some(256 * MIB));
    }
}

/// On a whole disk it goes by the size of the target; also of a second one in the btrfs.
#[cfg(target_os = "linux")]
#[test]
fn some_space_stays_free_on_a_whole_disk() {
    use crate::load::shared::mounted_tests::layout;
    let v = layout(
        &[(257, "@home", 0, false), (258, "@s/1", 257, true)],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let size = size(&v);
    let keep = |v: &Value, bytes: u64| {
        let b = built_on(v, &REPO, vec![("vdc".into(), bytes)]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let all = b.stage(crate::load::Stage::Snapshots).iter();
        let mut all = all.flat_map(|c| c.argv.windows(2));
        let said = all.find(|w| w[0] == "--keep-free");
        said.map(|w| w[1].parse::<u64>().unwrap())
    };
    let disks = |v: &mut Value, content: Value| {
        let all = v.at_mut(&["storage", "disks"]).unwrap();
        let all = all.as_array_mut().unwrap();
        let mut disk = all[0].clone();
        disk.put("name", "vdc");
        disk.put("partitions", Value::Arr(vec![]));
        disk.put("partition_table", Value::Null);
        disk.put("content", content);
        all.push(disk);
    };
    let at = ["storage", "disks", "0", "partitions", "2", "content"];
    let mut whole = text(&v, &[("vda3", "vdc")]);
    let content = whole.at(&at).unwrap().clone();
    let parts = whole.at_mut(&["storage", "disks", "0", "partitions"]);
    parts.unwrap().as_array_mut().unwrap().pop();
    disks(&mut whole, content);
    assert_eq!(keep(&whole, 20 * GIB), Some(2 * GIB));

    let both = "\"devices\":[\"vda3\",\"vdc\"]";
    let mut two = text(&v, &[("\"devices\":[\"vda3\"]", both)]);
    let mut content = two.at(&at).unwrap().clone();
    content.put("devid", 2u64);
    disks(&mut two, content);
    assert_eq!(keep(&two, 20 * GIB), Some((size + 20 * GIB) / 10));
}

/// A btrfs on a whole disk and on LUKS on another: each counts by its own target's size.
#[test]
fn whole_disks_count_by_their_targets_in_luks_too() {
    let mut v = text(
        &corpus_dump("pikaos4-luks"),
        &[(r#""devices":["dm-0"]"#, r#""devices":["vdc","dm-0"]"#)],
    );
    let dm = v.at_mut(&["storage", "dm_devices", "0"]).unwrap();
    dm.put("slaves", vec!["vdd".to_string()]);
    let mapped = dm.get_u64("size_bytes").unwrap();
    let mut its = dm.get("content").unwrap().clone();
    its.at_mut(&["device"]).unwrap().put("devid", 2u64);
    let disks = v.at_mut(&["storage", "disks"]).unwrap();
    let disks = disks.as_array_mut().unwrap();
    let parts = disks[0].get_mut("partitions").unwrap();
    let luks = parts.as_array_mut().unwrap().pop().unwrap();
    let old = disks[0].get_u64("size_bytes").unwrap();
    for (name, content) in [("vdc", &its), ("vdd", luks.get("content").unwrap())] {
        let mut disk = disks[0].clone();
        disk.put("name", name);
        disk.put("partitions", Value::Arr(vec![]));
        disk.put("partition_table", Value::Null);
        disk.put("content", content.clone());
        disks.push(disk);
    }
    let most = |need: u64| {
        let mut v = v.clone();
        live(&mut v, need, need, need);
        let to = vec![("vdc".into(), 10 * GIB), ("vdd".into(), 100 * GIB)];
        let b = built_on(&v, &[], to);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        b.space.first().map(|d| d.most)
    };
    // (LUKS's header is as big as it was.)
    assert_eq!(most(200 * GIB), Some(10 * GIB + mapped + (100 * GIB - old)));
    assert_eq!(most(60 * GIB), None);
}

/// With the newest first, one that something goes by the ID of is made before those.  If
/// it finds no room, the newest must write itself what the two share.
#[cfg(target_os = "linux")]
#[test]
fn one_made_first_for_its_id_may_be_missing_for_the_newest() {
    use crate::load::shared::mounted_tests::layout;
    for (line, want) in [
        (None, ["@s/3", "@s/2", "@s/1"]),
        (Some("subvolid=258,noauto"), ["@s/1", "@s/3", "@s/2"]),
    ] {
        let mut lines = vec![("/home", "subvol=@home")];
        lines.extend(line.map(|l| ("/mnt/old", l)));
        let v = layout(
            &[
                (257, "@home", 0, false),
                (258, "@s/1", 257, true),
                (259, "@s/2", 258, true),
                (260, "@s/3", 259, true),
            ],
            &[("/home", "@home"), ("/mnt/top", "")],
            &lines,
        );
        // (A tenth stays free, and the metadata.)
        let left = size(&v) / 10 * 9 - 200 * MIB;
        let subs = [
            ("@s/1", false, 5 * GIB, 5 * GIB, 5 * GIB),
            ("@s/2", false, 5 * GIB, 0, 0),
            ("@s/3", false, 5 * GIB, 0, 0),
        ];
        let b = built(&held(v, left - GIB, 0, &subs), &REPO);
        assert_eq!(order(&b), want);
        let n = notes(&b, NoteCode::SnapshotsMayNotFit);
        assert_eq!(named(&n[0]), want, "{n:?}");
        assert_eq!(n[0].text.matches("(up to 5 GiB)").count(), 3, "{n:?}");
    }
}

/// What the dump took a live snapshot to be made from may be made after it here: then
/// that one's files are its own to write, but no more than it holds.
#[cfg(target_os = "linux")]
#[test]
fn a_live_snapshot_counts_by_what_it_is_made_from_here() {
    use crate::load::shared::mounted_tests::layout;
    let need = |full: u64, made_from: Option<u64>| {
        let v = layout(
            &[
                (257, "@home", 0, false),
                (258, "@s/1", 257, true),
                (259, "@s/2", 258, true),
                (260, "@work", 259, false),
            ],
            &[("/home", "@home"), ("/mnt/top", "")],
            &[("/home", "subvol=@home")],
        );
        let size = size(&v);
        let subs = [
            ("@s/1", false, 5 * GIB, 2 * GIB, 2 * GIB),
            ("@s/2", false, 5 * GIB, GIB, GIB),
            ("@work", false, full, 0, MIB),
        ];
        let mut v = held(v, size - size / 10 - GIB, 0, &subs);
        if let Some(id) = made_from {
            let all = btrfs(&mut v).get_mut("subvolumes").unwrap();
            let mut all = all.as_array_mut().unwrap().iter_mut();
            let work = all.find(|s| s.get_u64("id") == Some(260)).unwrap();
            set_at(work, &["space", "made_from"], Value::from(id));
        }
        let n = notes(&built(&v, &REPO), NoteCode::LiveMayNotFit);
        n.first().map(|n| n.text.clone())
    };
    // An older dump doesn't say, and had it made from @s/2.
    for from in [None, Some(259)] {
        let t = need(5 * GIB, from).unwrap();
        assert!(t.contains("restored with it 3 GiB more"), "{t}");
    }
    let t = need(2 * GIB, None).unwrap();
    assert!(t.contains("restored with it 2 GiB more"), "{t}");
    assert_eq!(need(5 * GIB, Some(257)), None);
}

/// The corpus's Debian on ZFS, the pool uncompressed, with LOGICAL bytes in
/// its root dataset, which refers to REFERENCED.
fn on_zfs(logical: u64, referenced: u64) -> Value {
    let mut v = text(&corpus_dump("debian13-zfs"), &[("\"lz4\"", "\"off\"")]);
    let tools = v
        .get_mut("storage")
        .unwrap()
        .get_mut("zfs")
        .unwrap()
        .get_mut("tools")
        .unwrap();
    let pool = &mut tools
        .get_mut("imported_pools")
        .unwrap()
        .as_array_mut()
        .unwrap()[0];
    set_at(pool, &["size"], Value::from(13_421_772_800u64));
    for d in tools.get_mut("datasets").unwrap().as_array_mut().unwrap() {
        let root = d.get_str("name") == Some("rpool/ROOT/debian");
        let n = if root { logical } else { 4096 };
        set_at(
            d,
            &["space"],
            Obj::new().set("logical_referenced_bytes", n).build(),
        );
        if root {
            set_at(d, &["referenced"], Value::from(referenced));
        }
    }
    v
}

#[test]
fn a_zfs_pool_is_refused_only_by_both_figures() {
    let v = on_zfs(20 * GIB, 12 * GIB);
    let (p, _, calls) = asked(
        &v,
        &REPO,
        listing(&[file("/usr/a", 15 * GIB, ""), file("/boot/b", GIB, "")]),
    );
    assert_eq!((p.len(), calls.len()), (1, 1), "{p:?}");
    assert!(
        p[0].text.contains("at least 15.0 GiB,") && p[0].text.contains("ZFS pool rpool (/"),
        "{}",
        p[0].text
    );
    assert_eq!(p[0].str_field("fstype"), Some("zfs"));
    assert!(
        asked(&v, &REPO, listing(&[file("/usr/a", 9 * GIB, "")]))
            .0
            .is_empty()
    );
    let doubts = |v: &Value| built(v, &REPO).space.len();
    // A tenth less than ZFS says, which counts more than the files.
    assert_eq!(doubts(&on_zfs(14 * GIB, 12 * GIB)), 0);
    // Compression or dedup anywhere in it: a warning at most.
    let some = text(
        &v,
        &[(
            "\"compression\":\"off\",\"recordsize\":131072",
            "\"compression\":\"on\",\"recordsize\":131072",
        )],
    );
    assert_eq!(doubts(&some), 0);
    let dedup = text(
        &v,
        &[(
            "\"properties\":{\"mountpoint\":{\"value\":\"/\",\"source\":\"local\"}",
            "\"properties\":{\"dedup\":{\"value\":\"on\",\"source\":\"local\"}",
        )],
    );
    assert_ne!(dedup.compact(), v.compact());
    assert_eq!(doubts(&dedup), 0);
    assert_eq!(doubts(&corpus_dump("debian13-zfs")), 0);

    // What fits only without a tenth free.
    let n = |v: &Value| notes(&built(v, &REPO), NoteCode::LiveMayNotFit).len();
    assert_eq!(n(&on_zfs(12 * GIB, 12 * GIB)), 1);
    assert_eq!(n(&on_zfs(GIB, GIB)), 0);
    assert_eq!(n(&corpus_dump("debian13-zfs")), 0);
}

/// `FreeBSD` 15.2 on the X13, 2026-12-28: 45 copies of a 6 GiB file, made by
/// `cp`, shared their blocks: 16 GiB of a pool of 230.  A restore writes them
/// out, and stopped with the pool full, the disk erased and nothing said.
#[test]
fn copies_that_share_their_blocks_are_counted_on_freebsd() {
    // The corpus's FreeBSD 15 with a dataset of VMS bytes, COMPRESSION.
    let with = |vms: u64, compression: &str| {
        let mut v = corpus_dump("freebsd15");
        let zfs = v.get_mut("storage").unwrap().get_mut("zfs").unwrap();
        let tools = zfs.get_mut("tools").unwrap();
        // (As a dump has it since; its partition is of 15,030,288,384 bytes.)
        let pool = &mut tools.get_mut("imported_pools").unwrap().as_array_mut().unwrap()[0];
        set_at(pool, &["size"], Value::from(14_495_514_624u64));
        let sets = tools.get_mut("datasets").unwrap().as_array_mut().unwrap();
        for d in sets.iter_mut() {
            let n = d.get_u64("referenced").unwrap_or(0);
            set_at(d, &["space"], Obj::new().set("logical_referenced_bytes", n).build());
            // (Its own, not the space that the copies share.)
            if d.get_str("name") == Some("zroot") {
                set_at(d, &["used"], Value::from(vms + GIB));
                set_at(d, &["available"], Value::from(12 * GIB));
            }
        }
        let home = sets.iter_mut().find(|d| d.get_str("name") == Some("zroot/home")).unwrap();
        set_at(home, &["compression"], Value::from(compression));
        set_at(home, &["referenced"], Value::from(vms));
        set_at(home, &["space"], Obj::new().set("logical_referenced_bytes", vms).build());
        v
    };
    let v = with(40 * GIB, "off");
    let of = |out: &[String]| asked(&v, &REPO, listing(out));
    let (p, _, calls) = of(&[file("/home/vm1", 20 * GIB, ""), file("/home/vm2", 19 * GIB, "")]);
    assert_eq!((p.len(), calls.len()), (1, 1), "{p:?}");
    assert!(p[0].text.contains("ZFS pool zroot (/home)"), "{}", p[0].text);
    // Nor is what lies elsewhere counted: the root is compressed.
    assert!(of(&[file("/home/vm1", GIB, ""), file("/usr/x", 39 * GIB, "")]).0.is_empty());
    // Compressed: a warning, for all that the source's `used` says.
    let n = |v: &Value| notes(&built(v, &REPO), NoteCode::LiveMayNotFit).len();
    let on = with(40 * GIB, "on");
    assert_eq!((built(&on, &REPO).space.len(), n(&on)), (0, 1));
    // Where dedup is on, the restored copies share their blocks too.
    let mut dedup = on.clone();
    let tools = dedup.get_mut("storage").unwrap().get_mut("zfs").unwrap().get_mut("tools").unwrap();
    let sets = tools.get_mut("datasets").unwrap().as_array_mut().unwrap();
    let home = sets.iter_mut().find(|d| d.get_str("name") == Some("zroot/home")).unwrap();
    let is = Obj::new().set("value", "on").set("source", "local").build();
    set_at(home, &["properties"], Obj::new().set("dedup", is).build());
    assert_eq!(n(&dedup), 0);
    let small = with(GIB, "on");
    assert_eq!((built(&small, &REPO).space.len(), n(&small)), (0, 0));
}

#[test]
fn the_dump_records_what_each_subvolume_holds() {
    fn trees(at: &Path) -> std::io::Result<Box<dyn Trees>> {
        assert!(at.is_dir());
        const A: u64 = 1 << 30;
        let mut f = Fake::default();
        // (Subvolume 256 is @rootfs, mounted at /, where a fake /dev and
        // /boot are mounted.)
        f.dir(256, 256, 0, &[("boot", 257, false), ("a", 259, false)])
            .dir(256, 257, 0, &[("b", 258, false)])
            .file(256, 258, 0, &[X::Plain(A, 1024)])
            .file(256, 259, 0, &[X::Plain(2 * A, 2048)])
            // Its snapshot, with the file and an older one.
            .file(260, 259, 0, &[X::Plain(2 * A, 2048)])
            .file(260, 270, 0, &[X::Plain(3 * A, 4096)])
            // One that nothing mounted shows.
            .file(261, 270, 0, &[X::Plain(3 * A, 4096), X::Plain(4 * A, 1024)]);
        Ok(Box::new(f))
    }
    let runner = || {
        let line = |id: u32, parent: u32, of: &str, n: u32, path: &str| {
            format!(
                "ID {id} gen 99 parent {parent} top level {parent} parent_uuid {of} uuid 6c8a1b2c-0000-4000-8000-00000000000{n} path {path}\n"
            )
        };
        let root = "6c8a1b2c-0000-4000-8000-000000000001";
        let l = [
            line(256, 5, "-", 1, "@rootfs"),
            line(260, 256, root, 2, "@rootfs/snap"),
            line(261, 5, root, 3, "<FS_TREE>/old"),
        ];
        super::bios_btrfs_runner()
            .with("btrfs subvolume list -a -p -u -q /", &l.concat())
            .with("btrfs subvolume list -a -r /", &[&l[1][..], &l[2]].concat())
    };
    let t = super::bios_btrfs();
    t.file(
        "/sys/fs/btrfs/b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf/allocation/metadata/bytes_used",
        "77\n",
    );
    let dump = |no_sizes: bool, root: bool| {
        let mut sys = Sys::new(t.root(), Box::new(runner()), root);
        sys.btrfs_trees = Some(trees);
        let sys = if no_sizes { sys.without_sizes() } else { sys };
        let os = crate::osrel::read(&sys);
        crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z")
    };
    let v = dump(false, true);
    let fs = &arr(&v, &["storage", "btrfs"])[0];
    let k = 1024;
    let of = |v: &Value, names: &[&str]| -> Vec<u64> {
        names.iter().map(|n| u(v, &["space", n])).collect()
    };
    // Without /boot's, which a mount hides.
    assert_eq!(
        of(
            fs,
            &[
                "live_bytes",
                "live_disk_bytes",
                "live_sure_bytes",
                "metadata_bytes"
            ]
        ),
        [2048 * k, 2048 * k, 2048 * k, 77]
    );
    assert_eq!(fs.at(&["space", "why"]), Some(&Value::Null));
    let sub = |name: &str| {
        let l = arr(fs, &["subvolumes"])
            .iter()
            .find(|v| s(v, &["path"]).ends_with(name));
        l.unwrap().clone()
    };
    let adds = ["full_bytes", "adds_bytes", "adds_most_bytes"];
    assert_eq!(of(&sub("snap"), &adds), [6144 * k, 4096 * k, 4096 * k]);
    assert_eq!(of(&sub("old"), &adds), [5120 * k, 1024 * k, 5120 * k]);
    let files = sub("old").at(&["space", "has_files"]).cloned();
    assert_eq!(files, Some(Value::Bool(true)));
    let seen = |n: &str| sub(n).at(&["space", "seen"]).and_then(Value::as_bool);
    assert_eq!(
        (seen("rootfs"), seen("snap"), seen("old")),
        (Some(true), Some(true), Some(false))
    );
    // One made only to be compared has none, and is as it ever was.  (Only
    // these: a mount's free space is the test machine's.)
    let plain = dump(true, true);
    let of_btrfs = |v: &Value| arr(v, &["storage", "btrfs"]).clone();
    assert_eq!(of_btrfs(&plain), of_btrfs(&run(&t, true, runner())));
    assert!(of_btrfs(&plain)[0].get("space").is_none());
    // Not as root: it says so.
    let v = dump(false, false);
    let why = arr(&v, &["storage", "btrfs"])[0]
        .at(&["space", "why"])
        .cloned();
    assert!(why.is_none_or(|w| w.as_str().unwrap().contains("root")));
}

/// Snapshots are measured in the order in which load makes them, a mounted one too,
/// each by what it hasn't from the one it is made from.  So a live one comes first: the
/// default subvolume, here a copy of an older snapshot, and a writable copy.
#[test]
fn the_dump_measures_in_the_order_that_load_makes_them_in() {
    fn trees(_: &Path) -> std::io::Result<Box<dyn Trees>> {
        const A: u64 = 1 << 30;
        let mut f = Fake::default();
        // The live system has the first file, each snapshot that and more.
        f.file(256, 300, 0, &[X::Plain(A, 1024)])
            .file(260, 300, 0, &[X::Plain(A, 1024)])
            .file(260, 301, 0, &[X::Plain(2 * A, 1024)])
            .file(261, 301, 0, &[X::Plain(2 * A, 1024)])
            .file(261, 302, 0, &[X::Plain(3 * A, 2048)])
            .file(262, 301, 0, &[X::Plain(2 * A, 1024)])
            .file(262, 303, 0, &[X::Plain(4 * A, 4096)])
            .file(263, 304, 0, &[X::Plain(5 * A, 8192)])
            .file(264, 300, 0, &[X::Plain(A, 1024)])
            .file(264, 301, 0, &[X::Plain(2 * A, 1024)])
            .file(265, 300, 0, &[X::Plain(A, 1024)])
            .file(265, 302, 0, &[X::Plain(3 * A, 2048)]);
        Ok(Box::new(f))
    }
    let line = |id: u32, parent: u32, of: &str, path: &str| {
        format!(
            "ID {id} gen 99 parent {parent} top level {parent} parent_uuid {of} uuid 6c8a1b2c-0000-4000-8000-000000000{id} path {path}\n"
        )
    };
    let root = "6c8a1b2c-0000-4000-8000-000000000256";
    let l = [
        line(256, 5, "-", "@rootfs"),
        line(260, 256, root, "@rootfs/s1"),
        line(261, 256, root, "@rootfs/s2"),
        line(262, 5, root, "<FS_TREE>/@old"),
        line(263, 5, "-", "<FS_TREE>/@lone"),
        line(265, 256, root, "@rootfs/next"),
        line(
            264,
            256,
            "6c8a1b2c-0000-4000-8000-000000000260",
            "@rootfs/work",
        ),
    ];
    let r = super::bios_btrfs_runner()
        .with("btrfs subvolume list -a -p -u -q /", &l.concat())
        .with("btrfs subvolume list -a -r /", &l[1..6].concat())
        .with(
            "btrfs subvolume get-default /",
            "ID 265 gen 99 top level 256 path @rootfs/next\n",
        );
    let t = super::bios_btrfs();
    let mounted = "26 1 0:25 /@rootfs / rw,relatime shared:1 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=256,subvol=/@rootfs\n27 26 0:25 /@old /mnt/old rw,relatime shared:2 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=262,subvol=/@old\n28 26 0:25 /@lone /mnt/lone ro,relatime shared:3 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=263,subvol=/@lone\n";
    t.file("/proc/self/mountinfo", mounted);
    let mut sys = Sys::new(t.root(), Box::new(r), true);
    sys.btrfs_trees = Some(trees);
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    let fs = &arr(&v, &["storage", "btrfs"])[0];
    let k = 1024;
    // Not @lone: no live subvolume to make it from, but the system starts without it.
    for figure in ["live_bytes", "live_sure_bytes"] {
        assert_eq!(u(fs, &["space", figure]), 1024 * k, "{figure}");
    }
    let adds = |name: &str| {
        let mut l = arr(fs, &["subvolumes"]).iter();
        let v = l.find(|v| s(v, &["path"]).ends_with(name)).unwrap();
        ["adds_bytes", "adds_most_bytes"].map(|x| u(v, &["space", x]) / k)
    };
    assert_eq!([adds("work"), adds("next")], [[1024, 1024], [2048, 2048]]);
    assert_eq!([adds("s1"), adds("s2")], [[0, 0], [0, 2048]]);
    // (Made from the live system, which hasn't what s1 has.)
    assert_eq!(adds("@old"), [4096, 5120]);
    let from = |name: &str| {
        let mut l = arr(fs, &["subvolumes"]).iter();
        let v = l.find(|v| s(v, &["path"]).ends_with(name)).unwrap();
        v.at(&["space", "made_from"]).and_then(Value::as_u64)
    };
    let all = ["work", "next", "s1", "s2", "@old", "@lone"].map(from);
    assert_eq!(
        all,
        [256, 256, 264, 260, 256, 0].map(|id| Some(id).filter(|id| *id > 0))
    );
    // Load's own order.  (@old, which no line of fstab mounts, may be mounted by its ID,
    // which it can't have here: so that is filled in place.)
    let b = built(&v, &REPO);
    let both = [crate::load::Stage::Restore, crate::load::Stage::Snapshots].into_iter();
    let all = both.flat_map(|s| b.stage(s));
    let all = all.filter(|c| c.argv.get(2).is_some_and(|v| v == "fill"));
    let all: Vec<&str> = all.map(|c| &*c.argv[4]).collect();
    let made = ["work", "next", "s1", "s2"].map(|s| format!("@rootfs/{s}"));
    assert_eq!(
        (all[2], [&all[..2], &all[3..]].concat()),
        ("@old", made.each_ref().map(|s| &**s).to_vec())
    );
}

/// Reflinks, which a restore writes as files of their own (a real Fedora, 2026-12-26):
/// 1.8 GiB, a snapshot that fstab mounts, and two old ones, each with a file of its own
/// and three copies of that by `cp --reflink`.  The dump and the plan by it.
#[test]
fn reflinked_copies_in_snapshots_count_in_full() {
    const OLD: &str = "timeshift-btrfs/snapshots/2026-11-15_10-00-01/@";
    fn trees(_: &Path) -> std::io::Result<Box<dyn Trees>> {
        let mut f = Fake::default();
        for (i, tree) in [256, 260, 261, 262].into_iter().enumerate() {
            let own = X::Plain((i as u64 + 1) << 32, 954 << 10);
            f.file(tree, 300, 0, &[X::Packed(1 << 40, 64, 128, 0, 128)])
                .file(tree, 301, 0, &[X::Plain(1 << 34, 1_887_436)]);
            for copy in 0..4 {
                if tree != 256 {
                    f.file(tree, 400 + copy, 0, &[own]);
                }
            }
        }
        Ok(Box::new(f))
    }
    let line = |id: u32, parent: u32, of: &str, path: &str| {
        format!(
            "ID {id} gen {id} parent {parent} top level {parent} parent_uuid {of} uuid 6c8a1b2c-0000-4000-8000-000000000{id} path {path}\n"
        )
    };
    let root = "6c8a1b2c-0000-4000-8000-000000000256";
    let l = [
        line(256, 5, "-", "@rootfs"),
        line(260, 256, root, "@rootfs/.snapshots/1/snapshot"),
        line(261, 256, root, "@rootfs/.snapshots/2/snapshot"),
        line(262, 5, root, &format!("<FS_TREE>/{OLD}")),
    ];
    let r = super::bios_btrfs_runner()
        .with("btrfs subvolume list -a -p -u -q /", &l.concat())
        .with("btrfs subvolume list -a -r /", &l[1..3].concat());
    let t = super::bios_btrfs();
    let id = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    t.file("/proc/self/mountinfo", &format!("26 1 0:25 /@rootfs / rw,relatime shared:1 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=256,subvol=/@rootfs\n27 26 0:25 /{OLD} /mnt/old rw,relatime shared:2 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=262,subvol=/{OLD}\n"))
        .file("/etc/fstab", &format!("UUID={id} / btrfs subvol=@rootfs,compress=zstd:1 0 0\nUUID={id} /mnt/old btrfs subvol={OLD},compress=zstd:1 0 0\n"));
    let mut sys = Sys::new(t.root(), Box::new(r), true);
    sys.btrfs_trees = Some(trees);
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    // On a disk whose btrfs has so many MiB; the source's had 13 GiB.
    let on = |mib: u64| {
        let mut v = v.clone();
        crate::load::layout::for_each_device_mut(&mut v, |d| match d.get_str("name") {
            Some("vda") => d.put("size_bytes", Value::from(mib * MIB + 32 * MIB)),
            Some("vda6") => {
                d.put("sectors", Value::from(mib * 2048));
                let c = d.get_mut("content").unwrap();
                set_at(c, &["device", "total_bytes"], Value::from(13 * GIB));
                c.put("bytes_used", Value::from(4 * GIB));
            }
            _ => {}
        });
        built(&v, &REPO)
    };
    let (b, c) = (on(4096), on(8704));
    let n = notes(&b, NoteCode::LiveMayNotFit);
    assert_eq!(n.len(), 1, "{:?}", b.coded_notes());
    let more = format!("restored with it {} more", human(4 * 954 * MIB));
    assert!(n[0].text.contains(&more), "{}", n[0].text);
    assert!(notes(&c, NoteCode::LiveMayNotFit).is_empty());
    let n = notes(&c, NoteCode::SnapshotsMayNotFit);
    let f = n[0].fields.iter().find(|(k, _)| *k == "snapshots").unwrap();
    assert_eq!(f.1.as_array().unwrap().len(), 2, "{}", n[0].text);
}

/// What no mount showed comes before the snapshots and in full: it takes their room, and is
/// named before them; the top level's own files have no figure.
#[test]
fn what_no_mount_showed_comes_first() {
    let with = |data: u64| {
        let mut v = fedora();
        let size = size(&v);
        live(&mut v, size / 10 * 9 - 200 * MIB - 3 * GIB, 0, 0);
        snapshots(&mut v, &[("old", GIB, GIB)]);
        let uuid = btrfs(&mut v).str_at(&["uuid"]).unwrap().to_string();
        let data = format!(
            r#"{{"id": 400, "gen": 99, "parent": 5, "top_level": 5, "parent_uuid": null, "uuid": "bc000000-0000-4000-8000-000000000400", "path": "<FS_TREE>/@data", "readonly": false, "space": {{"live": false, "seen": true, "full_bytes": {data}, "full_disk_bytes": {data}}}}}"#
        );
        let subs = btrfs(&mut v).get_mut("subvolumes").unwrap();
        subs.as_array_mut().unwrap().push(crate::json::parse(&data).unwrap());
        let sources = format!(
            r#"[{{"path": "/", "from": "/", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/root"}},
                {{"path": "/home", "from": "/home", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/home"}},
                {{"path": "/.bko-holt/btrfs/{uuid}", "from": null, "device": "vda3", "fstype": "btrfs", "source": null, "subvol": "/", "exclude": ["/root", "/home"]}}]"#
        );
        set_at(v.get_mut("storage").unwrap(), &["backup_sources"], crate::json::parse(&sources).unwrap());
        built(&v, &REPO)
    };
    assert!(notes(&with(GIB / 2), NoteCode::SnapshotsMayNotFit).is_empty());
    for (data, all) in [(GIB + 900 * MIB, &["root/old"][..]), (4 * GIB, &["/", "@data", "root/old"])] {
        let b = with(data);
        let n = notes(&b, NoteCode::SnapshotsMayNotFit);
        assert_eq!(n.len(), 1, "{data}: {:?}", b.coded_notes());
        assert_eq!(named(&n[0]), all, "{}", n[0].text);
        assert!(n[0].text.contains("not all subvolumes may fit"), "{}", n[0].text);
        let said = "the top level's own files, @data (together up to ";
        assert_eq!(n[0].text.contains(said), data == 4 * GIB, "{}", n[0].text);
    }
}

/// What was compressed on the source may not be here: the warnings give both ends.
#[test]
fn a_warning_gives_both_ends_where_something_compresses() {
    let mut v = text(&fedora(), &[("subvol=root", "subvol=root,compress=zstd:1")]);
    let size = size(&v);
    live(&mut v, 3 * size, 2 * size, 0);
    let n = notes(&built(&v, &REPO), NoteCode::LiveMayNotFit);
    let said = format!(
        "about {} to {}, compressed",
        human(2 * size),
        human(3 * size)
    );
    assert!(n[0].text.contains(&said), "{}", n[0].text);
    live(&mut v, 2 * GIB, GIB, 0);
    snapshots(&mut v, &[("big", 2 * size, 2 * size)]);
    let n = notes(&built(&v, &REPO), NoteCode::SnapshotsMayNotFit);
    let said = format!("the snapshots need {} to {}", human(size), human(2 * size));
    assert!(n[0].text.contains(&said), "{}", n[0].text);
    let said = format!("root/big (up to {})", human(2 * size));
    assert!(n[0].text.contains(&said), "{}", n[0].text);
}

#[test]
fn a_dump_records_what_zfs_says_its_datasets_hold() {
    use crate::sys::FakeRunner;
    let get = "zfs get -H -p -t filesystem,volume -o name,value logicalreferenced";
    let t = Tree::new("scn-space-zfs");
    let r = FakeRunner::default().with(get, "tank\t10\ntank/a\t500\n");
    let sys = Sys::new(t.root(), Box::new(r), true);
    let mut v = crate::json::parse(r#"{"tools":{"datasets":[{"name":"tank"},{"name":"tank/a"}]}}"#)
        .unwrap();
    crate::report::add_zfs_sizes(&sys, &mut v, false);
    assert_eq!(
        v.compact(),
        r#"{"tools":{"datasets":[{"name":"tank","space":{"logical_referenced_bytes":10}},{"name":"tank/a","space":{"logical_referenced_bytes":500}}]}}"#
    );
}

#[test]
fn a_shrink_goes_by_what_the_restore_writes() {
    use crate::load::fit;
    // 11 GiB in use, most of it in snapshots, onto a disk 5 GiB smaller.
    let mut v = fedora();
    let mounts = v.get_mut("storage").unwrap().get_mut("mounts").unwrap();
    for m in mounts.as_array_mut().unwrap() {
        if m.get_str("device") == Some("vda3") {
            set_at(m, &["used_bytes"], Value::from(11 * GIB));
        }
    }
    let disk = u(&arr(&v, &["storage", "disks"])[0], &["size_bytes"]);
    let verdict = |v: &Value| fit::verdict(v, "vda", "vtb", disk - 5 * GIB).verdict;
    assert_eq!(verdict(&v), "data_wont_fit");
    // None of them is in the backup.
    live(&mut v, 2 * GIB, 2 * GIB, 0);
    snapshots(&mut v, &[("old", 9 * GIB, 9 * GIB)]);
    let seen = |v: &mut Value, yes: bool| {
        let subs = btrfs(v)
            .get_mut("subvolumes")
            .unwrap()
            .as_array_mut()
            .unwrap();
        for s in subs {
            let mine = s.get_str("path").is_some_and(|p| p.ends_with("old"));
            if mine {
                set_at(s, &["space", "seen"], Value::Bool(yes));
            } else {
                let o = Obj::new().set("live", true).set("seen", true);
                set_at(s, &["space"], o.build());
            }
        }
    };
    seen(&mut v, false);
    assert_eq!(verdict(&v), "smaller");
    // They are: load leaves out what finds no room.
    seen(&mut v, true);
    assert_eq!(verdict(&v), "smaller");
    // Nor does the spare room count, nor what the snapshots hold isn't known.
    live(&mut v, 7 * GIB, 7 * GIB, 7 * GIB);
    set_at(btrfs(&mut v), &["space", "why"], Value::from("late"));
    assert_eq!(verdict(&v), "smaller");
    // The live system can't fit; compressed it may.
    live(&mut v, 9 * GIB, 9 * GIB, 9 * GIB);
    assert_eq!(verdict(&v), "data_wont_fit");
    set_at(
        btrfs(&mut v),
        &["space", "live_compressed"],
        Value::Bool(true),
    );
    assert_eq!(verdict(&v), "smaller");
    // It wasn't measured: by what was in use, as without figures.
    set_at(btrfs(&mut v), &["space", "live_bytes"], Value::Null);
    assert_eq!(verdict(&v), "data_wont_fit");
}

#[test]
fn the_older_refusal_gives_way_to_the_figures_and_the_flag() {
    let mut v = fedora();
    let size = size(&v);
    let top = Obj::new().set("uncompressed_bytes", 2 * size).build();
    set_at(btrfs(&mut v), &["top_level"], top);
    let of = |v: &Value, args: &[&str]| {
        let b = built(v, args);
        let said = |t: &str| t.contains("its top level's files take");
        (
            b.problems.iter().filter(|p| said(p)).count(),
            b.coded_notes().iter().filter(|n| said(&n.text)).count(),
        )
    };
    assert_eq!(of(&v, &[]), (1, 0));
    assert_eq!(of(&v, &["--no-space-check"]), (0, 1));
    live(&mut v, GIB, GIB, GIB);
    assert_eq!(of(&v, &[]), (0, 0));
}

#[test]
fn a_refusals_figures_have_a_decimal_and_differ() {
    let of = |a: u64, b: u64| space::figures(a, b);
    let said = |a: &str, b: &str| (a.to_string(), b.to_string());
    let gib = |tenths: u64| tenths * GIB / 10;
    assert_eq!(of(412 * GIB, gib(2385)), said("412.0 GiB", "238.5 GiB"));
    assert_eq!(of(gib(2394), gib(2386)), said("239.4 GiB", "238.6 GiB"));
    assert_eq!(
        of(239 * GIB + 20 * MIB, 239 * GIB),
        said("239.02 GiB", "239.00 GiB")
    );
    assert_eq!(of(2048 * GIB, 100 * MIB), said("2.0 TiB", "100.0 MiB"));
    assert_eq!(of(u64::MAX, 0), said("16.0 EiB", "0.0 KiB"));
}

/// On a bigger disk whose partition would keep its size, what helps is the
/// flag that grows it, and with that flag the check passes.
#[test]
fn a_bigger_disk_is_told_to_grow_its_partition() {
    let mut v = fedora();
    let size = size(&v);
    live(&mut v, size + 2 * GIB, size + 2 * GIB, size + 2 * GIB);
    let disk = u(&arr(&v, &["storage", "disks"])[0], &["size_bytes"]);
    let said = |more: u64| {
        let l = Layout::from_json(v.clone()).unwrap();
        let m = Mapping {
            pairs: vec![("vda".into(), "vtb".into())],
            target_bytes: vec![("vda".into(), disk + more)],
            ..Mapping::default()
        };
        let o = opts(&REPO);
        let b = commands::build(&l, &o, &m);
        let out = listing(&[file("/usr/a", size + 2 * GIB, "")]);
        let sys = Sys::new(
            Tree::new("scn-space-grow").root(),
            Box::new(Lists(out, Rc::default())),
            true,
        );
        let (mut p, mut n) = (Vec::new(), Notes::new());
        space::confirm(
            &sys,
            &o,
            Some("/usr/bin/rustic-bko"),
            &b,
            true,
            &mut p,
            &mut n,
        );
        p.remove(0).text
    };
    let t = said(4 * GIB);
    assert!(
        t.contains("but its partition on this disk can hold only"),
        "{t}"
    );
    assert!(
        !t.contains("Restore to a bigger disk") && t.contains("Grow the system partition"),
        "{t}"
    );
    let flag = t.split('`').nth(1).unwrap();
    let pct = flag
        .strip_prefix("--fit-largest ")
        .unwrap()
        .parse()
        .unwrap();
    let to = crate::load::fit::Target {
        disk: "vda".into(),
        path: "/dev/vtb".into(),
        size_bytes: disk + 4 * GIB,
    };
    let grown = crate::load::fit::fit(&v, &[to], pct).v.unwrap();
    assert!(built(&grown, &REPO).space.is_empty(), "{flag}");
    // Too little of it, or as big as the old one.
    for more in [GIB, 0] {
        assert!(
            said(more).contains("this disk can hold only")
                && said(more).contains("Restore to a bigger disk.")
        );
    }
    // More than --fit-largest takes.
    let t = said(100 * GIB);
    assert!(t.contains("`--fit vda=fill`"), "{t}");
}

/// The dump V as it is planned onto an empty disk of BYTES: what the plan
/// says, and how often the backup was asked.
fn planned(
    v: &Value,
    bytes: u64,
    args: &[&str],
    out: Result<String, String>,
) -> (Vec<Problem>, String, usize) {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let runner = Lists(out, Rc::clone(&calls));
    let t = Tree::new("scn-space-plan");
    t.file("/usr/bin/rustic-bko", "x")
        .disk("vdb", "254:16", &[], 512)
        .file("/sys/block/vdb/size", &format!("{}\n", bytes / 512))
        .file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let o = opts(&[&REPO[..], &["--map", "vda=vdb"], args].concat());
    let p = crate::load::plan::check(&Layout::from_json(v.clone()).unwrap(), &o, &sys);
    let n = calls.borrow().len();
    (p.problems.0, format!("{:?}", p.notes), n)
}

/// A shrink of a btrfs that was measured is refused as any other target: only if the
/// backup says so too, and in the same words.
#[test]
fn a_shrink_is_refused_only_if_the_backup_says_so_too() {
    let mut v = fedora();
    let disk = u(&arr(&v, &["storage", "disks"])[0], &["size_bytes"]);
    let mounts = v.get_mut("storage").unwrap().get_mut("mounts").unwrap();
    for m in mounts.as_array_mut().unwrap() {
        if m.get_str("device") == Some("vda3") {
            set_at(m, &["used_bytes"], Value::from(10 * GIB));
        }
    }
    let to = |v: &Value, less: u64, held: u64, more: &[&str]| {
        let args = [&["--fit", "vda=fill"], more].concat();
        let (p, n, asked) = planned(v, disk - less, &args, listing(&[file("/a", held, "")]));
        let codes = [ProblemCode::DataWontFit, ProblemCode::LiveWontFit];
        let p = p.into_iter().filter(|p| codes.contains(&p.code));
        (p.collect::<Vec<_>>(), n, asked)
    };
    // Without figures, as ever.
    let (p, ..) = to(&v, 6 * GIB, GIB, &["--no-space-check"]);
    assert!(
        p[0].text
            .contains("would shrink by 6 GiB; that leaves less"),
        "{p:?}"
    );

    live(&mut v, 10 * GIB, 10 * GIB, 9 * GIB);
    let (p, _, asked) = to(&v, 6 * GIB, 10 * GIB, &[]);
    assert_eq!(
        (p.len(), p[0].code, asked),
        (1, ProblemCode::LiveWontFit, 1)
    );
    let t = &p[0].text;
    assert!(t.starts_with("Nothing was written. The live system needs at least 9.0 GiB, but this disk can hold only 7.0 GiB. Restore to a bigger disk. If you're sure this is wrong, use `--no-space-check`. Details: "), "{t}");
    // The backup has less.
    let (p, n, asked) = to(&v, 6 * GIB, 5 * GIB, &[]);
    assert_eq!((p.len(), asked), (0, 1), "{p:?}");
    assert!(n.contains("the restore goes on"), "{n}");
    // The switch.
    let (p, n, asked) = to(&v, 6 * GIB, 10 * GIB, &["--no-space-check"]);
    assert_eq!((p.len(), asked), (0, 0), "{p:?}");
    assert!(n.contains("--no-space-check was given"), "{n}");

    // Little room to spare: a warning, and on a small disk under 1 GiB is little.
    let (p, n, _) = to(&v, 3 * GIB, 10 * GIB, &[]);
    assert!(
        p.is_empty() && n.contains("the live system may not fit"),
        "{p:?} {n}"
    );
    let mut least = |bytes: u64| {
        live(&mut v, bytes, bytes, 0);
        to(&v, 10 * GIB, 0, &[])
            .1
            .contains("the live system may not fit")
    };
    let most = size(&fedora()) - 10 * GIB - 200 * MIB;
    assert!(least(most - 1020 * MIB) && !least(most - 1030 * MIB));

    // A snapshot alone refuses nothing.
    live(&mut v, 3 * GIB, 3 * GIB, 3 * GIB);
    snapshots(&mut v, &[("old", 7 * GIB, 7 * GIB)]);
    let (p, n, asked) = to(&v, 6 * GIB, 10 * GIB, &[]);
    assert_eq!((p.len(), asked), (0, 0), "{p:?}");
    assert!(n.contains("root/old (up to 7 GiB)"), "{n}");

    // Smaller than mkfs.btrfs makes: refused, and no switch.
    let most = size(&fedora()) - 80 * MIB;
    for more in [&[][..], &["--no-space-check"]] {
        let (p, ..) = to(&v, most, GIB, more);
        assert!(p[0].text.starts_with("Nothing was written. Any btrfs needs at least 109.0 MiB, but this disk can hold only "), "{p:?}");
        assert!(!p[0].text.contains("--no-space-check"), "{p:?}");
    }
    // Once the disk is partitioned, something was written.
    let (p, ..) = to(&v, most, GIB, &["--only", "format"]);
    assert!(p[0].text.starts_with("Any btrfs"), "{p:?}");
}

/// The dump V as it is planned: the check is part of the plan.
#[test]
fn the_plan_has_the_refusal() {
    let mut v = fedora();
    let size = size(&v);
    live(&mut v, 2 * size, 2 * size, 2 * size);
    let (problems, _, asked) = planned(&v, 16 * GIB, &[], listing(&[file("/a", 2 * size, "")]));
    let mine = problems
        .iter()
        .filter(|p| p.code == ProblemCode::LiveWontFit)
        .count();
    assert_eq!((mine, asked), (1, 1), "{problems:?}");
}

/// Without figures the newest come first where the source had more in use than fits, and
/// the warning says that which will be missing isn't known.
#[test]
fn without_figures_the_newest_come_first_where_it_may_not_fit() {
    let size = size(&fedora());
    let of = |total: u64, used: u64| {
        let mut v = fedora();
        snapshots(&mut v, &[("old", 0, 0), ("new", 0, 0)]);
        crate::load::layout::for_each_device_mut(&mut v, |d| {
            if d.get_str("name") == Some("vda3") {
                let c = d.get_mut("content").unwrap();
                set_at(c, &["device", "total_bytes"], Value::from(total));
                c.put("bytes_used", Value::from(used));
            }
        });
        built(&v, &REPO)
    };
    let b = of(2 * size, size + GIB);
    assert_eq!(order(&b), ["root/new", "root/old"]);
    let n = notes(&b, NoteCode::SnapshotsMayNotFit);
    assert!(n.len() == 1 && named(&n[0]).is_empty(), "{n:?}");
    let said = "Which will be missing isn't known (the dump is older";
    assert!(n[0].text.contains(said), "{}", n[0].text);
    for (total, used) in [(2 * size, size / 2), (size, size - GIB)] {
        let b = of(total, used);
        assert_eq!(order(&b), ["root/old", "root/new"]);
        assert!(notes(&b, NoteCode::SnapshotsMayNotFit).is_empty());
    }
}

#[test]
fn an_older_dump_is_warned_of_only_onto_a_smaller_file_system() {
    let of = |total: u64, used: u64| {
        let mut v = fedora();
        crate::load::layout::for_each_device_mut(&mut v, |d| {
            if d.get_str("name") == Some("vda3") {
                let c = d.get_mut("content").unwrap();
                set_at(c, &["device", "total_bytes"], Value::from(total));
                c.put("bytes_used", Value::from(used));
            }
        });
        let b = built(&v, &[]);
        assert!(b.space.is_empty());
        notes(&b, NoteCode::LiveMayNotFit).len()
    };
    let size = size(&fedora());
    assert_eq!(of(2 * size, size + GIB), 1);
    assert_eq!(of(2 * size, size - GIB), 0);
    assert_eq!(of(size, size + GIB), 0);
}

/// Figures no dump holds: planned around, and no sum wraps (a debug build
/// panics on one).
#[test]
fn odd_figures_dont_wrap() {
    for n in [u64::MAX, u64::MAX / 2 + 1, 0] {
        let mut v = fedora();
        live(&mut v, n, n, n);
        set_at(btrfs(&mut v), &["space", "metadata_bytes"], Value::from(n));
        snapshots(&mut v, &[("a", n, n), ("b", n, n)]);
        built(&v, &[]);
        built(&v, &["--btrfs-snapshots", "copy"]);
        // Snapshots alone.
        live(&mut v, GIB, GIB, 0);
        built(&v, &[]);
        let mut z = on_zfs(n, n);
        let tools = z.get_mut("storage").unwrap().get_mut("zfs").unwrap();
        let sets = tools.get_mut("tools").unwrap().get_mut("datasets").unwrap();
        for d in sets.as_array_mut().unwrap() {
            for k in ["referenced", "used", "available"] {
                set_at(d, &[k], Value::from(n));
            }
            set_at(d, &["space", "logical_referenced_bytes"], Value::from(n));
        }
        built(&z, &[]);
    }
}
