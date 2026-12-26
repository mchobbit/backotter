//! The app under `--ui=pipe` (pipe/, docs/design/ui.md "bko-rescue-gui:
//! the pipe protocol and the skin"): the same flows as under the scripted
//! Ui, with a fake GUI that gives the same replies over the pipe, ask the
//! same dialogs in the same order and end the same way.  The scripted Ui
//! is made full screen, as the pipe is, so the app picks the same texts.

use super::*;
use crate::json::{self, Value};
use crate::pipe::wire::fake::{Fake, In};
use crate::pipe::Pipe;
use crate::ui::{Cycle, Passphrase, Review};

/// The scripted Ui, full screen as the pipe is.
struct Full(Scripted);

impl Ui for Full {
    fn menu(&mut self, d: &crate::ui::Menu) -> Answer<usize> {
        self.0.menu(d)
    }
    fn radio(&mut self, d: &Radio) -> Answer<usize> {
        self.0.radio(d)
    }
    fn input(&mut self, d: &Input) -> Answer<String> {
        self.0.input(d)
    }
    fn password(&mut self, d: &Password) -> Answer<crate::secret::Secret> {
        self.0.password(d)
    }
    fn yes_no(&mut self, d: &Question) -> Answer<bool> {
        self.0.yes_no(d)
    }
    fn message(&mut self, d: &Message) -> Answer<()> {
        self.0.message(d)
    }
    fn view(&mut self, d: &TextView) -> Answer<()> {
        self.0.view(d)
    }
    fn progress(&mut self, d: &Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
        self.0.progress(d, tick)
    }
    fn words(&mut self, d: &Words) -> Answer<crate::secret::Secret> {
        self.0.words(d)
    }
    fn full_screen(&self) -> bool {
        true
    }
    fn passphrase(&mut self, d: &Passphrase) -> Answer<Vec<crate::secret::Secret>> {
        self.0.passphrase(d)
    }
    fn review(&mut self, d: &Review, typed: &mut Vec<String>) -> Answer<()> {
        self.0.review(d, typed)
    }
    fn cycle(&mut self, d: &Cycle) -> Answer<Vec<usize>> {
        self.0.cycle(d)
    }
    fn choose(&mut self, d: &crate::ui::Choose) -> Answer<crate::ui::Chosen> {
        self.0.choose(d)
    }
}

fn js(s: &str) -> String {
    let mut o = String::new();
    json::escape(s, &mut o);
    o
}

fn js_bytes(b: &[u8]) -> String {
    js(std::str::from_utf8(b).unwrap())
}

