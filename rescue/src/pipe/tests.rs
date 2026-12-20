//! The pipe against a fake GUI (wire::fake): each dialog's answers, the
//! refusals, ids, faults, the handshake, progress on a fake clock, the
//! secrets, the golden of every message (`tests/pipe-samples.jsonl`,
//! which bko-rescue-gui's tests read too), and a fuzz-style run.

use std::collections::VecDeque;

use super::wire::fake::{Fake, In};
use super::wire::IN_MAX;
use super::*;
use crate::bip39;
use crate::json::Value;
use crate::testkit::{fuzz_cases, golden, Rng};
use crate::ui::{Chrome, Cycle, CycleRow, Input, Menu, Message, Passphrase, Password, Progress, Question, Radio, Review, SerialRow, TextView, Words};

const HELLO: &str = r#"{"bko_rescue_ui":1,"type":"hello","program":"bko-rescue-gui","version":"0.1.0"}"#;
const CANARY: &str = "hunter2";
const WORDS: [&str; 12] = ["legal", "winner", "thank", "year", "wave", "sausage", "worth", "useful", "legal", "winner", "thank", "yellow"];

fn o(s: &str) -> Clean {
    Clean::ours(s)
}

fn c(title: &str) -> Chrome {
    Chrome::ours("Test", title)
}

/// A GUI that answers each dialog, shell, refusal and error with the next
/// of `answers` ("ID" its id; lines split on newlines), then hangs up.
fn gui(answers: &[&str]) -> Fake {
    let mut q: VecDeque<String> = answers.iter().map(|s| s.to_string()).collect();
    let mut last = 0;
    Fake {
        peer: Some(Box::new(move |m: &Value| {
            if matches!(m.get_str("type"), Some("tick" | "bye" | "hello")) {
                return Vec::new();
            }
            if let Some(id) = m.get_u64("id") {
                last = id;
            }
            match q.pop_front() {
                Some(a) => vec![In::Bytes(format!("{}\n", a.replace("ID", &last.to_string())).into_bytes())],
                None => vec![In::Eof],
            }
        })),
        ..Fake::default()
    }
}

fn pipe(answers: &[&str]) -> Pipe<Fake> {
    Pipe::new(gui(answers))
}

fn menu() -> Menu {
    let mut m = Menu::new(c("Which machine?"), o("Pick one."), vec![(o("lovelace"), o("Debian 13")), (o("hopper"), o("FreeBSD"))]);
    m.buttons.push(Button::other("Location", Some('l'), 1));
    m.buttons.push(Button::shell());
    m
}

fn radio() -> Radio {
    let mut r = Radio::new(c("Keyboard"), o("Which layout?"), vec![o("us"), o("de"), o("fr")], None);
    r.blocked = vec![(2, o("Its settings fail their checksum."))];
    r
}

fn review() -> Review {
    let row = |t: &str, e: &str| SerialRow { text: o(t), expect: e.into(), width: 8, ask: o("Type it"), wrong: o(&format!("Row {t} isn't confirmed.")), confirmed: o("ok") };
    Review {
        chrome: c("Review"),
        text: o("These are erased:"),
        rows: vec![row("ERASED  1.00 TB  CT1000  2318E6F3A9C1", "F3A9C1"), row("ERASED  2.00 TB  WD20  77AB01", "77AB01")],
        after: o("Then Restore."),
        blocked: None,
        notice: None,
        plain: o("plain"),
        buttons: vec![Button::new("Restore", None, Act::Ok), Button::other("Commands", Some('c'), 3), Button::back()],
    }
}

fn cycle() -> Cycle {
    Cycle {
        chrome: c("Advanced"),
        text: o("Space changes a row."),
        rows: vec![
            CycleRow { label: o("/          ext4    ->  "), choices: vec![o("ext4"), o("xfs")], start: 0, note: o("") },
            CycleRow { label: o("/home      btrfs   ->  "), choices: vec![o("btrfs")], start: 0, note: o("Only btrfs here.") },
        ],
        after: o(""),
        as_was: o("as it was"),
        changed: o("changed"),
        cant: o("none to have"),
        buttons: vec![Button::ok(), Button::back()],
    }
}

fn progress() -> Progress {
    let mut p = Progress::new(c("Restoring"), o("Stage 1 of 3"));
    p.after = o("Leave the computer on.");
    p.hidden = vec![Button::other("Log", Some('l'), 7)];
    p.buttons = vec![Button::other("Stop", None, 8)];
    p
}

fn ticks(seq: Vec<Tick>) -> (impl FnMut() -> Tick, std::rc::Rc<std::cell::Cell<usize>>) {
    let n = std::rc::Rc::new(std::cell::Cell::new(0));
    let k = n.clone();
    let mut q: VecDeque<Tick> = seq.into();
    (
        move || {
            k.set(k.get() + 1);
            q.pop_front().unwrap_or(Tick::Done)
        },
        n,
    )
}

fn at(pct: u8, line: &str, next_ms: u64) -> Tick {
    Tick::At { text: None, pct: Some(pct), line: o(line), next_ms }
}

