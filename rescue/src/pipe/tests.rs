//! The pipe against a fake GUI (wire::fake): each dialog's answers, the
//! refusals, ids, faults, the handshake, progress on a fake clock, the
//! secrets, the golden of every message (`tests/pipe-samples.jsonl`,
//! which bko-rescue-gui's tests read too), and a fuzz-style run.
//!
//! The GUI's lines are written here with ' for ", and `told` gives what
//! bko-rescue wrote as one short line a message.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use super::wire::IN_MAX;
use super::wire::fake::{Fake, In};
use super::*;
use crate::bip39;
use crate::json::{self, Value};
use crate::secret::CAP;
use crate::testkit::{Rng, fuzz_cases, golden};
use crate::ui::{
    Choose, Chrome, Cycle, CycleRow, Input, Menu, Message, Passphrase, Password, Progress,
    Question, Radio, Review, SerialRow, TextView, Words,
};

const HELLO: &str =
    "{'bko_rescue_ui':1,'type':'hello','program':'bko-rescue-gui','version':'0.1.0'}";
const CANARY: &str = "hunter2";
const WORDS: [&str; 12] = [
    "legal", "winner", "thank", "year", "wave", "sausage", "worth", "useful", "legal", "winner",
    "thank", "yellow",
];

// The dialogs.

fn o(s: &str) -> Clean {
    Clean::ours(s)
}

fn c(title: &str) -> Chrome {
    Chrome::ours("Test", title)
}

/// Two rows; OK, Back, Location (1), Shell.
fn menu() -> Menu {
    let items = vec![(o("lovelace"), o("Debian 13")), (o("hopper"), o("FreeBSD"))];
    let mut m = Menu::new(c("Which machine?"), o("Pick one."), items);
    m.buttons.push(Button::other("Location", Some('l'), 1));
    m.buttons.push(Button::shell());
    m
}

/// Three rows, the last one blocked; OK, Back.
fn radio() -> Radio {
    let items = vec![o("us"), o("de"), o("fr")];
    let mut r = Radio::new(c("Keyboard"), o("Which layout?"), items, None);
    r.blocked = vec![(2, o("Its settings fail their checksum."))];
    r
}

/// Two rows and a field; OK, Back.
fn choose() -> Choose {
    let items = vec![o("nas"), o("usb")];
    let mut ch = Choose::new(c("Type a location"), o("Found:"), items, None);
    ch.value = "sftp://x".into();
    ch
}

fn password() -> Password {
    Password::new(c("The backup password"), o("Type it."))
}

/// Two fields.
fn passphrase() -> Passphrase {
    let labels = vec![o("Passphrase:"), o("Type it again:")];
    Passphrase::new(c("Passphrases"), o("Type it twice."), labels)
}

fn words() -> Words {
    Words::new(c("Recovery key"), o("Type the twelve words."), o("plain"))
}

fn message() -> Message {
    Message::new(c("Done"), o("All done."))
}

/// Two rows, F3A9C1 and 77AB01; Restore, Commands (3), Back.
fn review() -> Review {
    // autorewritten
    let row = |t: &str, e: &str| SerialRow {
        text: o(t),
        expect: e.into(),
        width: 8,
        ask: o("Type it"),
        wrong: o(&format!("Row {t} isn't confirmed.")),
        confirmed: o("ok"),
    };
    Review {
        chrome: c("Review"),
        text: o("These are erased:"),
        rows: vec![
            row("ERASED  1.00 TB  CT1000  2318E6F3A9C1", "F3A9C1"),
            row("ERASED  2.00 TB  WD20  77AB01", "77AB01"),
        ],
        after: o("Then Restore."),
        blocked: None,
        notice: None,
        plain: o("plain"),
        buttons: vec![
            Button::new("Restore", None, Act::Ok),
            Button::other("Commands", Some('c'), 3),
            Button::back(),
        ],
    }
}

/// Two rows, of two choices and of one; OK, Back.
fn cycle() -> Cycle {
    // autorewritten
    let row = |label: &str, choices: Vec<Clean>, note: &str| CycleRow {
        label: o(label),
        choices,
        start: 0,
        note: o(note),
    };
    Cycle {
        chrome: c("Advanced"),
        text: o("Space changes a row."),
        rows: vec![
            row("/          ext4    ->  ", vec![o("ext4"), o("xfs")], ""),
            row(
                "/home      btrfs   ->  ",
                vec![o("btrfs")],
                "Only btrfs here.",
            ),
        ],
        after: o(""),
        as_was: o("as it was"),
        changed: o("changed"),
        cant: o("none to have"),
        buttons: vec![Button::ok(), Button::back()],
    }
}

/// Stop (8), and Log (7) with no button drawn; no OK.
fn progress() -> Progress {
    let mut p = Progress::new(c("Restoring"), o("Stage 1 of 3"));
    p.after = o("Leave the computer on.");
    p.hidden = vec![Button::other("Log", Some('l'), 7)];
    p.buttons = vec![Button::other("Stop", None, 8)];
    p
}

/// A ticker of `seq`, then Done; and how often it was asked.
fn ticks(seq: Vec<Tick>) -> (impl FnMut() -> Tick, Rc<Cell<usize>>) {
    let asked = Rc::new(Cell::new(0));
    let count = asked.clone();
    let mut seq = VecDeque::from(seq);
    let tick = move || {
        count.set(count.get() + 1);
        seq.pop_front().unwrap_or(Tick::Done)
    };
    (tick, asked)
}

fn at(pct: u8, line: &str, next_ms: u64) -> Tick {
    Tick::At {
        text: None,
        pct: Some(pct),
        line: o(line),
        next_ms,
    }
}

// The GUI.

/// A GUI's line, ' for ".
fn gui_line(s: &str) -> In {
    In::Bytes(format!("{}\n", s.replace('\'', "\"")).into_bytes())
}

/// An `ok` to the dialog that is up.  `'x':1`, a field no dialog knows,
/// stands for a payload without the dialog's own.
fn ok(payload: &str) -> String {
    format!("{{'id':ID,'answer':'ok',{payload}}}")
}

/// Words typed as the GUI sends them, letters only.
fn ok_words(w: &[&str]) -> String {
    ok(&format!("'secrets':['{}']", w.join("','")))
}

const BACK: &str = "{'id':ID,'answer':'back'}";

/// A GUI that answers each dialog, shell, refusal and error with the next
/// of `answers` ("ID" its id; several lines, split on newlines), then
/// hangs up.
fn pipe<S: AsRef<str>>(answers: &[S]) -> Pipe<Fake> {
    // autorewritten
    let mut answers: VecDeque<String> = answers.iter().map(|a| a.as_ref().to_string()).collect();
    let mut id = 0;
    Pipe::new(Fake {
        peer: Some(Box::new(move |m: &Value| {
            if matches!(m.get_str("type"), Some("tick" | "bye" | "hello")) {
                return Vec::new();
            }
            id = m.get_u64("id").unwrap_or(id);
            match answers.pop_front() {
                Some(a) => vec![gui_line(&a.replace("ID", &id.to_string()))],
                None => vec![In::Eof],
            }
        })),
        ..Fake::default()
    })
}

/// A GUI that sends `inbox`, whatever it is told.
fn pipe_of(inbox: Vec<In>) -> Pipe<Fake> {
    Pipe::new(Fake {
        inbox: inbox.into(),
        ..Fake::default()
    })
}

/// A GUI that sends `lines` all at once.
fn pipe_of_lines(lines: &[&str]) -> Pipe<Fake> {
    let lines = lines.join("\n").replace('\'', "\"");
    Pipe::new(Fake::sending(&[&lines]))
}

