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
        follow::after(&t, 9, move |seen| follow::run_of(&d, 5, 6401, &["close"], &format!(r#","steps_left":0,"done":["restore"],"skipped":[]{}"#, follow::OWNER), seen));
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
