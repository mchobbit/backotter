//! What no mount of a btrfs showed when the backup was made (load/snapshots/rest.rs), in a
//! whole run: restored after boot, in one step, and named where it isn't there.

use super::snapstage_tests::{missing, ran, states};
use super::*;
use crate::load::commands::Built;
use crate::load::state;

const OWN: &str = "the top level's own files";

/// @data and, in it, a read-only one: neither is a snapshot of anything mounted.
fn only_a_rest() -> Value {
    let subs = [
        (257, "@home", 0, false),
        (258, "@data", 0, false),
        (259, "@data/in", 0, true),
    ];
    let v = layout(&subs, &[("/home", "@home")], &[("/home", "subvol=@home")]);
    with_row(v, &[])
}

/// Where the backup has P of the top level.
fn at(p: &str) -> String {
    format!("1a2b3c4d:{ROW}{p}")
}

/// A machine with V, where format has made the subvolumes SUBS, and the boot stage has run.
fn booted(name: &str, v: Value, subs: &[&str]) -> Restore {
    let r = Restore::new(name, v);
    subs.iter().for_each(|p| r.b.subvolume(p));
    r.b.write(
        "in-row",
        &subs.iter().map(|p| format!("{p}\n")).collect::<String>(),
    );
    let (code, _, err) = r.load(&["--through", "boot"]);
    assert_eq!(code, EXIT_OK, "{err}");
    r
}

fn with_data(name: &str) -> Restore {
    booted(name, only_a_rest(), &["@data", "@data/in"])
}

/// The names in status's row of the stage, in the state STATE.
fn named(v: &Value, state: &str) -> String {
    let (is, why) = row(v, "snapshots");
    assert_eq!(is, state, "{why}");
    why
}

/// A plan with only a rest has the stage.  Until that has run status names all of it, and
/// what was read-only isn't yet; then all is there, and the list is gone.
#[test]
fn only_what_no_mount_showed() {
    let r = with_data("rest-only");
    assert!(!r.b.is_ro("@data/in"), "the boot stage leaves it writable");
    assert!(
        r.list().starts_with("This list is bko-holt's"),
        "{}",
        r.list()
    );
    let v = r.status();
    assert_eq!(
        named(&v, "not_done"),
        format!("not restored yet: {OWN}, @data, @data/in")
    );
    let all = v
        .get("snapshots_missing")
        .and_then(Value::as_array)
        .unwrap();
    let facts = |x: &Value| {
        (
            x.get_str("path").map(String::from),
            x.get_str("at").map(String::from),
            x.get_bool("rest"),
        )
    };
    let want = [("/", ""), ("@data", "/@data"), ("@data/in", "/@data/in")];
    let want = want.map(|(path, p)| {
        (
            Some(path.to_string()),
            Some(format!("{ROW}{p}")),
            Some(true),
        )
    });
    assert_eq!(all.iter().map(facts).collect::<Vec<_>>(), want);

    let (code, evs, err) = r.load(&["--through", "close", "--json"]);
    assert_eq!(
        (code, ran(&evs)),
        (EXIT_OK, vec!["snapshots", "close"]),
        "{err}"
    );
    assert_eq!(r.b.from(""), at(""), "{err}");
    assert_eq!(
        ["@data", "@data/in"].map(|p| r.b.from(p)),
        ["/@data", "/@data/in"].map(at)
    );
    assert_eq!(["@data", "@data/in"].map(|p| r.b.is_ro(p)), [false, true]);
    assert_eq!(r.list(), "");
    assert_eq!(r.restored().iter().filter(|x| x.contains(ROW)).count(), 1);
}