/// Every message written: its type, its id, and a refusal's notice, an
/// error's or a bye's why.
fn told(p: &Pipe<Fake>) -> Vec<String> {
    let short = |m: &Value| {
        let kind = m.get_str("type").unwrap();
        let id = m.get_u64("id").map_or(String::new(), |i| format!(" {i}"));
        let why = m.get_str("notice").filter(|_| kind == "refused");
        let why = why.or(m.get_str("why")).map(|w| format!(": {w}"));
        format!("{kind}{id}{}", why.unwrap_or_default())
    };
    p.wire.messages().iter().map(short).collect()
}

/// A secret as text: neither `Secret` nor `Answer` of it compares.
fn clear(s: &Secret) -> String {
    String::from_utf8(s.expose().to_vec()).unwrap()
}

// Each dialog.

#[test]
fn a_menu_round_trips_each_answer() {
    // autorewritten
    let m = menu();
    for (answer, want) in [
        ("{'id':ID,'answer':'ok','pick':1}", Answer::Ok(1)),
        ("{'id':ID,'answer':'ok','pick':null}", Answer::Back),
        ("{'id':ID,'answer':'back'}", Answer::Back),
        ("{'id':ID,'answer':'shell'}", Answer::Shell),
        ("{'id':ID,'answer':'button','n':1}", Answer::Button(1)),
        ("{'id':ID,'answer':'quit'}", Answer::Quit),
        // A field not known, and one that isn't this answer's.
        (
            "{'id':ID,'answer':'ok','pick':1,'later':'x','moved':9}",
            Answer::Ok(1),
        ),
    ] {
        let mut p = pipe(&[answer]);
        assert_eq!(p.menu(&m), want, "{answer}");
        assert_eq!(told(&p), ["menu 1"], "{answer}");
        assert!(p.wire.notes.is_empty(), "{answer}");
    }
    // No row is Back even with no Back button.
    let mut no_back = menu();
    no_back.buttons = vec![Button::ok()];
    assert_eq!(pipe(&[ok("'pick':null")]).menu(&no_back), Answer::Back);

    let mut p = pipe(&[BACK]);
    p.menu(&m);
    let v = &p.wire.messages()[0];
    assert_eq!(v.str_at(&["chrome", "title"]), Some("Which machine?"));
    let hopper = Value::Arr(vec!["hopper".into(), "FreeBSD".into()]);
    assert_eq!(v.get_arr("items").unwrap()[1], hopper);
    let b = v.get_arr("buttons").unwrap();
    assert!(b[0].get("n").is_none() && b[0].get("key").unwrap().is_null());
    assert_eq!(b[2].get_str("act"), Some("other"));
    assert_eq!(
        (b[2].get_u64("n"), b[2].get_str("key")),
        (Some(1), Some("l"))
    );
}

#[test]
fn a_radio_refuses_none_and_blocked_rows_as_the_full_screen_does() {
    // autorewritten
    let mut r = radio();
    r.blocked
        .push((2, o("Said by nobody: the first why counts.")));
    let mut p = pipe(&[
        ok("'pick':null"),
        ok("'pick':2"),
        ok("'pick':3"),
        ok("'x':1"),
        ok("'pick':1"),
    ]);
    assert_eq!(p.radio(&r), Answer::Ok(1));
    assert_eq!(
        told(&p),
        [
            "radio 1",
            "refused 1: Pick one first: move to it with the arrows.",
            "refused 1: Its settings fail their checksum.",
            "error 1: bad field pick",
            "error 1: bad field pick",
        ]
    );
    let v = &p.wire.messages()[0];
    assert_eq!(v.get("live"), Some(&Value::Bool(false)));
    let blocked = Value::Arr(vec![
        Value::UInt(2),
        "Its settings fail their checksum.".into(),
    ]);
    assert_eq!(v.get_arr("blocked").unwrap()[0], blocked);
}

#[test]
fn a_live_radio_calls_moved_in_order() {
    // autorewritten
    let r = radio();
    let moves =
        "{'id':ID,'moved':1}\n{'id':ID,'moved':0}\n{'id':ID,'moved':3}\n{'id':ID,'moved':2}";
    let mut p = pipe(&[
        moves,
        "{'id':ID,'moved':-1}",
        "{'id':ID,'moved':null}",
        "{'id':ID,'answer':'ok','pick':0,'moved':1}",
    ]);
    let mut seen = Vec::new();
    assert_eq!(p.radio_live(&r, &mut |i| seen.push(i)), Answer::Ok(0));
    assert_eq!(seen, [1, 0, 2]);
    assert_eq!(told(&p)[0], "radio 1");
    assert_eq!(told(&p)[1..], ["error 1: bad field moved"; 3]);
    assert_eq!(p.wire.messages()[0].get("live"), Some(&Value::Bool(true)));
    // Not live: moved is no answer.
    let mut p = pipe(&["{'id':ID,'moved':1}", BACK]);
    assert_eq!(p.radio(&r), Answer::Back);
    assert_eq!(told(&p), ["radio 1", "error 1: bad field moved"]);
}

#[test]
fn choose_takes_typed_text_before_the_row() {
    // autorewritten
    let ch = choose();
    let typed = |s: &str| Answer::Ok(Chosen::Typed(s.into()));
    let widest = "\u{e9}".repeat(INPUT_MAX);
    for (payload, want) in [
        // Its controls dropped, its spaces kept.
        (
            r"'typed':' sftp://nas/\u0007r ','pick':1",
            typed(" sftp://nas/r "),
        ),
        // Whatever the row is.
        ("'typed':'x','pick':9", typed("x")),
        ("'typed':'  ','pick':1", Answer::Ok(Chosen::Row(1))),
        (r"'typed':'\u0007','pick':0", Answer::Ok(Chosen::Row(0))),
        // Characters are counted, not bytes, and no control.
        (&format!(r"'typed':'\t{widest}'"), typed(&widest)),
    ] {
        assert_eq!(pipe(&[ok(payload)]).choose(&ch), want, "{payload}");
    }
    assert_eq!(pipe(&[BACK]).choose(&ch), Answer::Back);

    let mut p = pipe(&[
        ok("'typed':''"),
        ok("'pick':null"),
        ok("'typed':' ','pick':null"),
        ok("'typed':' ','pick':2"),
        ok("'x':1"),
        ok(&format!("'typed':'{widest}x','pick':0")),
        ok("'typed':null,'pick':0"),
        ok("'pick':0"),
    ]);
    assert_eq!(p.choose(&ch), Answer::Ok(Chosen::Row(0)));
    let none = "refused 1: Pick one first: move to it with the arrows.";
    let want = [
        "choose 1",
        none,
        none,
        none,
        "error 1: bad field pick",
        "error 1: bad field pick",
        "error 1: bad field typed",
        "error 1: bad field typed",
    ];
    assert_eq!(told(&p), want);
    assert_eq!(p.wire.messages()[0].get_str("value"), Some("sftp://x"));
}

#[test]
fn input_drops_controls_and_holds_to_its_max() {
    // autorewritten
    let mut i = Input::new(c("Address"), o("Type it."));
    i.max = 5;
    i.label = Some((o("To make it, type YES:"), 5));
    let mut p = pipe(&[
        ok("'text':'abcdef'"),
        ok("'x':1"),
        ok("'text':5"),
        ok(r"'text':'\u00e9\tb\u001bcde'"),
    ]);
    assert_eq!(p.input(&i), Answer::Ok("\u{e9}bcde".into()));
    assert_eq!(told(&p)[1..], ["error 1: bad field text"; 3]);
    let v = &p.wire.messages()[0];
    assert_eq!(v.get_u64("max"), Some(5));
    assert_eq!(v.get_arr("label").unwrap()[1], Value::UInt(5));
    // No dialog's own max goes past INPUT_MAX.
    i.max = INPUT_MAX + 9;
    let widest = "x".repeat(INPUT_MAX);
    let mut p = pipe(&[
        ok(&format!("'text':'{widest}x'")),
        ok(&format!("'text':'{widest}'")),
    ]);
    assert_eq!(p.input(&i), Answer::Ok(widest));
    assert_eq!(told(&p), ["input 1", "error 1: bad field text"]);
}

