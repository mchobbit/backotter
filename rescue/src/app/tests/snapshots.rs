//! A restore whose system is complete, but not all its btrfs snapshots
//! (bko-holt's `snapshots_failed`, exit 7; docs/design/btrfs-snapshots.md,
//! "When a snapshot fails"; rescue-screens.md, "10a. Done").

use super::super::restore::{B_FOLLOW, B_WARNINGS};
use super::*;

const TITLE: &str = "lovelace is restored, but not all its snapshots";
const WHOLE: &str = "lovelace is restored";
const FAILED: &str = "@snapshots/7/snapshot: failed: the pack 3f0a is damaged";
const SKIPPED: &str = "@snapshots/9/snapshot: skipped, no room";
const STATUS: &str = "Nothing to try again";

/// The restore, one run to close, whose end is 7.
fn restored(more: &[Reply]) -> Vec<Reply> {
    script(&[&to_restore(b"for md1"), &[P], more])
}

#[test]
fn done_names_the_missing_snapshots() {
    // Every stage is through, so this is Done and no Failure; but it doesn't
    // say that all is restored.
    let mut t = restore_t("app-rec-snapshots", false);
    let mut ui = Shots::new(restored(&[B(B_WARNINGS), Reply::Ok, B(B_RESTART)]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let flat = ui.flat(TITLE, 0);
    assert!(flat.contains("The system itself is complete.  2 btrfs snapshots weren't restored completely"), "{flat}");
    assert!(flat.contains("< Try again >") && flat.contains("asks for the backup's password again"), "{flat}");
    let list = ui.flat("What bko-holt warned of", 0);
    assert!(list.contains(FAILED) && list.contains(SKIPPED) && list.contains("There were 4 warnings:"), "{list}");
    // What was left of one, and how to get there.
    assert!(list.contains("could be restored is in .bko-holt-unfinished-271") && list.contains("A name that starts with .bko-holt-unfinished is in the top level"), "{list}");
    assert!(!ui.titles().iter().any(|x| x == WHOLE || x.contains("failed")), "{:?}", ui.titles());
    ui.golden(TITLE, 0, "done-snapshots");
}

#[test]
fn try_again_restores_the_missing_snapshots() {
    // The boot stage's keys_done wiped the password: status, then the
    // password again, and Go on's runs, which have them all this time.
    let mut t = restore_t("app-rec-snapshots", false);
    let again: &[Reply] = &[B(R_TRY), P, Sec(PASSWORD.to_vec()), P, P, Pick(0), P, B(B_DONE), P, P];
    let go_on = &[Secrets(vec![b"for md1".to_vec()]), P, B(B_GO_ON), P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()])];
    let mut ui = Shots::new(script(&[&restored(again), go_on, &[P, P, P, P, P, P, Reply::Quit]]));
    let end = t.app.run(&mut ui);
    let titles = ui.titles();
    assert_eq!(end, Exit::Quit, "{titles:#?}");
    ui.done();
    assert!(titles.ends_with(&[WHOLE.to_string()]), "{titles:#?}");
    let flat = ui.flat(WHOLE, 0);
    assert!(!flat.contains("snapshot") && !flat.contains("Try again"), "{flat}");
    let seen = t.seen.borrow();
    let runs = ["20-restore", "51-open", "52-mount", "53-restore", "54-boot", "56-close"];
    let ran: Vec<&String> = seen.loads.iter().filter(|x| runs.contains(&x.as_str())).collect();
    assert_eq!(ran, runs, "{:?}", seen.loads);
}

#[test]
fn try_again_says_why_it_cant() {
    // Go on refused: the reason, and that the system is complete.
    let mut t = restore_t("app-rec-snapshots", false);
    t.seen.borrow_mut().status = Some(|d| {
        let mut v = crate::json::parse(&d).unwrap();
        *v.get_mut("resume").unwrap() = crate::json::parse(r#"{"go_on":false,"why":["vdb: another disk is there"],"stages":[]}"#).unwrap();
        v.compact()
    });
    let mut ui = Shots::new(restored(&[B(R_TRY), P, Reply::Quit]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let flat = ui.flat(STATUS, 0);
    assert!(flat.contains("vdb: another disk is there") && flat.contains("The system itself is complete"), "{flat}");
    assert_eq!(t.seen.borrow().started.len(), 1);
}

/// The two last events of a run that lacks a snapshot.
fn lacking() -> [String; 2] {
    let failed = r#"{"event":"failed","stage":"restore","n":null,"code":"snapshots_failed","program":null,"argv":null,"status":null,"signal":null,"text":"x","tail":[],"log":null,"missing":[{"path":"@old","state":"not-in-backup","text":"@old: the backup hasn't got it"},{"path":"@snapshots/9/snapshot","state":"incomplete","kept_as":null,"text":"@snapshots/9/snapshot: skipped, no room"}]}"#;
    [failed.to_string(), r#"{"event":"end","exit":7,"stopped":false,"secs":2.0,"snapshots_missing":1}"#.to_string()]
}

#[test]
fn a_followed_restores_missing_snapshots_are_named() {
    // Another bko-rescue's, a run a stage: its copy lacked one, and its last
    // run is followed.  Go on is offered from the first screen.
    let title = "debian13-stack is restored, but not all its snapshots";
    let mut t = restore_t("app-rec-goon", false);
    let d = follow::earlier(&t, 2, &["close"], &follow::left(0));
    let mut lines = follow::events_of(&["restore"], 6300);
    lines.pop();
    lines.extend(lacking());
    fs::write(d.join("events-1"), lines.join("\n") + "\n").unwrap();
    fs::write(d.join("stderr-1"), "").unwrap();
    let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW), P, B(R_TRY)], &to_disks(), &[Reply::Quit]]));
    let end = t.app.run(&mut ui);
    assert_eq!(end, Exit::Quit, "{:#?}", ui.titles());
    let flat = ui.flat(title, 0);
    assert!(flat.contains(SKIPPED) && flat.contains("A btrfs snapshot wasn't restored completely"), "{flat}");
    assert!(!flat.contains("@old") && !flat.contains("subvolid"), "{flat}");
}
