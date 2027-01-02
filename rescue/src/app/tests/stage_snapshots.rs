//! bko-holt's stage `snapshots`, which makes the btrfs snapshots the system
//! starts without (docs/design/live-first.md, 3.8), and `resume.ask_again`.

use super::super::restore::{B_FOLLOW, B_HELP, B_POWER};
use super::*;

const DONE: &str = "lovelace is restored";
const NOT_ALL: &str = "lovelace is restored, but not all its snapshots";
const NOT_ALL_REST: &str = "lovelace is restored, but not all its subvolumes";
const AGAIN: &str = "The backup's password is needed again";
const SHA: &str = "d96eb1cb050075fea9a149802f66715587293889b6fbaa05015e53c0edfd54b1";
const ALL: [&str; 8] = ["partition", "assemble", "format", "mount", "restore", "boot", "snapshots", "close"];

type Says = Box<dyn Fn(String) -> String>;

/// The status document with the stage's row, where only DONE are done, and
/// with this `resume`.
fn says(done: &'static [&'static str], resume: &'static str) -> Says {
    Box::new(move |d| {
        let mut v = crate::json::parse(&d).unwrap();
        let rows: Vec<String> = ALL.iter().map(|n| format!(r#"{{"name":"{n}","state":"{}","why":""}}"#, if done.contains(n) { "done" } else { "not_done" })).collect();
        let next = ALL.iter().find(|n| !done.contains(n)).unwrap();
        for (k, x) in [("stages", format!("[{}]", rows.join(","))), ("resume", resume.to_string()), ("next", format!("\"{next}\"")), ("all_done", "false".into())] {
            *v.get_mut(k).unwrap() = crate::json::parse(&x).unwrap();
        }
        v.compact()
    })
}

const MADE: &[&str] = &["partition", "assemble", "format"];
/// After a restart, with the containers closed.
const OPEN_FIRST: &str = r#"{"go_on":true,"why":[],"stages":["open"],"ask_again":true}"#;
const ONLY_SNAPSHOTS: &str = r#"{"go_on":true,"why":[],"stages":["mount","snapshots","close"],"ask_again":false}"#;
const WITH_THE_COPY: &str = r#"{"go_on":true,"why":[],"stages":["mount","restore","boot","snapshots","close"],"ask_again":false}"#;
const REFUSED: &str = r#"{"go_on":false,"why":["the list of its snapshots can't be read"],"stages":[],"ask_again":false}"#;

/// A run of STAGES, each through: its events and its exit.
fn run(stages: &[&str]) -> Option<(String, i32)> {
    let t = follow::events_of(stages, 7001).join("\n").replacen(r#""dry_run":false"#, &format!(r#""dry_run":false,"plan_sha256":"{SHA}""#), 1);
    Some((t + "\n", 0))
}

/// The same, but its stage LAST fails at once.
fn fails(stages: &[&str], last: &str) -> Option<(String, i32)> {
    fails_at(run(stages).unwrap(), last)
}

fn fails_at((t, _): (String, i32), last: &str) -> Option<(String, i32)> {
    let (t, _) = t.split_once(&format!(r#"{{"event":"stage_done","stage":"{last}""#)).unwrap();
    let failed = format!(r#"{{"event":"failed","stage":"{last}","n":null,"code":"cmd_failed","program":null,"argv":null,"status":null,"signal":null,"text":"it failed","tail":[],"log":null}}"#);
    Some((format!("{t}{failed}\n{{\"event\":\"end\",\"exit\":1,\"stopped\":false,\"secs\":2.0}}\n"), 1))
}

/// bko-holt says that its keys are in place, in the boot stage.
fn keys_done((t, exit): (String, i32)) -> Option<(String, i32)> {
    let at = r#"{"event":"stage","stage":"boot","commands":1}"#;
    assert!(t.contains(at), "{t}");
    Some((t.replace(at, &format!("{at}\n{{\"event\":\"keys_done\",\"stage\":\"boot\"}}")), exit))
}

/// The run for a complete system, `--through close`: what is done is skipped,
/// and the stage `snapshots` wipes the keys too, and says so.
fn only_snapshots() -> Option<(String, i32)> {
    let (mut t, exit) = run(&ALL).unwrap();
    for x in &ALL[..6] {
        let ran = format!("{{\"event\":\"stage\",\"stage\":\"{x}\",\"commands\":1}}\n{{\"event\":\"stage_done\",\"stage\":\"{x}\",\"secs\":1.0,\"checked\":true}}");
        assert!(t.contains(&ran), "{t}");
        t = t.replace(&ran, &format!(r#"{{"event":"skip","stage":"{x}","state":"done"}}"#));
    }
    let at = r#"{"event":"stage_done","stage":"snapshots""#;
    assert!(t.contains(at), "{t}");
    Some((t.replace(at, &format!("{{\"event\":\"keys_done\",\"stage\":\"snapshots\",\"n\":1}}\n{at}")), exit))
}

/// The same run, but one snapshot is left out (exit 7).
fn lacks_one((t, _): (String, i32)) -> Option<(String, i32)> {
    let missing = r#"{"event":"failed","stage":"snapshots","n":null,"code":"snapshots_failed","program":null,"argv":null,"status":null,"signal":null,"text":"x","tail":[],"log":null,"missing":[{"path":"@snapshots/9/snapshot","state":"incomplete","kept_as":null,"text":"@snapshots/9/snapshot: skipped, no room"}]}"#;
    let end = r#"{"event":"end","exit":0"#;
    assert!(t.contains(end), "{t}");
    Some((t.replace(end, &format!("{missing}\n{{\"event\":\"end\",\"snapshots_missing\":1,\"exit\":7")), 7))
}

const SECRETS: &str = " --repo * --password-file * --key-file md1_crypt=*";
const DISKS: &str = " --map vda=* --map vdb=* --only-disk * --only-disk *";

/// SCENARIO with these status documents and runs in turn, and the calls that
/// its recording lacks.
fn t_of(scenario: &str, status: Vec<Says>, runs: Vec<Option<(String, i32)>>) -> T {
    let t = restore_t(scenario, false);
    {
        let mut seen = t.seen.borrow_mut();
        seen.next_status = status.into();
        seen.next_say = runs.into();
        let run = format!("{SECRETS}{DISKS} --snapshot * --expect-plan *");
        for (argv, call) in [
            (format!("load * --json --only status{SECRETS}{DISKS} --snapshot *"), "app-rec-reboot/15-status"),
            (format!("load * --json --only snapshots{run} --commit"), "app-rec-reboot/25-close"),
            (format!("load * --json --through close{run} --commit"), "app-rec-reboot/25-close"),
            (format!("load * --json --through close{run} --removable --no-nvram --commit"), "app-rec-reboot/25-close"),
        ] {
            seen.more.push((argv, call));
        }
    }
    t
}

/// Disks to Resume, Go on, and Review confirmed.
fn go_on() -> Vec<Reply> {
    let serials = Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]);
    script(&[&to_disks(), &[B(B_DONE), P, P, Secrets(vec![b"for md1".to_vec()]), P, B(B_GO_ON), P, serials]])
}

/// The two status documents before Resume, then LATER.
fn resume(done: &'static [&'static str], first: &'static str, later: Vec<Says>) -> Vec<Says> {
    let mut v = vec![says(done, first), says(done, first)];
    v.extend(later);
    v
}

/// The same before a first restore: as recorded.
fn anew(later: Vec<Says>) -> Vec<Says> {
    let mut v: Vec<Says> = vec![Box::new(|d| d), Box::new(|d| d)];
    v.extend(later);
    v
}

fn go(t: &mut T, parts: &[&[Reply]]) -> Shots {
    let mut ui = Shots::new(script(parts));
    let end = t.app.run(&mut ui);
    assert_eq!(end, Exit::Quit, "{:#?} {:#?}", ui.titles(), t.seen.borrow().started);
    ui.done();
    ui
}

/// The loads started: `only STAGE` or `through STAGE`.
fn runs(t: &T) -> Vec<String> {
    let of = |l: &str| {
        let w: Vec<&str> = l.split(' ').collect();
        let i = w.iter().position(|x| matches!(*x, "--only" | "--through")).unwrap();
        format!("{} {}", &w[i][2..], w[i + 1])
    };
    t.seen.borrow().started.iter().map(|(l, _, _)| of(l)).collect()
}

fn restored(ui: &Shots) -> bool {
    ui.titles().iter().any(|x| x.starts_with(DONE))
}

#[test]
fn boot_and_the_other_snapshots_are_one_run() {
    // Boot wipes the secrets, and the snapshots need them: only one process
    // can do both.
    let after = [run(&["open"]), run(&["mount"]), run(&["restore"]), keys_done(run(&["boot", "snapshots", "close"]).unwrap())];
    let all = r#"{"go_on":true,"why":[],"stages":["open","mount","restore","boot","snapshots","close"]}"#;
    let mut t = t_of("app-rec-reboot", resume(MADE, all, vec![]), after.into());
    let ui = go(&mut t, &[&go_on(), &[P, P, P, P, Reply::Quit]]);
    assert!(restored(&ui), "{:#?}", ui.titles());
    assert_eq!(runs(&t), ["only open", "only mount", "only restore", "through close"]);
    let done = ui.text(DONE, 0);
    assert!(done.contains("[x] Restore other subvolumes  [x] Finish"), "{done}");
    ui.golden(DONE, 0, "done-other-snapshots");
}

#[test]
fn a_complete_system_only_gets_its_other_snapshots() {
    // After a restart: open, then bko-holt says what is left.
    let after = [run(&["open"]), run(&["mount"]), only_snapshots()];
    let complete = says(&["partition", "assemble", "format", "restore", "boot"], ONLY_SNAPSHOTS);
    let mut t = t_of("app-rec-reboot", resume(MADE, OPEN_FIRST, vec![complete]), after.into());
    let ui = go(&mut t, &[&go_on(), &[P, P, P, P, P, Reply::Quit]]);
    assert!(restored(&ui), "{:#?}", ui.titles());
    assert_eq!(runs(&t), ["only open", "only mount", "through close"]);
    let r = ui.flat(s::RESUME_TITLE, 0);
    assert!(r.contains("A complete system there stays as it is: only its other snapshots and subvolumes are restored."), "{r}");
    ui.golden(s::RESUME_TITLE, 0, "resume-ask-again");
    // Another bko-rescue that follows `open` isn't told that it is the last.
    let seen = t.seen.borrow();
    let left = |i: usize| crate::json::parse(&seen.run_json[i]).ok().and_then(|v| v.get_u64("steps_left"));
    let lefts: Vec<Option<u64>> = (0..seen.run_json.len()).map(left).collect();
    assert_eq!(lefts, [Some(1), Some(1), Some(0)]);
}

#[test]
fn a_snapshot_that_cant_be_made_still_ends_in_done() {
    // The stage wiped the keys, yet nothing asks for them again after it.
    let after = [run(&["open"]), run(&["mount"]), lacks_one(only_snapshots().unwrap())];
    let complete = says(&["partition", "assemble", "format", "restore", "boot"], ONLY_SNAPSHOTS);
    let mut t = t_of("app-rec-reboot", resume(MADE, OPEN_FIRST, vec![complete]), after.into());
    let ui = go(&mut t, &[&go_on(), &[P, P, P, P, P, Reply::Quit]]);
    assert!(ui.titles().ends_with(&[NOT_ALL.to_string()]), "{:#?}", ui.titles());
    assert_eq!(runs(&t), ["only open", "only mount", "through close"]);
    assert!(t.app.secrets_wiped && ui.flat(NOT_ALL, 0).contains("asks for the backup's password again"));
}

#[test]
fn without_a_restart_resume_says_the_system_stays() {
    let after = [run(&["mount"]), only_snapshots()];
    let mut t = t_of("app-rec-goon", resume(&["partition", "assemble", "format", "restore", "boot"], ONLY_SNAPSHOTS, vec![]), after.into());
    let ui = go(&mut t, &[&go_on(), &[P, P, Reply::Quit]]);
    assert!(restored(&ui), "{:#?}", ui.titles());
    assert_eq!(runs(&t), ["only mount", "through close"]);
    let r = ui.flat(s::RESUME_TITLE, 0);
    assert!(r.contains("the system on these disks stays as it is") && !r.contains("copied"), "{r}");
    ui.golden(s::RESUME_TITLE, 0, "resume-snapshots");
}

#[test]
fn the_copy_runs_where_the_opened_disks_say_so() {
    let after = [run(&["open"]), run(&["mount"]), run(&["restore"]), run(&["boot", "snapshots", "close"])];
    let mut t = t_of("app-rec-reboot", resume(MADE, OPEN_FIRST, vec![says(MADE, WITH_THE_COPY)]), after.into());
    let ui = go(&mut t, &[&go_on(), &[P, P, P, P, P, P, Reply::Quit]]);
    assert!(restored(&ui), "{:#?}", ui.titles());
    assert_eq!(runs(&t), ["only open", "only mount", "only restore", "through close"]);
}

#[test]
fn open_alone_is_never_the_end() {
    // The second answer has no way on: Failure, and nothing more runs.
    // Try again asks once more.
    let erases = r#"{"go_on":true,"why":[],"stages":["format","mount","restore","boot","snapshots","close"]}"#;
    for (second, why) in [(REFUSED, "the list of its snapshots can't be read"), (OPEN_FIRST, s::NO_GO_ON), (erases, s::NO_GO_ON)] {
        let after = [run(&["open"]), run(&["mount"]), only_snapshots()];
        let complete = says(&["partition", "assemble", "format", "restore", "boot"], ONLY_SNAPSHOTS);
        let mut t = t_of("app-rec-reboot", resume(MADE, OPEN_FIRST, vec![says(MADE, second), complete]), after.into());
        let mut ui = Shots::new(script(&[&go_on(), &[P, P, B(R_TRY), P, P, P, P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit, "{second}: {:#?}", ui.titles());
        ui.done();
        let titles = ui.titles();
        let at = titles.iter().position(|x| x.starts_with("Problem: the restore stopped")).unwrap_or_else(|| panic!("{titles:#?}"));
        assert!(!titles[..at].iter().any(|x| x.starts_with(DONE)) && restored(&ui), "{titles:#?}");
        let f = ui.flat(&titles[at], 0);
        assert!(f.contains(&s::no_go_on(why)), "{f}");
        assert_eq!(runs(&t), ["only open", "only mount", "through close"], "{second}");
    }
}

#[test]
fn status_that_fails_after_open_isnt_done() {
    let junk: Says = Box::new(|_| "{}".into());
    let mut t = t_of("app-rec-reboot", resume(MADE, OPEN_FIRST, vec![junk]), vec![run(&["open"])]);
    let ui = go(&mut t, &[&go_on(), &[P, P, Back, Reply::Quit]]);
    assert!(!restored(&ui), "{:#?}", ui.titles());
    assert!(ui.titles().last().unwrap().starts_with("Problem: the restore stopped"), "{:#?}", ui.titles());
    assert_eq!(runs(&t), ["only open"]);
}

#[test]
fn a_followed_open_isnt_done() {
    let mut t = restore_t("app-rec-goon", false);
    follow::earlier(&t, 1, &["open"], r#","steps_left":1,"done":["partition"],"skipped":[]"#);
    let ui = go(&mut t, &[&[P, B(B_FOLLOW), P, Reply::Quit]]);
    assert!(ui.titles().ends_with(&["debian13-stack isn't restored yet".to_string()]), "{:#?}", ui.titles());
}

const STOPPED: &str = "Problem: the restore stopped at \"Restore other subvolumes\"";

#[test]
fn a_failed_boot_and_the_snapshots_are_tried_again_in_one_run() {
    let again = r#"{"go_on":true,"why":[],"stages":["boot","snapshots","close"],"ask_again":false}"#;
    let status = anew(vec![says(&["partition", "assemble", "format", "mount", "restore"], again)]);
    let mut t = t_of("app-rec-fail", status, vec![fails(&ALL, "boot"), run(&["boot", "snapshots", "close"])]);
    let ui = go(&mut t, &[&to_restore(b"for md1"), &[P, B(R_TRY), P, P, P, Reply::Quit]]);
    assert!(restored(&ui), "{:#?}", ui.titles());
    assert_eq!(runs(&t), ["through close", "through close"]);
    assert!(!t.seen.borrow().started[1].0.contains(" --erase "));
}

#[test]
fn after_the_wipe_the_snapshots_ask_for_the_password_again() {
    // The system is complete: Failure, its power-off text and Try again say
    // so.  Back at the password's message keeps Failure.
    let first = keys_done(fails(&ALL, "snapshots").unwrap());
    let left = || says(&["partition", "assemble", "format", "mount", "restore", "boot"], r#"{"go_on":true,"why":[],"stages":["snapshots","close"]}"#);
    let mut t = t_of("app-rec-wiped", anew(vec![left(), left()]), vec![first]);
    let ui = go(&mut t, &[&to_restore(b"for md1"), &[P, B(R_TRY), P, Back, B(R_TRY), P, P, Reply::Quit]]);
    let titles = ui.titles();
    assert!(titles.ends_with(&[AGAIN.to_string(), "The backup password".to_string()]), "{titles:#?}");
    assert_eq!(titles.iter().filter(|x| *x == STOPPED).count(), 2, "{titles:#?}");
    let m = ui.flat(AGAIN, 0);
    assert!(m.contains("The system itself is complete.") && !m.contains("before a restart"), "{m}");
    ui.golden(AGAIN, 0, "password-again");
    ui.golden(STOPPED, 0, "failure-other-snapshots");
    assert!(t.app.restore.is_none() && runs(&t).len() == 1);
}

#[test]
fn nothing_goes_over_a_system_that_may_be_in_use() {
    // No Go on, and `next` is mount: never run from there.
    let first = fails(&ALL, "snapshots");
    let mut t = t_of("app-rec-fail", anew(vec![says(MADE, REFUSED)]), vec![first]);
    let ui = go(&mut t, &[&to_restore(b"for md1"), &[P, B(R_TRY), P, Back, Reply::Quit]]);
    let m = ui.flat("Nothing to try again", 0);
    assert!(m.contains("the list of its snapshots can't be read"), "{m}");
    assert!(ui.titles().ends_with(&[STOPPED.to_string()]), "{:#?}", ui.titles());
    assert_eq!(runs(&t).len(), 1);
}

#[test]
fn without_an_entry_the_snapshots_are_made_too() {
    // With the password still there: one run, with the boot stage.
    let boot = r#"{"event":"failed","stage":"boot""#;
    let (first, exit) = fails(&ALL, "boot").unwrap();
    let mut t = t_of("app-rec-fail", vec![], vec![Some((first.replace(boot, &format!("{boot},\"program\":\"grub-install\"")), exit)), run(&["boot", "snapshots", "close"])]);
    let ui = go(&mut t, &[&to_restore(b"for md1"), &[P, B(B_HELP), B(R_FIX), Reply::Yes, P, P, Reply::Quit]]);
    assert!(restored(&ui), "{:#?}", ui.titles());
    assert_eq!(runs(&t), ["through close", "through close"]);
    assert!(t.seen.borrow().started[1].0.contains(" --removable --no-nvram "));
}

#[test]
fn without_an_entry_after_the_wipe_boot_then_the_password() {
    // Boot alone, which needs none; then the password for the rest, and
    // never Done without it.
    let boot = r#"{"event":"failed","stage":"boot""#;
    let (first, exit) = keys_done(fails(&ALL, "boot").unwrap()).unwrap();
    let left = says(&["partition", "assemble", "format", "mount", "restore", "boot"], r#"{"go_on":true,"why":[],"stages":["snapshots","close"]}"#);
    let mut t = t_of("app-rec-wiped", anew(vec![left]), vec![Some((first.replace(boot, &format!("{boot},\"program\":\"grub-install\"")), exit)), run(&["boot"])]);
    let ui = go(&mut t, &[&to_restore(b"for md1"), &[P, B(B_HELP), B(R_FIX), Reply::Yes, P, P, P, Back, B(B_POWER), Back, Reply::Quit]]);
    assert!(!restored(&ui), "{:#?}", ui.titles());
    assert!(ui.titles().ends_with(&[AGAIN, STOPPED, s::POWER_OFF_TITLE, STOPPED].map(String::from)), "{:#?}", ui.titles());
    // Nothing on the disks says yet that the system is complete.
    for x in [AGAIN, s::POWER_OFF_TITLE] {
        let m = ui.flat(x, 0);
        assert!(m.contains("Go on may copy the backup's files over the system again") && !m.contains("Go on restores them"), "{m}");
    }
    assert_eq!(runs(&t), ["through close", "only boot"]);
}

#[test]
fn a_stop_during_the_snapshots_says_the_system_is_complete() {
    // More than one look at the events, so that Cancel comes in the stage.
    let at = r#"{"event":"stage","stage":"snapshots","commands":1}"#;
    let (first, _) = run(&ALL).unwrap();
    let first = first.replace(at, &format!("{at}{}", "\n{\"event\":\"x\"}".repeat(60)));
    let mut t = t_of("app-rec-fail", vec![], vec![Some((first, 0))]);
    let ui = go(&mut t, &[&to_restore(b"for md1"), &[B(B_CANCEL), B(B_STOP), P, B(B_HELP), Back, B(B_POWER), Reply::Quit]]);
    let flat = |x| ui.flat(x, 0);
    assert!(flat("Stop the restore?").contains("The system itself is complete: only its other snapshots and subvolumes are still being restored."));
    assert!(flat("Problem: the restore was stopped").contains("the snapshot or subvolume being restored was interrupted"));
    assert!(flat(s::POWER_OFF_TITLE).contains("The system on these disks is complete"));
    ui.golden("Stop the restore?", 0, "stop-other-snapshots");
}

#[test]
fn snapshots_missing_are_made_by_try_again() {
    // The stage left one out (exit 7): Done says that Go on can make it after
    // a restart too, and a good second time leaves no warning.
    let left = says(&["partition", "assemble", "format", "restore", "boot"], ONLY_SNAPSHOTS);
    let after = vec![lacks_one(run(&ALL).unwrap()), run(&["mount"]), only_snapshots()];
    let mut t = t_of("app-rec-fail", anew(vec![left]), after);
    t.seen.borrow_mut().more.push((format!("load * --json --only mount{SECRETS}{DISKS} --snapshot * --expect-plan * --commit"), "app-rec-reboot/22-mount"));
    let ui = go(&mut t, &[&to_restore(b"for md1"), &[P, B(R_TRY), P, P, P, P, Reply::Quit]]);
    let d = ui.flat(NOT_ALL, 0);
    assert!(d.contains("Or restart first: Go on, from this stick, restores it later."), "{d}");
    assert!(ui.titles().ends_with(&[NOT_ALL.to_string(), DONE.to_string()]), "{:#?}", ui.titles());
    assert_eq!(runs(&t), ["through close", "only mount", "through close"]);
}

#[test]
fn what_no_mount_showed_is_written_over() {
    // Not all that is missing is a snapshot (`rest`), and what is there may have been used since:
    // Done and Resume say so.
    let rest = |t: String| t.replace(r#""path":"@snapshots/9/snapshot""#, r#""rest":true,"path":"@data""#).replace("@snapshots/9/snapshot: skipped, no room", "@data: failed: no room");
    let left = || {
        let says = says(&["partition", "assemble", "format", "restore", "boot"], ONLY_SNAPSHOTS);
        let with = |d: String| d.replacen('{', r#"{"snapshots_missing":[{"path":"@data","state":"incomplete","at":"/.bko-holt/btrfs/U/@data","rest":true}],"#, 1);
        Box::new(move |d| with(says(d))) as Says
    };
    let (first, exit) = lacks_one(run(&ALL).unwrap()).unwrap();
    let mut t = t_of("app-rec-fail", anew(vec![]), vec![Some((rest(first), exit))]);
    let ui = go(&mut t, &[&to_restore(b"for md1"), &[P, Reply::Quit]]);
    let d = ui.flat(NOT_ALL_REST, 0);
    assert!(d.contains("A btrfs subvolume wasn't restored completely") && d.contains("Until then, store nothing in it: it may be written over."), "{d}");
    ui.golden(NOT_ALL_REST, 0, "done-subvolumes");
    let mut t = t_of("app-rec-goon", vec![left(), left()], vec![run(&["mount"]), only_snapshots()]);
    let ui = go(&mut t, &[&go_on(), &[P, P, Reply::Quit]]);
    let r = ui.flat(s::RESUME_TITLE, 0);
    assert!(r.contains("first save elsewhere what you changed or stored there"), "{r}");
    ui.golden(s::RESUME_TITLE, 0, "resume-subvolumes");
}

#[test]
fn only_done_has_said_that_the_password_is_asked_for() {
    // Try again at Done, and then the stage fails: that Failure is the last
    // screen, though Done named the snapshot that is missing.
    let left = says(&["partition", "assemble", "format", "restore", "boot"], ONLY_SNAPSHOTS);
    let again = says(&["partition", "assemble", "format", "mount", "restore", "boot"], r#"{"go_on":true,"why":[],"stages":["snapshots","close"]}"#);
    let after = vec![lacks_one(run(&ALL).unwrap()), run(&["mount"]), fails_at(only_snapshots().unwrap(), "snapshots")];
    let mut t = t_of("app-rec-wiped", anew(vec![left, again]), after);
    t.seen.borrow_mut().more.push((format!("load * --json --only mount{SECRETS}{DISKS} --snapshot * --expect-plan * --commit"), "app-rec-reboot/22-mount"));
    let ui = go(&mut t, &[&to_restore(b"for md1"), &[P, B(R_TRY), P, P, P, P, B(R_TRY), P, P, Reply::Quit]]);
    assert!(ui.titles().ends_with(&[STOPPED, AGAIN, "The backup password"].map(String::from)), "{:#?}", ui.titles());
    // At Done itself, Try again needn't say it once more.
    let left = says(&["partition", "assemble", "format", "mount", "restore", "boot"], r#"{"go_on":true,"why":[],"stages":["snapshots","close"]}"#);
    let mut t = t_of("app-rec-wiped", anew(vec![left]), vec![lacks_one(keys_done(run(&ALL).unwrap()).unwrap())]);
    let ui = go(&mut t, &[&to_restore(b"for md1"), &[P, B(R_TRY), P, Reply::Quit]]);
    assert!(ui.titles().ends_with(&[NOT_ALL, "The backup password"].map(String::from)), "{:#?}", ui.titles());
}

#[test]
fn a_dry_run_of_open_says_that_more_comes() {
    let mut t = restore_t("app-rec-reboot", true);
    let (open, _) = run(&["open"]).unwrap();
    {
        let mut seen = t.seen.borrow_mut();
        seen.next_status = resume(MADE, OPEN_FIRST, vec![]).into();
        seen.next_say = vec![Some((open.replace(r#""commit":true,"dry_run":false"#, r#""commit":false,"dry_run":true"#), 0))].into();
        seen.more.push((format!("load * --json --only open{SECRETS}{DISKS} --snapshot * --expect-plan *"), "app-rec-reboot/21-open"));
    }
    let ui = go(&mut t, &[&go_on(), &[P, Reply::Quit]]);
    let d = ui.flat("The dry run of lovelace is done", 0);
    assert!(d.contains(s::DRY_ASK_AGAIN), "{d}");
    assert_eq!(runs(&t), ["only open"]);
}