#[test]
fn a_password_and_a_passphrase_come_back_as_secrets() {
    // autorewritten
    let mut p = pipe(&[ok("'x':1"), ok("'secret':'correct horse'")]);
    let a = p.password(&password()).map(|s| clear(&s));
    assert_eq!(a, Answer::Ok("correct horse".into()));
    assert_eq!(told(&p), ["password 1", "error 1: bad field secret"]);

    let mut p = pipe(&[
        ok("'secrets':['a']"),
        ok("'secrets':['a','a','a']"),
        ok("'x':1"),
        ok(r"'secrets':['a\u00e9','b']"),
    ]);
    let a = p.passphrase(&passphrase());
    let a = a.map(|v| v.iter().map(clear).collect::<Vec<_>>());
    assert_eq!(a, Answer::Ok(vec!["a\u{e9}".into(), "b".into()]));
    assert_eq!(told(&p)[1..], ["error 1: bad field secrets"; 3]);
}

/// A pasted password past secret::CAP is a person's answer: refused, the
/// dialog kept, no fault counted.
#[test]
fn a_secret_past_its_cap_is_refused_not_a_fault() {
    // autorewritten
    let big = r"\u00e9".repeat(CAP / 2 + 1);
    let refused = format!("refused 1: That is too long: at most {CAP} bytes.");

    let mut p = pipe(&[ok(&format!("'secret':'{big}'")), ok("'secret':'fits'")]);
    let a = p.password(&password()).map(|s| clear(&s));
    assert_eq!(a, Answer::Ok("fits".into()));
    assert_eq!(told(&p), ["password 1", &refused]);

    // Before their count is looked at.
    let mut p = pipe(&[
        ok(&format!("'secrets':['a','{big}']")),
        ok(&format!("'secrets':['{big}']")),
        ok("'secrets':['a','a']"),
    ]);
    assert!(matches!(p.passphrase(&passphrase()), Answer::Ok(_)));
    assert_eq!(told(&p), ["passphrase 1", &refused, &refused]);
    assert!(p.buffer_is_zero());

    let mut p = pipe(&[ok(&format!("'secrets':['{big}']")), BACK.into()]);
    assert!(matches!(p.words(&words()), Answer::Back));
    assert_eq!(told(&p), ["words 1", &refused]);
}

#[test]
fn words_follow_the_word_widgets_rules() {
    // autorewritten
    let w = words();
    // Four letters are enough, in either case.
    let short = WORDS.map(|x| &x[..x.len().min(4)]);
    let upper = short.map(str::to_uppercase);
    let upper = upper.each_ref().map(String::as_str);
    for typed in [WORDS, short, upper] {
        let a = pipe(&[ok_words(&typed)]).words(&w).map(|s| clear(&s));
        assert_eq!(a, Answer::Ok(WORDS.join(" ")));
    }

    let not_listed = |n: usize| format!("refused 1: Word {n} isn't one of the recovery words.");
    let empty = |n: usize| format!("refused 1: Type all 12 words first: word {n} is empty.");
    // Not the TUI's "(tha: thank, that)": no letters of the key go back.
    let partial = |n: usize| format!("refused 1: Word {n}: type more of it.");
    let bad = || "error 1: bad field secrets".to_string();
    // The words typed in place of the right ones (numbered from 1).
    let cases: [(&[(usize, &str)], String); 11] = [
        (&[(3, "xyzq")], not_listed(3)),
        (&[(1, "")], empty(1)),
        (&[(11, "tha")], partial(11)),
        (&[(6, "sausagess")], not_listed(6)),
        // Too long, though its first 8 letters are a word.
        (&[(6, "abstracts")], not_listed(6)),
        (&[(2, "w1nner")], bad()),
        // A character no GUI sends is a fault before any word is judged,
        // but for an earlier one that is too long.
        (&[(1, ""), (5, "wav3")], bad()),
        (&[(5, "waveswaves1")], bad()),
        // Else, with none too long, the first word at fault is the one named.
        (&[(4, "xyzq"), (11, "tha")], not_listed(4)),
        (&[(4, ""), (11, "tha")], empty(4)),
        (&[(4, "tha"), (11, "")], partial(4)),
    ];
    for (wrong, want) in cases {
        let mut typed = WORDS;
        for (n, word) in wrong {
            typed[n - 1] = word;
        }
        // The dialog stays, for the right ones.
        let mut p = pipe(&[ok_words(&typed), ok_words(&WORDS)]);
        let a = p.words(&w).map(|s| clear(&s));
        assert_eq!(a, Answer::Ok(WORDS.join(" ")), "{wrong:?}");
        assert_eq!(told(&p), ["words 1", &want], "{wrong:?}");
    }

    let mut p = pipe(&[ok_words(&WORDS[..11]), ok("'x':1")]);
    assert!(matches!(p.words(&w), Answer::Quit));
    assert_eq!(told(&p), ["words 1", &bad(), &bad()]);
    let v = &p.wire.messages()[0];
    assert_eq!(v.get_arr("list").unwrap().len(), bip39::list().len());
    let sizes = ["count", "unique", "word_max"].map(|k| v.get_u64(k).unwrap());
    assert_eq!(sizes, [12, 4, 8]);
}

#[test]
fn a_question_answers_yes_or_no() {
    let mut q = Question::new(c("Sure?"), o("Go on?"));
    q.buttons = vec![Button::back()];
    q.no_first = true;
    assert_eq!(pipe(&[ok("'yes':false")]).yes_no(&q), Answer::Ok(false));
    assert_eq!(pipe(&[BACK]).yes_no(&q), Answer::Back);
    let mut p = pipe(&[ok("'yes':'no'"), ok("'x':1"), ok("'yes':true")]);
    assert_eq!(p.yes_no(&q), Answer::Ok(true));
    assert_eq!(told(&p)[1..], ["error 1: bad field yes"; 2]);
}

#[test]
fn a_view_and_a_message() {
    // autorewritten
    let ok = "{'id':ID,'answer':'ok'}";
    let shell = "{'id':ID,'answer':'shell'}";
    let v = TextView::new(c("The log"), vec![o("line 1"), o("line 2")]);
    let mut p = pipe(&[BACK, ok]);
    assert_eq!(p.view(&v), Answer::Ok(()));
    assert_eq!(told(&p), ["view 1", "error 1: bad field answer"]);
    assert_eq!(p.wire.messages()[0].get_arr("lines").unwrap().len(), 2);

    // Back without a Back button, a shell without a Shell.
    let mut msg = message();
    let mut p = pipe(&[BACK, shell, ok]);
    assert_eq!(p.message(&msg), Answer::Ok(()));
    assert_eq!(told(&p)[1..], ["error 1: bad field answer"; 2]);
    // Esc is Back where the message says so.
    msg.esc_back = true;
    assert_eq!(pipe(&[BACK]).message(&msg), Answer::Back);
}

