//! `bko-rescue --ui=pipe`: every `Ui` call as one JSON line to
//! bko-rescue-gui, the graphical skin, and its answer read back
//! (docs/design/ui.md, "bko-rescue-gui: the pipe protocol and the skin").
//! The app is the same as under the terminal; only the dialogs travel.
//!
//! - `enc.rs` writes the messages, `flat.rs` reads the answers (secrets
//!   straight into `Secret`s), `wire.rs` has the fds, the fixed line
//!   buffer and the `Wire` trait (a fake one for the tests), `run.rs` the
//!   session: the handshake, the app, the shell's notice, the bye.
//! - Each dialog gets the next `id`.  An answer with an older id is
//!   dropped (one stderr line, the id only); one with a newer id, or one
//!   no person could have given, is an `error`, and the dialog stays.
//!   Eight faults in a row end the session (`bye` `faults`, exit 3).
//! - What the full screen's widgets refuse without returning (a radio with
//!   nothing chosen, a blocked row, Review's rows, the recovery words) is
//!   refused here too, with the same words, in a `refused` message.
//! - EOF, EPIPE, a caught signal and the GUI's `quit` are `Quit`, for this
//!   dialog and every later one.
//! - Nothing logs a line's content: `error` and stderr name the fault and
//!   the field only.  `Flat`'s Debug shows a secret's length.

pub mod enc;
pub mod flat;
pub mod run;
pub mod wire;

#[cfg(test)]
mod tests;

use crate::bip39::{COUNT, WORD_MAX};
use crate::json::Obj;
use crate::secret::Secret;
use crate::term::keys::Key;
use crate::text::Clean;
use crate::ui::{self, Act, Answer, Button, Chosen, INPUT_MAX, Tick, Ui};

use flat::{Flat, Item, Val};
use wire::{Got, Line, LineBuf, Wire};

pub use run::run_pipe;

/// Faults in a row that end the session.
pub const FAULTS_MAX: u32 = 8;
/// The GUI's hello is awaited this long.
pub const HELLO_MS: u64 = 10_000;
/// A progress dialog waits at least this long between ticks.
pub const TICK_MIN_MS: u64 = 10;

/// Why the pipe ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The GUI's `quit`.
    Quit,
    /// EOF on the answers.
    Eof,
    /// A write failed: the GUI is gone.
    Epipe,
    /// A caught signal.
    Signal,
    /// The handshake failed.
    Version,
    /// FAULTS_MAX faults in a row.
    Faults,
}

/// How the handshake went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hello {
    Ok,
    /// Another version, no hello, junk, or the GUI gone: `bye` sent.
    Failed,
    Signal,
}

/// Which answer came, before its dialog's payload is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    Ok,
    Back,
    Shell,
    Button(usize),
}

/// What a dialog makes of an answer.
pub enum Step<T> {
    Answer(Answer<T>),
    /// Not taken: the dialog stays, and says why.
    Refuse(Clean),
    /// No person could have given it: an `error` naming the field.
    Bad(&'static str),
}

impl<T> Step<T> {
    /// Back, Shell and a button, as they are; `Ok` is the dialog's own.
    fn other(s: Said) -> Step<T> {
        Step::Answer(match s {
            Said::Back => Answer::Back,
            Said::Shell => Answer::Shell,
            Said::Button(n) => Answer::Button(n),
            // Never called for Ok.
            Said::Ok => Answer::Quit,
        })
    }
}

/// The answers a dialog takes, from its buttons.
#[derive(Clone, Debug, Default)]
struct Rules {
    ok: bool,
    back: bool,
    shell: bool,
    /// The numbers of its other buttons.
    others: Vec<usize>,
    /// A live radio's rows: `moved` takes 0 to this - 1.
    moved: usize,
}

impl Rules {
    /// OK with or without a button for it: Enter on the body is an OK too.
    fn of(buttons: &[Button]) -> Rules {
        let mut r = Rules {
            ok: true,
            ..Rules::default()
        };
        r.add(buttons);
        r
    }