/// Words typed as the GUI sends them, letters only.
fn words_answer(w: &[&str]) -> String {
    let list: Vec<String> = w.iter().map(|x| format!("\"{x}\"")).collect();
    format!(r#"{{"id":ID,"answer":"ok","secrets":[{}]}}"#, list.join(","))
}

fn types(p: &Pipe<Fake>) -> Vec<String> {
    p.wire.types()
}

fn last(p: &Pipe<Fake>) -> Value {
    p.wire.messages().pop().unwrap()
}

#[test]
fn a_menu_round_trips_each_answer() {
    let m = menu();
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"ok","pick":1}"#]).menu(&m), Answer::Ok(1));
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"ok","pick":null}"#]).menu(&m), Answer::Back);
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"back"}"#]).menu(&m), Answer::Back);
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"shell"}"#]).menu(&m), Answer::Shell);
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"button","n":1}"#]).menu(&m), Answer::Button(1));
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"quit"}"#]).menu(&m), Answer::Quit);
    let mut p = pipe(&[r#"{"id":ID,"answer":"ok","pick":1,"later":"x"}"#]);
    assert_eq!(p.menu(&m), Answer::Ok(1));
    let v = last(&p);
    assert_eq!((v.get_str("type"), v.get_u64("id")), (Some("menu"), Some(1)));
    assert_eq!(v.str_at(&["chrome", "title"]), Some("Which machine?"));
    assert_eq!(v.get_arr("items").unwrap()[1], Value::Arr(vec!["hopper".into(), "FreeBSD".into()]));
    let b = v.get_arr("buttons").unwrap();
    assert_eq!(b[2].get_str("act"), Some("other"));
    assert_eq!((b[2].get_u64("n"), b[2].get_str("key")), (Some(1), Some("l")));
    assert!(b[0].get("n").is_none() && b[0].get("key").unwrap().is_null());
}

#[test]
fn answers_no_one_could_give_are_errors_and_the_dialog_stays() {
    let m = menu();
    let mut p = pipe(&[
        r#"{"id":ID,"answer":"ok","pick":2}"#,
        r#"{"id":ID,"answer":"button","n":9}"#,
        r#"{"id":ID,"answer":"plain"}"#,
        r#"{"id":ID,"answer":"ok","pick":"1"}"#,
        r#"{"answer":"ok","pick":1}"#,
        r#"{"id":ID,"answer":1}"#,
        r#"{"id":99,"answer":"ok","pick":1}"#,
        r#"{"id":ID,"answer":"ok","pick":0}"#,
    ]);
    assert_eq!(p.menu(&m), Answer::Ok(0));
    let whys: Vec<String> = p.wire.messages().iter().filter(|v| v.get_str("type") == Some("error")).map(|v| v.get_str("why").unwrap().to_string()).collect();
    assert_eq!(whys, ["bad field pick", "bad field n", "unknown answer", "bad field pick", "bad field id", "bad field answer", "wrong id"]);
    assert!(p.wire.messages().iter().filter(|v| v.get_str("type") == Some("error")).all(|v| v.get_u64("id") == Some(1)));
    // A message's Back without a Back button, a shell without a Shell.
    let msg = Message::new(c("Done"), o("All done."));
    let mut p = pipe(&[r#"{"id":ID,"answer":"back"}"#, r#"{"id":ID,"answer":"shell"}"#, r#"{"id":ID,"answer":"ok"}"#]);
    assert_eq!(p.message(&msg), Answer::Ok(()));
    assert_eq!(types(&p), ["message", "error", "error"]);
    let mut esc = msg.clone();
    esc.esc_back = true;
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"back"}"#]).message(&esc), Answer::Back);
}

#[test]
fn stale_ids_are_dropped_with_their_id_only() {
    let m = menu();
    let mut p = pipe(&[r#"{"id":ID,"answer":"ok","pick":0}"#, "{\"id\":1,\"answer\":\"ok\",\"pick\":1}\n{\"id\":ID,\"answer\":\"back\"}"]);
    assert_eq!(p.menu(&m), Answer::Ok(0));
    assert_eq!(p.menu(&m), Answer::Back);
    assert_eq!(types(&p), ["menu", "menu"]);
    assert_eq!(p.wire.notes, ["bko-rescue: --ui=pipe: an answer to dialog 1, which has ended, dropped"]);
}

#[test]
fn a_radio_refuses_none_and_blocked_rows_as_the_full_screen_does() {
    let r = radio();
    let mut p = pipe(&[r#"{"id":ID,"answer":"ok","pick":null}"#, r#"{"id":ID,"answer":"ok","pick":2}"#, r#"{"id":ID,"answer":"ok","pick":1}"#]);
    assert_eq!(p.radio(&r), Answer::Ok(1));
    let v = p.wire.messages();
    assert_eq!(types(&p), ["radio", "refused", "refused"]);
    assert_eq!(v[1].get_str("notice"), Some("Pick one first: move to it with the arrows."));
    assert_eq!(v[2].get_str("notice"), Some("Its settings fail their checksum."));
    assert_eq!(v[0].get("live"), Some(&Value::Bool(false)));
    assert_eq!(v[0].get_arr("blocked").unwrap()[0], Value::Arr(vec![Value::UInt(2), "Its settings fail their checksum.".into()]));
}

#[test]
fn a_live_radio_calls_moved_in_order() {
    let r = radio();
    let mut seen = Vec::new();
    let mut p = pipe(&["{\"id\":ID,\"moved\":1}\n{\"id\":ID,\"moved\":0}\n{\"id\":ID,\"moved\":3}\n{\"id\":ID,\"moved\":2}", r#"{"id":ID,"answer":"ok","pick":0}"#]);
    assert_eq!(p.radio_live(&r, &mut |i| seen.push(i)), Answer::Ok(0));
    assert_eq!(seen, [1, 0, 2]);
    assert_eq!(types(&p), ["radio", "error"]);
    assert_eq!(p.wire.messages()[0].get("live"), Some(&Value::Bool(true)));
    // Not live: moved is no answer.
    let mut p = pipe(&[r#"{"id":ID,"moved":1}"#, r#"{"id":ID,"answer":"back"}"#]);
    assert_eq!(p.radio(&r), Answer::Back);
    assert_eq!(p.wire.messages()[1].get_str("why"), Some("bad field moved"));
}

#[test]
fn choose_takes_typed_text_before_the_row() {
    let mut ch = crate::ui::Choose::new(c("Type a location"), o("Found:"), vec![o("nas"), o("usb")], None);
    ch.value = "sftp://x".into();
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"ok","typed":" sftp://nas/\u0007r ","pick":1}"#]).choose(&ch), Answer::Ok(Chosen::Typed(" sftp://nas/r ".into())));
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"ok","typed":"  ","pick":1}"#]).choose(&ch), Answer::Ok(Chosen::Row(1)));
    let mut p = pipe(&[r#"{"id":ID,"answer":"ok","typed":""}"#, r#"{"id":ID,"answer":"ok","pick":null}"#, r#"{"id":ID,"answer":"ok","pick":0}"#]);
    assert_eq!(p.choose(&ch), Answer::Ok(Chosen::Row(0)));
    assert_eq!(types(&p), ["choose", "refused", "refused"]);
    assert_eq!(p.wire.messages()[0].get_str("value"), Some("sftp://x"));
    let long = format!(r#"{{"id":ID,"answer":"ok","typed":"{}"}}"#, "x".repeat(INPUT_MAX + 1));
    let mut p = pipe(&[&long, r#"{"id":ID,"answer":"back"}"#]);
    assert_eq!(p.choose(&ch), Answer::Back);
    assert_eq!(p.wire.messages()[1].get_str("why"), Some("bad field typed"));
}

#[test]
fn input_drops_controls_and_holds_to_its_max() {
    let mut i = Input::new(c("Address"), o("Type it."));
    i.max = 5;
    i.label = Some((o("To make it, type YES:"), 5));
    let mut p = pipe(&[r#"{"id":ID,"answer":"ok","text":"abcdef"}"#, r#"{"id":ID,"answer":"ok"}"#, r#"{"id":ID,"answer":"ok","text":"a\tb\u001bcde"}"#]);
    assert_eq!(p.input(&i), Answer::Ok("abcde".into()));
    let v = p.wire.messages();
    assert_eq!((v[1].get_str("why"), v[2].get_str("why")), (Some("bad field text"), Some("bad field text")));
    assert_eq!(v[0].get_u64("max"), Some(5));
    assert_eq!(v[0].get_arr("label").unwrap()[1], Value::UInt(5));
}

#[test]
fn a_password_and_a_passphrase_come_back_as_secrets() {
    let pw = Password::new(c("The backup password"), o("Type it."));
    match pipe(&[r#"{"id":ID,"answer":"ok","secret":"correct horse"}"#]).password(&pw) {
        Answer::Ok(s) => assert_eq!(s.expose(), b"correct horse"),
        a => panic!("{:?}", a.map(|_| ())),
    }
    let pp = Passphrase::new(c("Passphrases"), o("Type it twice."), vec![o("Passphrase:"), o("Type it again:")]);
    let mut p = pipe(&[r#"{"id":ID,"answer":"ok","secrets":["a"]}"#, r#"{"id":ID,"answer":"ok","secrets":["a\u00e9","a\u00e9"]}"#]);
    match p.passphrase(&pp) {
        Answer::Ok(v) => assert_eq!(v.iter().map(|s| s.expose().to_vec()).collect::<Vec<_>>(), ["aé".as_bytes().to_vec(), "aé".as_bytes().to_vec()]),
        a => panic!("{:?}", a.map(|_| ())),
    }
    assert_eq!(p.wire.messages()[1].get_str("why"), Some("bad field secrets"));
}

/// A pasted password past secret::CAP is a person's answer: refused, the
/// dialog kept, no fault counted.
#[test]
fn a_secret_past_its_cap_is_refused_not_a_fault() {
    let pw = Password::new(c("The backup password"), o("Type it."));
    let big = r"\u00e9".repeat(crate::secret::CAP / 2 + 1);
    let mut p = pipe(&[&format!(r#"{{"id":ID,"answer":"ok","secret":"{big}"}}"#), r#"{"id":ID,"answer":"ok","secret":"fits"}"#]);
    match p.password(&pw) {
        Answer::Ok(s) => assert_eq!(s.expose(), b"fits"),
        a => panic!("{:?}", a.map(|_| ())),
    }
    let want = format!("That is too long: at most {} bytes.", crate::secret::CAP);
    assert_eq!(types(&p), ["password", "refused"]);
    assert_eq!(p.wire.messages()[1].get_str("notice"), Some(want.as_str()));
    let pp = Passphrase::new(c("Passphrases"), o("Type it twice."), vec![o("Passphrase:"), o("Type it again:")]);
    let mut p = pipe(&[&format!(r#"{{"id":ID,"answer":"ok","secrets":["a","{big}"]}}"#), r#"{"id":ID,"answer":"ok","secrets":["a","a"]}"#]);
    assert!(matches!(p.passphrase(&pp), Answer::Ok(_)));
    assert_eq!(types(&p), ["passphrase", "refused"]);
    assert!(p.buffer_is_zero());
}

#[test]
fn words_follow_the_word_widgets_rules() {
    let w = Words::new(c("Recovery key"), o("Type the twelve words."), o("plain"));
    let short: Vec<String> = WORDS.iter().map(|x| x[..x.len().min(4)].to_string()).collect();
    let short: Vec<&str> = short.iter().map(String::as_str).collect();
    let mut bad3 = WORDS;
    bad3[2] = "xyzq";
    let mut empty1 = WORDS;
    empty1[0] = "";
    let mut toolong = WORDS;
    toolong[5] = "sausagess";
    let mut digit = WORDS;
    digit[1] = "w1nner";
    let mut part = WORDS;
    part[10] = "tha";
    let mut p = pipe(&[&words_answer(&bad3), &words_answer(&empty1), &words_answer(&toolong), &words_answer(&digit), &words_answer(&WORDS[..11]), &words_answer(&part), &words_answer(&short)]);
    match p.words(&w) {
        Answer::Ok(s) => assert_eq!(s.expose(), WORDS.join(" ").as_bytes()),
        a => panic!("{:?}", a.map(|_| ())),
    }
    let v = p.wire.messages();
    assert_eq!(types(&p), ["words", "refused", "refused", "refused", "error", "error", "refused"]);
    assert_eq!(v[1].get_str("notice"), Some("Word 3 isn't one of the recovery words."));
    assert_eq!(v[2].get_str("notice"), Some("Type all 12 words first: word 1 is empty."));
    assert_eq!(v[3].get_str("notice"), Some("Word 6 isn't one of the recovery words."));
    assert_eq!(v[4].get_str("why"), Some("bad field secrets"));
    // Not the TUI's "(tha: thank, that)": no letters of the key go back.
    assert_eq!(v[6].get_str("notice"), Some("Word 11: type more of it."));
    assert_eq!(v[0].get_arr("list").unwrap().len(), bip39::list().len());
    assert_eq!((v[0].get_u64("count"), v[0].get_u64("unique"), v[0].get_u64("word_max")), (Some(12), Some(4), Some(8)));
}

#[test]
fn a_question_answers_yes_or_no() {
    let mut q = Question::new(c("Sure?"), o("Go on?"));
    q.buttons = vec![Button::back()];
    q.no_first = true;
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"ok","yes":false}"#]).yes_no(&q), Answer::Ok(false));
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"ok","yes":"no"}"#, r#"{"id":ID,"answer":"ok","yes":true}"#]).yes_no(&q), Answer::Ok(true));
    assert_eq!(pipe(&[r#"{"id":ID,"answer":"back"}"#]).yes_no(&q), Answer::Back);
}

#[test]
fn review_keeps_typed_on_every_answer_and_refuses_what_doesnt_match() {
    let r = review();
    let mut typed = vec!["f3 a9 c1".to_string(), String::new()];
    let mut p = pipe(&[
        r#"{"id":ID,"answer":"button","n":3,"typed":["f3a9c1","77ab"]}"#,
    ]);
    assert_eq!(p.review(&r, &mut typed), Answer::Button(3));
    assert_eq!(typed, ["f3a9c1", "77ab"]);
    assert_eq!(p.wire.messages()[0].get_arr("typed").unwrap()[0], Value::from("f3 a9 c1"));
    let mut p = pipe(&[
        r#"{"id":ID,"answer":"ok","typed":["f3a9c1","77ab"]}"#,
        r#"{"id":ID,"answer":"ok"}"#,
        r#"{"id":ID,"answer":"ok","typed":["f3a9c1"]}"#,
        r#"{"id":ID,"answer":"ok","typed":["F3A9C1"," 77 ab 01\u0000"]}"#,
    ]);
    assert_eq!(p.review(&r, &mut typed), Answer::Ok(()));
    assert_eq!(typed, ["F3A9C1", " 77 ab 01"]);
    let v = p.wire.messages();
    assert_eq!(types(&p), ["review", "refused", "error", "error"]);
    assert_eq!(v[1].get_str("notice"), Some("Row ERASED  2.00 TB  WD20  77AB01 isn't confirmed."));
    assert_eq!(v[0].get_arr("rows").unwrap()[0].get_str("expect"), Some("F3A9C1"));
    let mut blocked = review();
    blocked.blocked = Some(o("The plan has a problem."));
    let mut p = pipe(&[r#"{"id":ID,"answer":"ok","typed":["f3a9c1","77ab01"]}"#, r#"{"id":ID,"answer":"back","typed":["x","y"]}"#]);
    assert_eq!(p.review(&blocked, &mut typed), Answer::Back);
    assert_eq!(p.wire.messages()[1].get_str("notice"), Some("The plan has a problem."));
    assert_eq!(typed, ["x", "y"]);
}

#[test]
fn cycle_answers_a_choice_a_row() {
    let cy = cycle();
    let mut p = pipe(&[r#"{"id":ID,"answer":"ok","choices":[1,1]}"#, r#"{"id":ID,"answer":"ok","choices":[1]}"#, r#"{"id":ID,"answer":"ok","choices":[1,0]}"#]);
    assert_eq!(p.cycle(&cy), Answer::Ok(vec![1, 0]));
    assert_eq!(types(&p), ["cycle", "error", "error"]);
}

#[test]
fn a_view_and_a_message() {
    let v = TextView::new(c("The log"), vec![o("line 1"), o("line 2")]);
    let mut p = pipe(&[r#"{"id":ID,"answer":"ok"}"#]);
    assert_eq!(p.view(&v), Answer::Ok(()));
    assert_eq!(last(&p).get_arr("lines").unwrap().len(), 2);
}

#[test]
fn a_view_past_four_mib_keeps_its_last_lines() {
    let lines: Vec<Clean> = (0..20_000).map(|i| Clean::line(&format!("{i:05} {}", "x".repeat(300)), 512)).collect();
    let v = TextView::new(c("The log"), lines);
    let l = enc::line(enc::view(1, &v));
    assert!(l.len() <= wire::OUT_MAX, "{}", l.len());
    let got = crate::json::parse(l.trim_end()).unwrap();
    let arr = got.get_arr("lines").unwrap();
    let left: usize = arr[0].as_str().unwrap().split(' ').next().unwrap().trim_start_matches('(').parse().unwrap();
    assert!(left > 0 && left + arr.len() - 1 == 20_000, "{left} {}", arr.len());
    assert!(arr.last().unwrap().as_str().unwrap().starts_with("19999 "));
    // A small one is sent whole.
    assert_eq!(crate::json::parse(enc::line(enc::view(1, &TextView::new(c("x"), vec![o("a")]))).trim_end()).unwrap().get_arr("lines").unwrap().len(), 1);
}

#[test]
fn progress_ticks_only_on_change_and_never_after_done() {
    let p0 = progress();
    let mut p = Pipe::new(Fake::default());
    let (mut t, n) = ticks(vec![at(10, "1 GB", 500), at(10, "1 GB", 500), at(20, "2 GB", 500), Tick::At { text: Some(o("Stage 2 of 3")), pct: Some(20), line: o("2 GB"), next_ms: 300 }]);
    assert_eq!(p.progress(&p0, &mut t), Answer::Ok(()));
    assert_eq!(n.get(), 5, "four ticks and the Done");
    assert_eq!(types(&p), ["progress", "tick", "tick", "tick", "tick"]);
    let v = p.wire.messages();
    assert_eq!((v[1].get("pct"), v[1].get_str("line"), v[1].get("text")), (Some(&Value::UInt(10)), Some("1 GB"), Some(&Value::Null)));
    assert_eq!(v[3].get_str("text"), Some("Stage 2 of 3"));
    assert_eq!(v[4].get("done"), Some(&Value::Bool(true)));
    assert_eq!(p.wire.now, 1800);
    assert!(p.wire.waits.iter().all(|w| matches!(w, Some(x) if *x <= 500)), "{:?}", p.wire.waits);
    assert_eq!(v[0].get_arr("hidden").unwrap()[0].get_str("key"), Some("l"));
}

#[test]
fn progress_takes_an_answer_between_ticks_at_once() {
    let p0 = progress();
    let mut f = Fake::default();
    f.inbox.extend([In::After(1200), In::Bytes(b"{\"id\":1,\"answer\":\"button\",\"n\":7}\n".to_vec())]);
    let mut p = Pipe::new(f);
    let (mut t, n) = ticks(vec![at(1, "a", 1000), at(2, "b", 1000), at(3, "c", 1000)]);
    assert_eq!(p.progress(&p0, &mut t), Answer::Button(7));
    assert_eq!((n.get(), p.wire.now), (2, 1200));
    // A stop drawn as a button, and an ok with no ok button is an error.
    let mut f = Fake::default();
    f.inbox.extend([In::Bytes(b"{\"id\":1,\"answer\":\"ok\"}\n{\"id\":1,\"answer\":\"button\",\"n\":8}\n".to_vec())]);
    let mut p = Pipe::new(f);
    let (mut t, _) = ticks(vec![at(1, "a", 0)]);
    assert_eq!(p.progress(&p0, &mut t), Answer::Button(8));
    assert_eq!(p.wire.messages()[2].get_str("why"), Some("bad field answer"));
    // The shortest wait is TICK_MIN_MS.
    let mut p = Pipe::new(Fake::default());
    let (mut t, _) = ticks(vec![at(1, "a", 0), at(2, "a", 0)]);
    assert_eq!(p.progress(&Progress::new(c("x"), o("")), &mut t), Answer::Ok(()));
    assert_eq!(p.wire.now, 2 * TICK_MIN_MS);
}

#[test]
fn a_signal_or_an_eof_ends_progress_with_quit() {
    let p0 = progress();
    let mut f = Fake::default();
    f.inbox.extend([In::After(700), In::Signal]);
    let mut p = Pipe::new(f);
    let (mut t, n) = ticks(vec![at(1, "a", 500); 9]);
    assert_eq!(p.progress(&p0, &mut t), Answer::Quit);
    assert_eq!((p.end(), n.get()), (Some(End::Signal), 2));
    // And every later dialog quits at once, sending nothing.
    assert_eq!(p.menu(&menu()), Answer::Quit);
    assert_eq!(types(&p), ["progress", "tick"]);
    let mut f = Fake::default();
    f.inbox.extend([In::After(100), In::Eof]);
    let mut p = Pipe::new(f);
    let (mut t, _) = ticks(vec![at(1, "a", 500); 9]);
    assert_eq!(p.progress(&p0, &mut t), Answer::Quit);
    assert_eq!(p.end(), Some(End::Eof));
}

#[test]
fn eof_epipe_and_quit_end_this_dialog_and_every_later_one() {
    let m = menu();
    let mut p = Pipe::new(Fake::sending(&[]));
    assert_eq!(p.menu(&m), Answer::Quit);
    assert_eq!(p.end(), Some(End::Eof));
    let mut f = Fake::sending(&[r#"{"id":1,"answer":"ok","pick":0}"#]);
    f.writes_left = Some(1);
    let mut p = Pipe::new(f);
    assert_eq!(p.menu(&m), Answer::Ok(0));
    assert_eq!(p.menu(&m), Answer::Quit);
    assert_eq!(p.end(), Some(End::Epipe));
    assert_eq!(p.message(&Message::new(c("x"), o(""))), Answer::Quit);
    assert_eq!(p.wire.sent.len(), 1);
    // quit is taken whatever its id.
    let mut p = Pipe::new(Fake::sending(&[r#"{"id":77,"answer":"quit"}"#]));
    assert_eq!(p.menu(&m), Answer::Quit);
    assert_eq!(p.end(), Some(End::Quit));
    assert_eq!(p.menu(&m), Answer::Quit);
    assert_eq!(p.wire.sent.len(), 1);
}

#[test]
fn malformed_and_oversized_lines_are_errors_and_the_dialog_stays() {
    let m = menu();
    let mut f = Fake::default();
    let mut long = vec![b'{'; IN_MAX + 5];
    long.push(b'\n');
    f.inbox.extend([
        In::Bytes(long),
        In::Bytes(b"\xff\xfe\n".to_vec()),
        In::Bytes(b"[1]\n\n".to_vec()),
        // Half a line, then the rest.
        In::Bytes(b"{\"id\":1,\"ans".to_vec()),
        In::After(5),
        In::Bytes(b"wer\":\"ok\",\"pick\":1}\n".to_vec()),
    ]);
    let mut p = Pipe::new(f);
    assert_eq!(p.menu(&m), Answer::Ok(1));
    let whys: Vec<String> = p.wire.messages().iter().skip(1).map(|v| v.get_str("why").unwrap().to_string()).collect();
    assert_eq!(whys, ["too long", "not utf-8", "not json", "not json"]);
    assert!(p.buffer_is_zero());
}

#[test]
fn eight_faults_in_a_row_end_it_and_a_good_answer_resets_the_count() {
    let m = menu();
    let mut lines = vec!["junk"; 7];
    lines.push(r#"{"id":1,"answer":"ok","pick":0}"#);
    let mut p = Pipe::new(Fake::sending(&lines));
    assert_eq!(p.menu(&m), Answer::Ok(0));
    let r = radio();
    let mut lines = vec![r#"{"id":2,"answer":"ok","pick":null}"#];
    lines.extend(["junk"; 7]);
    lines.push(r#"{"id":2,"answer":"ok","pick":null}"#);
    lines.extend(["junk"; 8]);
    lines.push(r#"{"id":2,"answer":"ok","pick":0}"#);
    p.wire.inbox.extend(lines.iter().map(|l| In::Bytes(format!("{l}\n").into_bytes())));
    assert_eq!(p.radio(&r), Answer::Quit);
    assert_eq!(p.end(), Some(End::Faults));
    let v = last(&p);
    assert_eq!((v.get_str("type"), v.get_str("why"), v.get("code")), (Some("bye"), Some("faults"), Some(&Value::Int(3))));
    assert_eq!(p.menu(&m), Answer::Quit);
}

#[test]
fn the_handshake() {
    let mut p = Pipe::new(Fake::sending(&[HELLO]));
    assert_eq!(p.hello(true, "0.1.0", "linux"), Hello::Ok);
    let v = &p.wire.messages()[0];
    assert_eq!(p.wire.sent[0], r#"{"bko_rescue_ui":1,"type":"hello","program":"bko-rescue","version":"0.1.0","dry_run":true,"os":"linux"}"#);
    assert_eq!(v.get_str("type"), Some("hello"));
    let fail = |inbox: Vec<In>| {
        let mut f = Fake::default();
        f.inbox.extend(inbox);
        let mut p = Pipe::new(f);
        let h = p.hello(false, "0.1.0", "linux");
        (h, p)
    };
    for (inbox, why) in [
        (vec![In::Bytes(HELLO.replace(":1,", ":2,").into_bytes()), In::Bytes(b"\n".to_vec())], "the GUI speaks another version"),
        (vec![In::Bytes(b"{\"type\":\"hello\"}\n".to_vec())], "the GUI speaks another version"),
        (vec![In::Bytes(b"{\"id\":1,\"answer\":\"ok\"}\n".to_vec())], "the GUI's first line isn't a hello"),
        (vec![In::Bytes(b"hello\n".to_vec())], "the GUI's first line isn't a hello"),
        (vec![In::Eof], "the GUI went before its hello"),
        (vec![], "no hello from the GUI in 10 s"),
        (vec![In::After(HELLO_MS + 1), In::Bytes(format!("{HELLO}\n").into_bytes())], "no hello from the GUI in 10 s"),
    ] {
        let (h, p) = fail(inbox);
        assert_eq!(h, Hello::Failed, "{why}");
        assert_eq!(p.end(), Some(End::Version));
        assert_eq!(p.wire.sent[1], r#"{"type":"bye","why":"version","code":3,"want":1}"#, "{why}");
        assert_eq!(p.wire.notes, [format!("bko-rescue: --ui=pipe: {why}; this bko-rescue speaks version 1")]);
    }
    let (h, p) = fail(vec![]);
    assert_eq!((h, p.wire.now), (Hello::Failed, HELLO_MS));
    let (h, _) = fail(vec![In::After(10), In::Signal]);
    assert_eq!(h, Hello::Signal);
}

#[test]
fn a_failed_handshake_exits_3_before_any_session() {
    let mut p = Pipe::new(Fake::sending(&["{}"]));
    let opts = crate::app::Opts { holt: None, rustic: "rustic-bko".into(), dry_run: false };
    let mut asked = false;
    let code = run::session(&mut p, opts, || {
        asked = true;
        Err("no".into())
    }, crate::term::profile::Os::Linux);
    assert_eq!((code, asked), (run::EXIT_PROTOCOL, false));
}

#[test]
fn the_shell_notice_waits_for_any_answer() {
    let mut p = pipe(&[r#"{"id":ID,"answer":"ok"}"#, r#"{"id":ID,"answer":"back"}"#, r#"{"id":ID,"answer":"quit"}"#]);
    assert!(p.shell());
    assert!(p.shell());
    assert!(!p.shell());
    assert_eq!(p.wire.sent[0], r#"{"type":"shell","id":1}"#);
}

#[test]
fn a_secret_is_never_in_a_message_or_a_stderr_line() {
    let pw = Password::new(c("The backup password"), o(""));
    let pp = Passphrase::new(c("Passphrases"), o(""), vec![o("a"), o("b")]);
    let w = Words::new(c("Recovery key"), o(""), o(""));
    let m = menu();
    let mut p = pipe(&[
        // In a refusal's and an error's path.
        &format!(r#"{{"id":ID,"answer":"ok","secrets":["{CANARY}"]}}"#),
        &format!(r#"{{"id":ID,"answer":"ok","secret":"{CANARY}","pick":"{CANARY}"}}"#),
        &format!(r#"{{"id":ID,"answer":"ok","secrets":["{CANARY}","{CANARY}"],"x":"{}"}}"#, "y".repeat(IN_MAX)),
        &format!(r#"{{"id":ID,"answer":"ok","secrets":["{CANARY}","{CANARY}"],"x":{{"{CANARY}":1}}}}"#),
        &format!(r#"{{"id":ID,"answer":"ok","secrets":["{CANARY}","{CANARY}"]}}"#),
        &format!(r#"{{"id":ID,"answer":"ok","secret":"{CANARY}"}}"#),
        &format!(r#"{{"id":ID,"answer":"ok","secret":"{CANARY}","secret":"{CANARY}"}}"#),
        &format!(r#"{{"id":ID,"answer":"ok","secret":"{}"}}"#, CANARY.repeat(400)),
        &format!(r#"{{"id":ID,"answer":"ok","secret":"{CANARY}"}}"#),
        &format!(r#"{{"id":ID,"answer":"ok","secrets":["{CANARY}","x","x","x","x","x","x","x","x","x","x","x"]}}"#),
        r#"{"id":ID,"answer":"ok","secrets":["hunter","x","x","x","x","x","x","x","x","x","x","x"]}"#,
        // Partial: the TUI would say "(hun: hundred, hungry, hunt)".
        r#"{"id":ID,"answer":"ok","secrets":["hun","legal","winner","thank","year","wave","sausage","worth","useful","legal","winner","yellow"]}"#,
        r#"{"id":ID,"answer":"back"}"#,
        &format!(r#"{{"id":ID,"answer":"ok","pick":0,"secret":"{CANARY}"}}"#),
    ]);
    match p.passphrase(&pp) {
        Answer::Ok(v) => assert!(v.iter().all(|s| s.expose() == CANARY.as_bytes())),
        a => panic!("{:?}", a.map(|_| ())),
    }
    match p.password(&pw) {
        Answer::Ok(s) => assert_eq!(s.expose(), CANARY.as_bytes()),
        a => panic!("{:?}", a.map(|_| ())),
    }
    match p.password(&pw) {
        Answer::Ok(s) => assert_eq!(s.expose(), CANARY.as_bytes()),
        a => panic!("{:?}", a.map(|_| ())),
    }
    assert_eq!(p.words(&w).map(|_| ()), Answer::Back);
    assert_eq!(p.menu(&m), Answer::Ok(0));
    assert!(p.buffer_is_zero(), "the line buffer is wiped");
    let all = format!("{:?}{:?}", p.wire.sent, p.wire.notes);
    assert!(!all.contains(CANARY) && !all.contains("hunter"), "{all}");
    // The words message carries the whole list; nothing else names a word.
    let rest: Vec<&String> = p.wire.sent.iter().filter(|l| !l.contains(r#""type":"words""#)).collect();
    let rest = format!("{rest:?}{:?}", p.wire.notes);
    assert!(!rest.contains("hun") && !rest.contains("hundred"), "{rest}");
    assert!(p.wire.types().contains(&"error".to_string()) && p.wire.types().contains(&"refused".to_string()));
}

/// One message of each type, as encoded: the golden both sides read.
#[test]
fn every_message_type_matches_its_golden() {
    let mut banner = c("Which machine is this?").first();
    banner.banner = o("DRY RUN: nothing will be written");
    let mut m = menu();
    m.chrome = banner;
    m.notice = Some(o("Location needs a stick."));
    m.focus_button = Some(2);
    let mut r = radio();
    r.try_it = Some(o("Try it here:"));
    let mut ch = crate::ui::Choose::new(c("Type a location"), o("Backups found here:"), vec![o("sftp://nas/backotter"), o("/media/usb")], Some(0));
    ch.between = o("Or type one:");
    ch.value = "sftp://".into();
    let mut inp = Input::new(c("Make a partition table"), o("The disk has none."));
    inp.label = Some((o("To make it, type YES:"), 5));
    inp.max = 3;
    inp.notice = Some(o("Type YES, in capitals."));
    let pw = Password::new(c("The backup password"), o("The repository's password:"));
    let mut w = Words::new(c("Recovery key"), o("Type the twelve words."), o("plain"));
    w.after = o("Space takes a completion.");
    let mut pp = Passphrase::new(c("Passphrase for / (LUKS)"), o("The old passphrase."), vec![o("Passphrase:")]);
    pp.notice = Some(o("They didn't match."));
    let mut q = Question::new(c("Restart?"), o("Restart now?"));
    q.no_first = true;
    q.esc_no = true;
    let mut msg = Message::new(c("Problem"), o("Something went wrong.\n\n  sda   ok\n  sdb   FAILED"));
    msg.buttons.insert(0, Button::other("Fix it", Some('f'), 20));
    msg.focus = 1;
    let view = TextView::new(c("Commands"), vec![o("bko-holt plan --json"), o("bko-holt load --commit \"x\\y\"")]);
    let mut rv = review();
    rv.notice = Some(o("Row 2 isn't confirmed."));
    let lines = [
        enc::hello(true, "0.1.0", "linux"),
        enc::menu(1, &m),
        enc::radio(2, &r, true),
        enc::choose(3, &ch),
        enc::input(4, &inp),
        enc::password(5, &pw),
        enc::words(6, &w),
        enc::passphrase(7, &pp),
        enc::question(8, &q),
        enc::message(9, &msg),
        enc::view(10, &view),
        enc::progress(11, &progress()),
        enc::tick_of(11, &Tick::At { text: Some(o("Stage 2 of 3")), pct: Some(42), line: o("12.0 of 61.2 GB"), next_ms: 500 }),
        enc::tick_of(11, &Tick::At { text: None, pct: None, line: o("2:05"), next_ms: 500 }),
        enc::tick_done(11),
        enc::review(12, &rv, &["f3a9c1".to_string(), "77".to_string()]),
        enc::cycle(13, &cycle()),
        enc::refused(2, &o("Pick one first: move to it with the arrows.")),
        enc::error(Some(3), "bad field pick"),
        enc::error(None, "not json"),
        enc::shell(14),
        enc::bye("done", 0),
        enc::bye("version", 3),
    ];
    let text: String = lines.into_iter().map(enc::line).collect();
    // Every line is JSON, and each type is there.
    for l in text.lines() {
        crate::json::parse(l).unwrap();
    }
    golden("tests/pipe-samples.jsonl", &text);
}

/// What the GUI may send: good answers for KIND, a canary among them.
fn good_answers(kind: usize) -> Vec<String> {
    let w = words_answer(&WORDS);
    let v: Vec<&str> = match kind {
        0 => vec![r#"{"id":ID,"answer":"ok","pick":1}"#, r#"{"id":ID,"answer":"button","n":1}"#, r#"{"id":ID,"answer":"shell"}"#],
        1 | 2 => vec![r#"{"id":ID,"answer":"ok","pick":2}"#, r#"{"id":ID,"moved":1}"#, r#"{"id":ID,"answer":"back"}"#],
        3 => vec![r#"{"id":ID,"answer":"ok","typed":"sftp://x"}"#, r#"{"id":ID,"answer":"ok","pick":null}"#],
        4 => vec![r#"{"id":ID,"answer":"ok","text":"abc"}"#],
        5 => vec![r#"{"id":ID,"answer":"ok","secret":"hunter2"}"#],
        6 => vec![&w],
        7 => vec![r#"{"id":ID,"answer":"ok","secrets":["hunter2","hunter2"]}"#],
        8 => vec![r#"{"id":ID,"answer":"ok","yes":true}"#],
        9 | 10 => vec![r#"{"id":ID,"answer":"ok"}"#],
        11 => vec![r#"{"id":ID,"answer":"ok","typed":["F3A9C1","77AB01"]}"#, r#"{"id":ID,"answer":"button","n":3,"typed":["a","b"]}"#],
        12 => vec![r#"{"id":ID,"answer":"ok","choices":[1,0]}"#],
        _ => vec![r#"{"id":ID,"answer":"button","n":7}"#],
    };
    v.into_iter().map(|s| s.replace("ID", "1")).collect()
}

fn mutate(rng: &mut Rng, good: &str) -> Vec<u8> {
    let mut b = good.as_bytes().to_vec();
    match rng.below(10) {
        0 => {
            let n = rng.below(80) as usize;
            b = (0..n).map(|_| rng.below(256) as u8).filter(|&x| x != b'\n').collect();
        }
        1 => b.truncate(rng.below(b.len() as u64 + 1) as usize),
        2 | 3 => {
            for _ in 0..=rng.below(4) {
                let at = rng.below(b.len() as u64) as usize;
                b[at] = *rng.pick(&[0u8, 0xff, 0xc3, b'"', b'\\', b'{', b'[', b']', b'}', b',', b':', b'1', b'-', b'x', b' ', 0x7f]);
            }
        }
        4 => {
            let at = rng.below(b.len() as u64) as usize;
            let s = rng.pick(&["99999999999999999999999", "-1", "1e9", "1.5", "null", "[[1]]", "{}", "\"\\ud800\"", "\"\\u0000\"", "true"]);
            b.splice(at..at, s.bytes());
        }
        5 => {
            let s = String::from_utf8_lossy(&b).replace(":1", ":2").replace(":1,", ":0,");
            b = s.into_bytes();
        }
        6 => {
            let to: &&str = rng.pick(&["\"back\"", "\"shell\"", "\"button\"", "\"plain\"", "\"quit\"", "null"]);
            let s = String::from_utf8_lossy(&b).replace("\"ok\"", to);
            b = s.into_bytes();
        }
        7 if rng.below(20) == 0 => b = vec![b'x'; IN_MAX + rng.below(100) as usize],
        _ => {}
    }
    b
}

/// Random and broken answers against every dialog: no panic, every answer
/// of a good shape, the canary in no message or note, and nothing left in
/// the buffer past what waits.
#[test]
fn fuzz_answers_against_every_dialog() {
    let mut rng = Rng::new(0x70_19e);
    let m = menu();
    let r = radio();
    let mut ch = crate::ui::Choose::new(c("Type"), o(""), vec![o("a"), o("b")], None);
    ch.buttons.push(Button::shell());
    let inp = Input::new(c("Input"), o(""));
    let pw = Password::new(c("Password"), o(""));
    let w = Words::new(c("Words"), o(""), o(""));
    let pp = Passphrase::new(c("Passphrase"), o(""), vec![o("a"), o("b")]);
    let q = Question::new(c("Q"), o(""));
    let msg = Message::new(c("M"), o(""));
    let view = TextView::new(c("V"), vec![o("x")]);
    let rv = review();
    let cy = cycle();
    let pr = progress();
    for case in 0..fuzz_cases(100_000) / 10 {
        let kind = rng.below(14) as usize;
        let good = good_answers(kind);
        let mut f = Fake { chunk: 1 + rng.below(64) as usize, ..Fake::default() };
        for _ in 0..=rng.below(4) {
            let g = rng.pick(&good).clone();
            let mut l = mutate(&mut rng, &g);
            l.push(b'\n');
            f.inbox.push_back(In::Bytes(l));
        }
        if rng.below(2) == 0 {
            f.inbox.push_back(In::Bytes(format!("{}\n", rng.pick(&good)).into_bytes()));
        }
        f.inbox.push_back(if rng.below(2) == 0 { In::Eof } else { In::Bytes(b"{\"answer\":\"quit\"}\n".to_vec()) });
        let mut p = Pipe::new(f);
        let shape = match kind {
            0 => match p.menu(&m) {
                Answer::Ok(i) => i < 2,
                Answer::Button(n) => n == 1,
                Answer::Plain => false,
                _ => true,
            },
            1 | 2 => {
                let mut moves = Vec::new();
                let a = if kind == 1 { p.radio(&r) } else { p.radio_live(&r, &mut |i| moves.push(i)) };
                moves.iter().all(|&i| i < 3)
                    && match a {
                        Answer::Ok(i) => i < 2,
                        Answer::Back | Answer::Quit => true,
                        _ => false,
                    }
            }
            3 => match p.choose(&ch) {
                Answer::Ok(Chosen::Row(i)) => i < 2,
                Answer::Ok(Chosen::Typed(t)) => !t.trim().is_empty() && t.chars().count() <= INPUT_MAX && !t.chars().any(char::is_control),
                Answer::Button(_) | Answer::Plain => false,
                _ => true,
            },
            4 => match p.input(&inp) {
                Answer::Ok(t) => t.chars().count() <= INPUT_MAX && !t.chars().any(char::is_control),
                Answer::Button(_) | Answer::Plain | Answer::Shell => false,
                _ => true,
            },
            5 => match p.password(&pw) {
                Answer::Ok(s) => s.len() <= crate::secret::CAP,
                Answer::Button(_) | Answer::Plain | Answer::Shell => false,
                _ => true,
            },
            6 => match p.words(&w) {
                Answer::Ok(s) => {
                    let t = String::from_utf8(s.expose().to_vec()).unwrap();
                    t.split(' ').count() == 12 && t.split(' ').all(|x| bip39::list().contains(&x))
                }
                Answer::Button(_) | Answer::Plain | Answer::Shell => false,
                _ => true,
            },
            7 => match p.passphrase(&pp) {
                Answer::Ok(v) => v.len() == 2,
                Answer::Button(_) | Answer::Plain | Answer::Shell => false,
                _ => true,
            },
            8 => !matches!(p.yes_no(&q), Answer::Button(_) | Answer::Plain | Answer::Shell | Answer::Back),
            9 => !matches!(p.message(&msg), Answer::Button(_) | Answer::Plain | Answer::Shell | Answer::Back),
            10 => !matches!(p.view(&view), Answer::Button(_) | Answer::Plain | Answer::Shell | Answer::Back),
            11 => {
                let mut typed = vec![String::new(); 2];
                let a = p.review(&rv, &mut typed);
                typed.len() == 2
                    && match a {
                        Answer::Ok(()) => typed.iter().zip(&rv.rows).all(|(t, x)| ui::matches(t, &x.expect)),
                        Answer::Button(n) => n == 3,
                        Answer::Plain | Answer::Shell => false,
                        _ => true,
                    }
            }
            12 => match p.cycle(&cy) {
                Answer::Ok(v) => v.len() == 2 && v[0] < 2 && v[1] < 1,
                Answer::Button(_) | Answer::Plain | Answer::Shell => false,
                _ => true,
            },
            _ => {
                let (mut t, _) = ticks(vec![at(1, "a", 100); 3]);
                match p.progress(&pr, &mut t) {
                    Answer::Button(n) => n == 7 || n == 8,
                    Answer::Ok(()) | Answer::Quit => true,
                    _ => false,
                }
            }
        };
        assert!(shape, "case {case}: kind {kind}: an answer of the wrong shape");
        assert!(p.buffer_tail_is_zero(), "case {case}: bytes left behind");
        let seen = format!("{:?}{:?}", p.wire.sent, p.wire.notes);
        assert!(!seen.contains(CANARY), "case {case}: the canary showed");
    }
}