#[test]
fn a_view_past_four_mib_keeps_its_last_lines() {
    // autorewritten
    let sent = |lines: Vec<Clean>| {
        let l = enc::line(enc::view(1, &TextView::new(c("The log"), lines)));
        assert!(l.len() <= wire::OUT_MAX, "{}", l.len());
        json::parse(l.trim_end()).unwrap()
    };
    let long = |i: usize| Clean::line(&format!("{i:05} {}", "x".repeat(300)), 512);
    let got = sent((0..20_000).map(long).collect());
    let lines: Vec<&str> = got
        .get_arr("lines")
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap())
        .collect();
    // "(N earlier lines left out ...".
    let left = lines[0].split(' ').next().unwrap();
    let left: usize = left.trim_start_matches('(').parse().unwrap();
    assert!(left > 0 && left + lines.len() - 1 == 20_000, "{left}");
    assert!(lines.last().unwrap().starts_with("19999 "));
    // A small one is sent whole.
    assert_eq!(sent(vec![o("a")]).get_arr("lines").unwrap().len(), 1);
}

#[test]
fn review_keeps_typed_on_every_answer_and_refuses_what_doesnt_match() {
    // autorewritten
    let r = review();
    let commands = "{'id':ID,'answer':'button','n':3,'typed':['f3a9c1','77ab']}";
    let mut typed = vec!["f3 a9 c1".to_string(), String::new()];
    let mut p = pipe(&[commands]);
    assert_eq!(p.review(&r, &mut typed), Answer::Button(3));
    assert_eq!(typed, ["f3a9c1", "77ab"]);
    let v = &p.wire.messages()[0];
    let came_in = Value::Arr(vec!["f3 a9 c1".into(), "".into()]);
    assert_eq!(v.get("typed"), Some(&came_in));
    assert_eq!(
        v.get_arr("rows").unwrap()[0].get_str("expect"),
        Some("F3A9C1")
    );

    let mut p = pipe(&[
        ok("'typed':['f3a9c1','77ab']"),
        ok("'typed':['x','y']"),
        ok(r"'typed':['F3A9C1',' 77 ab 01\u0000']"),
    ]);
    assert_eq!(p.review(&r, &mut typed), Answer::Ok(()));
    assert_eq!(typed, ["F3A9C1", " 77 ab 01"]);
    assert_eq!(
        told(&p),
        [
            "review 1",
            "refused 1: Row ERASED  2.00 TB  WD20  77AB01 isn't confirmed.",
            // The first row that doesn't match.
            "refused 1: Row ERASED  1.00 TB  CT1000  2318E6F3A9C1 isn't confirmed.",
        ]
    );

    // Blocked, whatever the rows say; what was typed is kept all the same.
    let mut blocked = review();
    blocked.blocked = Some(o("The plan has a problem."));
    let mut p = pipe(&[ok("'typed':['f3a9c1','77ab01']"), ok("'typed':['x','y']")]);
    assert_eq!(p.review(&blocked, &mut typed), Answer::Quit);
    assert_eq!(told(&p)[1..], ["refused 1: The plan has a problem."; 2]);
    assert_eq!(typed, ["x", "y"]);
    // Back is still an answer, and keeps it too.
    let back = "{'id':ID,'answer':'back','typed':['','z']}";
    assert_eq!(pipe(&[back]).review(&blocked, &mut typed), Answer::Back);
    assert_eq!(typed, ["", "z"]);
}

#[test]
fn a_review_answer_without_good_typed_is_bad_and_changes_nothing() {
    // autorewritten
    let r = review();
    let mut typed = vec!["kept".to_string(), "too".to_string()];
    let widest = "\u{e9}".repeat(INPUT_MAX);
    let mut p = pipe(&[
        "{'id':ID,'answer':'ok'}",
        BACK,
        "{'id':ID,'answer':'button','n':3}",
        &ok("'typed':['F3A9C1']"),
        &ok("'typed':['F3A9C1','77AB01','']"),
        &ok("'typed':[1,2]"),
        &ok(&format!("'typed':['F3A9C1','{widest}x']")),
        "{'id':ID,'answer':'quit','typed':['x','y']}",
    ]);
    assert_eq!(p.review(&r, &mut typed), Answer::Quit);
    assert_eq!(p.end(), Some(End::Quit));
    assert_eq!(told(&p)[1..], ["error 1: bad field typed"; 7]);
    assert_eq!(typed, ["kept", "too"]);
    // The most a field takes is taken.
    let back = format!("{{'id':ID,'answer':'back','typed':['','{widest}']}}");
    assert_eq!(pipe(&[back]).review(&r, &mut typed), Answer::Back);
    assert_eq!(typed, ["", &widest]);
}

#[test]
fn cycle_answers_a_choice_a_row() {
    // autorewritten
    let mut p = pipe(&[
        // The second row has one choice only.
        ok("'choices':[1,1]"),
        ok("'choices':[1]"),
        ok("'choices':[1,0,0]"),
        ok("'choices':[-1,0]"),
        ok("'choices':['1','0']"),
        ok("'choices':1"),
        ok("'choices':[1,0]"),
    ]);
    assert_eq!(p.cycle(&cycle()), Answer::Ok(vec![1, 0]));
    assert_eq!(told(&p)[0], "cycle 1");
    assert_eq!(told(&p)[1..], ["error 1: bad field choices"; 6]);
}

#[test]
fn the_pipe_is_a_full_screen() {
    assert!(pipe_of(vec![]).full_screen());
}

// Progress.

#[test]
fn progress_ticks_only_on_change_and_never_after_done() {
    // autorewritten
    let stage = |text: &str, pct: u8, next_ms: u64| Tick::At {
        text: Some(o(text)),
        pct: Some(pct),
        line: o("2 GB"),
        next_ms,
    };
    let mut p = pipe_of(vec![]);
    let (mut tick, asked) = ticks(vec![
        at(10, "1 GB", 500),
        at(10, "1 GB", 500),
        at(10, "2 GB", 500),
        // The dialog's own text is on the screen already.
        stage("Stage 1 of 3", 10, 500),
        stage("Stage 1 of 3", 20, 500),
        stage("Stage 2 of 3", 20, 300),
        stage("Stage 2 of 3", 20, 300),
    ]);
    assert_eq!(p.progress(&progress(), &mut tick), Answer::Ok(()));
    assert_eq!(asked.get(), 8, "seven ticks and the Done");
    let sent = &p.wire.sent;
    assert_eq!(
        sent[1..],
        [
            r#"{"type":"tick","id":1,"text":null,"pct":10,"line":"1 GB"}"#,
            r#"{"type":"tick","id":1,"text":null,"pct":10,"line":"2 GB"}"#,
            r#"{"type":"tick","id":1,"text":null,"pct":20,"line":"2 GB"}"#,
            r#"{"type":"tick","id":1,"text":"Stage 2 of 3","pct":20,"line":"2 GB"}"#,
            r#"{"type":"tick","id":1,"done":true}"#,
        ]
    );
    let v = &p.wire.messages()[0];
    assert_eq!(v.get_arr("hidden").unwrap()[0].get_str("key"), Some("l"));
    assert_eq!(p.wire.now, 3100);
    let mut waits = p.wire.waits.iter();
    assert!(
        waits.all(|w| w.is_some_and(|w| w <= 500)),
        "{:?}",
        p.wire.waits
    );
}