    fn add(&mut self, buttons: &[Button]) {
        for b in buttons {
            match b.act {
                Act::Ok => self.ok = true,
                Act::Back => self.back = true,
                Act::Shell => self.shell = true,
                Act::Other(n) => self.others.push(n),
            }
        }
    }
}

/// What the line buffer had next.
enum Ev {
    Line(Flat),
    /// A line that is no answer at all, and why.
    Fault(String),
    Timeout,
    Eof,
    Signal,
}

/// What a line means for the dialog that is up.
enum Meaning {
    /// The GUI is going away.
    Quit,
    /// For this earlier dialog, which has ended.
    Stale(u64),
    /// A live radio's focus is on this row.
    Moved(usize),
    Said(Said),
}

impl Meaning {
    /// Of `fl` for dialog `id`, or the fault in it.
    fn of(fl: &Flat, id: u64, r: &Rules) -> Result<Meaning, &'static str> {
        // autorewritten
        let answer = match fl.get("answer") {
            None => None,
            Some(Val::Str(s)) => Some(s.as_str()),
            Some(_) => return Err("bad field answer"),
        };
        // Taken whatever its id.
        if answer == Some("quit") {
            return Ok(Meaning::Quit);
        }
        let Some(got) = fl.int("id").and_then(|n| u64::try_from(n).ok()) else {
            return Err("bad field id");
        };
        if got < id {
            return Ok(Meaning::Stale(got));
        }
        if got > id {
            return Err("wrong id");
        }
        let Some(answer) = answer else {
            return match pick(fl.get("moved"), r.moved) {
                Some(Some(row)) => Ok(Meaning::Moved(row)),
                _ if fl.has("moved") => Err("bad field moved"),
                _ => Err("bad field answer"),
            };
        };
        let said = match answer {
            "ok" if r.ok => Said::Ok,
            "back" if r.back => Said::Back,
            "shell" if r.shell => Said::Shell,
            // This dialog has no button for it.
            "ok" | "back" | "shell" => return Err("bad field answer"),
            "button" => match fl.int("n").and_then(|n| usize::try_from(n).ok()) {
                Some(n) if r.others.contains(&n) => Said::Button(n),
                _ => return Err("bad field n"),
            },
            _ => return Err("unknown answer"),
        };
        Ok(Meaning::Said(said))
    }
}

pub struct Pipe<W: Wire> {
    pub wire: W,
    buf: LineBuf,
    /// The last id given.
    id: u64,
    /// Faults since the last good answer.
    faults: u32,
    end: Option<End>,
}

impl<W: Wire> Pipe<W> {
    pub fn new(wire: W) -> Pipe<W> {
        Pipe {
            wire,
            buf: LineBuf::new(),
            id: 0,
            faults: 0,
            end: None,
        }
    }

    pub fn end(&self) -> Option<End> {
        self.end
    }

    /// Whether the answer buffer is all zero (for the tests).
    pub fn buffer_is_zero(&self) -> bool {
        self.buf.is_zero()
    }

    /// Whether the answer buffer is zero past what waits to be read.
    pub fn buffer_tail_is_zero(&self) -> bool {
        self.buf.tail_is_zero()
    }

    /// Write one message; false (and the pipe ended) when it can't be.
    /// Only a failed write stops the next one: a bye still goes out after
    /// a quit, an EOF or a signal.
    pub fn send(&mut self, o: Obj) -> bool {
        if self.end == Some(End::Epipe) {
            return false;
        }
        let sent = self.wire.write_line(enc::line(o).as_bytes()).is_ok();
        if !sent {
            self.end = Some(End::Epipe);
        }
        sent
    }

