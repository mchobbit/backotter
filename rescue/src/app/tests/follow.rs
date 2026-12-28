//! A restore an earlier bko-rescue started, followed from its run.json
//! (restore.rs, `earlier_run`; rescue-screens.md, "9. Restore").

use super::super::restore::{B_FIRST, B_FOLLOW, B_LEAVE, B_LOG, B_LOOK};
use super::*;

/// bko-holt's events for a run of STAGES, each through, as it writes
/// them: `start` first (of process PID), `end` last.
pub(super) fn events_of(stages: &[&str], pid: u32) -> Vec<String> {
    let names: Vec<String> = stages.iter().map(|x| format!("{x:?}")).collect();
    let mut v = vec![format!(
        r#"{{"event":"start","format":"bko-holt-events","schema":1,"version":"0.2.6","pid":{pid},"commit":true,"dry_run":false,"stages":[{}],"log":"/run/bko-holt/log/load.log","layout":{{"hostname":"debian13-stack"}}}}"#,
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
    for (f, text) in [("password", "correct horse"), ("k0", "for md1")] {
        fs::write(d.join(f), text).unwrap();
    }
    run_of(&d, n, 6393, stages, more, &t.seen);
    d
}

/// Session D's N-th load, PID, a run of STAGES, started: its events but
/// the `end` still to come, and run.json.
pub(super) fn run_of(d: &Path, n: usize, pid: u32, stages: &[&str], more: &str, seen: &RefCell<Seen>) {
    let mut lines = events_of(stages, pid);
    let end = lines.pop().unwrap();
    fs::write(d.join(format!("events-{n}")), lines.join("\n") + "\n").unwrap();
    fs::write(d.join(format!("stderr-{n}")), "").unwrap();
    run_json_of(d, n, pid, more);
    let mut seen = seen.borrow_mut();
    seen.procs.push((pid, Some("90210")));
    seen.to_come = vec![end];
}

/// run.json of session D's N-th load, PID, with the fields MORE.
fn run_json_of(d: &Path, n: usize, pid: impl std::fmt::Display, more: &str) {
    let at = d.display();
    fs::write(
        d.with_file_name("run.json"),
        format!(r#"{{"format":"bko-rescue-run","session":"{at}","events":"{at}/events-{n}","stderr":"{at}/stderr-{n}","pid":{pid},"host":"debian13-stack","install_id":""{more}}}"#),
    )
    .unwrap();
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
    for (stages, more) in [(&["close"][..], left(0)), (all, r#","steps_left":0,"done":[],"skipped":[]"#.to_string()), (all, String::new())] {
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
fn run_json_names_a_runs_unit_before_systemd_is_asked_for_it() {
    // Go on's first two runs.  From the moment systemd is asked a run may
    // be there, and may be it alone: its bko-rescue may die before the
    // answer.
    let two = [&to_disks()[..], &[B(B_DONE), P, P, Secrets(vec![b"for md1".to_vec()]), P], &[B(B_GO_ON), P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, Reply::Quit]];
    let read = |b: &str| {
        let v = crate::json::parse(b).unwrap();
        let events = v.get_str("events").unwrap().rsplit('/').next().unwrap().to_string();
        (events, v.get_str("unit").map(str::to_string), v.get_u64("pid"), v.get_u64("steps_left"))
    };
    let unit = |n: usize| Some(format!("bko-rescue-load-411-{n}"));
    let mut t = restore_t("app-rec-goon", false);
    t.seen.borrow_mut().systemd = Some(VecDeque::new());
    let mut ui = Shots::new(script(&two));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let seen = t.seen.borrow();
    let at_start: Vec<_> = seen.run_json.iter().map(|b| read(b)).collect();
    assert_eq!(at_start, [("events-1".into(), unit(1), None, Some(5)), ("events-2".into(), unit(2), None, Some(4))]);
    // And with its pid, once it has said that.
    let now = fs::read_to_string(t.base.0.join("run.json")).unwrap();
    assert_eq!(read(&now), ("events-2".into(), unit(2), seen.load_pid, Some(4)));
    drop(seen);
    // Without systemd too it is named before its start.
    let mut t = restore_t("app-rec-goon", false);
    let mut ui = Shots::new(script(&two));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let seen = t.seen.borrow();
    let at_start: Vec<_> = seen.run_json.iter().map(|b| read(b)).collect();
    assert_eq!(at_start, [("events-1".into(), None, None, Some(5)), ("events-2".into(), None, None, Some(4))]);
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

// ---- Its bko-rescue still open (QA 4) ----

/// run.json's `owner`, the bko-rescue of `earlier`'s session.
pub(super) const OWNER: &str = r#","owner":{"pid":411,"start":"90100"}"#;

/// `earlier`, its bko-rescue still open.
pub(super) fn open(t: &T, n: usize, stages: &[&str], more: &str) -> PathBuf {
    let d = earlier(t, n, stages, &format!("{more}{OWNER}"));
    t.seen.borrow_mut().procs.push((411, Some("90100")));
    d
}

/// Process PID ended.
fn gone(seen: &RefCell<Seen>, pid: u32) {
    seen.borrow_mut().procs.retain(|(p, _)| *p != pid);
}

/// Nothing happens for N looks at run.json, then WHAT.
pub(super) fn after(t: &T, n: usize, what: impl FnOnce(&RefCell<Seen>) + 'static) {
    let mut seen = t.seen.borrow_mut();
    seen.on_look.extend((0..n).map(|_| -> OnLook { Box::new(|_| {}) }));
    seen.on_look.push_back(Box::new(what));
}

/// The session's files as its own bko-rescue needs them for its next run.
fn untouched(d: &Path, what: &str) {
    for (f, text) in [("password", "correct horse"), ("k0", "for md1")] {
        assert_eq!(fs::read_to_string(d.join(f)).ok().as_deref(), Some(text), "{what}: {f}");
    }
    assert!(d.with_file_name("run.json").exists(), "{what}: run.json");
}

#[test]
fn an_open_bko_rescues_files_are_left_alone() {
    // Another bko-rescue follows a restore whose own is still open and has
    // steps to come (QA 4: the first one's password, key files and layout
    // went at the end of the step it followed, right before its next).
    let mut t = restore_t("app-rec-goon", false);
    let d = open(&t, 2, &["partition"], &left(2));
    let mut ui = Shots::new(followed(&[Reply::Quit]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    untouched(&d, "a step followed to its end");
    assert_eq!(ui.titles(), ["A restore is still running"], "no end screen: its next step is waited for");
    assert!(ui.flat("A restore is still running", 0).contains("open in another bko-rescue on this computer (pid 411)."));
    // Started between two of its steps, nothing followed.
    let mut t = restore_t("app-rec-goon", false);
    let d = open(&t, 2, &["partition"], &left(2));
    fs::write(d.join("events-2"), events_of(&["partition"], 6393).join("\n") + "\n").unwrap();
    gone(&t.seen, 6393);
    let mut ui = Shots::new(script(&[&[P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    untouched(&d, "a start between two steps");
    assert_eq!(ui.titles(), ["A restore is still running"]);
    // The last step, a whole restore, a failure: its bko-rescue has still
    // to save the log, or may try again.
    let last = r#","steps_left":0,"done":["partition","assemble","mount","restore","boot"],"skipped":["format"]"#.to_string();
    for (stages, more, fails) in [(&["close"][..], last, false), (super::super::plan::STAGES, left(0), false), (&["boot"][..], left(1), true)] {
        let mut t = restore_t("app-rec-goon", false);
        let d = open(&t, 2, stages, &more);
        if fails {
            t.seen.borrow_mut().to_come = vec![r#"{"event":"end","exit":1,"stopped":false,"secs":2.0}"#.into()];
        }
        let mut ui = Shots::new(followed(&[B(B_LEAVE)]));
        assert_eq!(t.app.run(&mut ui), Exit::Done(0));
        ui.done();
        untouched(&d, &format!("{stages:?} fails: {fails}"));
        // The log is the other one's to save.
        assert!(!t.base.0.join("restore-logs").exists());
        let title = if fails { "Problem: the restore stopped before its first stage" } else { "debian13-stack is restored" };
        let s = ui.flat(&ui.titles()[1], 0);
        assert!(fails || ui.titles()[1] == title, "{:?}", ui.titles());
        assert!(s.contains(if fails { "is still open (pid 411): go on there." } else { "is still open (pid 411): restart from there." }) && s.contains("kill 411"), "{s}");
        for b in ["< Restart >", "< Power off >", "< First screen >", "< Try again >"] {
            assert!(!s.contains(b), "{b}: {s}");
        }
        assert!(s.contains("< Leave bko-rescue >") && s.contains("< Shell >"), "{s}");
        if stages == ["close"] {
            ui.golden(title, 0, "done-elsewhere");
        }
    }
}

#[test]
fn secrets_at_keys_done_are_an_open_bko_rescues_to_wipe() {
    // A followed boot stage's keys_done: while its bko-rescue is open the
    // secrets are that one's to wipe.  Once it is gone they go here, at
    // the next look, not only at the run's end.
    let mut t = restore_t("app-rec-goon", false);
    let d = open(&t, 2, &["boot"], &left(1));
    let mut lines = events_of(&["boot"], 6393);
    let (end, done) = (lines.pop().unwrap(), lines.pop().unwrap());
    fs::write(d.join("events-2"), lines.join("\n") + "\n").unwrap();
    // `!gone 1`, no process: where a look ends.
    t.seen.borrow_mut().to_come = vec![r#"{"event":"keys_done","stage":"boot","n":2}"#.into(), "!gone 1".into(), "!gone 411".into(), "!gone 1".into(), done, end];
    // Each look at the progress screen is one read: the log opened after
    // the first and the second.
    let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW), B(B_LOG), Reply::Shell]]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
    untouched(&d, "keys_done, its bko-rescue open");
    let mut ui = Shots::new(script(&[&[B(B_LOG), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(!d.join("password").exists() && !d.join("k0").exists(), "gone with its bko-rescue");
    assert!(d.join("events-2").exists() && d.with_file_name("run.json").exists(), "the run goes on");
}

#[test]
fn its_next_runs_are_followed_too() {
    // The copy, then boot and close, each a run its own bko-rescue starts:
    // all shown here with nothing pressed, and Done after the last.
    let mut t = restore_t("app-rec-goon", false);
    let d = open(&t, 4, &["restore"], &left(2));
    let (d5, d6) = (d.clone(), d.clone());
    let more = |n: u64, done: &str| format!(r#","steps_left":{n},"done":[{done}],"skipped":["format"]{OWNER}"#);
    let (boot, close) = (more(1, r#""partition","assemble","mount","restore""#), more(0, r#""partition","assemble","mount","restore","boot""#));
    // Looks: the start's and Follow it's, two after the copy, one after
    // boot.
    after(&t, 3, move |seen| run_of(&d5, 5, 6401, &["boot"], &boot, seen));
    after(&t, 0, |_| {});
    // Try again there names its files from 1 again: the pid tells its run
    // from the one before.
    after(&t, 0, move |seen| run_of(&d6, 5, 6402, &["close"], &close, seen));
    let mut ui = Shots::new(followed(&[P, P, Reply::Quit]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["A restore is still running", "debian13-stack is restored"]);
    let s = ui.text("debian13-stack is restored", 0);
    assert!(s.contains("[-] Make filesystems") && s.matches("[x]").count() == 6, "{s}");
    untouched(&d, "followed to the end");
}

#[test]
fn a_bko_rescue_gone_while_its_next_run_is_waited_for() {
    // Its next step doesn't come for a while (it asks something there),
    // then it is gone: its files go now, and the rest is the user's.
    let mut t = restore_t("app-rec-goon", false);
    let d = open(&t, 2, &["restore"], &left(2));
    after(&t, 10, |seen| gone(seen, 411));
    let mut ui = Shots::new(followed(&[P, Reply::Quit]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let title = "debian13-stack isn't restored yet";
    assert_eq!(ui.titles(), ["A restore is still running", title]);
    assert!(ui.flat(title, 0).contains("The bko-rescue that ran it is gone") && ui.flat(title, 0).contains("< Go on >"));
    assert!(!d.exists() && !t.base.0.join("run.json").exists());
    // It started one more before it went: that one is followed first.
    let mut t = restore_t("app-rec-goon", false);
    let d = open(&t, 2, &["restore"], &left(2));
    let at = d.clone();
    after(&t, 10, move |seen| {
        run_of(&at, 3, 6401, &["boot"], &format!(r#","steps_left":1,"done":["restore"],"skipped":[]{OWNER}"#), seen);
        gone(seen, 411);
    });
    let mut ui = Shots::new(followed(&[P, Reply::Quit]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(d.join("password").exists() && t.app.restore.as_ref().unwrap().run.is_some(), "{:?}", ui.titles());
}

#[test]
fn a_restore_ended_there_says_so_and_a_killed_one_is_taken_over() {
    // Its next step couldn't be started (run.json is gone, it is open):
    // the screen says where to go on, and how to end it.
    let mut t = restore_t("app-rec-goon", false);
    let d = open(&t, 2, &["restore"], &left(2));
    let at = d.with_file_name("run.json");
    after(&t, 4, move |_| fs::remove_file(at).unwrap());
    let mut ui = Shots::new(followed(&[B(B_FIRST), Reply::Shell]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
    ui.done();
    let title = "debian13-stack isn't restored yet";
    let s = ui.flat(title, 0);
    assert!(s.contains("The next one didn't start.") && s.contains("(pid 411): go on there.") && s.contains("kill 411") && !s.contains("< Go on >"), "{s}");
    assert!(d.join("password").exists());
    // `kill 411` in the shell: from here on it is ours to clean up and go
    // on with.
    gone(&t.seen, 411);
    let mut ui = Shots::new(script(&[&[B(B_FIRST), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [title, "Which machine is this?"]);
    assert!(!d.exists());
}

#[test]
fn a_run_begun_since_keeps_its_files() {
    // The end screen of a failed step; the restore was tried again there,
    // and that bko-rescue is gone: its run goes on with the session's
    // files, so the first screen finds it instead of wiping them.  Its
    // events may have the old names, and run.json no pid yet.
    for (n, no_pid) in [(3, false), (2, false), (2, true)] {
        let mut t = restore_t("app-rec-goon", false);
        let d = open(&t, 2, &["boot"], &left(1));
        t.seen.borrow_mut().to_come = vec![r#"{"event":"end","exit":1,"stopped":false,"secs":2.0}"#.into()];
        let mut ui = Shots::new(followed(&[Reply::Shell]));
        assert_eq!(t.app.run(&mut ui), Exit::Shell);
        run_of(&d, n, 6401, &["boot"], &format!("{}{OWNER}", left(1)), &t.seen);
        if no_pid {
            let at = d.with_file_name("run.json");
            let v = fs::read_to_string(&at).unwrap();
            assert!(v.contains(r#""pid":6401"#), "{v}");
            fs::write(&at, v.replace(r#""pid":6401"#, r#""pid":null"#)).unwrap();
        }
        gone(&t.seen, 411);
        let mut ui = Shots::new(script(&[&[P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        assert_eq!(ui.titles(), ["A restore is still running"], "events-{n}, no pid: {no_pid}");
        assert!(ui.flat("A restore is still running", 0).contains("(bko-holt, pid 6401)"));
        untouched(&d, "a run going on");
    }
    // A start that finds the run through and its bko-rescue gone: that one
    // started one more in the same moment.
    let mut t = restore_t("app-rec-goon", false);
    let d = earlier(&t, 2, &["restore"], &format!("{}{OWNER}", left(1)));
    gone(&t.seen, 6393);
    let at = d.clone();
    after(&t, 1, move |seen| run_of(&at, 3, 6401, &["boot"], &format!("{}{OWNER}", left(0)), seen));
    let mut ui = Shots::new(script(&[&[P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["A restore is still running"]);
    untouched(&d, "a run begun at the start");
}

#[test]
fn its_pid_and_start_time_tell_whether_a_bko_rescue_is_open() {
    let me = std::process::id();
    let of = |pid: u32, start: &str| format!(r#"{},"owner":{{"pid":{pid},"start":{start}}}"#, left(2));
    for (more, procs, open) in [
        // Its own process; and with no start time to compare, any of its
        // pid: what an open one uses is never deleted on a doubt.
        (of(411, r#""90100""#), vec![(411, Some("90100"))], true),
        (of(411, r#""90100""#), vec![(411, None)], true),
        (of(411, "null"), vec![(411, Some("90100"))], true),
        // The pid used again by another program.
        (of(411, r#""90100""#), vec![(411, Some("777"))], false),
        (of(411, r#""90100""#), vec![], false),
        // Ours now.
        (of(me, r#""90100""#), vec![(me, Some("90100"))], false),
        // An older bko-rescue's run.json: the pid in its session's name.
        (String::new(), vec![(411, Some("90100"))], true),
        (String::new(), vec![(410, Some("90100"))], false),
    ] {
        let mut t = restore_t("app-rec-goon", false);
        let d = earlier(&t, 2, &["restore"], &more);
        t.seen.borrow_mut().procs.extend(procs.clone());
        let mut ui = Shots::new(followed(&[Reply::Quit]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        assert_eq!(d.join("password").exists(), open, "{more} {procs:?}");
    }
    // Ours, as we write it for the next one.
    for start in [Some("4242"), None] {
        let mut t = restore_t("app-rec-restore", false);
        t.seen.borrow_mut().procs.push((me, start));
        let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let v = run_json(&t);
        assert_eq!((v.at(&["owner", "pid"]).and_then(|p| p.as_u64()), v.str_at(&["owner", "start"])), (Some(u64::from(me)), start), "{}", v.compact());
    }
}

// ---- A run that hasn't said its pid (QA 36+4) ----

const UNIT: &str = "bko-rescue-load-411-7";

/// What `systemctl show` says of a unit.
pub(super) fn unit(load: &str, active: &str, job: &str) -> String {
    format!("Job={job}\nLoadState={load}\nActiveState={active}\n")
}

/// Session D's N-th load as its start leaves it until it says something:
/// its files empty, and run.json with its unit, no pid and the fields MORE.
fn asked_for(d: &Path, n: usize, more: &str, seen: &RefCell<Seen>) {
    for f in ["events", "stderr"] {
        fs::write(d.join(format!("{f}-{n}")), "").unwrap();
    }
    run_json_of(d, n, "null", &format!(r#","unit":"{UNIT}"{more}"#));
    seen.borrow_mut().to_come.clear();
}

/// What becomes of session D's load while the app looks on.
type Then = Box<dyn FnOnce(PathBuf, &RefCell<Seen>)>;

/// An earlier bko-rescue's session, itself gone, whose whole restore was
/// `asked_for`: systemd SAYS of it, a question each, and it still writes
/// all its events.
fn unsaid(t: &T, says: &[String]) -> PathBuf {
    let d = earlier(t, 1, &["close"], "");
    asked_for(&d, 1, r#","steps_left":0,"done":[],"skipped":[]"#, &t.seen);
    let mut seen = t.seen.borrow_mut();
    seen.procs.clear();
    seen.to_come = events_of(super::super::plan::STAGES, 6401);
    seen.systemd = Some(says.iter().cloned().collect());
    d
}

#[test]
fn a_run_without_a_pid_is_followed_when_its_unit_runs() {
    // Its bko-rescue left (it couldn't tell either), or died, before the
    // load said `start`: with no pid known it was taken for dead, and its
    // files were wiped, while systemd ran it.
    for state in ["active", "activating", "deactivating"] {
        let mut t = restore_t("app-rec-goon", false);
        let d = unsaid(&t, &[unit("loaded", state, ""), unit("loaded", state, "")]);
        let mut ui = Shots::new(script(&[&[P, P, Reply::Shell]]));
        assert_eq!(t.app.run(&mut ui), Exit::Shell, "{state}");
        untouched(&d, state);
        let s = ui.flat("A restore is still running", 0);
        assert!(s.contains("A restore of debian13-stack, started by an earlier bko-rescue, is still running here (bko-holt)."), "{s}");
        let mut ui = Shots::new(script(&[&[P, P, B(B_FOLLOW), P, B(B_RESTART)]]));
        assert_eq!(t.app.run(&mut ui), Exit::Done(0), "{state}");
        ui.done();
        assert_eq!(ui.titles(), ["A restore is still running", "debian13-stack is restored"], "{state}");
        assert!(!d.exists() && !t.base.0.join("run.json").exists(), "{state}: over");
        assert_eq!(ran(&t).iter().filter(|x| **x == format!("/fake/bin/systemctl show --property=LoadState,ActiveState,Job {UNIT}")).count(), 2);
        // Should it end without a word, its unit says so.
        assert_eq!(t.seen.borrow().attached, [Some(UNIT.to_string())]);
    }
    // A long run: its `start` is out of the tail's reach, and run.json
    // has the pid only once something took the progress screen away.
    let mut t = restore_t("app-rec-goon", false);
    let d = unsaid(&t, &[unit("loaded", "active", "")]);
    let line = format!("{{\"event\":\"warning\",\"text\":\"{}\"}}\n", "x".repeat(64 * 1024));
    fs::write(d.join("events-1"), format!("{}\n{}", events_of(&["restore"], 6393)[0], line.repeat(65))).unwrap();
    let mut ui = Shots::new(script(&[&[P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    untouched(&d, "a long run");
    assert_eq!(ui.titles(), ["A restore is still running"]);
}

#[test]
fn a_run_without_a_pid_whose_unit_is_gone_is_over() {
    // It never ran, or is through: its files go, as any ended run's.
    let over = |t: &mut T, d: &Path, replies: &[Reply], what: &str| {
        let mut ui = Shots::new(script(&[replies]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit, "{what}");
        ui.done();
        assert_eq!(ui.titles(), ["Which machine is this?"], "{what}");
        assert!(!d.exists() && !t.base.0.join("run.json").exists(), "{what}");
    };
    for (load, state) in [("not-found", "inactive"), ("loaded", "failed"), ("loaded", "inactive")] {
        let mut t = restore_t("app-rec-goon", false);
        let d = unsaid(&t, &[unit(load, state, "")]);
        over(&mut t, &d, &[P, P, P, Reply::Quit], &format!("{load} {state}"));
    }
    // Its events say that it is through, with no pid in reach: no question.
    let mut t = restore_t("app-rec-goon", false);
    let d = unsaid(&t, &[]);
    fs::write(d.join("events-1"), events_of(&["close"], 6393).pop().unwrap() + "\n").unwrap();
    over(&mut t, &d, &[P, P, Reply::Quit], "its end came");
    // An older bko-rescue's run.json, and one with a unit that isn't ours:
    // there is nothing to ask, so it may run, and its files stay.
    let title = "A restore may still be running";
    for named in ["", r#","unit":null"#, r#","unit":"ssh.service""#, r#","unit":"--host=nas.local""#, r#","unit":"bko-rescue-load-""#] {
        let mut t = restore_t("app-rec-goon", false);
        let d = unsaid(&t, &[]);
        run_json_of(&d, 1, "null", named);
        let mut ui = Shots::new(script(&[&[P, B(B_LOOK), P, B(B_ANYWAY), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit, "{named}");
        ui.done();
        assert_eq!(ui.titles(), [title, title, "Which machine is this?"], "{named}");
        untouched(&d, named);
    }
}

#[test]
fn a_restore_systemd_says_nothing_of_is_left_alone() {
    let title = "Problem: the restore may be running";
    // No answer; one that says nothing; a start that waits for its turn.
    for said in [String::new(), "Access denied\n".to_string(), unit("loaded", "inactive", "1207")] {
        let mut t = restore_t("app-rec-goon", false);
        let d = unsaid(&t, &[said.clone(), said.clone(), said.clone(), said.clone(), unit("loaded", "active", "")]);
        // Nothing here leads to another restore: only to another look.
        let mut ui = Shots::new(script(&[&[P, P, Back, B(B_LOOK), P, P, P, P, P, Reply::Shell]]));
        assert_eq!(t.app.run(&mut ui), Exit::Shell, "{said:?}");
        ui.done();
        assert_eq!(ui.titles(), [title; 4], "{said:?}");
        untouched(&d, &said);
        let s = ui.flat(title, 0);
        assert!(s.contains("< Look again >") && s.contains("< Shell >") && s.contains("< Leave bko-rescue >"), "{s}");
        assert!(s.contains("Don't turn the computer off.") && s.contains(&format!("systemctl status {UNIT}")), "{s}");
        if said.is_empty() {
            ui.golden(title, 0, "may-run-yet");
        }
        // Left, and the next bko-rescue started: the same, until it is
        // known to run.
        let mut ui = Shots::new(script(&[&[P, P, B(B_LEAVE)]]));
        assert_eq!(t.app.run(&mut ui), Exit::Done(1), "{said:?}");
        untouched(&d, &said);
        let mut ui = Shots::new(script(&[&[P, P, B(B_FOLLOW), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit, "{said:?}");
        assert_eq!(ui.titles(), ["A restore is still running", "debian13-stack is restored"], "{said:?}");
    }
    // No systemctl to ask with.
    let mut t = restore_t("app-rec-goon", false);
    let d = unsaid(&t, &[]);
    t.seen.borrow_mut().systemd = None;
    let mut ui = Shots::new(script(&[&[P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), [title]);
    untouched(&d, "no systemctl");
}

#[test]
fn a_restore_that_cant_be_followed_is_said_to_go_on() {
    // Its events are gone, and it runs: Follow it went on to the first
    // screens without a word, as if nothing were running.
    let (asked, title) = ("A restore is still running", "Problem: the restore can't be shown");
    for open in [false, true] {
        let mut t = restore_t("app-rec-goon", false);
        let d = earlier(&t, 1, &["restore"], if open { OWNER } else { "" });
        fs::remove_file(d.join("events-1")).unwrap();
        if open {
            t.seen.borrow_mut().procs.push((411, Some("90100")));
        }
        // Nothing here leads to another restore: only to another look.
        let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW), Back, B(B_LOOK), P, B(B_FOLLOW), B(B_LOOK), P, B(B_FOLLOW), B(B_LEAVE)]]));
        assert_eq!(t.app.run(&mut ui), Exit::Done(1), "{open}");
        ui.done();
        assert_eq!(ui.titles(), [asked, title, title, asked, title, asked, title], "{open}");
        untouched(&d, title);
        let s = ui.flat(title, 0);
        assert!(s.contains("The restore of debian13-stack goes on by itself, but it can't be shown here (") && s.contains("No such file or directory"), "{s}");
        assert!(s.contains("don't start another restore until this one has ended"), "{s}");
        assert!(s.contains("< Look again >") && s.contains("< Shell >") && s.contains("< Leave bko-rescue >"), "{s}");
        if !open {
            ui.golden(title, 0, "cant-follow");
        }
        // Over: the first screen, and its files wiped as any ended run's.
        t.seen.borrow_mut().procs.clear();
        let mut ui = Shots::new(script(&[&[P, P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit, "{open}");
        assert_eq!(ui.titles(), ["Which machine is this?"], "{open}");
        assert!(!d.exists(), "{open}");
    }
}

#[test]
fn a_restore_open_elsewhere_that_cant_be_shown_is_not_said_to_go_on() {
    // No bko-holt runs, and its bko-rescue is on its last screen or between
    // two steps: nothing goes on by itself, so what to do is said.
    let (asked, title) = ("A restore is still running", "Problem: the restore can't be shown");
    let mut t = restore_t("app-rec-goon", false);
    let d = earlier(&t, 1, &["restore"], OWNER);
    fs::remove_file(d.join("events-1")).unwrap();
    t.seen.borrow_mut().procs = vec![(411, Some("90100"))];
    let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW), B(B_LOOK), P, B(B_FOLLOW), B(B_LEAVE)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(1));
    ui.done();
    assert_eq!(ui.titles(), [asked, title, asked, title]);
    untouched(&d, title);
    let s = ui.flat(title, 0);
    assert!(s.contains("is open in another bko-rescue on this computer (pid 411), but it can't be shown here (") && s.contains("or close that bko-rescue"), "{s}");
    assert!(!s.contains("goes on by itself") && !s.contains("turn the computer off"), "{s}");
    // Closed there: the first screen, so a restore can be started.
    t.seen.borrow_mut().procs.clear();
    let mut ui = Shots::new(script(&[&[P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), ["Which machine is this?"]);
    assert!(!d.exists());
}

#[test]
fn a_run_being_started_is_waited_for_while_its_bko_rescue_is_open() {
    // run.json names the next run before systemd is asked for it, so it
    // may not be there yet, or never.  Looks: the start's and Follow it's,
    // one after the copy, and then this happens, one look apart.
    let last = format!(r#","steps_left":0,"done":["partition","assemble","mount","restore"],"skipped":["format"]{OWNER}"#);
    let follow = |then: Then, replies: &[Reply]| {
        let mut t = restore_t("app-rec-goon", false);
        let d = open(&t, 4, &["restore"], &left(1));
        let (at, more, there) = (d.clone(), last.clone(), d.clone());
        after(&t, 3, move |seen| asked_for(&at, 5, &more, seen));
        after(&t, 1, move |seen| then(there, seen));
        let mut ui = Shots::new(followed(replies));
        let end = t.app.run(&mut ui);
        ui.done();
        assert!(d.join("password").exists() && d.join("k0").exists());
        (end, ui, t)
    };
    // It says `start`: followed on, with nothing pressed.
    let more = last.clone();
    let (end, ui, _t) = follow(Box::new(move |d, seen| run_of(&d, 5, 6401, &["close"], &more, seen)), &[P, B(B_LEAVE)]);
    assert_eq!((end, ui.titles()), (Exit::Done(0), vec!["A restore is still running".to_string(), "debian13-stack is restored".to_string()]));
    // It couldn't be started.
    let (end, ui, _t) = follow(Box::new(|d, _| fs::remove_file(d.with_file_name("run.json")).unwrap()), &[Reply::Quit]);
    let title = "debian13-stack isn't restored yet";
    assert_eq!((end, ui.titles()), (Exit::Quit, vec!["A restore is still running".to_string(), title.to_string()]));
    assert!(ui.flat(title, 0).contains("The next one didn't start.") && ui.flat(title, 0).contains("(pid 411): go on there."));
    // Its bko-rescue is gone: systemd says whether it runs, as at a start.
    let dies = |_: PathBuf, seen: &RefCell<Seen>| {
        gone(seen, 411);
        seen.borrow_mut().systemd = Some([unit("loaded", "active", "")].into());
    };
    let (end, ui, t) = follow(Box::new(dies), &[P, P, Reply::Quit]);
    assert_eq!((end, ui.titles()), (Exit::Quit, vec!["A restore is still running".to_string(); 2]));
    assert!(ui.flat("A restore is still running", 1).contains("(bko-holt)") && t.base.0.join("run.json").exists());
}

#[test]
fn a_bko_rescue_begun_while_a_run_is_being_started_waits_for_it() {
    let begun = |to_come: u64, looks: usize, then: Then, replies: &[Reply]| {
        let mut t = restore_t("app-rec-goon", false);
        let d = open(&t, 3, &["mount"], "");
        asked_for(&d, 4, &format!("{}{OWNER}", left(to_come)), &t.seen);
        let there = d.clone();
        after(&t, looks, move |seen| then(there, seen));
        let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW)], replies]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        assert!(d.join("password").exists() && d.join("k0").exists());
        ui
    };
    // It says `start` (run.json has no pid yet), and is followed; the step
    // after it is waited for.
    let says = |d: PathBuf, seen: &RefCell<Seen>| {
        let at = d.with_file_name("run.json");
        let was = fs::read(&at).unwrap();
        run_of(&d, 4, 6401, &["restore"], "", seen);
        fs::write(at, was).unwrap();
    };
    let progress = |ui: &Shots| ui.inner.asked.iter().filter(|(k, _)| *k == "progress").count();
    let ui = begun(1, 4, Box::new(says), &[P, Reply::Quit]);
    assert_eq!(ui.titles(), ["A restore is still running"]);
    assert_eq!(progress(&ui), 3, "{:?}", ui.inner.asked);
    // The restore's last: Done comes at its end, not before it began.
    let ui = begun(0, 4, Box::new(says), &[P, Reply::Quit]);
    assert_eq!(ui.titles(), ["A restore is still running", "debian13-stack is restored"]);
    assert_eq!(progress(&ui), 2, "{:?}", ui.inner.asked);
    // It doesn't come: that bko-rescue is where to look.
    let ui = begun(1, 20, Box::new(|_, _| {}), &[Reply::Quit]);
    assert_eq!(ui.titles(), ["A restore is still running"]);
    // It couldn't be started.
    let ui = begun(1, 4, Box::new(|d, _| fs::remove_file(d.with_file_name("run.json")).unwrap()), &[Reply::Quit]);
    let title = "this machine isn't restored yet";
    assert_eq!(ui.titles(), ["A restore is still running", title]);
    assert!(ui.flat(title, 0).contains("The next one didn't start."));
}

#[test]
fn a_run_tried_again_that_said_no_pid_keeps_its_files() {
    // A failed step's end screen; tried again there, that bko-rescue died
    // as it started the run: its events have the old name, no pid says
    // that it is another run, and only its unit does.
    let mut t = restore_t("app-rec-goon", false);
    let d = open(&t, 2, &["boot"], &format!(r#","unit":"bko-rescue-load-411-3"{}"#, left(1)));
    t.seen.borrow_mut().to_come = vec![r#"{"event":"end","exit":1,"stopped":false,"secs":2.0}"#.into()];
    let mut ui = Shots::new(followed(&[Reply::Shell]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
    asked_for(&d, 2, &format!("{}{OWNER}", left(1)), &t.seen);
    gone(&t.seen, 411);
    t.seen.borrow_mut().systemd = Some([unit("loaded", "active", "")].into());
    let mut ui = Shots::new(script(&[&[P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["A restore is still running"]);
    untouched(&d, "tried again");
}

#[test]
fn plain_mode_follows_an_open_bko_rescues_runs() {
    use crate::plain::tests::In;
    let mut t = restore_t("app-rec-goon", false);
    let d = open(&t, 4, &["restore"], &left(1));
    let at = d.clone();
    after(&t, 21, move |seen| run_of(&at, 5, 6401, &["close"], &format!(r#","steps_left":0,"done":["partition","restore"],"skipped":[]{OWNER}"#), seen));
    let line = FakeLine::new(vec![In::Bytes(b"f\n".to_vec()), In::Pause(120_000), In::Bytes(b"l\n".to_vec())]);
    let mut pl = Plain::new(line, Lines::Utf8);
    assert_eq!(t.app.run(&mut pl), Exit::Done(0));
    let out = pl.into_line().out;
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for w in [
        "Now: waiting for the next step. The bko-rescue that runs this restore starts it, and may be waiting for you there (pid 411).",
        "Type l and Enter to leave bko-rescue, or s and Enter to shell.",
        "debian13-stack is restored",
        "is still open (pid 411): restart from there. If you can't get to it, end it from the shell here: kill 411",
        "l) leave bko-rescue s) shell",
    ] {
        assert!(words.contains(w), "{w}\n{out}");
    }
    untouched(&d, "plain mode");
}

#[test]
fn leaving_while_its_next_run_is_waited_for() {
    let mut t = restore_t("app-rec-goon", false);
    let d = open(&t, 4, &["restore"], &left(2));
    let mut ui = Shots::new(followed(&[B(B_LEAVE)]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    assert_eq!(ui.inner.asked.iter().filter(|(k, x)| *k == "progress" && x == "Restoring debian13-stack").count(), 1, "{:?}", ui.inner.asked);
    untouched(&d, "left while it was waited for");
}