#[test]
fn progress_takes_an_answer_between_ticks_at_once() {
    // autorewritten
    let p0 = progress();
    let log = "{'id':1,'answer':'button','n':7}";
    let mut p = pipe_of(vec![In::After(1200), gui_line(log)]);
    let (mut tick, asked) = ticks(vec![at(1, "a", 1000), at(2, "b", 1000), at(3, "c", 1000)]);
    assert_eq!(p.progress(&p0, &mut tick), Answer::Button(7));
    assert_eq!((asked.get(), p.wire.now), (2, 1200));

    // A stop drawn as a button, and an ok with no ok button is an error.
    let mut p = pipe_of_lines(&[
        "{'id':1,'answer':'ok'}\n{'id':1,'moved':0}\njunk\n{'id':1,'answer':'button','n':8}",
    ]);
    let (mut tick, _) = ticks(vec![at(1, "a", 0)]);
    assert_eq!(p.progress(&p0, &mut tick), Answer::Button(8));
    let want = [
        "error 1: bad field answer",
        "error 1: bad field moved",
        "error 1: not json",
    ];
    assert_eq!(told(&p)[2..], want);
    let mut with_ok = progress();
    with_ok.buttons.push(Button::ok());
    let mut p = pipe_of_lines(&["{'id':1,'answer':'ok'}"]);
    let (mut tick, asked) = ticks(vec![at(1, "a", 0)]);
    assert_eq!(p.progress(&with_ok, &mut tick), Answer::Ok(()));
    assert_eq!(asked.get(), 1);
}

#[test]
fn a_progress_wait_is_at_least_tick_min_ms() {
    let mut p = pipe_of(vec![]);
    let (mut tick, _) = ticks(vec![at(1, "a", 0), at(2, "a", 0)]);
    let bare = Progress::new(c("x"), o(""));
    assert_eq!(p.progress(&bare, &mut tick), Answer::Ok(()));
    assert_eq!(p.wire.now, 2 * TICK_MIN_MS);
}

/// Three lines come at once, just as the second tick is due: the first is
/// read, then the tick goes before the next one, so a GUI that never stops
/// talking can't hold the ticks up.
#[test]
fn a_due_tick_goes_before_a_waiting_line() {
    // autorewritten
    let lines =
        "{'id':0,'answer':'ok'}\n{'id':1,'answer':'back'}\n{'id':1,'answer':'button','n':8}";
    let mut p = pipe_of(vec![In::After(500), gui_line(lines)]);
    let (mut tick, asked) = ticks(vec![at(1, "a", 500), at(2, "b", 500), at(3, "c", 500)]);
    assert_eq!(p.progress(&progress(), &mut tick), Answer::Button(8));
    assert_eq!((asked.get(), p.wire.now), (2, 500));
    let want = [
        "progress 1",
        "tick 1",
        "tick 1",
        "error 1: bad field answer",
    ];
    assert_eq!(told(&p), want);
}

#[test]
fn a_signal_or_an_eof_ends_progress_with_quit() {
    // autorewritten
    for (last, end) in [(In::Signal, End::Signal), (In::Eof, End::Eof)] {
        let mut p = pipe_of(vec![In::After(700), last]);
        let (mut tick, asked) = ticks(vec![at(1, "a", 500); 9]);
        assert_eq!(p.progress(&progress(), &mut tick), Answer::Quit);
        assert_eq!((p.end(), asked.get()), (Some(end), 2));
        // And every later dialog quits at once, sending nothing.
        assert_eq!(p.menu(&menu()), Answer::Quit);
        assert_eq!(p.progress(&progress(), &mut tick), Answer::Quit);
        assert_eq!(asked.get(), 2);
        assert_eq!(told(&p), ["progress 1", "tick 1"]);
    }
}

#[test]
fn a_tick_that_cant_be_written_ends_progress_with_quit() {
    // The first tick, then the Done.
    for writes in [1, 2] {
        let mut p = pipe_of(vec![]);
        p.wire.writes_left = Some(writes);
        let (mut tick, asked) = ticks(vec![at(1, "a", 500)]);
        assert_eq!(p.progress(&progress(), &mut tick), Answer::Quit);
        assert_eq!((p.end(), asked.get()), (Some(End::Epipe), writes));
    }
}

// Ids, faults and endings.

#[test]
fn answers_no_one_could_give_are_errors_and_the_dialog_stays() {
    // autorewritten
    // One answer, then a good one.
    let good = "{'id':ID,'answer':'ok','pick':0}";
    for (answer, why) in [
        ("{'id':ID,'answer':'ok','pick':2}", "bad field pick"),
        ("{'id':ID,'answer':'ok','pick':-1}", "bad field pick"),
        ("{'id':ID,'answer':'ok','pick':'1'}", "bad field pick"),
        ("{'id':ID,'answer':'ok'}", "bad field pick"),
        ("{'id':ID,'answer':'button','n':9}", "bad field n"),
        ("{'id':ID,'answer':'button','n':-1}", "bad field n"),
        ("{'id':ID,'answer':'button'}", "bad field n"),
        ("{'id':ID,'answer':'plain'}", "unknown answer"),
        ("{'id':ID}", "bad field answer"),
        ("{'answer':'ok','pick':1}", "bad field id"),
        ("{'id':-1,'answer':'ok','pick':1}", "bad field id"),
        ("{'id':'1','answer':'ok','pick':1}", "bad field id"),
        ("{'id':2,'answer':'ok','pick':1}", "wrong id"),
        // The first thing wrong is the one named: an answer that is no
        // string, then the id, then the rest.
        ("{'id':99,'answer':1}", "bad field answer"),
        ("{'answer':null}", "bad field answer"),
        ("{'answer':'plain'}", "bad field id"),
        ("{'id':99,'answer':'plain'}", "wrong id"),
        ("{'id':99,'moved':1}", "wrong id"),
    ] {
        let mut p = pipe(&[answer, good]);
        assert_eq!(p.menu(&menu()), Answer::Ok(0), "{answer}");
        assert_eq!(told(&p), ["menu 1", &format!("error 1: {why}")], "{answer}");
        let note = format!("bko-rescue: --ui=pipe: an answer to dialog 1 not taken: {why}");
        assert_eq!(p.wire.notes, [note], "{answer}");
    }
    // A button's number where no button has one.
    let mut p = pipe(&["{'id':ID,'answer':'button','n':1}", good]);
    assert_eq!(p.message(&message()), Answer::Ok(()));
    assert_eq!(told(&p), ["message 1", "error 1: bad field n"]);
}

#[test]
fn stale_ids_are_dropped_with_their_id_only() {
    // autorewritten
    let m = menu();
    let stale_then_back =
        "{'id':1,'answer':'ok','pick':1}\n{'id':1,'moved':7}\n{'id':ID,'answer':'back'}";
    let mut p = pipe(&["{'id':ID,'answer':'ok','pick':0}", stale_then_back]);
    assert_eq!(p.menu(&m), Answer::Ok(0));
    assert_eq!(p.menu(&m), Answer::Back);
    assert_eq!(told(&p), ["menu 1", "menu 2"]);
    let note = "bko-rescue: --ui=pipe: an answer to dialog 1, which has ended, dropped";
    assert_eq!(p.wire.notes, [note; 2]);
}

#[test]
fn malformed_and_oversized_lines_are_errors_and_the_dialog_stays() {
    // autorewritten
    let mut long = vec![b'{'; IN_MAX + 5];
    long.push(b'\n');
    let mut p = pipe_of(vec![
        In::Bytes(long),
        In::Bytes(b"\xff\xfe\n".to_vec()),
        gui_line("[1]\n"),
        gui_line("{'id':1,'id':1}"),
        // Half a line, then the rest.
        In::Bytes(b"{\"id\":1,\"ans".to_vec()),
        In::After(5),
        In::Bytes(b"wer\":\"ok\",\"pick\":1}\n".to_vec()),
    ]);
    assert_eq!(p.menu(&menu()), Answer::Ok(1));
    let want = [
        "menu 1",
        "error 1: too long",
        "error 1: not utf-8",
        "error 1: not json",
        "error 1: not json",
        "error 1: bad field id",
    ];
    assert_eq!(told(&p), want);
    assert!(p.buffer_is_zero());
    let mut waits = p.wire.waits.iter();
    assert!(waits.all(Option::is_none), "a dialog waits for ever");
}