    /// The next answer line, waiting at most `wait_ms` (None: until one
    /// comes).  The wait is for the whole line, however slowly its bytes
    /// come; a line already in the buffer is taken with no time left too.
    fn event(&mut self, wait_ms: Option<u64>) -> Ev {
        // autorewritten
        let until = wait_ms.map(|w| self.wire.now_ms().saturating_add(w));
        loop {
            if let Some(ev) = self.buffered() {
                return ev;
            }
            let left = until.map(|u| u.saturating_sub(self.wire.now_ms()));
            if left == Some(0) {
                return Ev::Timeout;
            }
            match self.buf.fill(&mut self.wire, left) {
                Got::Data(_) | Got::Timeout => {}
                Got::Eof => return Ev::Eof,
                Got::Signal => return Ev::Signal,
            }
        }
    }

    /// The whole line waiting in the buffer, if one is; wiped from there,
    /// good or bad, before anything is made of it.
    fn buffered(&mut self) -> Option<Ev> {
        // autorewritten
        let n = match self.buf.line()? {
            Line::Whole(n) => n,
            Line::TooLong => return Some(Ev::Fault("too long".to_string())),
        };
        let parsed = flat::parse(self.buf.bytes(n));
        self.buf.consume(n + 1);
        Some(match parsed {
            Ok(fl) => Ev::Line(fl),
            Err(bad) => Ev::Fault(bad.why()),
        })
    }

    /// An `error` for dialog `id`, which waits on (None); or Quit, when
    /// that was the last fault allowed (`bye` sent, the pipe ended) or the
    /// GUI is gone.
    fn fault<T>(&mut self, id: u64, why: &str) -> Option<Answer<T>> {
        // autorewritten
        self.faults += 1;
        self.wire.note(&format!(
            "bko-rescue: --ui=pipe: an answer to dialog {id} not taken: {why}"
        ));
        if !self.send(enc::error(Some(id), why)) {
            return Some(Answer::Quit);
        }
        if self.faults < FAULTS_MAX {
            return None;
        }
        self.send(enc::bye("faults", 3));
        Some(self.ended(End::Faults))
    }

    /// The pipe ends, and this dialog with it.
    fn ended<T>(&mut self, e: End) -> Answer<T> {
        self.end = Some(e);
        Answer::Quit
    }

    /// What an event means for dialog `id`: Some(answer) ends it, None
    /// waits on.  `f` is the dialog's own say on an answer it has a button
    /// for.  Anything a person could have done resets the faults, a
    /// refused answer too; a stale line leaves them as they are.
    fn route<T>(
        &mut self,
        id: u64,
        ev: Ev,
        r: &Rules,
        moved: &mut Option<&mut dyn FnMut(usize)>,
        f: &mut dyn FnMut(Said, &mut Flat) -> Step<T>,
    ) -> Option<Answer<T>> {
        // autorewritten
        let mut fl = match ev {
            Ev::Line(fl) => fl,
            Ev::Fault(why) => return self.fault(id, &why),
            Ev::Timeout => return None,
            Ev::Eof => return Some(self.ended(End::Eof)),
            Ev::Signal => return Some(self.ended(End::Signal)),
        };
        let said = match Meaning::of(&fl, id, r) {
            Ok(Meaning::Said(said)) => said,
            Ok(Meaning::Quit) => return Some(self.ended(End::Quit)),
            Ok(Meaning::Stale(got)) => {
                self.wire.note(&format!(
                    "bko-rescue: --ui=pipe: an answer to dialog {got}, which has ended, dropped"
                ));
                return None;
            }
            Ok(Meaning::Moved(row)) => {
                self.faults = 0;
                if let Some(moved) = moved {
                    moved(row);
                }
                return None;
            }
            Err(why) => return self.fault(id, why),
        };
        match f(said, &mut fl) {
            Step::Answer(a) => {
                self.faults = 0;
                Some(a)
            }
            Step::Refuse(notice) => {
                self.faults = 0;
                let sent = self.send(enc::refused(id, &notice));
                (!sent).then_some(Answer::Quit)
            }
            Step::Bad(field) => self.fault(id, &format!("bad field {field}")),
        }
    }

    /// The next id, and its message sent; None when the pipe has ended.
    fn open(&mut self, make: impl FnOnce(u64) -> Obj) -> Option<u64> {
        if self.end.is_some() {
            return None;
        }
        self.id += 1;
        let id = self.id;
        self.send(make(id)).then_some(id)
    }

