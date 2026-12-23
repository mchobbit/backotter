//! A restore an earlier bko-rescue started, followed from its run.json
//! (restore.rs, `earlier_run`; rescue-screens.md, "9. Restore").

use super::super::restore::{B_FIRST, B_FOLLOW};
use super::*;

/// bko-holt's events for a run of STAGES, each through, as it writes
/// them: `start` first, `end` last.
fn events_of(stages: &[&str]) -> Vec<String> {
    let names: Vec<String> = stages.iter().map(|x| format!("{x:?}")).collect();
    let mut v = vec![format!(
        r#"{{"event":"start","format":"bko-holt-events","schema":1,"version":"0.2.6","pid":6393,"commit":true,"dry_run":false,"stages":[{}],"log":"/run/bko-holt/log/load.log","layout":{{"hostname":"debian13-stack"}}}}"#,
        names.join(",")
    )];
    for x in stages {
        v.push(format!(r#"{{"event":"stage","stage":"{x}","commands":1}}"#));
        v.push(format!(r#"{{"event":"stage_done","stage":"{x}","secs":1.0,"checked":true}}"#));
    }
    v.push(r#"{"event":"end","exit":0,"stopped":false,"secs":2.0}"#.to_string());
    v
}

/// An earlier bko-rescue's session on T's computer, its N-th load, a run
/// of STAGES, still running: its secrets, its events so far, and run.json
/// with the fields MORE after the ones every bko-rescue wrote.
pub(super) fn earlier(t: &T, n: usize, stages: &[&str], more: &str) -> PathBuf {
    let d = t.base.0.join("s-411-0");
    fs::DirBuilder::new().mode(0o700).create(&d).unwrap();
    let mut lines = events_of(stages);
    let end = lines.pop().unwrap();
    for (f, text) in [(format!("events-{n}"), lines.join("\n") + "\n"), (format!("stderr-{n}"), String::new()), ("password".into(), "correct horse".into()), ("k0".into(), "for md1".into())] {
        fs::write(d.join(f), text).unwrap();
    }
    let at = d.display();
    fs::write(
        t.base.0.join("run.json"),
        format!(r#"{{"format":"bko-rescue-run","session":"{at}","events":"{at}/events-{n}","stderr":"{at}/stderr-{n}","pid":6393,"host":"debian13-stack","install_id":""{more}}}"#),
    )
    .unwrap();
    let mut seen = t.seen.borrow_mut();
    seen.procs.push((6393, Some("90210")));
    seen.to_come = vec![end];
    d
}

/// run.json's fields after a run with N to come, partition and assemble
/// done and format passed over before it.
pub(super) fn left(n: u64) -> String {
    format!(r#","steps_left":{n},"done":["partition","assemble"],"skipped":["format"]"#)
}

/// Follow it to its end, then REPLIES.
pub(super) fn followed(replies: &[Reply]) -> Vec<Reply> {
    script(&[&[P, B(B_FOLLOW), P], replies])
}

#[test]
fn a_followed_step_that_isnt_the_last_never_says_restored() {
    // A restore of several steps, its bko-rescue gone during one: only it
    // knew the rest, so the step's end isn't the restore's (QA 1: Done
    // here, with Restart, after partition alone had wiped the disk).  With
    // an older bko-rescue's run.json, which says nothing of the rest, too.
    for (stage, more, title) in [
        ("partition", r#","steps_left":1,"done":[],"skipped":[]"#.to_string(), "debian13-stack isn't restored yet"),
        ("restore", left(2), "debian13-stack isn't restored yet"),
        ("partition", String::new(), "debian13-stack may not be restored yet"),
        ("restore", String::new(), "debian13-stack may not be restored yet"),
        ("close", String::new(), "debian13-stack may not be restored yet"),
    ] {
        let mut t = restore_t("app-rec-goon", false);
        let dir = earlier(&t, 2, &[stage], &more);
        let mut ui = Shots::new(followed(&[P, B(B_FIRST), P, P, Reply::Quit]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        // Its own screen, twice (Enter alone presses nothing here), then
        // the first screen: the machine, and so on to Resume.
        assert_eq!(ui.titles(), ["A restore is still running", title, title, "Which machine is this?"], "{stage}");
        let s = ui.flat(title, 0);
        assert!(s.contains("< Go on >    < Shell >") && !s.contains("< Restart >") && !s.contains("< Power off >"), "{s}");
        assert!(t.app.restore.is_none() && !t.app.secrets_wiped);
        // Its files wiped, as at any followed run's end, and no log of a
        // restore that isn't over.
        assert!(!dir.exists() && !t.base.0.join("run.json").exists() && !t.base.0.join("restore-logs").exists(), "{stage}");
        if more == left(2) {
            // The steps before it ticked, as run.json gives them.
            let s = ui.text(title, 0);
            assert!(s.contains("[x] Make partitions           [x] Set up") && s.contains("[-] Make filesystems") && s.contains("[x] Copy your files back      [ ] Make it bootable"), "{s}");
            ui.golden(title, 0, "step-done");
        }
    }
}

#[test]
fn a_followed_last_step_or_whole_restore_is_done() {
    // The last step (run.json says none is left), and the ordinary restore,
    // one run through every stage, whose run.json may be an older
    // bko-rescue's: Done, as if this one had started it.
    let all = super::super::plan::STAGES;
    for (stages, more) in [(&["close"][..], left(0)), (&all[..], r#","steps_left":0,"done":[],"skipped":[]"#.to_string()), (&all[..], String::new())] {
        let mut t = restore_t("app-rec-goon", false);
        let dir = earlier(&t, 1, stages, &more);
        let mut ui = Shots::new(followed(&[B(B_RESTART)]));
        assert_eq!(t.app.run(&mut ui), Exit::Done(0));
        ui.done();
        assert_eq!(ui.titles(), ["A restore is still running", "debian13-stack is restored"], "{stages:?}");
        assert!(ui.text("debian13-stack is restored", 0).contains("[x] Make partitions           [x] Set up"), "{stages:?}");
        assert!(!dir.exists() && !t.base.0.join("run.json").exists());
        assert_eq!(t.seen.borrow().offs, ["reboot"]);
    }
}

#[test]
fn start_agains_first_close_followed_doesnt_tick_finish() {
    // Start again's `--only close` only lets go of what is open: Finish
    // isn't ticked by it, followed or not.
    let mut t = restore_t("app-rec-goon", false);
    earlier(&t, 1, &["close"], r#","steps_left":2,"done":[],"skipped":[]"#);
    let mut ui = Shots::new(followed(&[Reply::Quit]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let s = ui.text("debian13-stack isn't restored yet", 0);
    assert!(s.contains("[ ] Finish") && !s.contains("[x]"), "{s}");
}

#[test]
fn a_followed_failure_leads_to_the_first_screen() {
    // It can't be tried again from here (its arguments were the other
    // session's): its text says to start from the first screen, and a
    // button goes there.
    let mut t = restore_t("app-rec-goon", false);
    earlier(&t, 2, &["boot"], &left(1));
    t.seen.borrow_mut().to_come = vec![
        r#"{"event":"failed","stage":"boot","n":1,"code":"cmd_failed","program":"grub-install","argv":["grub-install"],"status":1,"signal":null,"text":"grub-install failed (exit status: 1):\n    no.","tail":["no."]}"#.into(),
        r#"{"event":"end","exit":1,"stopped":false,"secs":2.0}"#.into(),
    ];
    let mut ui = Shots::new(followed(&[B(B_FIRST), P, P, Reply::Quit]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let title = "Problem: the restore stopped at \"Make it bootable\"";
    assert_eq!(ui.titles(), ["A restore is still running", title, "Which machine is this?"]);
    let s = ui.flat(title, 0);
    assert!(s.contains("start again from the first screen.") && s.contains("< First screen >") && !s.contains("Try again"), "{s}");
    // The log's words go short for that line (its box has 17 rows).
    assert!(s.contains("The log is in this computer's memory only:"), "{s}");
}

/// run.json as T's own bko-rescue wrote it.
fn run_json(t: &T) -> crate::json::Value {
    crate::json::parse(&fs::read_to_string(t.base.0.join("run.json")).unwrap()).unwrap()
}

fn names(v: &crate::json::Value, k: &str) -> Vec<String> {
    v.get_arr(k).unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect()
}

#[test]
fn run_json_says_how_many_steps_are_left() {
    // Go on's six runs, quit at the first and at the fourth (the copy):
    // the runs after it, and the stages before it as status and the runs
    // so far left them.
    for (ends, left, done) in [(0, 5, vec!["partition"]), (3, 2, vec!["partition", "assemble", "format", "mount"])] {
        let mut t = restore_t("app-rec-goon", false);
        let mut ui = Shots::new(script(&[
            &to_disks(),
            &[B(B_DONE), P, P, Secrets(vec![b"for md1".to_vec()]), P],
            &[B(B_GO_ON), P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()])],
            &vec![P; ends],
            &[Reply::Quit],
        ]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        let v = run_json(&t);
        assert_eq!(v.get_u64("steps_left"), Some(left), "{}", v.compact());
        assert_eq!((names(&v, "done"), names(&v, "skipped")), (done.iter().map(|x| x.to_string()).collect(), Vec::<String>::new()));
        assert_eq!(v.get_u64("pid"), t.seen.borrow().load_pid, "written again once load said its pid, the same");
    }
    // An ordinary restore is one run: none after it.
    let mut t = restore_t("app-rec-restore", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let v = run_json(&t);
    assert_eq!((v.get_u64("steps_left"), names(&v, "done")), (Some(0), Vec::new()));
}

#[test]
fn plain_mode_says_a_followed_step_isnt_the_restore() {
    let mut t = restore_t("app-rec-goon", false);
    earlier(&t, 2, &["restore"], &left(2));
    let line = FakeLine::new(vec![crate::plain::tests::In::Bytes(b"f\n".to_vec()), crate::plain::tests::In::Pause(60_000), crate::plain::tests::In::Bytes(b"g\n".to_vec())]);
    let mut pl = Plain::new(line, Lines::Utf8);
    let _ = t.app.run(&mut pl);
    let out = pl.into_line().out;
    assert!(out.contains("debian13-stack isn't restored yet") && !out.contains("is restored\n"), "{out}");
    assert!(out.contains("[x] Copy your files back: done in") && out.contains("g) go on") && out.contains("Which machine is this?"), "{out}");
}