/// The archiver fails: all of it is named, as the events, the end and status do; what is
/// there stays.  The flag is set again all the same.  The next try restores it.
#[test]
fn what_failed_is_named_one_by_one() {
    let r = with_data("rest-bad");
    r.b.write("bad", &format!("{}\n", at("")));
    r.b.write("why", "error: connection lost\n");
    let (code, evs, err) = r.load(&["--through", "close", "--json"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert_order(&evs);
    let failed = of_kind(&evs, "snapshot_failed");
    let paths: Vec<_> = failed
        .iter()
        .map(|e| (e.get_str("path").unwrap(), e.get_bool("rest")))
        .collect();
    assert_eq!(
        paths,
        [
            ("/", Some(true)),
            ("@data", Some(true)),
            ("@data/in", Some(true))
        ]
    );
    assert!(
        failed
            .iter()
            .all(|e| e.get_str("cause") == Some("error: connection lost")),
        "{failed:?}"
    );
    assert_eq!(evs.last().unwrap().get_u64("snapshots_missing"), Some(3));
    let end = "the system is restored and complete, but 3 of the 3 btrfs subvolumes that load restores last weren't restored completely:";
    let end = &err[err.find(end).unwrap_or_else(|| panic!("{err}"))..];
    for (name, p) in [(OWN, ""), ("@data", "/@data"), ("@data/in", "/@data/in")] {
        let line = format!(
            "  {name}: failed: error: connection lost; what is there of it stays, but may not be complete; the backup has its files at {ROW}{p}\n"
        );
        assert!(end.contains(&line), "{line}{end}");
    }
    assert!(
        end.contains("writes the backup's files over those of the same name, in the top level"),
        "{end}"
    );
    assert!(
        end.contains("Use this bko-holt for it, or a newer one"),
        "{end}"
    );
    assert!(
        r.b.is_ro("@data/in") && r.list().contains("\nbooted\n"),
        "{}",
        r.list()
    );
    let v = r.status();
    assert_eq!(states(&v), "done done partly");
    assert!(
        missing(&v)[1].starts_with("@data incomplete @data: failed: "),
        "{:?}",
        missing(&v)
    );

    r.b.write("bad", "");
    let (code, _, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert_eq!(
        (r.b.from("@data/in"), r.b.is_ro("@data/in")),
        (at("/@data/in"), true)
    );
    assert_eq!(r.list(), "");
}

/// Somebody stored files in the empty one since the system started: those stay, the rest
/// comes back, and each run says so, also after a restart.
#[test]
fn files_in_the_empty_one_stay() {
    let r = with_data("rest-used");
    r.b.write(&format!("{TOP}/@data/in/mine"), "mine");
    let why = [
        "something else is there",
        "an earlier run couldn't restore it",
        "an earlier run",
    ];
    for (n, why) in why.into_iter().enumerate() {
        if n == 2 {
            // (As a restart leaves it: only the list knows.)
            std::fs::remove_file(r.t.p(&status::snapshots_failed_marker())).unwrap();
            let v = r.status();
            let why = named(&v, "partly");
            assert_eq!(why, "1 of 3 missing or not complete: @data/in");
            assert_eq!(
                missing(&v),
                ["@data/in not-made-yet @data/in: not restored yet"]
            );
        }
        let (code, _, err) = r.load(&["--through", "close"]);
        assert_eq!(code, EXIT_SNAPSHOTS, "{n}: {err}");
        let end = &err[err.rfind("the system is restored and complete").unwrap()..];
        assert!(end.contains("but 1 of the 3 btrfs subvolumes that load restores last wasn't restored completely:\n")
            && end.contains(&format!("  @data/in: not restored: {why}")), "{n}: {end}");
        assert!(end.contains(&format!("{ROW}/@data/in\n")), "{n}: {end}");
        assert!(end.contains("Restore such a one by hand"), "{n}: {end}");
        assert_eq!(
            err.matches("WARNING: a part of a btrfs, load goes on without it")
                .count(),
            1,
            "{err}"
        );
        assert_eq!(
            (r.b.from("@data"), r.b.from("@data/in")),
            (at("/@data"), String::new())
        );
        assert_eq!(r.b.read(&format!("{TOP}/@data/in/mine")), "mine");
        assert!(!r.b.is_ro("@data/in"), "it is somebody else's");
    }
}

/// More are left out than a failed step's last lines show: each has its own cause.
#[test]
fn many_are_left_out() {
    let names: Vec<String> = (0..9).map(|n| format!("@d{n}")).collect();
    let mut subs = vec![(257, "@home", 0, false)];
    subs.extend(
        names
            .iter()
            .zip(258..)
            .map(|(p, id)| (id, p.as_str(), 0, false)),
    );
    let v = layout(&subs, &[("/home", "@home")], &[("/home", "subvol=@home")]);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let r = booted("rest-many", with_row(v, &[]), &names);
    for p in &names {
        r.b.write(&format!("{TOP}/{p}/mine"), "mine");
    }
    let (code, _, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let end = &err[err
        .find("but 9 of the 10 btrfs")
        .unwrap_or_else(|| panic!("{err}"))..];
    for p in &names {
        assert!(
            end.contains(&format!("  {p}: not restored: something else is there")),
            "{end}"
        );
    }
    assert!(!end.contains(&format!("{OWN}: ")), "{end}");
}

/// The top level can't be mounted: all of it is skipped, and nothing is tried.
#[test]
fn a_top_level_that_cant_be_mounted() {
    let mut r = with_data("rest-shut");
    let mount: &'static str =
        Box::leak(format!("subvolid=5,noatime /dev/vdb3 {TOP}\n").into_boxed_str());
    r.fails = Box::leak(Box::new([mount]));
    let (code, evs, err) = r.load(&["--only", "snapshots", "--json"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert_eq!(of_kind(&evs, "snapshot_skipped").len(), 3, "{err}");
    assert!(of_kind(&evs, "snapshot_failed").is_empty(), "{err}");
    let why = format!(
        "@data: skipped, its btrfs's top level couldn't be mounted; the backup has its files at {ROW}/@data"
    );
    assert!(err.contains(&why), "{err}");
    assert!(!r.ran(" rest ") && !r.ran(" if-ours "));
}

/// Only what stays free for the system is left: the archiver is stopped, nothing is
/// deleted, and the snapshots after it are tried.
#[test]
fn a_full_disk_ends_the_rest() {
    let subs = [
        (257, "@home", 0, false),
        (258, "@data", 0, false),
        (259, "@old", 257, true),
    ];
    let v = layout(&subs, &[("/home", "@home")], &[("/home", "subvol=@home")]);
    let r = booted("rest-full", with_row(v, &[]), &["@data"]);
    r.b.write("free", &format!("1000\n{}", "9999999999\n".repeat(4)));
    let (code, _, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let end = &err[err
        .find("but 2 of the 3 btrfs")
        .unwrap_or_else(|| panic!("{err}"))..];
    let said =
        "@data: failed: no room, but for what stays free for the system; what is there of it stays";
    assert!(end.contains(said) && !end.contains("@old"), "{end}");
    assert_eq!(r.b.from("@data"), at("/@data"));
    assert!(r.b.is_ro("@old"), "{err}");
}

/// A list from a load that knew only of snapshots: the top level's own files are still to
/// come.  And each of two btrfs's has its own.
#[test]
fn what_an_older_list_says() {
    let mut r = with_data("rest-old-list");
    let old = "bko-holt keeps this list.\nbackup \"1a2b3c4d\"\nbooted\nwhole a \"@data\"\nwhole b \"@data/in\"\n";
    r.b.write(&format!("{TOP}/{}", state::NAME), old);
    let v = r.status();
    assert_eq!(
        named(&v, "partly"),
        format!("1 of 3 missing or not complete: {OWN}")
    );
    let text = r.status_text();
    let said = "not all its btrfs subvolumes and snapshots are restored yet.  To restore them:";
    assert!(
        text.contains(said) && text.contains("over those of the same name"),
        "{text}"
    );
    // The disk is closed: this session's own marks say what failed.
    r.b.write("bad", &format!("{}\n", at("")));
    r.load(&["--through", "close"]);
    r.s = r.sys(None);
    let v = r.status();
    let all = missing(&v);
    assert!(
        all.len() == 1 && all[0].starts_with("/ incomplete the top level's own files: failed: "),
        "{all:?}"
    );
}

/// V as the plan of a run with MORE, and a target.
fn plan_of(v: &Value, more: &[&str]) -> Built {
    let layout = Layout::from_json(v.clone()).unwrap();
    let args = [&["--map", "vda=vdb"][..], more].concat();
    let mapping = crate::load::target::Mapping {
        pairs: vec![("vda".into(), "vdb".into())],
        ..Default::default()
    };
    let b = crate::load::commands::build(&layout, &opts_of(&args), &mapping);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    b
}

fn text(b: &Built, s: Stage) -> String {
    b.stage(s).iter().map(Cmd::shell).collect()
}

/// The place of each of WHAT in TEXT, which has them in this order.
fn in_order(text: &str, what: &[&str]) {
    let at = what
        .iter()
        .map(|w| text.find(w).unwrap_or_else(|| panic!("no {w} in\n{text}")));
    let at: Vec<usize> = at.collect();
    assert!(at.is_sorted(), "{what:?}: {at:?}\n{text}");
}

const REPO: [&str; 4] = ["--repo", "/srv/r", "--password-file", "/k/pw"];

/// Quotas go on once all is restored, with the limit on @data, which could stop that.
/// Simple ones are on from the start, and only its limit waits.
#[test]
fn quotas_wait_for_the_rest() {
    let mut v = only_a_rest();
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put("quota_enabled", true);
    let groups = r#"[{"qgroupid": "0/257", "max_referenced": 7}, {"qgroupid": "0/258", "max_exclusive": 8}, {"qgroupid": "1/0"}]"#;
    fs.put("qgroups", crate::json::parse(groups).unwrap());
    let b = plan_of(&v, &REPO);
    let (format, late) = (text(&b, Stage::Format), text(&b, Stage::Snapshots));
    assert!(
        !format.contains("btrfs quota") && !format.contains("qgroup"),
        "{format}"
    );
    in_order(
        &late,
        &[
            " rest ",
            " if-ours ",
            "btrfs quota enable",
            "qgroup create 1/0",
            "qgroup limit 7",
            "qgroup limit -e 8",
            "umount",
        ],
    );
    // (By hand there is no such stage, and the note says what to do.)
    let b = plan_of(&v, &[]);
    assert!(
        b.notes.iter().any(|n| n.contains("turn its quotas on")),
        "{:?}",
        b.notes
    );

    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put(
        "features",
        crate::json::parse(r#"["simple_quota"]"#).unwrap(),
    );
    let b = plan_of(&v, &REPO);
    let (format, late) = (text(&b, Stage::Format), text(&b, Stage::Snapshots));
    assert!(
        format.contains("qgroup limit 7") && format.contains("qgroup create 1/0"),
        "{format}"
    );
    assert!(!format.contains("limit -e 8"), "{format}");
    in_order(&late, &[" rest ", "qgroup limit -e 8"]);
    assert!(
        !late.contains("quota enable") && !late.contains("qgroup limit 7"),
        "{late}"
    );
}

/// The step leaves out what is restored elsewhere, and what is made as a snapshot, and
/// comes before those; the archiver is asked for what it needs.
#[test]
fn what_the_step_leaves_out() {
    let subs = [
        (257, "@home", 0, false),
        (258, "@data", 0, false),
        (259, "@old", 257, true),
    ];
    let v = layout(&subs, &[("/home", "@home")], &[("/home", "subvol=@home")]);
    let b = plan_of(&with_row(v, &[]), &REPO);
    let late = text(&b, Stage::Snapshots);
    let step =
        format!("rest {TOP} --sub @data --leave @rootfs --leave @home --leave @old --keep-free ");
    in_order(
        &late,
        &[
            "list-booted",
            &step,
            &format!("--from latest:{ROW} --run "),
            &format!("btrfs-snapshot make {TOP} @old "),
        ],
    );
    let c = b
        .stage(Stage::Snapshots)
        .iter()
        .find(|c| c.shell().contains(&step))
        .unwrap();
    assert!(
        c.env
            .contains(&("RUSTIC_STRICT_EXIT".into(), "true".into()))
    );
    let restore = text(&b, Stage::Restore);
    let list = format!("list-begin {TOP} --rest --sub @data latest @old\n");
    in_order(&restore, &["--verify-existing", &list]);
    let all: Vec<_> = b
        .late
        .iter()
        .map(|l| (l.name.as_deref().unwrap(), l.is_rest))
        .collect();
    assert_eq!(all, [("/", true), ("@data", true), ("@old", false)]);
    for needs in ["--target-metadata", "--verify-existing", "--glob-file"] {
        assert!(b.restore_options.iter().any(|o| o == needs), "{needs}");
    }
}

/// What fstab names is empty until then, and so is the default subvolume: the plan says so.
/// Without --repo it says how to restore it by hand, without what is made as a snapshot.
#[test]
fn what_the_notes_say() {
    let subs = [
        (257, "@home", 0, false),
        (258, "@data", 0, false),
        (259, TS, 257, false),
    ];
    let v = layout(&subs, &[("/home", "@home")], &[("/home", "subvol=@home")]);
    let mut v = with_row(v, &[]);
    let line = r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/data", "type": "btrfs", "options": "subvol=@data", "freq": 0, "passno": 0, "resolves_to": "vda3"}"#;
    let lines = v.at_mut(&["storage", "fstab"]).unwrap();
    lines
        .as_array_mut()
        .unwrap()
        .push(crate::json::parse(line).unwrap());
    let has = |b: &Built, what: &str| b.notes.iter().any(|n| n.contains(what));
    let b = plan_of(&v, &REPO);
    let empty = "is empty until the snapshots stage has run";
    assert!(
        has(&b, &format!("@data, which fstab mounts at /data, {empty}")),
        "{:#?}",
        b.notes
    );
    let b = plan_of(&v, &[]);
    let dir = TS.strip_suffix("/@").unwrap();
    let but = format!(
        "restore {ROW} onto that, but for {TS}, {dir}/info.json, and what is in them, with"
    );
    assert!(has(&b, &but) && !has(&b, empty), "{:#?}", b.notes);

    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put(
        "default_subvolume",
        crate::json::parse(r#"{"id": 258}"#).unwrap(),
    );
    let b = plan_of(&v, &REPO);
    assert!(
        has(&b, &format!("@data, the default subvolume, {empty}")),
        "{:#?}",
        b.notes
    );
}