    /// A dialog: its message, then answers until one ends it.
    fn ask<T>(
        &mut self,
        make: impl FnOnce(u64) -> Obj,
        r: Rules,
        mut moved: Option<&mut dyn FnMut(usize)>,
        f: &mut dyn FnMut(Said, &mut Flat) -> Step<T>,
    ) -> Answer<T> {
        // autorewritten
        let Some(id) = self.open(make) else {
            return Answer::Quit;
        };
        loop {
            let ev = self.event(None);
            if let Some(a) = self.route(id, ev, &r, &mut moved, f) {
                return a;
            }
        }
    }

    /// The handshake: our hello, then the GUI's within HELLO_MS.
    pub fn hello(&mut self, dry_run: bool, version: &str, os: &str) -> Hello {
        // autorewritten
        if !self.send(enc::hello(dry_run, version, os)) {
            return Hello::Failed;
        }
        // `event` waits for a whole line, or until HELLO_MS is up.
        let why = match self.event(Some(HELLO_MS)) {
            Ev::Line(fl) if fl.str("type") != Some("hello") => "the GUI's first line isn't a hello",
            Ev::Line(fl) if fl.int("bko_rescue_ui") != Some(enc::VERSION as i64) => {
                "the GUI speaks another version"
            }
            Ev::Line(_) => return Hello::Ok,
            Ev::Fault(_) => "the GUI's first line isn't a hello",
            Ev::Timeout => "no hello from the GUI in 10 s",
            Ev::Eof => "the GUI went before its hello",
            Ev::Signal => {
                self.end = Some(End::Signal);
                return Hello::Signal;
            }
        };
        self.wire.note(&format!(
            "bko-rescue: --ui=pipe: {why}; this bko-rescue speaks version {}",
            enc::VERSION
        ));
        self.send(enc::bye("version", 3));
        self.end = Some(End::Version);
        Hello::Failed
    }

    /// The app asked for a shell: the GUI says there is none here and
    /// answers when the app may go on.  False: the pipe ended.
    pub fn shell(&mut self) -> bool {
        let any = Rules {
            ok: true,
            back: true,
            shell: true,
            ..Rules::default()
        };
        let go_on = &mut |_: Said, _: &mut Flat| Step::Answer(Answer::Ok(()));
        self.ask(enc::shell, any, None, go_on) != Answer::Quit
    }

    /// The last message.
    pub fn bye(&mut self, why: &str, code: i32) {
        self.send(enc::bye(why, code));
    }
}

