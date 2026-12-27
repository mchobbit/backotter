//! Try again before the erase that Review confirmed has begun, and after
//! (`restore::Wipe`; rescue-screens.md, "10b. Failure").

use super::super::restore::{Seen, Wipe};
use super::*;

const SHA: &str = "d96eb1cb050075fea9a149802f66715587293889b6fbaa05015e53c0edfd54b1";
const LOCKED: &str = r#"{"event":"failed","stage":null,"n":null,"code":"lock_held","program":null,"argv":null,"status":null,"signal":null,"text":"another load is running (pid 4711)","pid":4711}"#;
const DISKS: &str = "Where each disk goes";
const NOTICE: &str = "These disks may have changed since you confirmed them: confirm again.";
const RESTORED: &str = "lovelace is restored";

/// A run of STAGES: its start, EVENTS, and its end with EXIT.
fn run_of(stages: &[&str], events: &[&str], exit: i32) -> Option<(String, i32)> {
    let mut t = broken_off(stages, events);
    t.push_str(&format!("{{\"event\":\"end\",\"exit\":{exit},\"stopped\":{}}}\n", exit == 5));
    Some((t, exit))
}

/// The same with no end.
fn broken_off(stages: &[&str], events: &[&str]) -> String {
    let names: Vec<String> = stages.iter().map(|x| format!("\"{x}\"")).collect();
    let start = format!(
        r#"{{"event":"start","format":"bko-holt-events","schema":1,"version":"0.2.6","pid":7001,"commit":true,"dry_run":false,"stages":[{}],"plan_sha256":"{SHA}"}}"#,
        names.join(",")
    );
    [start.as_str()].iter().chain(events).map(|l| format!("{l}\n")).collect()
}

