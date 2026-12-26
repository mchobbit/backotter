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

fn opts(args: &[&str]) -> Options {
    let mut a: Vec<String> = vec!["l.json".into()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        panic!("{args:?}")
    };
    *Box::new(o)
}

fn built(v: &Value, args: &[&str]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let to = |d: &str| (d.to_string(), d.replace("vd", "vt"));
    let m = Mapping {
        pairs: l.disks.iter().map(|d| to(&d.name)).collect(),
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
            t = re(&t, "total_bytes", size);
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
fn snapshots_that_dont_fit_are_named_the_newest_first() {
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
    let n = notes(&b, NoteCode::SnapshotsMayNotFit);
    assert_eq!(n.len(), 1, "{:?}", b.coded_notes());
    let t = &n[0].text;
    // new takes all the room; the older ones don't fit, one of them never.
    assert!(
        t.contains(&format!(
            "root/big (won't fit: {}), root/old (won't fit: {} to {})",
            human(9 * GIB),
            human(GIB / 2),
            human(GIB)
        )),
        "{t}"
    );
    assert!(!t.contains("root/new"), "{t}");
    assert!(t.contains("makes them all the same"), "{t}");
    let paths: Vec<&str> = {
        let f = n[0].fields.iter().find(|(k, _)| *k == "snapshots").unwrap();
        f.1.as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect()
    };
    assert_eq!(paths, ["root/big", "root/old"]);

    // They fit: no warning.
    let mut v = fedora();
    live(&mut v, GIB, GIB, 0);
    snapshots(&mut v, &[("old", MIB, MIB)]);
    assert!(notes(&built(&v, &[]), NoteCode::SnapshotsMayNotFit).is_empty());
    // As copies each takes all that it holds.
    live(&mut v, size / 10 * 9 - meta - 7 * GIB, 0, 0);
    assert!(notes(&built(&v, &[]), NoteCode::SnapshotsMayNotFit).is_empty());
    let n = notes(
        &built(&v, &["--btrfs-snapshots", "copy"]),
        NoteCode::SnapshotsMayNotFit,
    );
    assert!(n[0].text.contains(&human(8 * GIB)), "{n:?}");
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
        let n = notes(
            &built(&out, &["--btrfs-snapshots", how]),
            NoteCode::SnapshotsMayNotFit,
        );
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

#[test]
fn the_newest_snapshots_come_first_by_their_own_tools_order() {
    let sub = |path: &str, id: u64| {
        let o = Obj::new()
            .set("path", format!("<FS_TREE>/{path}"))
            .set("id", id);
        space::sub_of(&o.build()).unwrap()
    };
    let l = [
        // After a Timeshift restore an ID says nothing between its own.
        sub("timeshift-btrfs/snapshots/2026-01-02_00-00-01/@", 700),
        sub("timeshift-btrfs/snapshots/2026-03-02_00-00-01/@", 300),
        sub("@/.snapshots/9/snapshot", 500),
        sub("@/.snapshots/10/snapshot", 400),
        sub("@/.snapshots/10/snapshot/var", 401),
        sub("mine", 450),
    ];
    let order: Vec<&str> = space::newest_first(&l)
        .into_iter()
        .map(|i| l[i].path.as_str())
        .collect();
    assert_eq!(
        order,
        [
            "mine",
            "@/.snapshots/10/snapshot",
            "@/.snapshots/10/snapshot/var",
            "@/.snapshots/9/snapshot",
            "timeshift-btrfs/snapshots/2026-03-02_00-00-01/@",
            "timeshift-btrfs/snapshots/2026-01-02_00-00-01/@",
        ]
    );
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
    // 11 GiB in use, most of it in snapshots, onto a disk 6 GiB smaller.
    let mut v = fedora();
    let mounts = v.get_mut("storage").unwrap().get_mut("mounts").unwrap();
    for m in mounts.as_array_mut().unwrap() {
        if m.get_str("device") == Some("vda3") {
            set_at(m, &["used_bytes"], Value::from(11 * GIB));
        }
    }
    let disk = u(&arr(&v, &["storage", "disks"])[0], &["size_bytes"]);
    let verdict = |v: &Value| fit::verdict(v, "vda", "vtb", disk - 6 * GIB).verdict;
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
    // They are, and load makes them all.
    seen(&mut v, true);
    assert_eq!(verdict(&v), "data_wont_fit");
    // Not all was measured: by what was in use, as without figures.
    seen(&mut v, false);
    set_at(btrfs(&mut v), &["space", "why"], Value::from("late"));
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

/// A shrink that the data doesn't survive is refused in the same words, and
/// --no-space-check goes on where a btrfs can be made so small.
#[test]
fn a_shrink_is_refused_in_the_same_words() {
    let mut v = fedora();
    let disk = u(&arr(&v, &["storage", "disks"])[0], &["size_bytes"]);
    let mounts = v.get_mut("storage").unwrap().get_mut("mounts").unwrap();
    for m in mounts.as_array_mut().unwrap() {
        if m.get_str("device") == Some("vda3") {
            set_at(m, &["used_bytes"], Value::from(10 * GIB));
        }
    }
    let to = |v: &Value, less: u64, more: &[&str]| {
        let args = [&["--fit", "vda=fill"], more].concat();
        let (p, n, _) = planned(v, disk - less, &args, listing(&[file("/a", 10 * GIB, "")]));
        let p = p
            .into_iter()
            .filter(|p| matches!(p.code, ProblemCode::DataWontFit | ProblemCode::LiveWontFit));
        (p.collect::<Vec<_>>(), n)
    };
    // Without figures, as ever.
    let (p, _) = to(&v, 6 * GIB, &["--no-space-check"]);
    assert!(
        p[0].text
            .contains("would shrink by 6 GiB; that leaves less"),
        "{p:?}"
    );

    live(&mut v, 10 * GIB, 10 * GIB, 9 * GIB);
    let (p, _) = to(&v, 6 * GIB, &[]);
    assert_eq!((p.len(), p[0].code), (1, ProblemCode::DataWontFit));
    let t = &p[0].text;
    assert!(t.starts_with("Nothing was written. The live system needs at least 9.0 GiB, but this disk can hold only "), "{t}");
    assert!(t.contains(" Restore to a bigger disk. If you're sure this is wrong, use `--no-space-check`. Details: btrfs bc000000-0000-4000-8000-000000000004 (/, /home); "), "{t}");
    assert!(t.ends_with("no compression on the new disk."), "{t}");
    // Once the disk is partitioned, something was.
    let (p, _) = to(&v, 6 * GIB, &["--only", "format"]);
    assert!(p[0].text.starts_with("The live system"), "{p:?}");
    // The switch: it goes on, with a warning.
    let (p, n) = to(&v, 6 * GIB, &["--no-space-check"]);
    assert!(
        p.is_empty()
            && n.contains("WARNING: the live system won't fit")
            && n.contains("--no-space-check was given"),
        "{p:?} {n}"
    );
    // (The fit's own lines have one too, whatever the check comes to.)
    let f = {
        use crate::load::fit::{By, Target, fit_by_opts};
        let to = Target {
            disk: "vda".into(),
            path: "/dev/vdb".into(),
            size_bytes: disk - 6 * GIB,
        };
        fit_by_opts(&v, &[(to, By::Fill)], true)
    };
    assert!(
        f.report()
            .iter()
            .any(|l| l.contains("WARNING: its btrfs shrinks by 6 GiB")),
        "{:?}",
        f.report()
    );

    // Where it isn't sure, it doesn't say "at least".
    let mut unsure = v.clone();
    set_at(
        btrfs(&mut unsure),
        &["space", "live_compressed"],
        Value::Bool(true),
    );
    let (p, _) = to(&unsure, 6 * GIB, &[]);
    let t = &p[0].text;
    assert!(
        t.contains("The live system and any snapshots need about ")
            && !t.contains("at least")
            && !t.contains("no compression"),
        "{t}"
    );
    assert!(t.contains("--no-space-check"), "{t}");

    // Smaller than mkfs.btrfs makes: refused all the same, and no switch.
    let most = size(&v) - 80 * MIB;
    for more in [&[][..], &["--no-space-check"]] {
        let (p, _) = to(&v, most, more);
        assert!(
            p[0].text
                .starts_with("Nothing was written. The live system needs at least 9.0 GiB"),
            "{p:?}"
        );
        assert!(!p[0].text.contains("--no-space-check"), "{p:?}");
    }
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

#[test]
fn an_older_dump_is_warned_of_only_onto_a_smaller_file_system() {
    let of = |total: u64, used: u64| {
        let mut v = fedora();
        crate::load::layout::for_each_device_mut(&mut v, |d| {
            if d.get_str("name") == Some("vda3") {
                let c = d.get_mut("content").unwrap();
                c.put("total_bytes", Value::from(total));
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