/// Without controls, as the full screen's field drops them.
fn no_controls(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// A field's text without controls; None when that is still more than `max`
/// characters.
fn typed_text(s: &str, max: usize) -> Option<String> {
    let text = no_controls(s);
    (text.chars().count() <= max).then_some(text)
}

/// A list of strings (`typed`), each without controls and at most
/// INPUT_MAX characters, `n` of them.
fn strings(v: Option<&Val>, n: usize) -> Option<Vec<String>> {
    // autorewritten
    match v {
        Some(Val::Arr(items)) if items.len() == n => items
            .iter()
            .map(|item| match item {
                Item::Str(s) => typed_text(s, INPUT_MAX),
                Item::Int(_) => None,
            })
            .collect(),
        _ => None,
    }
}

/// A row of `n`: Some(Some(row)), Some(None) for null, None for anything
/// else.
fn pick(v: Option<&Val>, n: usize) -> Option<Option<usize>> {
    match v {
        Some(Val::Null) => Some(None),
        Some(Val::Int(i)) => usize::try_from(*i).ok().filter(|&i| i < n).map(Some),
        _ => None,
    }
}

/// The twelve words typed into a `Words` widget, a word at a time, so its
/// rules (completion, the list, what each refusal says) are the full
/// screen's; but a refusal never names the letters typed (a recovery
/// key's) or the words they could start.
fn take_words(secrets: &[Secret]) -> Step<Secret> {
    // autorewritten
    use crate::bip39::{Typed, typed};

    let mut words = crate::widgets::words::Words::new();
    for (i, secret) in secrets.iter().enumerate() {
        let letters = secret.expose();
        if !letters.iter().all(u8::is_ascii_alphabetic) {
            return Step::Bad("secrets");
        }
        // The widget would drop the letters past its longest word, and
        // could then take what is left.
        if letters.len() > WORD_MAX {
            return Step::Refuse(Clean::ours(&format!(
                "Word {} isn't one of the recovery words.",
                i + 1
            )));
        }
        words.cur = i;
        for &b in letters {
            words.key(Key::Char(char::from(b)));
        }
    }
    // Words::take names a part-typed word's letters and its completions;
    // under the pipe they would travel back in `refused`, so that refusal
    // is said here without them.  The first fault in word order, as take's.
    for i in 0..COUNT {
        match typed(words.word(i)) {
            Typed::Whole(_) | Typed::Completes(_) => {}
            Typed::Partial => {
                return Step::Refuse(Clean::ours(&format!("Word {}: type more of it.", i + 1)));
            }
            Typed::Empty | Typed::Unknown => break,
        }
    }
    match words.take() {
        Ok(key) => Step::Answer(Answer::Ok(key)),
        Err(why) => Step::Refuse(why),
    }
}

/// A secret past `secret::CAP`: refused, as the full screen's field stops
/// taking characters there.
fn over_cap() -> Clean {
    Clean::ours(&format!(
        "That is too long: at most {} bytes.",
        crate::secret::CAP
    ))
}

/// The answer's `secrets`, when there are `n` of them.
fn secrets_of(fl: &mut Flat, n: usize) -> Option<Vec<Secret>> {
    match fl.take("secrets") {
        Some(Val::Secrets(v)) if v.len() == n => Some(v),
        // A wrong count drops (wipes) them.
        _ => None,
    }
}

impl<W: Wire> Ui for Pipe<W> {
    fn menu(&mut self, d: &ui::Menu) -> Answer<usize> {
        let n = d.items.len();
        self.ask(
            |id| enc::menu(id, d),
            Rules::of(&d.buttons),
            None,
            &mut |said, fl| match said {
                Said::Ok => match pick(fl.get("pick"), n) {
                    Some(Some(i)) => Step::Answer(Answer::Ok(i)),
                    // The full screen's OK with no row: Back.
                    Some(None) => Step::Answer(Answer::Back),
                    None => Step::Bad("pick"),
                },
                s => Step::other(s),
            },
        )
    }

    fn radio(&mut self, d: &ui::Radio) -> Answer<usize> {
        self.radio_of(d, None)
    }

    fn radio_live(&mut self, d: &ui::Radio, moved: &mut dyn FnMut(usize)) -> Answer<usize> {
        self.radio_of(d, Some(moved))
    }

    fn choose(&mut self, d: &ui::Choose) -> Answer<Chosen> {
        let n = d.items.len();
        self.ask(
            |id| enc::choose(id, d),
            Rules::of(&d.buttons),
            None,
            &mut |said, fl| match said {
                Said::Ok => {
                    if let Some(v) = fl.get("typed") {
                        let Val::Str(t) = v else {
                            return Step::Bad("typed");
                        };
                        let t = no_controls(t);
                        if t.chars().count() > INPUT_MAX {
                            return Step::Bad("typed");
                        }
                        if !t.trim().is_empty() {
                            return Step::Answer(Answer::Ok(Chosen::Typed(t)));
                        }
                    }
                    match fl.get("pick") {
                        None if fl.has("typed") => Step::Refuse(d.none.clone()),
                        p => match pick(p, n) {
                            Some(Some(i)) => Step::Answer(Answer::Ok(Chosen::Row(i))),
                            Some(None) => Step::Refuse(d.none.clone()),
                            None => Step::Bad("pick"),
                        },
                    }
                }
                s => Step::other(s),
            },
        )
    }

    fn input(&mut self, d: &ui::Input) -> Answer<String> {
        let max = d.max.min(INPUT_MAX);
        self.ask(
            |id| enc::input(id, d),
            Rules::of(&d.buttons),
            None,
            &mut |said, fl| match said {
                Said::Ok => match fl.str("text").map(no_controls) {
                    Some(t) if t.chars().count() <= max => Step::Answer(Answer::Ok(t)),
                    _ => Step::Bad("text"),
                },
                s => Step::other(s),
            },
        )
    }

    fn password(&mut self, d: &ui::Password) -> Answer<Secret> {
        self.ask(
            |id| enc::password(id, d),
            Rules::of(&d.buttons),
            None,
            &mut |said, fl| match said {
                Said::Ok => match fl.take("secret") {
                    Some(Val::Secret(s)) => Step::Answer(Answer::Ok(s)),
                    Some(Val::Over) => Step::Refuse(over_cap()),
                    _ => Step::Bad("secret"),
                },
                s => Step::other(s),
            },
        )
    }

    fn yes_no(&mut self, d: &ui::Question) -> Answer<bool> {
        self.ask(
            |id| enc::question(id, d),
            Rules::of(&d.buttons),
            None,
            &mut |said, fl| match said {
                Said::Ok => match fl.bool("yes") {
                    Some(y) => Step::Answer(Answer::Ok(y)),
                    None => Step::Bad("yes"),
                },
                s => Step::other(s),
            },
        )
    }

    fn message(&mut self, d: &ui::Message) -> Answer<()> {
        let mut r = Rules::of(&d.buttons);
        r.back |= d.esc_back;
        self.ask(
            |id| enc::message(id, d),
            r,
            None,
            &mut |said, _| match said {
                Said::Ok => Step::Answer(Answer::Ok(())),
                s => Step::other(s),
            },
        )
    }

    fn view(&mut self, d: &ui::TextView) -> Answer<()> {
        self.ask(
            |id| enc::view(id, d),
            Rules::of(&d.buttons),
            None,
            &mut |said, _| match said {
                Said::Ok => Step::Answer(Answer::Ok(())),
                s => Step::other(s),
            },
        )
    }

    fn progress(&mut self, d: &ui::Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
        let mut r = Rules::default();
        r.add(&d.buttons);
        r.add(&d.hidden);
        let Some(id) = self.open(|id| enc::progress(id, d)) else {
            return Answer::Quit;
        };
        let mut shown = d.text.clone();
        let mut last: Option<(Option<u8>, Clean)> = None;
        let mut f = |said: Said, _: &mut Flat| match said {
            Said::Ok => Step::Answer(Answer::Ok(())),
            s => Step::other(s),
        };
        loop {
            let next_ms = match tick() {
                Tick::Done => {
                    return if self.send(enc::tick_done(id)) {
                        Answer::Ok(())
                    } else {
                        Answer::Quit
                    };
                }
                Tick::At {
                    text,
                    pct,
                    line,
                    next_ms,
                } => {
                    let text = text.filter(|t| *t != shown);
                    let same = last.as_ref().is_some_and(|(p, l)| *p == pct && *l == line);
                    if text.is_some() || !same {
                        if !self.send(enc::tick(id, text.as_ref(), pct, &line)) {
                            return Answer::Quit;
                        }
                        if let Some(t) = text {
                            shown = t;
                        }
                        last = Some((pct, line));
                    }
                    next_ms.max(TICK_MIN_MS)
                }
            };
            let until = self.wire.now_ms().saturating_add(next_ms);
            loop {
                let now = self.wire.now_ms();
                if now >= until {
                    break;
                }
                let ev = self.event(Some(until - now));
                if matches!(ev, Ev::Timeout) {
                    break;
                }
                if let Some(a) = self.route(id, ev, &r, &mut None, &mut f) {
                    return a;
                }
            }
        }
    }

    fn words(&mut self, d: &ui::Words) -> Answer<Secret> {
        self.ask(
            |id| enc::words(id, d),
            Rules::of(&d.buttons),
            None,
            &mut |said, fl| match said {
                Said::Ok if matches!(fl.get("secrets"), Some(Val::Over)) => {
                    Step::Refuse(over_cap())
                }
                Said::Ok => match secrets_of(fl, COUNT) {
                    Some(v) => take_words(&v),
                    None => Step::Bad("secrets"),
                },
                s => Step::other(s),
            },
        )
    }

    fn full_screen(&self) -> bool {
        true
    }

    fn passphrase(&mut self, d: &ui::Passphrase) -> Answer<Vec<Secret>> {
        let n = d.labels.len();
        self.ask(
            |id| enc::passphrase(id, d),
            Rules::of(&d.buttons),
            None,
            &mut |said, fl| match said {
                Said::Ok if matches!(fl.get("secrets"), Some(Val::Over)) => {
                    Step::Refuse(over_cap())
                }
                Said::Ok => match secrets_of(fl, n) {
                    Some(v) => Step::Answer(Answer::Ok(v)),
                    None => Step::Bad("secrets"),
                },
                s => Step::other(s),
            },
        )
    }

    fn review(&mut self, d: &ui::Review, typed: &mut Vec<String>) -> Answer<()> {
        let n = d.rows.len();
        let start = typed.clone();
        self.ask(
            |id| enc::review(id, d, &start),
            Rules::of(&d.buttons),
            None,
            &mut |said, fl| {
                let Some(v) = strings(fl.get("typed"), n) else {
                    return Step::Bad("typed");
                };
                *typed = v;
                match said {
                    Said::Ok => {
                        if let Some(why) = &d.blocked {
                            Step::Refuse(why.clone())
                        } else if let Some(row) = d
                            .rows
                            .iter()
                            .enumerate()
                            .find(|(i, x)| !ui::matches(&typed[*i], &x.expect))
                        {
                            Step::Refuse(row.1.wrong.clone())
                        } else {
                            Step::Answer(Answer::Ok(()))
                        }
                    }
                    s => Step::other(s),
                }
            },
        )
    }

    fn cycle(&mut self, d: &ui::Cycle) -> Answer<Vec<usize>> {
        self.ask(
            |id| enc::cycle(id, d),
            Rules::of(&d.buttons),
            None,
            &mut |said, fl| match said {
                Said::Ok => {
                    let Some(Val::Arr(v)) = fl.get("choices") else {
                        return Step::Bad("choices");
                    };
                    if v.len() != d.rows.len() {
                        return Step::Bad("choices");
                    }
                    let mut out = Vec::with_capacity(v.len());
                    for (item, row) in v.iter().zip(&d.rows) {
                        match item {
                            Item::Int(c)
                                if usize::try_from(*c).is_ok_and(|c| c < row.choices.len()) =>
                            {
                                out.push(*c as usize)
                            }
                            _ => return Step::Bad("choices"),
                        }
                    }
                    Step::Answer(Answer::Ok(out))
                }
                s => Step::other(s),
            },
        )
    }
}

impl<W: Wire> Pipe<W> {
    fn radio_of(&mut self, d: &ui::Radio, moved: Option<&mut dyn FnMut(usize)>) -> Answer<usize> {
        let n = d.items.len();
        let live = moved.is_some();
        let mut r = Rules::of(&d.buttons);
        if live {
            r.moved = n;
        }
        self.ask(
            |id| enc::radio(id, d, live),
            r,
            moved,
            &mut |said, fl| match said {
                Said::Ok => match pick(fl.get("pick"), n) {
                    Some(Some(i)) => match d.blocked.iter().find(|(b, _)| *b == i) {
                        Some((_, why)) => Step::Refuse(why.clone()),
                        None => Step::Answer(Answer::Ok(i)),
                    },
                    Some(None) => Step::Refuse(d.none.clone()),
                    None => Step::Bad("pick"),
                },
                s => Step::other(s),
            },
        )
    }
}