/// Seven faults, `line`, and as many faults again as `more`: whether the
/// session is still there for a last good answer.
fn survives(line: &str, more: usize) -> bool {
    // autorewritten
    let mut lines = vec!["junk"; 7];
    lines.push(line);
    lines.extend(vec!["junk"; more]);
    lines.push("{'id':1,'answer':'ok','pick':0}");
    let mut p = pipe_of_lines(&lines);
    let a = p.radio_live(&radio(), &mut |_| ());
    let faults = told(&p).iter().filter(|m| m.starts_with("error")).count();
    if a == Answer::Ok(0) {
        assert_eq!((p.end(), faults), (None, 7 + more));
        return true;
    }
    assert_eq!((a, p.end()), (Answer::Quit, Some(End::Faults)));
    let bye = r#"{"type":"bye","why":"faults","code":3}"#;
    assert_eq!(p.wire.sent.last().unwrap(), bye);
    assert_eq!(p.menu(&menu()), Answer::Quit);
    false
}

#[test]
fn eight_faults_in_a_row_end_it_and_what_a_person_does_resets_the_count() {
    // autorewritten
    for line in [
        "{'id':1,'answer':'ok','pick':null}",
        "{'id':1,'answer':'ok','pick':2}",
        "{'id':1,'moved':1}",
    ] {
        assert!(survives(line, 7), "{line}");
        assert!(!survives(line, 8), "{line}");
    }
    // A stale line is no fault, and no reset.
    assert!(survives("{'id':0,'answer':'back'}", 0));
    assert!(!survives("{'id':0,'answer':'back'}", 1));
    // A move to a row that isn't there is itself the eighth fault.
    assert!(!survives("{'id':1,'moved':9}", 0));

    // An answer resets it for the next dialog.
    let mut lines = vec!["junk"; 7];
    lines.push("{'id':1,'answer':'back'}");
    lines.extend(["junk"; 7]);
    lines.push("{'id':2,'answer':'back'}");
    let mut p = pipe_of_lines(&lines);
    assert_eq!(p.menu(&menu()), Answer::Back);
    assert_eq!(p.menu(&menu()), Answer::Back);
}

#[test]
fn eof_epipe_and_quit_end_this_dialog_and_every_later_one() {
    // autorewritten
    let m = menu();
    // quit is taken whatever its id, or with none.
    for (last, end) in [
        (In::Eof, End::Eof),
        (In::Signal, End::Signal),
        (gui_line("{'id':77,'answer':'quit'}"), End::Quit),
        (gui_line("{'answer':'quit'}"), End::Quit),
    ] {
        let mut p = pipe_of(vec![last]);
        assert_eq!(p.menu(&m), Answer::Quit);
        assert_eq!(p.end(), Some(end));
        assert_eq!(p.menu(&m), Answer::Quit);
        assert!(!p.shell());
        // The bye still goes.
        p.bye("quit", 0);
        assert_eq!(told(&p), ["menu 1", "bye: quit"]);
        assert_eq!(p.end(), Some(end));
        assert!(p.wire.notes.is_empty());
    }

    let mut p = pipe_of_lines(&["{'id':1,'answer':'ok','pick':0}"]);
    p.wire.writes_left = Some(1);
    assert_eq!(p.menu(&m), Answer::Ok(0));
    assert_eq!(p.menu(&m), Answer::Quit);
    assert_eq!(p.end(), Some(End::Epipe));
    // Nothing more is written, were the pipe there again.
    p.wire.writes_left = None;
    assert_eq!(p.message(&message()), Answer::Quit);
    p.bye("quit", 0);
    assert_eq!(told(&p), ["menu 1"]);
}

#[test]
fn a_write_that_fails_in_a_dialog_ends_it() {
    // autorewritten
    // A refusal that can't be written, and an error.
    for answer in ["{'id':1,'answer':'ok','pick':null}", "junk"] {
        let mut p = pipe_of_lines(&[answer, "{'id':1,'answer':'ok','pick':0}"]);
        p.wire.writes_left = Some(1);
        assert_eq!(p.radio(&radio()), Answer::Quit, "{answer}");
        assert_eq!(p.end(), Some(End::Epipe), "{answer}");
    }
    // Where the eighth error can't be written, it ended because the GUI is
    // gone; where only the bye after it can't, because of the faults.
    for (writes, end) in [(8, End::Epipe), (9, End::Faults)] {
        let mut p = pipe_of_lines(&["junk"; 9]);
        p.wire.writes_left = Some(writes);
        assert_eq!(p.menu(&menu()), Answer::Quit);
        assert_eq!(p.end(), Some(end));
        assert_eq!((p.wire.sent.len(), p.wire.notes.len()), (writes, 8));
    }
}