/// A command of STAGE's that fails.
fn failing(stage: &str) -> [String; 4] {
    [
        format!(r#"{{"event":"stage","stage":"{stage}","commands":2}}"#),
        format!(r#"{{"event":"cmd","stage":"{stage}","n":1,"of":2,"kind":"run","argv":["x"],"would":false}}"#),
        format!(r#"{{"event":"cmd_done","stage":"{stage}","n":1,"status":1}}"#),
        format!(r#"{{"event":"failed","stage":"{stage}","n":1,"code":"cmd_failed","program":"x","argv":["x"],"status":1,"text":"x failed: target is busy"}}"#),
    ]
}

/// A run of STAGE alone whose first command fails.
fn fails(stage: &str) -> Option<(String, i32)> {
    let e = failing(stage);
    run_of(&[stage], &e.each_ref().map(String::as_str), 1)
}

const PROBLEMS: &str = r#"{"event":"problems","problems":[{"code":"in_use","text":"/dev/vdb is in use"}],"exit":4}"#;
const PROBLEMS_ALONE: &str = r#"{"format":"bko-holt-error","schema":1,"code":"x","text":"x","exit":2}"#;
const PARTITION: &str = r#"{"event":"stage","stage":"partition","commands":25}"#;

/// The restore that failed in boot, with what its next loads do.
fn again_t(next: Vec<Option<(String, i32)>>) -> T {
    let t = restore_t("app-rec-start-again", false);
    t.seen.borrow_mut().next_say = next.into();
    t.seen.borrow_mut().load_log = Some((1, 7, 100));
    t
}

fn serials() -> Reply {
    Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()])
}

/// Disks to Resume.
fn to_resume() -> Vec<Reply> {
    script(&[&to_disks(), &[B(B_DONE), P, P, Secrets(vec![b"for md1".to_vec()]), P]])
}

/// Start again, confirmed on Review.
fn start_again() -> Vec<Reply> {
    let new = b"a new one".to_vec();
    script(&[&to_resume(), &[B(B_START_AGAIN), Secrets(vec![new.clone(), new]), P, serials()]])
}

fn words(t: String) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn go(t: &mut T, parts: &[&[Reply]]) -> Shots {
    let mut ui = Shots::new(script(parts));
    let end = t.app.run(&mut ui);
    assert_eq!(end, Exit::Quit, "{:?} {:#?}", ui.titles(), t.seen.borrow().started);
    ui.done();
    ui
}

/// The loads started: `only STAGE` or `through STAGE`, with `erase` where
/// both disks are named --erase.
fn runs(t: &T) -> Vec<String> {
    let of = |(l, _, _): &Started| {
        let word = |k: &str| l.split(k).nth(1).and_then(|x| x.split(' ').next()).map(|x| format!("{} {x}", k.trim().trim_start_matches('-')));
        let erase = match l.matches(" --erase ").count() {
            0 => "",
            2 => " erase",
            n => panic!("{n} --erase: {l}"),
        };
        assert!(l.contains(&format!(" --expect-plan {SHA} ")) && l.ends_with(" --commit"), "{l}");
        format!("{}{erase}", word(" --only ").or_else(|| word(" --through ")).unwrap())
    };
    t.seen.borrow().started.iter().map(of).collect()
}

const AGAIN: [&str; 3] = ["only close erase", "only partition erase", "through close erase"];

/// Status D with KEY (and the key in it) set to VALUE.
fn with(d: String, keys: &[(&[&str], &str)]) -> String {
    let mut v = crate::json::parse(&d).unwrap();
    for (path, value) in keys {
        let at = path.iter().fold(&mut v, |v, k| v.get_mut(k).unwrap_or_else(|| panic!("no {k}")));
        *at = crate::json::parse(value).unwrap();
    }
    v.compact()
}

/// A partition stage of this layout began: bko-holt took its marks off.
fn unmarked(d: String) -> String {
    let marks = r#"{"partitioned":[],"restore_started":false,"restore_complete":false,"boot":false}"#;
    with(closed(d), &[(&["marks"], marks), (&["next"], r#""partition""#), (&["resume"], r#"{"go_on":false,"why":["x"],"stages":[]}"#)])
}

/// The same, where what holds the disks wasn't let go of: status, with no
/// --erase, says that they are held, and has no next stage.
fn held(d: String) -> String {
    with(unmarked(d), &[(&["next"], "null"), (&["stages"], "[]")])
}

/// Every stage done, as another load left it.
fn all_done(d: String) -> String {
    with(closed(d), &[(&["marks", "boot"], "true"), (&["next"], "null"), (&["all_done"], "true"), (&["resume"], r#"{"go_on":false,"why":[],"stages":[]}"#)])
}

/// Plan D with what vdb holds made VALUE (a status as it is).
fn vdb_holds(d: String, value: &str) -> String {
    let mut v = crate::json::parse(&d).unwrap();
    let Some(crate::json::Value::Arr(all)) = v.get_mut("candidates") else { return d };
    let c = all.iter_mut().find(|c| c.get_str("node") == Some("vdb")).unwrap();
    *c.get_mut("contents").unwrap() = crate::json::parse(value).unwrap();
    v.compact()
}

/// Start again (or T as it is, with no FIRST), then Try again, which must
/// start nothing more: it goes back to Disks, which says why, after JOBS
/// (its status, its plan).
fn asks_again(t: &mut T, first: &[Reply], jobs: usize, about: &str) {
    let mut ui = Shots::new(script(&[first]));
    assert_eq!(t.app.run(&mut ui), Exit::Plain, "{about}");
    asks_now(t, jobs, about);
}

/// The same from the Failure screen.
fn asks_now(t: &mut T, jobs: usize, about: &str) {
    let made = runs(t);
    let oks: Vec<Reply> = (0..=jobs).map(|_| P).collect();
    let ui = go(t, &[&[B(R_TRY)], &oks, &[Reply::Quit]]);
    assert_eq!(runs(t), made, "{about}: nothing more is started");
    assert_eq!(ui.titles().last().map(String::as_str), Some(DISKS), "{about}");
    let disks = ui.flat(DISKS, 0);
    assert!(disks.contains(NOTICE), "{about}: {disks}");
}

/// Start again, RUNS_MADE runs of it, then to plain mode from Failure.
fn started(runs_made: usize) -> Vec<Reply> {
    let oks: Vec<Reply> = (0..runs_made).map(|_| P).collect();
    script(&[&start_again(), &oks, &[Reply::Plain]])
}

/// START again with its runs, then Shell, and back at Failure.
fn to_shell(t: &mut T, first: &[Reply]) {
    let mut ui = Shots::new(script(&[first, &[Reply::Shell]]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
}

/// The old restore's tree is closed.
fn closed(d: String) -> String {
    let v = d.replace(r#""open": {"containers": [{"source": "md1", "node": "/dev/mapper/md1_crypt"}], "pools": [], "mounted": ["/mnt/bko-target"]}"#, r#""open": {"containers": [], "pools": [], "mounted": []}"#);
    assert_ne!(v, d);
    v
}

#[test]
fn try_again_after_a_failed_close_starts_again() {
    // Status still tells of the old restore (Go on: boot, close).  Try again
    // finished that one, and said it was restored.
    let mut t = again_t(vec![fails("close")]);
    let ui = go(&mut t, &[&start_again(), &[P, B(R_TRY), P, P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&["only close erase"], &AGAIN[..]].concat());
    assert_eq!(ui.titles().last().map(String::as_str), Some(RESTORED));
    let done = ui.text(RESTORED, 0);
    assert_eq!(done.matches("[x]").count(), 7, "{done}");
    // The new passphrase's file is there for all of them.
    assert!(t.seen.borrow().started.iter().all(|(l, _, _)| l.contains(" --password-file ") && l.contains(" --key-file md1_crypt=")));
}

#[test]
fn try_again_after_try_again_still_starts_again() {
    // Stopped by the user, then failed once more.
    let stop = run_of(&["close"], &[r#"{"event":"stage","stage":"close","commands":2}"#], 5);
    let mut t = again_t(vec![stop, fails("close")]);
    go(&mut t, &[&start_again(), &[P, B(R_TRY), P, P, P, B(R_TRY), P, P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&["only close erase"; 2], &AGAIN[..]].concat());
}

#[test]
fn try_again_after_a_refused_partition_stage_starts_again() {
    // Refused by the plan's checks, or with nothing run in the stage: the
    // disks hold the old restore.  Close was through: nothing is open now,
    // and a stage that began took bko-holt's marks off.
    let refused = [run_of(&["partition"], &[PROBLEMS], 4), run_of(&["partition"], &[PARTITION], 5)];
    let status: [fn(String) -> String; 2] = [closed, unmarked];
    for (says, status) in refused.into_iter().zip(status) {
        let mut t = again_t(vec![None, says]);
        t.seen.borrow_mut().try_status = Some(status);
        let ui = go(&mut t, &[&start_again(), &[P, P, B(R_TRY), P, P, P, P, Reply::Quit]]);
        assert_eq!(runs(&t), [&AGAIN[..2], &AGAIN[1..]].concat());
        assert_eq!(ui.titles().last().map(String::as_str), Some(RESTORED));
    }
}

#[test]
fn try_again_after_the_partition_stage_began() {
    // It failed part way, the disks wiped, or before that: what holds them
    // couldn't be let go of, and status had no next stage ("Nothing to try
    // again").  From the partition stage again.
    let status: [fn(String) -> String; 2] = [unmarked, held];
    for (status, wiped) in [(status[0], true), (status[1], false), (status[0], false)] {
        let mut t = again_t(vec![None, fails("partition")]);
        t.seen.borrow_mut().try_status = Some(status);
        if wiped {
            t.seen.borrow_mut().review_plan = Some(|n, d| if n == 0 { d } else { vdb_holds(d, "[]") });
        }
        let ui = go(&mut t, &[&start_again(), &[P, P, B(R_TRY), P, P, P, P, Reply::Quit]]);
        assert_eq!(runs(&t), [&AGAIN[..2], &AGAIN[1..]].concat());
        assert_eq!(ui.titles().last().map(String::as_str), Some(RESTORED));
    }
    // It was through, and boot failed: boot and close, nothing erased.
    let boot = failing("boot");
    let mut t = again_t(vec![None, None, run_of(super::plan::STAGES, &boot.each_ref().map(String::as_str), 1)]);
    go(&mut t, &[&start_again(), &[P, P, P, B(R_TRY), P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&AGAIN[..], &["only boot", "only close"]].concat());
}

#[test]
fn try_again_after_go_on_never_erases() {
    let mut t = again_t(vec![fails("boot")]);
    go(&mut t, &[&to_resume(), &[B(B_GO_ON), P, serials(), P, B(R_TRY), P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), ["only boot", "only boot", "only close"]);
    // Nor where a Start again was confirmed before it, and failed.
    let mut t = again_t(vec![run_of(&["close"], &[PROBLEMS], 4), fails("boot")]);
    let disks = [P, B(B_HELP), B(R_FIX), P, B(B_DONE), P, P];
    let ask = [Secrets(vec![b"for md1".to_vec()]), P, B(B_GO_ON), P, serials()];
    go(&mut t, &[&start_again(), &disks, &ask, &[P, B(R_TRY), P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), ["only close erase", "only boot", "only boot", "only close"]);
}

#[test]
fn start_again_tried_again_writes_only_the_disks_confirmed() {
    let mut t = again_t(vec![fails("close")]);
    // Another disk under vdb's name, as Try again plans.
    t.seen.borrow_mut().review_plan = Some(|n, d| if n == 0 { d } else { d.replace("12884901888", "16106127360") });
    let ui = go(&mut t, &[&start_again(), &[P, B(R_TRY), P, P, B(B_FIX), P, Reply::Quit]]);
    assert_eq!(runs(&t), ["only close erase"]);
    let titles = ui.titles();
    assert!(titles.ends_with(&["Problem: the disks changed".to_string(), "Where each disk goes".to_string()]), "{titles:?}");
}

#[test]
fn start_again_tried_again_without_its_secrets_asks_for_them() {
    let mut t = again_t(vec![fails("close")]);
    let mut ui = Shots::new(script(&[&start_again(), &[P, Reply::Plain]]));
    assert_eq!(t.app.run(&mut ui), Exit::Plain);
    t.app.secrets_wiped = true;
    t.app.keys.clear();
    let ui = go(&mut t, &[&[B(R_TRY), Reply::Quit]]);
    assert_eq!(runs(&t), ["only close erase"]);
    assert_eq!(ui.titles().last().map(String::as_str), Some("The backup password"));
}

#[test]
fn start_again_tried_again_keeps_reformat() {
    let mut t = again_t(vec![fails("close")]);
    let new = b"a new one".to_vec();
    let review = [B(B_START_AGAIN), Secrets(vec![new.clone(), new]), P, B(B_ADVANCED), Choices(vec![0, 0, 1]), P, serials()];
    go(&mut t, &[&to_resume(), &review, &[P, B(R_TRY), P, P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&["only close erase"], &AGAIN[..]].concat());
    assert!(t.seen.borrow().started.iter().all(|(l, _, _)| l.contains(" --reformat /srv=ext4 ")), "{:#?}", t.seen.borrow().started);
}

#[test]
fn try_again_that_cant_tell_goes_back_to_disks() {
    // The partition run's events broke off.
    let broke = || Some((broken_off(&["partition"], &[PARTITION]), 1));
    let mut t = again_t(vec![None, broke()]);
    let ui = go(&mut t, &[&start_again(), &[P, P, B(R_TRY), P, P, B(B_DONE), P, P, Secrets(vec![b"for md1".to_vec()]), P, Reply::Quit]]);
    assert_eq!(runs(&t), AGAIN[..2]);
    assert!(ui.flat(DISKS, 1).contains(NOTICE), "{:?}", ui.titles());
    // Go on or Start again, asked anew.
    assert_eq!(ui.titles().last().map(String::as_str), Some("A restore was started here before"));
    // Where status has the partition stage next, that is what was confirmed.
    let mut t = again_t(vec![None, broke()]);
    t.seen.borrow_mut().try_status = Some(unmarked);
    go(&mut t, &[&start_again(), &[P, P, B(R_TRY), P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&AGAIN[..2], &AGAIN[1..]].concat());
}

#[test]
fn another_load_running_isnt_erased() {
    // It held the lock, then finished its restore on these disks.  Refused
    // at close, or at partition.
    for n in 0..2 {
        let mut says = vec![None; n];
        says.push(run_of(&[["close", "partition"][n]], &[LOCKED], 1));
        let mut t = again_t(says);
        t.seen.borrow_mut().try_status = Some(all_done);
        asks_again(&mut t, &started(n + 1), 0, "the lock held");
    }
}

#[test]
fn a_restore_made_by_hand_since_isnt_erased() {
    // From another console, in text mode: it takes no lock.
    let other_machines: fn(String) -> String = |d| {
        let d = unmarked(d);
        d.replace(r#""ours":true"#, r#""ours":false"#).replace(r#""recorded":true"#, r#""recorded":false"#)
    };
    let under_way: fn(String) -> String = |d| with(closed(d), &[(&["marks", "restore_complete"], "false")]);
    let other_backup: fn(String) -> String = |d| d.replace(r#""boot": false}"#, r#""boot": false, "snapshot": "3a91f0c2"}"#);
    let more_open: fn(String) -> String = |d| d.replace(r#"["/mnt/bko-target"]"#, r#"["/mnt/bko-target", "/mnt/bko-target/boot"]"#);
    let not_said: fn(String) -> String = |d| d.replace(r#""open": {"#, r#""opened": {"#);
    let done: fn(String) -> String = all_done;
    for (status, about) in [(done, "done"), (other_machines, "another machine's"), (under_way, "under way"), (other_backup, "another backup"), (more_open, "more is open"), (not_said, "open isn't said")] {
        let mut t = again_t(vec![fails("close")]);
        t.seen.borrow_mut().try_status = Some(status);
        asks_again(&mut t, &started(1), 1, about);
    }
    // After a partition stage of ours took the marks off, any there are
    // another's: the same ones as before, too.
    let stopped = || run_of(&["partition"], &[PARTITION], 5);
    for says in [stopped(), fails("partition")] {
        let mut t = again_t(vec![None, says]);
        t.seen.borrow_mut().try_status = Some(closed);
        asks_again(&mut t, &started(2), 1, "marks again");
    }
}

#[test]
fn a_disk_that_holds_something_else_isnt_erased() {
    // Same name and size, and no serial to tell them apart.
    let other: fn(usize, String) -> String = |n, d| if n == 0 { d } else { vdb_holds(d, r#"[{"dev":"vdb1","type":"ext4","label":"photos","size_bytes":1,"used_bytes":null}]"#) };
    let mut t = again_t(vec![fails("close")]);
    t.seen.borrow_mut().review_plan = Some(other);
    asks_again(&mut t, &started(1), 2, "before the partition stage");
    let mut t = again_t(vec![None, fails("partition")]);
    t.seen.borrow_mut().try_status = Some(unmarked);
    t.seen.borrow_mut().review_plan = Some(other);
    asks_again(&mut t, &started(2), 2, "part way through it");
}

#[test]
fn what_a_file_system_uses_counts_where_nothing_was_open() {
    let of = |used: u64| vec![plan::Content { dev: "vdb1".into(), kind: Some("ext4".into()), used_bytes: Some(used), ..plan::Content::default() }];
    let disk = |used| plan::Disk { node: "vdb".into(), contents: of(used), ..plan::Disk::default() };
    let status = |open: &[&str]| plan::Status { open_what: Some(open.iter().map(|x| x.to_string()).collect()), ..plan::Status::default() };
    let p = plan::Plan { candidates: vec![disk(2)], ..plan::Plan::default() };
    for (open, used, same) in [(&[][..], 2, true), (&[], 1, false), (&["mounted x"], 1, true)] {
        let seen = Seen::new(status(open), vec![disk(used)]);
        assert_eq!(seen.holds_disks(&p, &status(&[]), Wipe::Due), same, "{open:?} {used}");
    }
}

#[test]
fn after_shell_the_disks_are_always_asked_for_again() {
    // A restore by hand there: of another machine, status has partition
    // next all the same.  Before the erase, part way, and with the
    // partition stage through and to run again.
    let cases: [(Vec<_>, fn(String) -> String, usize); 4] = [
        (vec![fails("close")], unmarked, 0),
        (vec![fails("close")], |d| d, 0),
        (vec![None, fails("partition")], unmarked, 0),
        (vec![None, None, assemble_failed()], from_partition, 1),
    ];
    for (i, (says, status, jobs)) in cases.into_iter().enumerate() {
        let n = says.len();
        let mut t = again_t(says);
        t.seen.borrow_mut().try_status = Some(status);
        let oks: Vec<Reply> = (0..n).map(|_| P).collect();
        to_shell(&mut t, &script(&[&start_again(), &oks]));
        asks_now(&mut t, jobs, &format!("case {i}"));
    }
    // With no Shell, the last is repeated; not where a disk's table isn't
    // the one that this session recorded.
    let mut t = again_t(vec![None, None, assemble_failed()]);
    t.seen.borrow_mut().try_status = Some(from_partition);
    go(&mut t, &[&start_again(), &[P, P, P, B(R_TRY), P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t)[..4], [&AGAIN[..], &["only partition erase"]].concat());
    let mut t = again_t(vec![None, None, assemble_failed()]);
    t.seen.borrow_mut().try_status = Some(|d| with(from_partition(d), &[(&["marks", "partitioned"], r#"["vdc"]"#)]));
    asks_again(&mut t, &started(3), 1, "a table that isn't recorded");
}

#[test]
fn the_help_says_what_try_again_does_before_the_erase() {
    let help = |says: Vec<Option<(String, i32)>>, shell: bool| {
        let n = says.len();
        let mut t = again_t(says);
        let oks: Vec<Reply> = (0..n).map(|_| P).collect();
        let first = script(&[&start_again(), &oks]);
        if shell {
            to_shell(&mut t, &first);
        }
        let ui = go(&mut t, &[if shell { &[] } else { &first }, &[B(B_HELP), Reply::Quit]]);
        let title = ui.titles().last().unwrap().clone();
        ui.whole(&title, 0)
    };
    // Not that the disks weren't erased: an earlier restore may have.
    let yet = "This attempt has not erased the disks yet.";
    let due = &format!("Try again starts again and erases the disks. {yet}");
    let ask = "Try again asks you to confirm the disks again.";
    let report = "If it fails the same way, make a report.";
    let stop = || run_of(&["close"], &[r#"{"event":"stage","stage":"close","commands":2}"#], 5);
    let t = words(help(vec![stop()], false));
    assert!(t.contains(due) && !t.contains("where it stopped"), "{t}");
    let t = words(help(vec![fails("close")], false));
    assert!(t.contains(&format!("{due} {report}")) && !t.contains("runs the stage again"), "{t}");
    let t = words(help(vec![fails("close")], true));
    assert!(t.contains(&format!("{ask} {report}")) && !t.contains(yet), "{t}");
    // Once it began, failed or stopped: they may have been.
    let t = words(help(vec![None, fails("partition")], false));
    assert!(t.contains(&format!("Try again starts again and erases the disks. {report}")), "{t}");
    let part = failing("partition");
    let t = words(help(vec![None, run_of(&["partition"], &[&part[0], &part[1]], 5)], false));
    assert!(t.contains("Try again starts again and erases the disks. Your backup"), "{t}");
    // Once it ended: as before.
    let boot = failing("boot");
    let t = words(help(vec![None, None, run_of(super::plan::STAGES, &boot.each_ref().map(String::as_str), 5)], false));
    assert!(t.contains("Try again goes on from where it stopped"), "{t}");
    // Nor is it said where an erase begun anew was refused.
    let mut t = again_t(vec![None, fails("partition"), run_of(&["partition"], &[PARTITION], 5)]);
    t.seen.borrow_mut().try_status = Some(unmarked);
    let ui = go(&mut t, &[&start_again(), &[P, P, B(R_TRY), P, P, P, B(B_HELP), Reply::Quit]]);
    let t = words(ui.whole(ui.titles().last().unwrap(), 0));
    assert!(t.contains("you stopped the restore") && !t.contains(yet), "{t}");
}

#[test]
fn a_first_restore_tried_again_before_its_erase_begins_anew() {
    // Onto the source's own disks: their tables and file systems are the
    // layout's, so status had nothing to run next, or mount, which would
    // have copied over the old system.
    fn fresh() -> String {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../testvm/rescue/scenarios/app-rec-nonext/15-status/stdout")).unwrap()
    }
    let mount: fn(String) -> String = |_| with(fresh(), &[(&["next"], r#""mount""#)]);
    let none: fn(String) -> String = |_| with(fresh(), &[(&["next"], "null")]);
    for status in [none, mount] {
        let mut t = restore_t("app-rec-nonext", false);
        t.seen.borrow_mut().next_say = vec![run_of(super::plan::STAGES, &[PROBLEMS], 4)].into();
        t.seen.borrow_mut().try_status = Some(status);
        go(&mut t, &[&to_restore(b"for md1"), &[P, B(R_TRY), P, P, P, Reply::Quit]]);
        assert_eq!(runs(&t), ["through close erase"; 2]);
    }
}

#[test]
fn what_a_run_says_of_the_erase() {
    let after = |text: &str| {
        let mut f = crate::demo::Follow::new();
        f.feed(text.as_bytes(), 0);
        Wipe::after(&f)
    };
    let of = |events: &[&str], exit: i32| after(&run_of(super::plan::STAGES, events, exit).unwrap().0);
    let part = failing("partition");
    let part = part.each_ref().map(String::as_str);
    let would = part[1].replace(r#""would":false"#, r#""would":true"#);
    let mount = failing("mount");
    let done = r#"{"event":"stage_done","stage":"partition","checked":true}"#;
    assert_eq!(of(&[PROBLEMS], 4), Wipe::Due);
    assert_eq!(of(&part[..1], 1), Wipe::Due, "no command of it");
    assert_eq!(of(&[part[0], &would, r#"{"event":"stage_done","stage":"partition","checked":false}"#], 0), Wipe::Due, "a dry run's");
    assert_eq!(after(r#"{"format":"bko-holt-error","schema":1,"code":"x","text":"x","exit":2}"#.to_string().as_str()), Wipe::Unsure, "a line without its end");
    assert_eq!(after("{\"format\":\"bko-holt-error\",\"schema\":1,\"code\":\"x\",\"text\":\"x\",\"exit\":2}\n"), Wipe::Due);
    assert_eq!(of(&part, 1), Wipe::Begun);
    assert_eq!(after(&broken_off(&["partition"], &part[..2])), Wipe::Begun, "killed in a command");
    assert_eq!(of(&[part[0], part[3]], 1), Wipe::Begun, "its failure names a command");
    assert_eq!(of(&[part[0], &part[3].replace(r#""n":1"#, r#""n":null"#)], 1), Wipe::Due, "its failure names none");
    assert_eq!(of(&[part[0], done], 0), Wipe::Past);
    assert_eq!(of(&[r#"{"event":"skip","stage":"partition","state":"nothing"}"#], 1), Wipe::Past, "nothing to erase");
    assert_eq!(of(&[mount[0].as_str(), &mount[1]], 1), Wipe::Past, "a later stage's command");
    assert_eq!(after(""), Wipe::Unsure);
    assert_eq!(after(&broken_off(&["partition"], &[PARTITION])), Wipe::Unsure);
    assert_eq!(of(&[], 0), Wipe::Unsure, "an end that says it is through");
    assert_eq!(of(&["not JSON"], 4), Wipe::Unsure);
    assert_eq!(after(&broken_off(&["partition"], &[part[0], part[1], "not JSON"])), Wipe::Begun);
}

/// Stop's question and Power off's say what is true of the disks, and what
/// Try again then does.
#[test]
fn stop_and_power_off_say_whether_the_disks_were_erased() {
    // More events than one look takes, so the run is still there to stop.
    let live = |stage: &str, events: &[&str]| {
        let more = format!(r#"{{"event":"progress","stage":"{stage}","bytes":1,"total_bytes":null}}"#);
        let all: Vec<&str> = events.iter().copied().chain(std::iter::repeat_n(more.as_str(), 60)).collect();
        run_of(&[stage], &all, 0)
    };
    let close = failing("close");
    let part = failing("partition");
    let boot = failing("boot");
    let yet = "this attempt had not erased the disks yet. On the next screen, Try again starts again and erases them.";
    let begun = "The disks may be erased by then. On the next screen, Try again starts again and erases them.";
    let asked = "The disks may be erased by then. On the next screen, Try again asks you to confirm the disks again.";
    let over = "The disks are then half written";
    let cases = [
        (vec![live("close", &[&close[0], &close[1]])], false, yet),
        (vec![live("close", &[&close[0], &close[1]])], true, asked),
        (vec![None, live("partition", &[&part[0]])], false, yet),
        (vec![None, live("partition", &[&part[0], &part[1]])], false, begun),
        (vec![None, live("partition", &[&part[0], &part[1]])], true, asked),
        (vec![None, None, live("boot", &[&boot[0], &boot[1]])], false, over),
        (vec![None, None, live("boot", &[&boot[0], &boot[1]])], true, over),
        (vec![None, None, live("boot", &[&boot[0]])], false, over),
    ];
    for (i, (says, shell, want)) in cases.into_iter().enumerate() {
        let oks: Vec<Reply> = (1..says.len()).map(|_| P).collect();
        let mut t = again_t(says);
        let mut first = script(&[&start_again(), &oks]);
        if shell {
            to_shell(&mut t, &first);
            first.clear();
        }
        let ui = go(&mut t, &[&first, &[B(B_CANCEL), Reply::Quit]]);
        let text = words(ui.whole(s::STOP_TITLE, 0));
        for x in [yet, begun, asked, over] {
            assert_eq!(text.contains(x), x == want, "case {i}: {text}");
        }
    }
    let kept = "The disks stay as they are. This attempt has not erased the disks yet. After a restart, the restore has to start again from the beginning.";
    let unsure = "The disks stay as they are. After a restart, the restore may have to start again from the beginning.";
    let half = "The disks stay as they are, half written.";
    let ended = || run_of(super::plan::STAGES, &boot.each_ref().map(String::as_str), 1);
    for (says, shell, want) in [(vec![fails("close")], false, kept), (vec![fails("close")], true, unsure), (vec![None, fails("partition")], false, unsure), (vec![None, None, ended()], false, half)] {
        let oks: Vec<Reply> = says.iter().map(|_| P).collect();
        let mut t = again_t(says);
        let mut first = script(&[&start_again(), &oks]);
        if shell {
            to_shell(&mut t, &first);
            first.clear();
        }
        let ui = go(&mut t, &[&first, &[B(super::restore::B_POWER), Reply::Quit]]);
        let text = ui.flat(s::POWER_OFF_TITLE, 0).split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(text.contains(want), "{text}");
    }
}

#[test]
fn another_loads_log_is_seen() {
    // The same backup restored again by hand: every mark is as it was.
    let mine = Some((1, 7, 200));
    for (now, about) in [(Some((1, 7, 201)), "longer"), (Some((1, 8, 200)), "another file"), (Some((2, 7, 200)), "another device"), (None, "gone")] {
        let mut t = again_t(vec![fails("close")]);
        let mut ui = Shots::new(started(1));
        assert_eq!(t.app.run(&mut ui), Exit::Plain);
        assert_eq!(t.app.log_mark, mine, "{about}: as our own run left it");
        t.seen.borrow_mut().load_log = now;
        asks_now(&mut t, 0, about);
    }
    // None as our run ended, and one now.
    let mut t = again_t(vec![fails("close")]);
    t.seen.borrow_mut().load_log = None;
    let mut ui = Shots::new(started(1));
    assert_eq!(t.app.run(&mut ui), Exit::Plain);
    t.seen.borrow_mut().load_log = mine;
    asks_now(&mut t, 0, "a new one");
    // It came while Try again planned.
    let mut t = again_t(vec![fails("close")]);
    let mut ui = Shots::new(started(1));
    assert_eq!(t.app.run(&mut ui), Exit::Plain);
    t.seen.borrow_mut().log_looks = [mine, Some((1, 7, 300))].into();
    asks_now(&mut t, 2, "after the first look");
    // No run of ours has ended since Review: as it was then.
    for grown in [false, true] {
        let mut t = again_t(Vec::new());
        t.seen.borrow_mut().no_start = Some(super::sys::NotStarted::No("no room".into()));
        let mut ui = Shots::new(script(&[&start_again(), &[Reply::Plain]]));
        assert_eq!(t.app.run(&mut ui), Exit::Plain);
        t.seen.borrow_mut().no_start = None;
        t.seen.borrow_mut().started.clear();
        if grown {
            t.seen.borrow_mut().load_log = Some((1, 7, 300));
            asks_now(&mut t, 0, "no run of ours");
        } else {
            go(&mut t, &[&[B(R_TRY), P, P, P, P, P, Reply::Quit]]);
            assert_eq!(runs(&t), AGAIN);
        }
    }
    // There never was one (it can't be read): the other checks alone.
    let mut t = again_t(vec![fails("close")]);
    t.seen.borrow_mut().load_log = None;
    go(&mut t, &[&start_again(), &[P, B(R_TRY), P, P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&["only close erase"], &AGAIN[..]].concat());
}

/// bko-holt's RUN_DIR is /var/run/bko-holt outside Linux.
#[test]
fn another_loads_log_is_looked_for_where_bko_holt_says() {
    let in_dir = |dir: &str| {
        let api = String::from_utf8(fixture("scenarios/app-rec-start-again/01-version/stdout")).unwrap();
        let here = r#""run_dir":"/run/bko-holt""#;
        assert!(api.contains(here), "{api}");
        let t = t_with("stick-three", "lovelace", LINUX, false, |f| {
            f.version = Some(api.replace(here, &format!(r#""run_dir":"{dir}""#)));
            f.disks = "app-rec-start-again".into();
            f.in_turn = true;
        });
        t.seen.borrow_mut().next_say = vec![fails("close")].into();
        t.seen.borrow_mut().load_log = Some((1, 7, 100));
        t
    };
    for grown in [false, true] {
        let mut t = in_dir("/var/run/bko-holt");
        let mut ui = Shots::new(started(1));
        assert_eq!(t.app.run(&mut ui), Exit::Plain);
        assert_eq!(t.app.log_mark, Some((1, 7, 200)));
        if grown {
            t.seen.borrow_mut().load_log = Some((1, 7, 300));
            asks_now(&mut t, 0, "/var/run");
        } else {
            go(&mut t, &[&[B(R_TRY), P, P, P, P, P, Reply::Quit]]);
            assert_eq!(runs(&t), [&["only close erase"], &AGAIN[..]].concat());
        }
    }
    // One that can't be used: always asked again.
    let mut t = in_dir("run");
    let mut ui = Shots::new(started(1));
    assert_eq!(t.app.run(&mut ui), Exit::Plain);
    assert_eq!((&t.app.run_dir, t.app.log_mark), (&None, None));
    asks_now(&mut t, 0, "no run_dir");
}

#[test]
fn what_our_close_didnt_close_was_closed_by_another() {
    // Its first command failed, and yet nothing is open.
    let mut t = again_t(vec![fails("close")]);
    t.seen.borrow_mut().try_status = Some(closed);
    asks_again(&mut t, &started(1), 1, "not our close");
    // Nor did a stop with no command run.
    let mut t = again_t(vec![run_of(&["close"], &[r#"{"event":"stage","stage":"close","commands":2}"#], 5)]);
    t.seen.borrow_mut().try_status = Some(closed);
    asks_again(&mut t, &started(1), 1, "stopped before a command");
    // One command ended well, and a later one failed: that may be ours (its
    // last ones only set the md superblocks).
    let e = failing("close");
    let well = e[2].replace(r#""status":1"#, r#""status":0"#);
    let mut t = again_t(vec![run_of(&["close"], &[&e[0], &e[1], &well, &e[1], &e[2], &e[3]], 1)]);
    t.seen.borrow_mut().try_status = Some(closed);
    go(&mut t, &[&start_again(), &[P, B(R_TRY), P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&AGAIN[..1], &AGAIN[1..]].concat());
}

/// Assemble failed, and closed what it made: status has partition next.
fn from_partition(d: String) -> String {
    let marks = r#"{"partitioned":["vdb","vdc"],"restore_started":false,"restore_complete":false,"boot":false}"#;
    with(closed(d), &[(&["marks"], marks), (&["next"], r#""partition""#), (&["resume"], r#"{"go_on":false,"why":["x"],"stages":[]}"#)])
}

fn assemble_failed() -> Option<(String, i32)> {
    let e = failing("assemble");
    let part = r#"{"event":"stage_done","stage":"partition","checked":true}"#;
    let all: Vec<&str> = [part].into_iter().chain(e.iter().map(String::as_str)).collect();
    run_of(super::plan::STAGES, &all, 1)
}

#[test]
fn a_copy_isnt_erased_because_partition_is_next() {
    // A table that can't be read any more, say.
    for key in ["restore_started", "restore_complete"] {
        let mut t = again_t(vec![None, None, assemble_failed()]);
        t.seen.borrow_mut().try_status = Some(if key == "restore_started" { |d| with(from_partition(d), &[(&["marks", "restore_started"], "true")]) } else { |d| with(from_partition(d), &[(&["marks", "restore_complete"], "true")]) });
        asks_again(&mut t, &started(3), 1, key);
    }
}

#[test]
fn an_erase_begun_anew_is_due_again() {
    // After assemble failed, the partition stage once more, which can't let
    // go of the disks: status then has no next, and it is tried again.
    let mut t = again_t(vec![None, None, assemble_failed(), fails("partition")]);
    t.seen.borrow_mut().try_status = Some(from_partition);
    let mut ui = Shots::new(script(&[&start_again(), &[P, P, P, B(R_TRY), P, P, P, Reply::Plain]]));
    assert_eq!(t.app.run(&mut ui), Exit::Plain);
    assert_eq!(runs(&t), [&AGAIN[..], &["only partition erase"]].concat());
    t.seen.borrow_mut().try_status = Some(held);
    go(&mut t, &[&[B(R_TRY), P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&AGAIN[..], &["only partition erase"], &AGAIN[1..]].concat());
}

#[test]
fn a_first_restores_partition_stage_on_record_isnt_skipped() {
    // Its `--through close` would skip it, and fail in assemble once more.
    fn fresh(_: String) -> String {
        let d = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../testvm/rescue/scenarios/app-rec-nonext/15-status/stdout")).unwrap();
        let marks = r#"{"partitioned":["vdb","vdc"],"restore_started":false,"restore_complete":false,"boot":false}"#;
        with(d, &[(&["marks"], marks)])
    }
    let mut t = restore_t("app-rec-nonext", false);
    t.seen.borrow_mut().next_say = vec![assemble_failed(), None, None].into();
    t.seen.borrow_mut().try_status = Some(fresh);
    // The scenario has no such run, so each fails before it begins.
    t.seen.borrow_mut().load_says = Some(Ok(PROBLEMS_ALONE.as_bytes().to_vec()));
    go(&mut t, &[&to_restore(b"for md1"), &[P, B(R_TRY), P, P, P, B(R_TRY), P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), ["through close erase", "only partition erase", "only partition erase"]);
}

#[test]
fn a_new_review_starts_afresh_after_shell() {
    let mut t = again_t(vec![fails("close"), fails("close")]);
    to_shell(&mut t, &script(&[&start_again(), &[P]]));
    let new = b"a new one".to_vec();
    let disks = [B(R_TRY), P, B(B_DONE), P, P, Secrets(vec![b"for md1".to_vec()]), P];
    let review = [B(B_START_AGAIN), Secrets(vec![new.clone(), new]), P, serials()];
    go(&mut t, &[&disks, &review, &[P, B(R_TRY), P, P, P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&["only close erase"; 2], &AGAIN[..]].concat());
}

#[test]
fn each_thing_seen_on_a_disk_counts() {
    let content = || plan::Content { dev: "vdb1".into(), kind: Some("ext4".into()), label: Some("a".into()), size_bytes: Some(5), used_bytes: None };
    let disk = || plan::Disk { node: "vdb".into(), contents: vec![content()], ..plan::Disk::default() };
    let status = |ours: &[&str]| plan::Status { open_what: Some(Vec::new()), ours: ours.iter().map(|x| x.to_string()).collect(), ..plan::Status::default() };
    let same = |now: plan::Disk, ours: &[&str], wipe: Wipe| {
        let p = plan::Plan { candidates: vec![now], ..plan::Plan::default() };
        Seen::new(status(&["vdb"]), vec![disk()]).holds_disks(&p, &status(ours), wipe)
    };
    let with = |c: plan::Content| plan::Disk { contents: vec![c], ..disk() };
    for wipe in [Wipe::Due, Wipe::Begun, Wipe::Unsure] {
        assert!(same(disk(), &["vdb"], wipe), "{wipe:?}");
        assert!(!same(plan::Disk { unread: Some("x".into()), ..disk() }, &["vdb"], wipe), "unread");
        assert!(!same(plan::Disk { unread: Some("x".into()), contents: Vec::new(), ..disk() }, &["vdb"], wipe), "unread, and nothing found");
        assert!(!same(plan::Disk { blank: true, ..disk() }, &["vdb"], wipe), "blank");
        assert!(!same(disk(), &[], wipe), "ours");
        assert!(!same(plan::Disk { node: "vdc".into(), ..disk() }, &["vdb"], wipe), "no such disk");
        for c in [
            plan::Content { dev: "vdb2".into(), ..content() },
            plan::Content { kind: Some("xfs".into()), ..content() },
            plan::Content { label: Some("b".into()), ..content() },
            plan::Content { size_bytes: Some(6), ..content() },
            plan::Content { used_bytes: Some(1), ..content() },
        ] {
            assert!(!same(with(c.clone()), &["vdb"], wipe), "{c:?}");
        }
        // Wiped, once the partition stage may have run.
        assert_eq!(same(plan::Disk { contents: Vec::new(), blank: true, ..disk() }, &[], wipe), wipe != Wipe::Due);
    }
    // By status alone.
    let seen = Seen::new(status(&["vdb"]), vec![disk()]);
    assert!(seen.holds(&status(&["vdb"]), Wipe::Due) && !seen.holds(&status(&[]), Wipe::Due), "ours");
}

#[test]
fn an_unsure_run_goes_by_the_marks_and_by_next() {
    let broke = || Some((broken_off(&["partition"], &[PARTITION]), 1));
    // Partition isn't next, though no mark is there.
    let not_next: fn(String) -> String = |d| with(unmarked(d), &[(&["next"], "null")]);
    // It is, and marks are there: not ours, as our stage took them off.
    let marked: fn(String) -> String = from_partition;
    let as_before: fn(String) -> String = |d| with(closed(d), &[(&["next"], r#""partition""#), (&["resume"], r#"{"go_on":false,"why":["x"],"stages":[]}"#)]);
    for (status, about) in [(not_next, "next"), (marked, "marks"), (as_before, "Review's marks again")] {
        let mut t = again_t(vec![None, broke()]);
        t.seen.borrow_mut().try_status = Some(status);
        asks_again(&mut t, &started(2), 1, about);
    }
    // With no word of the stage either, Review's marks may still be there,
    // but no others.
    let of = |started: bool, complete: bool| plan::Status { restore_started: started, restore_complete: complete, open_what: Some(Vec::new()), ..plan::Status::default() };
    let seen = Seen::new(of(true, false), Vec::new());
    assert!(seen.holds(&of(true, false), Wipe::Unsure) && seen.holds(&of(false, false), Wipe::Unsure));
    assert!(!seen.holds(&of(true, true), Wipe::Unsure));
}
