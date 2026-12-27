//! Try again before the erase that Review confirmed has begun, and after
//! (`restore::Wipe`; rescue-screens.md, "10b. Failure").

use super::super::restore::Wipe;
use super::*;

const SHA: &str = "d96eb1cb050075fea9a149802f66715587293889b6fbaa05015e53c0edfd54b1";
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
const PARTITION: &str = r#"{"event":"stage","stage":"partition","commands":25}"#;

/// The restore that failed in boot, with what its next loads do.
fn again_t(next: Vec<Option<(String, i32)>>) -> T {
    let t = restore_t("app-rec-start-again", false);
    t.seen.borrow_mut().next_say = next.into();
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

/// The old restore's tree is closed.
fn closed(d: String) -> String {
    let v = d.replace(r#""open": {"containers": [{"source": "md1", "node": "/dev/mapper/md1_crypt"}], "pools": [], "mounted": ["/mnt/bko-target"]}"#, r#""open": {"containers": [], "pools": [], "mounted": []}"#);
    assert_ne!(v, d);
    v
}

/// The partition stage began and didn't end.
fn partly(d: String) -> String {
    let mut v = crate::json::parse(&closed(d)).unwrap();
    *v.get_mut("next").unwrap() = crate::json::parse(r#""partition""#).unwrap();
    *v.get_mut("resume").unwrap() = crate::json::parse(r#"{"go_on":false,"why":["x"],"stages":[]}"#).unwrap();
    v.compact()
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
    // disks hold the old restore.  Close was through: nothing is open now.
    let refused = [run_of(&["partition"], &[PROBLEMS], 4), run_of(&["partition"], &[PARTITION], 5)];
    for says in refused {
        let mut t = again_t(vec![None, says]);
        t.seen.borrow_mut().try_status = Some(closed);
        let ui = go(&mut t, &[&start_again(), &[P, P, B(R_TRY), P, P, P, P, Reply::Quit]]);
        assert_eq!(runs(&t), [&AGAIN[..2], &AGAIN[1..]].concat());
        assert_eq!(ui.titles().last().map(String::as_str), Some(RESTORED));
    }
}

#[test]
fn try_again_after_the_partition_stage_began_goes_by_status() {
    // It failed part way: status has it next, and each stage runs alone.
    let mut t = again_t(vec![None, fails("partition"), fails("partition")]);
    t.seen.borrow_mut().try_status = Some(partly);
    go(&mut t, &[&start_again(), &[P, P, B(R_TRY), P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&AGAIN[..2], &["only partition erase"]].concat());
    assert_eq!(t.app.restore.as_ref().unwrap().runs.len(), 7);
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
    let ui = go(&mut t, &[&[B(R_TRY), P, Reply::Quit]]);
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
    // The partition run's events broke off, or Shell was opened since: a
    // restore by hand there would be erased.
    let notice = "These disks may have changed since you confirmed them: confirm again.";
    let title = "Where each disk goes";
    for by_hand in [false, true] {
        let mut t = again_t(if by_hand { vec![fails("close")] } else { vec![None, Some((broken_off(&["partition"], &[PARTITION]), 1))] });
        let before: &[Reply] = if by_hand { &[P] } else { &[P, P] };
        if by_hand {
            let mut ui = Shots::new(script(&[&start_again(), before, &[Reply::Shell]]));
            assert_eq!(t.app.run(&mut ui), Exit::Shell);
        }
        let to_failure = if by_hand { vec![] } else { script(&[&start_again(), before]) };
        let ui = go(&mut t, &[&to_failure, &[B(R_TRY), P, P, B(B_DONE), P, P, Secrets(vec![b"for md1".to_vec()]), P, Reply::Quit]]);
        assert_eq!(runs(&t).len(), before.len(), "nothing more started");
        let disks = ui.flat(title, if by_hand { 0 } else { 1 });
        assert!(disks.contains(notice), "{disks}");
        // Go on or Start again, asked anew.
        assert_eq!(ui.titles().last().map(String::as_str), Some("A restore was started here before"));
    }
    // Where status has the partition stage next, that is what was confirmed.
    let mut t = again_t(vec![None, Some((broken_off(&["partition"], &[PARTITION]), 1)), fails("partition")]);
    t.seen.borrow_mut().try_status = Some(partly);
    go(&mut t, &[&start_again(), &[P, P, B(R_TRY), P, P, P, Reply::Quit]]);
    assert_eq!(runs(&t), [&AGAIN[..2], &["only partition erase"]].concat());
}

#[test]
fn a_first_restore_tried_again_before_its_erase_begins_anew() {
    // Onto the source's own disks: their tables and file systems are the
    // layout's, so status had nothing to run next, or mount, which would
    // have copied over the old system.
    let mount: fn(String) -> String = |d| d.replace(r#""next": null"#, r#""next": "mount""#);
    for status in [None, Some(mount)] {
        let mut t = restore_t("app-rec-nonext", false);
        t.seen.borrow_mut().next_say = vec![run_of(super::plan::STAGES, &[PROBLEMS], 4)].into();
        t.seen.borrow_mut().try_status = status;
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
    assert_eq!(of(&part, 1), Wipe::Past);
    assert_eq!(after(&broken_off(&["partition"], &part[..2])), Wipe::Past, "killed in a command");
    assert_eq!(of(&[part[0], done], 0), Wipe::Past);
    assert_eq!(of(&[r#"{"event":"skip","stage":"partition","state":"nothing"}"#], 1), Wipe::Past, "nothing to erase");
    assert_eq!(of(&[mount[0].as_str(), &mount[1]], 1), Wipe::Past, "a later stage's command");
    assert_eq!(after(""), Wipe::Unsure);
    assert_eq!(after(&broken_off(&["partition"], &[PARTITION])), Wipe::Unsure);
    assert_eq!(of(&[], 0), Wipe::Unsure, "an end that says it is through");
    assert_eq!(of(&["not JSON"], 4), Wipe::Unsure);
    assert_eq!(after(&broken_off(&["partition"], &[part[0], part[1], "not JSON"])), Wipe::Past);
}