#[test]
fn the_shell_notice_waits_for_any_answer() {
    // autorewritten
    let mut p = pipe(&[
        "{'id':ID,'answer':'back'}",
        "{'id':ID,'answer':'ok'}",
        "{'id':ID,'answer':'shell'}",
        "{'id':ID,'answer':'button','n':1}",
        "{'id':ID,'answer':'back'}",
        "{'id':ID,'answer':'quit'}",
    ]);
    assert_eq!(p.menu(&menu()), Answer::Back);
    assert!(p.shell());
    assert!(p.shell());
    assert!(p.shell());
    assert!(!p.shell());
    assert_eq!(p.wire.sent[1], r#"{"type":"shell","id":2}"#);
    let want = ["shell 3", "shell 4", "error 4: bad field n", "shell 5"];
    assert_eq!(told(&p)[2..], want);
}

// The handshake.

#[test]
fn the_handshake() {
    // autorewritten
    // What comes after the GUI's hello waits for the first dialog.
    let early = format!("{HELLO}\n{{'id':1,'answer':'back'}}");
    let mut p = pipe_of(vec![gui_line(&early)]);
    assert_eq!(p.hello(true, "0.1.0", "linux"), Hello::Ok);
    assert_eq!(
        p.wire.sent,
        [
            r#"{"bko_rescue_ui":1,"type":"hello","program":"bko-rescue","version":"0.1.0","dry_run":true,"os":"linux"}"#
        ]
    );
    assert!(!p.buffer_is_zero() && p.buffer_tail_is_zero());
    assert_eq!(p.menu(&menu()), Answer::Back);
    assert!(p.buffer_is_zero());
    assert_eq!(told(&p), ["hello", "menu 1"]);
    assert!(p.wire.notes.is_empty());
}

#[test]
fn a_handshake_that_fails_says_why_and_bye() {
    // autorewritten
    let none = "no hello from the GUI in 10 s";
    let not_one = "the GUI's first line isn't a hello";
    let other = "the GUI speaks another version";
    let half = |s: &str| In::Bytes(s.replace('\'', "\"").into_bytes());
    let (start, rest) = HELLO.split_at(20);
    for (inbox, why) in [
        (vec![gui_line(&HELLO.replace(":1,", ":2,"))], other),
        (vec![gui_line(&HELLO.replace(":1,", ":'1',"))], other),
        (vec![gui_line("{'type':'hello'}")], other),
        (vec![gui_line("{'id':1,'answer':'ok'}")], not_one),
        (vec![gui_line("{'bko_rescue_ui':2,'type':'menu'}")], not_one),
        (vec![gui_line("hello")], not_one),
        (vec![In::Eof], "the GUI went before its hello"),
        (vec![], none),
        (vec![In::After(HELLO_MS + 1), gui_line(HELLO)], none),
        // The ten seconds are for the whole line.
        (
            vec![
                In::After(6000),
                half(start),
                In::After(6000),
                gui_line(rest),
            ],
            none,
        ),
    ] {
        let mut p = pipe_of(inbox);
        assert_eq!(p.hello(false, "0.1.0", "linux"), Hello::Failed, "{why}");
        assert_eq!(p.end(), Some(End::Version));
        let bye = r#"{"type":"bye","why":"version","code":3,"want":1}"#;
        assert_eq!(p.wire.sent[1..], [bye], "{why}");
        let note = format!("bko-rescue: --ui=pipe: {why}; this bko-rescue speaks version 1");
        assert_eq!(p.wire.notes, [note]);
        assert!(why != none || p.wire.now == 10_000, "{}", p.wire.now);
    }
}

#[test]
fn a_handshake_cut_short_says_nothing() {
    // autorewritten
    let mut p = pipe_of(vec![In::After(10), In::Signal]);
    assert_eq!(p.hello(false, "0.1.0", "linux"), Hello::Signal);
    assert_eq!(p.end(), Some(End::Signal));
    assert_eq!((told(&p).len(), p.wire.notes.len()), (1, 0));
    // The GUI gone before our hello, and before our bye.
    for (writes, end, notes) in [(0, End::Epipe, 0), (1, End::Version, 1)] {
        let mut p = pipe_of_lines(&["junk"]);
        p.wire.writes_left = Some(writes);
        assert_eq!(p.hello(false, "0.1.0", "linux"), Hello::Failed);
        assert_eq!((p.end(), p.wire.notes.len()), (Some(end), notes));
    }
}

#[test]
fn a_failed_handshake_exits_3_before_any_session() {
    // autorewritten
    let mut p = pipe_of_lines(&["{}"]);
    let opts = crate::app::Opts {
        holt: None,
        rustic: "rustic-bko".into(),
        dry_run: false,
    };
    let mut asked = false;
    let base = || {
        asked = true;
        Err("no".into())
    };
    let code = run::session(&mut p, opts, base, crate::term::profile::Os::Linux);
    assert_eq!((code, asked), (run::EXIT_PROTOCOL, false));
}

// Secrets.

#[test]
fn a_secret_is_never_in_a_message_or_a_stderr_line() {
    // autorewritten
    let twice = format!("'secrets':['{CANARY}','{CANARY}']");
    let once = format!("'secret':'{CANARY}'");
    let twelve = |first: &str| ok_words(&[&[first], &["x"; 11][..]].concat());
    // Partial: the TUI would say "(hun: hundred, hungry, hunt)".
    let mut partial = WORDS;
    partial[0] = "hun";
    let mut p = pipe(&[
        // The passphrase, in an error's path.
        ok(&format!("'secrets':['{CANARY}']")),
        ok(&format!("{once},'pick':'{CANARY}'")),
        ok(&format!("{twice},'x':'{}'", "y".repeat(IN_MAX))),
        ok(&format!("{twice},'x':{{'{CANARY}':1}}")),
        ok(&twice),
        // Two passwords, in an error's and a refusal's.
        ok(&once),
        ok(&format!("{once},{once}")),
        ok(&format!("'secret':'{}'", CANARY.repeat(400))),
        ok(&once),
        // The words, in the same two.
        twelve(CANARY),
        twelve("hunter"),
        ok_words(&partial),
        BACK.into(),
        // The menu.
        ok(&format!("'pick':0,{once}")),
    ]);
    match p.passphrase(&passphrase()) {
        Answer::Ok(v) => assert!(v.iter().all(|s| clear(s) == CANARY)),
        a => panic!("{:?}", a.map(|_| ())),
    }
    for _ in 0..2 {
        let a = p.password(&password()).map(|s| clear(&s));
        assert_eq!(a, Answer::Ok(CANARY.into()));
    }
    assert_eq!(p.words(&words()).map(|_| ()), Answer::Back);
    assert_eq!(p.menu(&menu()), Answer::Ok(0));
    assert!(p.buffer_is_zero(), "the line buffer is wiped");

    let said = told(&p);
    assert!(said.iter().any(|m| m.starts_with("error")));
    assert!(said.iter().any(|m| m.starts_with("refused")));
    // The words message carries the whole list; nothing else names a word.
    let list = r#""type":"words""#;
    for l in p.wire.sent.iter().chain(&p.wire.notes) {
        assert!(!l.contains("hunter"), "{l}");
        assert!(!l.contains("hun") || l.contains(list), "{l}");
    }
}

// Every message, and any answer.

/// One message of each type, as encoded: the golden both sides read.
#[test]
fn every_message_type_matches_its_golden() {
    // autorewritten
    let mut m = menu();
    m.chrome = c("Which machine is this?").first();
    m.chrome.banner = o("DRY RUN: nothing will be written");
    m.notice = Some(o("Location needs a stick."));
    m.focus_button = Some(2);
    let mut r = radio();
    r.try_it = Some(o("Try it here:"));
    let found = vec![o("sftp://nas/backotter"), o("/media/usb")];
    let mut ch = Choose::new(
        c("Type a location"),
        o("Backups found here:"),
        found,
        Some(0),
    );
    ch.between = o("Or type one:");
    ch.value = "sftp://".into();
    let mut inp = Input::new(c("Make a partition table"), o("The disk has none."));
    inp.label = Some((o("To make it, type YES:"), 5));
    inp.max = 3;
    inp.notice = Some(o("Type YES, in capitals."));
    let pw = Password::new(c("The backup password"), o("The repository's password:"));
    let mut w = words();
    w.after = o("Space takes a completion.");
    let mut pp = Passphrase::new(
        c("Passphrase for / (LUKS)"),
        o("The old passphrase."),
        vec![o("Passphrase:")],
    );
    pp.notice = Some(o("They didn't match."));
    let mut q = Question::new(c("Restart?"), o("Restart now?"));
    q.no_first = true;
    q.esc_no = true;
    let mut msg = Message::new(
        c("Problem"),
        o("Something went wrong.\n\n  sda   ok\n  sdb   FAILED"),
    );
    msg.buttons
        .insert(0, Button::other("Fix it", Some('f'), 20));
    msg.focus = 1;
    let view = TextView::new(
        c("Commands"),
        vec![
            o("bko-holt plan --json"),
            o("bko-holt load --commit \"x\\y\""),
        ],
    );
    let mut rv = review();
    rv.notice = Some(o("Row 2 isn't confirmed."));
    let stage = Tick::At {
        text: Some(o("Stage 2 of 3")),
        pct: Some(42),
        line: o("12.0 of 61.2 GB"),
        next_ms: 500,
    };
    let timer = Tick::At {
        text: None,
        pct: None,
        line: o("2:05"),
        next_ms: 500,
    };
    let messages = [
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
        enc::tick_of(11, &stage),
        enc::tick_of(11, &timer),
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
    let text: String = messages.into_iter().map(enc::line).collect();
    for l in text.lines() {
        json::parse(l).unwrap();
    }
    golden("tests/pipe-samples.jsonl", &text);
}

/// A good answer to dialog 1, broken in one of seven ways, or left whole.
fn mutate(rng: &mut Rng, good: &str) -> Vec<u8> {
    // autorewritten
    const BYTES: &[u8] = b"\0\xff\xc3\"\\{[]},:1-x \x7f";
    const VALUES: &[&str] = &[
        "99999999999999999999999",
        "-1",
        "1e9",
        "1.5",
        "null",
        "[[1]]",
        "{}",
        r#""\ud800""#,
        r#""\u0000""#,
        "true",
    ];
    const ANSWERS: &[&str] = &["'back'", "'shell'", "'button'", "'plain'", "'quit'", "null"];
    let mut b = good.as_bytes().to_vec();
    match rng.below(10) {
        0 => {
            let n = rng.below(80);
            b = (0..n).map(|_| rng.below(256) as u8).collect();
            b.retain(|&x| x != b'\n');
        }
        1 => b.truncate(rng.below(b.len() as u64 + 1) as usize),
        2 | 3 => {
            for _ in 0..=rng.below(4) {
                let at = rng.below(b.len() as u64) as usize;
                b[at] = *rng.pick(BYTES);
            }
        }
        4 => {
            let at = rng.below(b.len() as u64) as usize;
            b.splice(at..at, rng.pick(VALUES).bytes());
        }
        // An id from the future or a stale one, and other numbers with it.
        5 => {
            let other = if rng.below(2) == 0 { ":0" } else { ":2" };
            b = good.replace(":1", other).into_bytes();
        }
        6 => {
            let other = rng.pick(ANSWERS).replace('\'', "\"");
            b = good.replace("\"ok\"", &other).into_bytes();
        }
        7 if rng.below(20) == 0 => b = vec![b'x'; IN_MAX + rng.below(100) as usize],
        _ => {}
    }
    b
}

/// Whether an answer has the shape its dialog may give: Quit always, an
/// `Ok` as `ok` says, and else one of `others`.  Never Plain.
fn fits<T>(a: Answer<T>, others: &[Answer<()>], ok: impl FnOnce(T) -> bool) -> bool {
    match a {
        Answer::Quit => true,
        Answer::Ok(t) => ok(t),
        a => others.contains(&a.map(|_| ())),
    }
}

/// Random and broken answers against every dialog: no panic, every answer
/// of a good shape, the canary in no message or note, and nothing left in
/// the buffer past what waits.
#[test]
fn fuzz_answers_against_every_dialog() {
    // autorewritten
    /// Asks its dialog; whether the answer fits it.
    type Ask = Box<dyn Fn(&mut Pipe<Fake>) -> bool>;
    fn dialog(
        good: &[&str],
        ask: impl Fn(&mut Pipe<Fake>) -> bool + 'static,
    ) -> (Vec<String>, Ask) {
        let line = |s: &&str| s.replace("ID", "1").replace('\'', "\"");
        (good.iter().map(line).collect(), Box::new(ask))
    }
    use Answer::{Back, Button as Pressed, Shell};
    let field = |t: &str| t.chars().count() <= INPUT_MAX && !t.chars().any(char::is_control);
    let plain_ok = "{'id':ID,'answer':'ok'}";
    let to_radio = [
        "{'id':ID,'answer':'ok','pick':2}",
        "{'id':ID,'moved':1}",
        BACK,
    ];
    let mut ch = choose();
    ch.buttons.push(Button::shell());
    let dialogs = [
        dialog(
            &[
                "{'id':ID,'answer':'ok','pick':1}",
                "{'id':ID,'answer':'button','n':1}",
                "{'id':ID,'answer':'shell'}",
            ],
            |p| fits(p.menu(&menu()), &[Back, Shell, Pressed(1)], |i| i < 2),
        ),
        dialog(&to_radio, |p| fits(p.radio(&radio()), &[Back], |i| i < 2)),
        dialog(&to_radio, |p| {
            let mut moves = Vec::new();
            let a = p.radio_live(&radio(), &mut |i| moves.push(i));
            fits(a, &[Back], |i| i < 2) && moves.iter().all(|&i| i < 3)
        }),
        dialog(
            &[
                "{'id':ID,'answer':'ok','typed':'sftp://x'}",
                "{'id':ID,'answer':'ok','pick':null}",
            ],
            move |p| {
                fits(p.choose(&ch), &[Back, Shell], |chosen| match chosen {
                    Chosen::Row(i) => i < 2,
                    Chosen::Typed(t) => !t.trim().is_empty() && field(&t),
                })
            },
        ),
        dialog(&["{'id':ID,'answer':'ok','text':'abc'}"], move |p| {
            let d = Input::new(c("Input"), o(""));
            fits(p.input(&d), &[Back], |t| field(&t))
        }),
        dialog(&[&ok(&format!("'secret':'{CANARY}'"))], |p| {
            fits(p.password(&password()), &[Back], |s| s.len() <= CAP)
        }),
        dialog(&[&ok_words(&WORDS)], |p| {
            fits(p.words(&words()), &[Back], |s| {
                let s = clear(&s);
                let mut each = s.split(' ');
                s.split(' ').count() == 12 && each.all(|w| bip39::list().contains(&w))
            })
        }),
        dialog(&[&ok(&format!("'secrets':['{CANARY}','{CANARY}']"))], |p| {
            fits(p.passphrase(&passphrase()), &[Back], |v| v.len() == 2)
        }),
        dialog(&["{'id':ID,'answer':'ok','yes':true}"], |p| {
            let d = Question::new(c("Q"), o(""));
            fits(p.yes_no(&d), &[], |_| true)
        }),
        dialog(&[plain_ok], |p| fits(p.message(&message()), &[], |()| true)),
        dialog(&[plain_ok], |p| {
            let d = TextView::new(c("V"), vec![o("x")]);
            fits(p.view(&d), &[], |()| true)
        }),
        dialog(
            &[
                "{'id':ID,'answer':'ok','typed':['F3A9C1','77AB01']}",
                "{'id':ID,'answer':'button','n':3,'typed':['a','b']}",
            ],
            |p| {
                let d = review();
                let mut typed = vec![String::new(); 2];
                let a = p.review(&d, &mut typed);
                let mut rows = typed.iter().zip(&d.rows);
                typed.len() == 2
                    && fits(a, &[Back, Pressed(3)], |()| {
                        rows.all(|(t, row)| ui::matches(t, &row.expect))
                    })
            },
        ),
        dialog(&["{'id':ID,'answer':'ok','choices':[1,0]}"], |p| {
            fits(p.cycle(&cycle()), &[Back], |v| {
                v.len() == 2 && v[0] < 2 && v[1] < 1
            })
        }),
        dialog(&["{'id':ID,'answer':'button','n':7}"], |p| {
            let (mut tick, _) = ticks(vec![at(1, "a", 100); 3]);
            let a = p.progress(&progress(), &mut tick);
            fits(a, &[Pressed(7), Pressed(8)], |()| true)
        }),
    ];

    let mut rng = Rng::new(0x70_19e);
    for case in 0..fuzz_cases(100_000) / 10 {
        let kind = rng.below(dialogs.len() as u64) as usize;
        let (good, ask) = &dialogs[kind];
        let mut inbox = Vec::new();
        for _ in 0..=rng.below(4) {
            let good = rng.pick(good);
            let mut l = mutate(&mut rng, good);
            l.push(b'\n');
            inbox.push(In::Bytes(l));
        }
        if rng.below(2) == 0 {
            inbox.push(gui_line(rng.pick(good).as_str()));
        }
        inbox.push(match rng.below(2) {
            0 => In::Eof,
            _ => gui_line("{'answer':'quit'}"),
        });
        let mut p = pipe_of(inbox);
        p.wire.chunk = 1 + rng.below(64) as usize;
        assert!(
            ask(&mut p),
            "case {case}: kind {kind}: an answer of the wrong shape"
        );
        assert!(p.buffer_tail_is_zero(), "case {case}: bytes left behind");
        let mut said = p.wire.sent.iter().chain(&p.wire.notes);
        assert!(
            !said.any(|l| l.contains(CANARY)),
            "case {case}: the canary showed"
        );
    }
}