/// The answer line a person gives `reply` on a dialog of `kind`; None for
/// a progress run to its end (nothing to send).
fn answer(kind: &str, id: u64, reply: Reply) -> Option<String> {
    let body = match (kind, reply) {
        (_, Reply::Back) => r#""answer":"back""#.to_string(),
        (_, Reply::Shell) => r#""answer":"shell""#.to_string(),
        (_, Reply::Quit) => r#""answer":"quit""#.to_string(),
        (_, Reply::Button(n)) => format!(r#""answer":"button","n":{n}"#),
        ("progress", Reply::Ok) => return None,
        ("menu" | "radio" | "choose", Reply::Pick(i)) => format!(r#""answer":"ok","pick":{i}"#),
        ("input", Reply::Text(s)) => format!(r#""answer":"ok","text":{}"#, js(&s)),
        ("choose", Reply::Text(s)) => format!(r#""answer":"ok","typed":{}"#, js(&s)),
        ("password", Reply::Secret(b)) => format!(r#""answer":"ok","secret":{}"#, js_bytes(&b)),
        ("words", Reply::Secret(b)) => {
            let w: Vec<String> = b.split(|&c| c == b' ').map(js_bytes).collect();
            format!(r#""answer":"ok","secrets":[{}]"#, w.join(","))
        }
        ("passphrase", Reply::Secrets(v)) => {
            let w: Vec<String> = v.iter().map(|b| js_bytes(b)).collect();
            format!(r#""answer":"ok","secrets":[{}]"#, w.join(","))
        }
        ("review", Reply::Serials(v)) => {
            let w: Vec<String> = v.iter().map(|s| js(s)).collect();
            format!(r#""answer":"ok","typed":[{}]"#, w.join(","))
        }
        ("cycle", Reply::Choices(v)) => format!(r#""answer":"ok","choices":{v:?}"#),
        ("question", Reply::Yes) => r#""answer":"ok","yes":true"#.to_string(),
        ("question", Reply::No) => r#""answer":"ok","yes":false"#.to_string(),
        ("message" | "view", Reply::Ok) => r#""answer":"ok""#.to_string(),
        (k, r) => panic!("no answer for {r:?} on a {k}"),
    };
    Some(format!("{{\"id\":{id},{body}}}\n"))
}

type Asked = Rc<RefCell<Vec<(String, String)>>>;

/// A GUI giving `replies` in order, recording each dialog as the scripted
/// Ui does: (kind, title).
fn gui(replies: Vec<Reply>, asked: Asked) -> Fake {
    let mut q: VecDeque<Reply> = replies.into();
    Fake {
        peer: Some(Box::new(move |m: &Value| {
            let kind = match m.get_str("type").unwrap_or("") {
                "tick" | "bye" | "hello" => return Vec::new(),
                "refused" | "error" => panic!("the pipe didn't take an answer: {} (to {:?})", m.compact(), asked.borrow().last()),
                "question" => "yes_no".to_string(),
                k => k.to_string(),
            };
            let title = m.str_at(&["chrome", "title"]).unwrap_or("").to_string();
            asked.borrow_mut().push((kind.clone(), title.clone()));
            let r = q.pop_front().unwrap_or_else(|| panic!("no reply left for {kind} {title:?}"));
            let k = if kind == "yes_no" { "question" } else { &kind };
            answer(k, m.get_u64("id").unwrap(), r).map(|l| vec![In::Bytes(l.into_bytes())]).unwrap_or_default()
        })),
        ..Fake::default()
    }
}

/// The flow under the scripted Ui and under the pipe: what each asked, how
/// each ended, and the commands each ran (their own directories aside).
pub(super) fn both(make: impl Fn() -> T, replies: Vec<Reply>) -> (Vec<(String, String)>, Exit) {
    let mut a = make();
    let mut full = Full(Scripted::new(replies.clone()));
    let ea = a.app.run(&mut full);
    assert!(full.0.replies.is_empty(), "replies left: {:?}", full.0.replies);
    let own = |t: &T, l: &str| l.replace(&t.app.session.dir.display().to_string(), "SESSION").replace(&t.base.0.display().to_string(), "BASE");
    let ran_a: Vec<String> = ran(&a).iter().map(|l| own(&a, l)).collect();

    let mut b = make();
    let asked: Asked = Rc::default();
    let mut pipe = Pipe::new(gui(replies, asked.clone()));
    let eb = b.app.run(&mut pipe);
    let ran_b: Vec<String> = ran(&b).iter().map(|l| own(&b, l)).collect();

    let want: Vec<(String, String)> = full.0.asked.iter().map(|(k, t)| (k.to_string(), t.clone())).collect();
    assert_eq!(*asked.borrow(), want);
    assert_eq!(ea, eb);
    assert_eq!(ran_a, ran_b);
    assert!(pipe.buffer_is_zero());
    assert!(!pipe.wire.sent.iter().any(|l| l.contains("correct horse") || l.contains("two words")), "no secret is sent");
    (want, ea)
}

#[test]
fn machine_password_and_snapshot_under_the_pipe() {
    let (asked, e) = both(|| tt("stick-three", "lovelace"), script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), P, Reply::Quit]]));
    assert_eq!(e, Exit::Quit);
    let titles: Vec<&str> = asked.iter().map(|(_, t)| t.as_str()).filter(|t| !t.is_empty()).collect();
    assert!(titles.contains(&"The backup password") && titles.contains(&"Which backup?"), "{titles:?}");
}

#[test]
fn the_recovery_key_under_the_pipe() {
    let swapped = b"winner legal thank year wave sausage worth useful legal winner thank yellow".to_vec();
    let (asked, _) = both(
        || tt("stick-three", "lovelace"),
        // As tests.rs's the_recovery_key, but for its third Back: Machine
        // has no Back button, so no person could give it (the pipe says so).
        script(&[&start(), &[Pick(0), B(B_RECOVERY), Sec(swapped), P, Sec(WORDS.to_vec()), P, P, P, Back, Back, Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), P, Reply::Quit]]),
    );
    assert_eq!(asked.iter().filter(|(k, _)| k == "words").count(), 2);
}

#[test]
fn disks_passphrases_and_review_under_the_pipe() {
    let pass = b"two words".to_vec();
    let (asked, _) = both(
        || disks_t("app-lovelace", false),
        script(&[
            &to_disks(),
            &[Pick(0), Pick(0), Pick(0), P],
            &[B(crate::app::disks::B_DONE), P, P],
            &[Secrets(vec![pass.clone(), b"two wordz".to_vec()]), Secrets(vec![pass.clone(), pass.clone()]), P],
            &[P, Serials(vec!["F3A9C1".into(), "XK7HPL".into()])],
            &[P, Reply::Quit],
        ]),
    );
    assert!(asked.iter().any(|(k, t)| k == "review" && t == "Ready to restore"), "{asked:?}");
    assert_eq!(asked.iter().filter(|(k, _)| k == "passphrase").count(), 2);
}

/// T's words with one space between each two.
fn flat(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// All a person can read on the full screen under the list, or in a message
/// with none, with TABS Tabs from the first focus to the text and Down to
/// its end.
fn read_to_the_end(d: &mut Dialog, tabs: usize) -> String {
    use crate::term::keys::Key;
    let under = |d: &mut Dialog| -> Vec<String> {
        let t = d.canvas().dump(Lines::Utf8, false);
        let rows: Vec<&str> = t.lines().take_while(|l| !l.contains("< Back >")).collect();
        let list = rows.iter().rposition(|l| l.starts_with("  \u{2502}  \u{2514}"));
        let from = list.or_else(|| rows.iter().position(|l| l.starts_with("  \u{250c}"))).unwrap() + 1;
        rows[from..].iter().map(|l| flat(&l.replace('\u{2502}', " "))).filter(|l| !l.is_empty() && l != "v more below" && l != "^ more above").collect()
    };
    for _ in 0..tabs {
        d.key(Key::Tab);
    }
    let mut read = under(d);
    while d.key(Key::Down) == crate::widgets::Did::Changed {
        // The rows shown before stay as they are; the rest are new.
        let now = under(d);
        let same = (0..=now.len()).rev().find(|&k| read.ends_with(&now[..k])).unwrap();
        read.extend_from_slice(&now[same..]);
    }
    read.join(" ")
}

/// The app at a dialog of KIND over the pipe, given REPLIES to it: what
/// the GUI is sent of it.
fn sent_of(mut t: T, replies: Vec<Reply>, kind: &str) -> Value {
    let mut pipe = Pipe::new(gui(replies, Asked::default()));
    assert_eq!(t.app.run(&mut pipe), Exit::Quit);
    pipe.wire.messages().into_iter().rev().find(|m| m.get_str("type") == Some(kind)).expect(kind)
}

/// Review on the full screen, of R, what the GUI is sent of it.
fn as_drawn(r: &Value) -> Review {
    let row = |x: &Value| crate::ui::SerialRow {
        text: Clean::text(x.get_str("text").unwrap(), cap::LINE),
        expect: x.get_str("expect").unwrap().to_string(),
        width: 6,
        ask: Clean::default(),
        wrong: Clean::default(),
        confirmed: Clean::default(),
    };
    Review {
        chrome: Chrome::ours(s::SCR_REVIEW, s::REVIEW_TITLE),
        text: Clean::text(r.get_str("text").unwrap(), cap::PROBLEM),
        rows: r.get_arr("rows").unwrap().iter().map(row).collect(),
        after: Clean::text(r.get_str("after").unwrap(), usize::MAX),
        blocked: None,
        notice: None,
        plain: Clean::default(),
        buttons: vec![Button::new(s::BTN_RESTORE, None, crate::ui::Act::Ok), Button::back()],
    }
}

/// `review_shows_the_notes_of_too_little_room` in every front end.
pub(super) fn room_notes_are_whole(make: &dyn Fn() -> T) {
    let r = sent_of(make(), to_review_and_quit(), "review");
    let after = r.get_str("after").unwrap();
    let l: Vec<&str> = after.lines().collect();
    assert!(l[0].contains("own /srv disk") && l[1].contains("the live system may not fit") && l[2].contains("not all 20 snapshots may fit"), "{after}");
    assert!(l[2].contains("2026-11-20_10-00-01") && l[2].ends_with("to have them all"), "{after}");
    assert!(!after.contains("Review doesn't show") && after.ends_with(s::NOTHING_CHANGED), "{after}");
    let mut plain = Plain::new(FakeLine::typed("1\ncorrect horse\n1\n1\n1\n\no\ntwo words\ntwo words\n"), Lines::Utf8);
    assert_eq!(make().app.run(&mut plain), Exit::Quit);
    let out = flat(&plain.into_line().out);
    for l in &l {
        assert!(out.contains(&flat(l)), "not in plain mode: {l}\n{out}");
    }
    assert_eq!(read_to_the_end(&mut Dialog::review(&as_drawn(&r), &[]), 2), flat(after));
}

/// However many of the disks are the machine's own, Review names each with
/// what it held, and what comes after them is there too: all of it over
/// the pipe, in plain mode, and on the full screen, by scrolling.
#[test]
fn review_loses_nothing_with_many_own_disks_in_any_front_end() {
    for (n, plan) in [(0, with_own_disks::<0> as fn(usize, String) -> String), (1, with_own_disks::<1>), (2, with_own_disks::<2>), (3, with_own_disks::<3>), (9, with_own_disks::<9>), (40, with_own_disks::<40>)] {
        let make = || {
            let t = disks_t("app-lovelace", false);
            t.seen.borrow_mut().review_plan = Some(plan);
            t
        };
        let r = sent_of(make(), to_review_and_quit(), "review");
        let after = r.get_str("after").unwrap();
        let warning = after.lines().next().unwrap();
        if n == 0 {
            assert_eq!(warning, "The WDC WD20EFRX-68EUZN0 is lovelace's own /srv disk: anything saved on it after 22 Nov 2026 is lost.");
        } else {
            assert!(warning.starts_with("Anything saved after 22 Nov 2026 on lovelace's own disks is lost: the WDC WD20EFRX-68EUZN0 (/srv)"), "{warning}");
            for (name, _, held) in (0..n).map(another_own_disk) {
                assert!(warning.contains(&format!("the {name} ({})", held.join(", "))), "{name} of {n}: {warning}");
            }
        }
        if n == 1 {
            assert!(warning.ends_with(" is lost: the WDC WD20EFRX-68EUZN0 (/srv) and the Samsung SSD 980 1TB (/home)."), "{warning}");
        }
        assert_eq!(
            after.lines().skip(1).collect::<Vec<_>>(),
            [
                "Changes:  The encrypted disks open with the passphrase you typed.",
                "Not touched: the KINGSTON SA400S37480G, this stick.  No problems found.",
                s::NOTHING_CHANGED
            ],
            "{n} more own disks"
        );

        // Plain mode says every line of it (the last one at its start).
        let mut plain = Plain::new(FakeLine::typed("1\ncorrect horse\n1\n1\n1\n\no\ntwo words\ntwo words\n"), Lines::Utf8);
        assert_eq!(make().app.run(&mut plain), Exit::Quit);
        let out = plain.into_line().out;
        for l in after.lines() {
            assert!(flat(&out).contains(&flat(l)), "{n} more own disks, not in plain mode: {l}\n{out}");
        }

        let d = as_drawn(&r);
        assert_eq!(d.rows.len(), n + 2);
        assert_eq!(read_to_the_end(&mut Dialog::review(&d, &[]), n + 2), flat(after), "{n} more own disks on the full screen");
    }
}

/// The same of the overview of the disks, which warns of each own disk and
/// lists the disks not used and not offered under its list.
#[test]
fn the_overview_of_the_disks_loses_nothing_with_many_own_disks() {
    for (n, plan) in [(0, with_own_disks::<0> as fn(usize, String) -> String), (2, with_own_disks::<2>), (40, with_own_disks::<40>)] {
        let make = || {
            let t = disks_t("app-lovelace", false);
            t.seen.borrow_mut().disks_plan = Some(plan);
            t
        };
        let m = sent_of(make(), script(&[&to_disks(), &[Reply::Quit]]), "menu");
        let after = m.get_str("after").unwrap();
        for i in 0..n {
            let want = format!("Old disk {} is lovelace's own {} disk.  It will be erased and refilled from the 22 Nov 2026 backup: anything saved on it after that is lost.", i + 3, another_own_disk(i).2.join(", "));
            assert!(after.lines().any(|l| l == want), "{want}\n{after}");
        }
        for want in ["Not used:     KINGSTON SA400S37480G", "Not used:     CT1000P3PSSD8", "Not offered:  SanDisk Ultra, 32.0 GB: this stick"] {
            assert!(after.contains(want), "{n} more own disks: {want}\n{after}");
        }

        let mut plain = Plain::new(FakeLine::typed("1\ncorrect horse\n1\n"), Lines::Utf8);
        assert_eq!(make().app.run(&mut plain), Exit::Quit);
        let out = flat(&plain.into_line().out);
        assert_eq!(out.matches("It will be ERASED. Anything saved on it after 22 Nov 2026 is lost.").count(), n + 1, "{out}");
        assert!(out.contains("Not used: KINGSTON SA400S37480G") && out.contains("Not offered: SanDisk Ultra, 32.0 GB: this stick"), "{out}");

        let items = m.get_arr("items").unwrap().iter().map(|x| (Clean::text(x.as_array().unwrap()[0].as_str().unwrap(), cap::PROBLEM), Clean::default())).collect();
        let mut d = crate::ui::Menu::new(Chrome::ours(s::SCR_DISKS, s::DISKS_TITLE), Clean::text(m.get_str("text").unwrap(), cap::PROBLEM), items);
        d.after = Clean::text(after, usize::MAX);
        d.buttons = vec![Button::other(s::BTN_OK, None, crate::app::disks::B_DONE), Button::back()];
        assert_eq!(read_to_the_end(&mut Dialog::menu(&d), 1), flat(after), "{n} more own disks on the full screen");
    }
}

/// The plan of app-lovelace with 40 disks here, all of them refused.
fn no_disk_will_do(_: usize, doc: String) -> String {
    let mut v = json::parse(&doc).unwrap();
    let one = v.get_arr("candidates").unwrap()[0].clone();
    let refused = |i: usize| {
        let mut c = one.clone();
        c.put("node", format!("sdx{i}"));
        c.put("model", format!("ST8000VN{i:03}-2M2101"));
        c.put("refused", Value::Obj(vec![("code".into(), "too_small".into()), ("text".into(), format!("it is {i} GB too small for what the backup has on that disk").into())]));
        c
    };
    v.put("candidates", Value::Arr((0..40).map(refused).collect()));
    v.compact()
}

/// An old disk no disk here can take: the message says why of every one.
#[test]
fn why_no_disk_will_do_is_told_of_every_disk() {
    let t = disks_t("app-lovelace", false);
    t.seen.borrow_mut().disks_plan = Some(no_disk_will_do);
    let m = sent_of(t, script(&[&to_disks(), &[Pick(0), Reply::Quit]]), "message");
    let text = m.get_str("text").unwrap();
    assert!(text.contains(s::NO_CANDIDATES), "{text}");
    for i in 0..40 {
        assert!(text.lines().any(|l| l.contains(&format!("ST8000VN{i:03}-2M2101")) && l.ends_with(&format!("it is {i} GB too small for what the backup has on that disk"))), "disk {i}: {text}");
    }
    let mut d = Message::new(Chrome::ours(s::SCR_DISKS, "Old disk 1 of 2"), Clean::text(text, usize::MAX));
    d.buttons = vec![Button::other(s::BTN_OK, None, B_TRY), Button::back()];
    assert_eq!(read_to_the_end(&mut Dialog::message(&d), 0), flat(text), "on the full screen");
}

/// Resume's choices come after its disks, however many those are: which
/// backup Go on is for, or why there is none, and that Start again erases
/// them all.
#[test]
fn resume_tells_its_choices_after_every_disk() {
    let why = "a reason of bko-holt's, as long as one is taken ".repeat(6);
    for (n, go_on) in [(0, true), (40, true), (0, false), (40, false)] {
        let resume = |ui: &mut dyn Ui| {
            let mut t = restore_t("app-rec-closed", false);
            let there = script(&[
                &to_disks(),
                &[
                    B(B_DONE),
                    P,
                    P,
                    Secrets(vec![b"for md1".to_vec()]),
                    P,
                    Reply::Quit,
                ],
            ]);
            assert_eq!(t.app.run(&mut Full(Scripted::new(there))), Exit::Quit);
            let one = t
                .app
                .plan
                .as_ref()
                .unwrap()
                .candidate("vdb")
                .unwrap()
                .clone();
            for i in 0..n {
                let (model, serial, _) = another_own_disk(i);
                let node = format!("sdx{i}");
                t.app
                    .map
                    .push((node.clone(), node.clone(), format!("/dev/{node}")));
                t.app
                    .plan
                    .as_mut()
                    .unwrap()
                    .candidates
                    .push(crate::app::plan::Disk {
                        node,
                        model: Some(model),
                        serial: Some(serial),
                        ..one.clone()
                    });
            }
            let st = t.app.status.as_mut().unwrap();
            if !go_on {
                (st.go_on, st.why_not) = (false, vec![why.clone(); 4]);
            }
            t.app.resume_screen(ui);
        };
        let mut pipe = Pipe::new(gui(vec![Reply::Quit], Asked::default()));
        resume(&mut pipe);
        let m = pipe
            .wire
            .messages()
            .into_iter()
            .rev()
            .find(|m| m.get_str("type") == Some("message"))
            .unwrap();
        let text = m.get_str("text").unwrap();
        for (name, serial, _) in (0..n).map(another_own_disk) {
            assert!(
                text.lines()
                    .any(|l| l.contains(&name) && l.ends_with(&serial)),
                "{name} of {n}: {text}"
            );
        }
        let choices = if go_on {
            s::resume_choices_unsure("22 Nov 2026 02:00 UTC+01:00")
        } else {
            "Start again erases everything on these disks first.  Review comes next and asks for the serials.".into()
        };
        assert!(text.ends_with(&choices), "{n} more disks: {text}");

        let mut plain = Plain::new(FakeLine::typed(""), Lines::Utf8);
        resume(&mut plain);
        assert!(
            flat(&plain.into_line().out).contains(&flat(&choices)),
            "{n} more disks, in plain mode"
        );

        let mut d = Message::new(
            Chrome::ours(s::SCR_RESUME, s::RESUME_TITLE),
            Clean::text(text, usize::MAX),
        );
        d.buttons = vec![
            Button::other(s::BTN_START_AGAIN, None, B_TRY),
            Button::back(),
        ];
        assert_eq!(
            read_to_the_end(&mut Dialog::message(&d), 0),
            flat(text),
            "{n} more disks on the full screen"
        );
    }
}

/// Review's plan of app-lovelace with a problem bko-holt tells at length:
/// more than is taken of it.
fn a_long_problem(_: usize, doc: String) -> String {
    let mut v = json::parse(&doc).unwrap();
    let text: String = (0..cap::PROBLEM).map(|i| format!("{i} ")).collect();
    v.put("ok", false);
    v.put("problems", Value::Arr(vec![Value::Obj(vec![("code".into(), "something_odd".into()), ("text".into(), text.into())])]));
    v.compact()
}

/// A problem's help goes on to what can be done and "Your backup is safe",
/// however much bko-holt says: over the pipe, in plain mode, and on the
/// full screen, where the arrows scroll it and Enter is still Try again.
#[test]
fn a_long_problems_help_is_told_to_its_end() {
    for (scenario, plan, todo) in [
        ("app-lovelace", Some(a_long_problem as fn(usize, String) -> String), s::REVIEW_PROBLEM_TODO),
        ("app-lovelace-luks-unread", None, s::LUKS_UNREAD_TODO),
        ("app-lovelace-stale-pool", None, s::ZFS_STALE_POOL_TODO),
    ] {
        let make = || {
            let t = disks_t(scenario, false);
            t.seen.borrow_mut().review_plan = plan;
            t
        };
        let pass = b"two words".to_vec();
        let to_help = script(&[
            &to_disks(),
            &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass]), P, P],
            &[Serials(vec!["F3A9C1".into(), "XK7HPL".into()]), Reply::Quit],
        ]);
        let m = sent_of(make(), to_help, "message");
        let text = m.get_str("text").unwrap();
        let end = format!("{}{todo}\n\n{}", s::TODO, s::BACKUP_SAFE);
        assert!(text.ends_with(&end), "{scenario}: {text}");

        let mut plain = Plain::new(FakeLine::typed("1\ncorrect horse\n1\n1\n1\n\no\ntwo words\ntwo words\nf3a9c1\nxk7hpl\nr\n"), Lines::Utf8);
        assert_eq!(make().app.run(&mut plain), Exit::Quit);
        assert!(flat(&plain.into_line().out).contains(&flat(&end)), "{scenario}");

        let mut d = Message::new(Chrome::ours(s::SCR_REVIEW, s::REVIEW_PROBLEM_TITLE), Clean::text(text, usize::MAX));
        d.buttons = vec![Button::other("A fix", None, B_FIX), Button::other(s::BTN_TRY_AGAIN, None, B_TRY), Button::shell(), Button::back()];
        d.focus = 1;
        let mut d = Dialog::message(&d);
        assert_eq!(read_to_the_end(&mut d, 0), flat(text), "{scenario} on the full screen");
        assert_eq!(d.key(crate::term::keys::Key::Enter), crate::widgets::Did::Press(1), "{scenario}");
    }
}

#[test]
fn a_followed_step_under_the_pipe_leads_to_the_first_screen() {
    let make = || {
        let t = restore_t("app-rec-goon", false);
        follow::earlier(&t, 2, &["restore"], &follow::left(2));
        t
    };
    let (asked, e) = both(make, follow::followed(&[B(crate::app::restore::B_FIRST), P, P, Reply::Quit]));
    assert_eq!(e, Exit::Quit);
    let titles: Vec<&str> = asked.iter().filter(|(k, _)| k != "progress").map(|(_, t)| t.as_str()).collect();
    assert_eq!(titles, ["A restore is still running", "debian13-stack isn't restored yet", "Which machine is this?"]);
}

#[test]
fn an_open_bko_rescues_runs_followed_under_the_pipe() {
    // Its next run comes after a while of waiting, the restore's last.
    let make = || {
        let t = restore_t("app-rec-goon", false);
        let d = follow::open(&t, 4, &["restore"], &follow::left(1));
        follow::after(&t, 10, move |seen| follow::run_of(&d, 5, 6401, &["close"], &format!(r#","steps_left":0,"done":["restore"],"skipped":[]{}"#, follow::OWNER), seen));
        t
    };
    // The wait ends by itself, and so does the run.
    let (asked, e) = both(make, follow::followed(&[P, P, B(crate::app::restore::B_LEAVE)]));
    assert_eq!(e, Exit::Done(0));
    let (kind, title) = asked.last().unwrap();
    assert_eq!((kind.as_str(), title.as_str()), ("message", "debian13-stack is restored"));
    assert_eq!(asked.iter().filter(|(k, x)| k == "progress" && x == "Restoring debian13-stack").count(), 2, "the wait and the last run: {asked:?}");
}

#[test]
fn a_locked_drive_under_the_pipe() {
    // The GUI is sent the commands as the screen has them, a line each.
    let mut t = found::locked_drive(vec![found::nothing_found()]);
    let mut pipe = Pipe::new(gui(script(&[&start(), &[Pick(0), P, Reply::Shell]]), Rc::default()));
    assert_eq!(t.app.run(&mut pipe), Exit::Shell);
    let sent = pipe.wire.sent.concat();
    assert!(sent.contains("It is plugged in (/dev/sdb1), but locked."), "{sent}");
    assert!(sent.contains(r"\n  blockdev --setro /dev/sdb1\n  cryptsetup open --readonly /dev/sdb1 bko-sdb1\n"), "{sent}");
}

#[test]
fn a_shell_under_the_pipe_is_the_guis_notice_then_the_same_step() {
    // Machine's Shell: the notice, then Machine again.
    let mut t = tt("stick-three", "lovelace");
    let asked: Asked = Rc::default();
    let mut f = gui(script(&[&start(), &[Reply::Shell, Reply::Quit]]), asked.clone());
    // The GUI's notice answers "ok" (its Back).
    let mut peer = f.peer.take().unwrap();
    f.peer = Some(Box::new(move |m: &Value| {
        if m.get_str("type") == Some("shell") {
            return vec![In::Bytes(format!("{{\"id\":{},\"answer\":\"ok\"}}\n", m.get_u64("id").unwrap()).into_bytes())];
        }
        peer(m)
    }));
    let mut pipe = Pipe::new(f);
    let end = crate::pipe::run::drive(&mut t.app, &mut pipe);
    // The bye is session()'s, after the wipe.
    assert_eq!((end.code, end.bye), (0, Some("quit")));
    let types = pipe.wire.types();
    assert!(types.contains(&"shell".to_string()), "{types:?}");
    assert!(!types.contains(&"bye".to_string()), "{types:?}");
    assert_eq!(t.seen.borrow().shells, 0, "no shell runs under the pipe");
    let a = asked.borrow();
    assert_eq!(a.iter().filter(|(_, t)| t == "Which machine is this?").count(), 2, "{a:?}");
}
