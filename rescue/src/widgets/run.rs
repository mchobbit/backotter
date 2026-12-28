//! The full-screen runner: the `Ui` on a terminal.  One loop per dialog
//! around the events (term/event.rs): keys to the dialog, resizes, the
//! periodic full redraw (the profile's `refresh_s`, which heals a screen
//! a kernel message garbled), a progress dialog's ticker and its timer,
//! and SIGHUP, SIGTERM and hang-ups, which end it with `Answer::Quit`.
//!
//! - Each new dialog is a full redraw; within one, only what changed is
//!   sent, once the keys that came together are all handled.
//! - A terminal smaller than 80x24 gets the too-small notice instead
//!   (D10), at its own size, until it grows.
//! - On the first screen (`Chrome::first`) `L` cycles the line style,
//!   `C` turns colour on and off, and `P` answers `Answer::Plain` (D4).
//!
//! Where events come from and bytes go is the `Io` trait: `Term` for the
//! real terminal, a fake in the tests.

use std::io;

use crate::screen::{self, Screen};
use crate::secret::Secret;
use crate::term::event::{Event, Term};
use crate::term::keys::Key;
use crate::term::profile::Profile;
use crate::term::tty::{self, Size};
use crate::ui::{self, Act, Answer, Tick, Ui};

use super::small::too_small;
use super::{Dialog, Did, NO};

pub trait Io {
    /// The next event; `Tick` at `until` (from `now_ms`) if nothing came.
    fn next(&mut self, until: Option<u64>) -> io::Result<Event>;
    /// Whether events are waiting already.
    fn queued(&self) -> bool;
    fn now_ms(&mut self) -> u64;
    /// The terminal's size, read now.
    fn measure(&mut self) -> Size;
    /// One frame's bytes.
    fn write(&mut self, b: &[u8]) -> io::Result<()>;
    /// `L` or `C` changed the profile.
    fn set_profile(&mut self, p: &Profile);
}

impl Io for Term {
    fn next(&mut self, until: Option<u64>) -> io::Result<Event> {
        self.events.next(until)
    }

    fn queued(&self) -> bool {
        self.events.queued()
    }

    fn now_ms(&mut self) -> u64 {
        self.events.now_ms()
    }

    fn measure(&mut self) -> Size {
        // Not `events.size()`, which is up to 250 ms old.
        tty::size()
    }

    // `Term` has these two itself, and its own win over the trait's.
    fn write(&mut self, b: &[u8]) -> io::Result<()> {
        Term::write(self, b)
    }

    fn set_profile(&mut self, p: &Profile) {
        Term::set_profile(self, p);
    }
}

/// How a dialog's loop ended.
enum Ran {
    /// A button, or a key that does what one does.
    Act(Act),
    /// `P` on the first screen, or `p` on the too-small notice.
    Plain,
    /// A signal, a hang-up or an error.
    Quit,
    /// The ticker said so.
    Done,
}

impl Ran {
    /// The answer that is the same for every dialog.
    fn answer<T>(self) -> Answer<T> {
        match self {
            Ran::Act(Act::Back) => Answer::Back,
            Ran::Act(Act::Shell) => Answer::Shell,
            Ran::Act(Act::Other(n)) => Answer::Button(n),
            Ran::Plain => Answer::Plain,
            // OK and Done are each dialog's own to answer.
            Ran::Act(Act::Ok) | Ran::Quit | Ran::Done => Answer::Quit,
        }
    }
}

pub struct FullScreen<I: Io> {
    io: I,
    screen: Screen,
    pub profile: Profile,
    signal: Option<i32>,
    error: Option<io::Error>,
    /// When the last full frame went out.
    full_at: u64,
}

impl FullScreen<Term> {
    /// The real terminal, raw, for `p` (not a plain profile).
    pub fn open(p: &Profile) -> io::Result<FullScreen<Term>> {
        let term = Term::open(p)?;
        let size = term.events.size();
        Ok(FullScreen::new(term, p, size))
    }
}

impl<I: Io> FullScreen<I> {
    pub fn new(io: I, p: &Profile, size: Size) -> FullScreen<I> {
        FullScreen {
            io,
            screen: Screen::new(p.lines, p.colour, p.caps, size),
            profile: p.clone(),
            signal: None,
            error: None,
            full_at: 0,
        }
    }

    /// The signal that ended a dialog with `Answer::Quit`, to exit with
    /// as 128 + it once the terminal is back.
    pub fn signal(&self) -> Option<i32> {
        self.signal
    }

    /// The error that ended a dialog with `Answer::Quit`, if one did.
    pub fn error(&self) -> Option<&io::Error> {
        self.error.as_ref()
    }

    pub fn io(&mut self) -> &mut I {
        &mut self.io
    }

    pub fn into_io(self) -> I {
        self.io
    }

    /// The loop of one dialog, until a button is pressed (`Ran::Act`),
    /// the ticker says Done, or it has to end.  A `fresh` dialog starts
    /// with a full redraw.
    fn run(
        &mut self,
        d: &mut Dialog,
        ticker: Option<&mut dyn FnMut() -> Tick>,
        fresh: bool,
    ) -> Ran {
        self.run_watched(d, ticker, fresh, None)
    }

    /// `run`, telling `watch` of the dialog after each key that changed
    /// it.
    fn run_watched(
        &mut self,
        d: &mut Dialog,
        ticker: Option<&mut dyn FnMut() -> Tick>,
        fresh: bool,
        watch: Option<&mut dyn FnMut(&Dialog)>,
    ) -> Ran {
        // autorewritten
        self.run_inner(d, ticker, fresh, watch).unwrap_or_else(|e| {
            self.error = Some(e);
            Ran::Quit
        })
    }

    fn run_inner(
        &mut self,
        d: &mut Dialog,
        mut ticker: Option<&mut dyn FnMut() -> Tick>,
        fresh: bool,
        mut watch: Option<&mut dyn FnMut(&Dialog)>,
    ) -> io::Result<Ran> {
        // autorewritten
        let refresh_ms = self.profile.refresh_s.saturating_mul(1000).max(1000);
        let start = self.io.now_ms();
        if fresh {
            self.screen.invalidate();
        }
        let mut tick_at = start;
        loop {
            let now = self.io.now_ms();
            let elapsed_s = now.saturating_sub(start) / 1000;
            if let Some(tick) = &mut ticker {
                if now >= tick_at {
                    match tick() {
                        Tick::Done => return Ok(Ran::Done),
                        Tick::At {
                            text,
                            pct,
                            line,
                            next_ms,
                        } => {
                            d.set_progress(text, pct, line);
                            tick_at = now.saturating_add(next_ms.max(10));
                        }
                    }
                }
                d.set_elapsed(elapsed_s);
            }
            if now >= self.full_at.saturating_add(refresh_ms) {
                self.screen.invalidate();
            }
            // Keys that came together are all handled before it draws.
            if !self.io.queued() {
                self.draw(d, now)?;
            }

            // Wake for the ticker, the timer's next second and the redraw.
            let mut until = self.full_at.saturating_add(refresh_ms);
            if ticker.is_some() {
                let next_second = start + (elapsed_s + 1) * 1000;
                until = until.min(tick_at).min(next_second);
            }
            let ended = match self.io.next(Some(until))? {
                Event::Key(k, _) if self.small() => self.key_when_small(k),
                Event::Key(k, _) => self.key(d, k, &mut watch),
                Event::Resize(size) => {
                    self.screen.resize(size);
                    None
                }
                Event::Tick => None,
                Event::Signal(sig) => {
                    self.signal = Some(sig);
                    Some(Ran::Quit)
                }
                Event::Hangup => Some(Ran::Quit),
            };
            if let Some(ran) = ended {
                return Ok(ran);
            }
        }
    }

    fn small(&self) -> bool {
        !self.screen.fits(screen::ROWS, screen::COLS)
    }

    fn draw(&mut self, d: &mut Dialog, now: u64) -> io::Result<()> {
        // autorewritten
        // Any full frame, whatever asked for it, puts off the next redraw.
        if self.screen.pending_full() {
            self.full_at = now;
        }
        let canvas = if self.small() {
            too_small(self.screen.size())
        } else {
            d.canvas()
        };
        let bytes = self.screen.frame(&canvas);
        self.io.write(&bytes)
    }

    /// A key on the too-small notice; the dialog never sees it.
    fn key_when_small(&mut self, k: Key) -> Option<Ran> {
        // autorewritten
        match k {
            Key::Char('p' | 'P') => Some(Ran::Plain),
            Key::Char('s' | 'S') => Some(Ran::Act(Act::Shell)),
            Key::Enter => {
                let size = self.io.measure();
                self.screen.resize(size);
                None
            }
            _ => None,
        }
    }

    fn key(
        &mut self,
        d: &mut Dialog,
        k: Key,
        watch: &mut Option<&mut dyn FnMut(&Dialog)>,
    ) -> Option<Ran> {
        // autorewritten
        match d.key(k) {
            Did::Press(i) => Some(Ran::Act(d.buttons[i].act)),
            Did::Pick => Some(Ran::Act(Act::Ok)),
            Did::Back => Some(Ran::Act(Act::Back)),
            Did::Letter(c) => self.letter(d, c),
            Did::Changed => {
                if let Some(watch) = watch {
                    watch(d);
                }
                None
            }
            Did::Nothing => None,
        }
    }

    /// A letter none of the dialog's buttons has: one of its hidden ones,
    /// else the first screen's `L`, `C` and `P`.
    fn letter(&mut self, d: &Dialog, c: char) -> Option<Ran> {
        // autorewritten
        if let Some(b) = d.hidden.iter().find(|b| b.key == Some(c)) {
            return Some(Ran::Act(b.act));
        }
        if !d.chrome.first {
            return None;
        }
        let p = &mut self.profile;
        match c {
            // Only the styles this console draws (profile.rs's table).
            'l' => p.lines = p.lines.next_in(p.draws),
            'c' => p.colour = !p.colour,
            'p' => return Some(Ran::Plain),
            _ => return None,
        }
        self.screen.set_profile(p.lines, p.colour, p.caps);
        self.io.set_profile(p);
        None
    }
}

impl<I: Io> Ui for FullScreen<I> {
    fn menu(&mut self, m: &ui::Menu) -> Answer<usize> {
        let mut d = Dialog::menu(m);
        match self.run(&mut d, None, true) {
            Ran::Act(Act::Ok) => match d.list().and_then(|l| l.cur) {
                Some(i) => Answer::Ok(i),
                None => Answer::Back,
            },
            r => r.answer(),
        }
    }

    fn radio(&mut self, r: &ui::Radio) -> Answer<usize> {
        let mut d = Dialog::radio(r);
        let mut fresh = true;
        loop {
            match self.run(&mut d, None, fresh) {
                Ran::Act(Act::Ok) => match d.list().and_then(|l| l.cur) {
                    Some(i) => match r.blocked.iter().find(|(b, _)| *b == i) {
                        Some((_, why)) => d.notice = Some(why.clone()),
                        None => return Answer::Ok(i),
                    },
                    // Not greyed out: it says why, and again each time.
                    None => d.notice = Some(r.none.clone()),
                },
                x => return x.answer(),
            }
            fresh = false;
        }
    }

    fn choose(&mut self, c: &ui::Choose) -> Answer<ui::Chosen> {
        let mut d = Dialog::choose(c);
        let mut fresh = true;
        loop {
            match self.run(&mut d, None, fresh) {
                Ran::Act(Act::Ok) => {
                    let typed = d.field().map(|f| f.value_text()).unwrap_or_default();
                    if !d.on_list() && !typed.trim().is_empty() {
                        return Answer::Ok(ui::Chosen::Typed(typed));
                    }
                    match d.list().and_then(|l| l.cur) {
                        Some(i) => return Answer::Ok(ui::Chosen::Row(i)),
                        None => d.notice = Some(c.none.clone()),
                    }
                }
                x => return x.answer(),
            }
            fresh = false;
        }
    }

    fn input(&mut self, i: &ui::Input) -> Answer<String> {
        let mut d = Dialog::input(i);
        match self.run(&mut d, None, true) {
            Ran::Act(Act::Ok) => Answer::Ok(d.field().map(|f| f.value_text()).unwrap_or_default()),
            r => r.answer(),
        }
    }

    fn password(&mut self, p: &ui::Password) -> Answer<Secret> {
        let mut d = Dialog::password(p);
        // The dialog's own Secret is wiped when `d` drops, whatever the
        // answer.
        match self.run(&mut d, None, true) {
            Ran::Act(Act::Ok) => {
                Answer::Ok(d.field_mut().map(|f| f.take_secret()).unwrap_or_default())
            }
            r => r.answer(),
        }
    }

    fn yes_no(&mut self, q: &ui::Question) -> Answer<bool> {
        let mut d = Dialog::question(q);
        match self.run(&mut d, None, true) {
            Ran::Act(Act::Ok) => Answer::Ok(true),
            Ran::Act(Act::Other(NO)) => Answer::Ok(false),
            r => r.answer(),
        }
    }

    fn message(&mut self, m: &ui::Message) -> Answer<()> {
        let mut d = Dialog::message(m);
        match self.run(&mut d, None, true) {
            Ran::Act(Act::Ok) => Answer::Ok(()),
            r => r.answer(),
        }
    }

    fn view(&mut self, v: &ui::TextView) -> Answer<()> {
        let mut d = Dialog::view(v);
        match self.run(&mut d, None, true) {
            Ran::Act(Act::Ok) => Answer::Ok(()),
            r => r.answer(),
        }
    }

    fn progress(&mut self, p: &ui::Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
        let mut d = Dialog::progress(p);
        match self.run(&mut d, Some(tick), true) {
            Ran::Done | Ran::Act(Act::Ok) => Answer::Ok(()),
            r => r.answer(),
        }
    }

    fn words(&mut self, w: &ui::Words) -> Answer<Secret> {
        let mut d = Dialog::words(w);
        let mut fresh = true;
        loop {
            match self.run(&mut d, None, fresh) {
                Ran::Act(Act::Ok) => match d.words_part().map(|p| p.take()) {
                    Some(Ok(s)) => return Answer::Ok(s),
                    // Says why, each time it is pressed.
                    Some(Err(why)) => d.notice = Some(why),
                    None => return Answer::Back,
                },
                x => return x.answer(),
            }
            fresh = false;
        }
    }

    fn radio_live(&mut self, r: &ui::Radio, moved: &mut dyn FnMut(usize)) -> Answer<usize> {
        let mut d = Dialog::radio(r);
        let mut fresh = true;
        let mut at = d.list().and_then(|l| l.cur);
        let mut watch = |d: &Dialog| {
            let now = d.list().and_then(|l| l.cur);
            if now != at {
                at = now;
                if let Some(i) = now {
                    moved(i);
                }
            }
        };
        loop {
            match self.run_watched(&mut d, None, fresh, Some(&mut watch)) {
                Ran::Act(Act::Ok) => match d.list().and_then(|l| l.cur) {
                    Some(i) => match r.blocked.iter().find(|(b, _)| *b == i) {
                        Some((_, why)) => d.notice = Some(why.clone()),
                        None => return Answer::Ok(i),
                    },
                    None => d.notice = Some(r.none.clone()),
                },
                x => return x.answer(),
            }
            fresh = false;
        }
    }

    fn full_screen(&self) -> bool {
        true
    }

    fn passphrase(&mut self, p: &ui::Passphrase) -> Answer<Vec<Secret>> {
        let mut d = Dialog::passphrase(p);
        // The fields' Secrets are wiped when `d` drops, whatever the
        // answer.
        match self.run(&mut d, None, true) {
            Ran::Act(Act::Ok) => Answer::Ok(d.take_secrets()),
            r => r.answer(),
        }
    }

    fn review(&mut self, r: &ui::Review, typed: &mut Vec<String>) -> Answer<()> {
        // The fields start as typed before for each row's same disk (the
        // app drops a value whose disk changed); a row is confirmed only
        // by what its own field holds.
        let mut d = Dialog::review(r, typed);
        let mut fresh = true;
        loop {
            let ran = self.run(&mut d, None, fresh);
            if let Some(x) = d.serials() {
                *typed = x.values.clone();
            }
            match ran {
                Ran::Act(Act::Ok) => {
                    // Not greyed out: it says why, each time.
                    if let Some(why) = &r.blocked {
                        d.notice = Some(why.clone());
                    } else if let Some(i) = r.rows.iter().enumerate().position(|(i, x)| {
                        !ui::matches(typed.get(i).map_or("", String::as_str), &x.expect)
                    }) {
                        d.notice = Some(r.rows[i].wrong.clone());
                        d.focus_serial(i);
                    } else {
                        return Answer::Ok(());
                    }
                }
                x => return x.answer(),
            }
            fresh = false;
        }
    }

    fn cycle(&mut self, c: &ui::Cycle) -> Answer<Vec<usize>> {
        let mut d = Dialog::cycle(c);
        match self.run(&mut d, None, true) {
            Ran::Act(Act::Ok) => {
                Answer::Ok(d.cycle_part().map(|x| x.choice.clone()).unwrap_or_default())
            }
            r => r.answer(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::term::out::{Caps, LineSet, Lines};
    use crate::testkit::{Checker, Rules};
    use crate::text::Clean;
    use crate::ui::{Button, Chrome, Menu, Message, Password, Progress, Question, Radio};
    use std::collections::VecDeque;

    /// Events at set times; time moves only as the runner waits.  With
    /// none left, a hang-up.
    pub struct FakeIo {
        pub script: VecDeque<(u64, Event)>,
        pub now: u64,
        pub size: Size,
        pub frames: Vec<Vec<u8>>,
        pub profiles: Vec<Profile>,
    }

    impl FakeIo {
        pub fn new(script: &[(u64, Event)]) -> FakeIo {
            FakeIo {
                script: script.iter().copied().collect(),
                now: 0,
                size: Size {
                    rows: 24,
                    cols: 80,
                    assumed: false,
                },
                frames: Vec::new(),
                profiles: Vec::new(),
            }
        }
    }

    impl Io for FakeIo {
        fn next(&mut self, until: Option<u64>) -> io::Result<Event> {
            match (self.script.front(), until) {
                (Some(&(at, _)), Some(u)) if at > u => {
                    self.now = self.now.max(u);
                    Ok(Event::Tick)
                }
                (Some(&(at, e)), _) => {
                    self.script.pop_front();
                    self.now = self.now.max(at);
                    if let Event::Resize(s) = e {
                        self.size = s;
                    }
                    Ok(e)
                }
                (None, _) => Ok(Event::Hangup),
            }
        }
        fn queued(&self) -> bool {
            false
        }
        fn now_ms(&mut self) -> u64 {
            self.now
        }
        fn measure(&mut self) -> Size {
            self.size
        }
        fn write(&mut self, b: &[u8]) -> io::Result<()> {
            self.frames.push(b.to_vec());
            Ok(())
        }
        fn set_profile(&mut self, p: &Profile) {
            self.profiles.push(p.clone());
        }
    }

    pub fn profile(lines: Lines, colour: bool, caps: Caps) -> Profile {
        Profile {
            plain: None,
            lines,
            colour,
            caps,
            draws: LineSet::ALL,
            esc_ms: 100,
            refresh_s: 60,
            serial: false,
            rule: "test".into(),
            lines_why: "test".into(),
            colour_why: "test".into(),
        }
    }

    fn keys(ks: &[Key]) -> Vec<(u64, Event)> {
        ks.iter()
            .enumerate()
            .map(|(i, &k)| (i as u64 * 10, Event::Key(k, i as u32)))
            .collect()
    }

    fn ui(script: &[(u64, Event)]) -> FullScreen<FakeIo> {
        let p = profile(Lines::Utf8, true, Caps::ALL);
        FullScreen::new(
            FakeIo::new(script),
            &p,
            Size {
                rows: 24,
                cols: 80,
                assumed: false,
            },
        )
    }

    fn o(s: &str) -> Clean {
        Clean::ours(s)
    }

    fn menu() -> Menu {
        let items = (0..5).map(|i| (o(&format!("m{i}")), o("x"))).collect();
        Menu::new(Chrome::ours("Test", "A menu"), o("Pick one."), items)
    }

    /// Every frame sent is allowed for the profile; the screen they
    /// leave, as text.
    fn checked(f: &FullScreen<FakeIo>) -> String {
        let mut ck = Checker::new(Rules {
            lines: Lines::Utf8,
            colour: true,
            caps: Caps::ALL,
            rows: 24,
            cols: 80,
        });
        for fr in &f.io.frames {
            ck.feed(fr);
        }
        assert_eq!(ck.result(), Ok(()));
        let mut s = String::new();
        for r in 1..=24 {
            for c in 1..=80 {
                s.push(ck.shown(r, c).map_or(' ', |(ch, _)| ch));
            }
            s.push('\n');
        }
        s
    }

    #[test]
    fn a_menu_moves_and_enter_picks() {
        let mut f = ui(&keys(&[
            Key::Down,
            Key::Down,
            Key::Up,
            Key::Down,
            Key::Down,
            Key::Enter,
        ]));
        assert_eq!(f.menu(&menu()), Answer::Ok(3));
        checked(&f);
        // One full frame, then small diffs.
        assert!(f.io.frames[0].len() > 1500);
        assert!(
            f.io.frames[1..].iter().all(|fr| fr.len() < 200),
            "{:?}",
            f.io.frames.iter().map(Vec::len).collect::<Vec<_>>()
        );
    }

    #[test]
    fn esc_backs_out_and_buttons_answer() {
        assert_eq!(ui(&keys(&[Key::Esc])).menu(&menu()), Answer::Back);
        let mut m = menu();
        m.buttons.push(Button::shell());
        m.buttons.push(Button::other("Keyboard", Some('k'), 7));
        assert_eq!(ui(&keys(&[Key::Char('s')])).menu(&m), Answer::Shell);
        assert_eq!(ui(&keys(&[Key::Char('K')])).menu(&m), Answer::Button(7));
        assert_eq!(
            ui(&keys(&[Key::Tab, Key::Tab, Key::Enter])).menu(&m),
            Answer::Back
        );
    }

    #[test]
    fn a_radio_with_nothing_chosen_says_why_ok_waits() {
        let r = Radio::new(
            Chrome::ours("Machine", "Which machine?"),
            o("Pick."),
            vec![o("a"), o("b")],
            None,
        );
        let mut f = ui(&keys(&[
            Key::Enter,
            Key::Enter,
            Key::Down,
            Key::Down,
            Key::Enter,
        ]));
        assert_eq!(f.radio(&r), Answer::Ok(1));
        let shown = String::from_utf8_lossy(&f.io.frames.concat()).to_string();
        assert!(shown.contains("Pick one first"), "the notice");
        checked(&f);
    }

    /// Type a location with backups found: Enter on the list takes the
    /// row; typing in the field and Enter takes the address; Enter on a
    /// row with something typed still takes the row; OK with an empty
    /// field takes the row.
    #[test]
    fn a_list_and_a_field_answer_a_row_or_what_was_typed() {
        let mut c = crate::ui::Choose::new(
            Chrome::ours("Machine", "Where is the backup?"),
            o("Found:"),
            vec![o("disk a"), o("disk b")],
            Some(0),
        );
        c.between = o("Or type:");
        c.buttons = vec![Button::ok(), Button::shell()];
        let mut f = ui(&keys(&[Key::Down, Key::Enter]));
        assert_eq!(f.choose(&c), Answer::Ok(crate::ui::Chosen::Row(1)));
        assert!(
            checked(&f).contains("(*) disk b"),
            "the choice follows the focus"
        );
        let mut f = ui(&keys(&[Key::Enter]));
        assert_eq!(
            f.choose(&c),
            Answer::Ok(crate::ui::Chosen::Row(0)),
            "the first row chosen at the start"
        );
        let mut f = ui(&keys(&[
            Key::Tab,
            Key::Char('/'),
            Key::Char('s'),
            Key::Enter,
        ]));
        assert_eq!(
            f.choose(&c),
            Answer::Ok(crate::ui::Chosen::Typed("/s".into())),
            "s is typed in the field, not Shell"
        );
        let mut f = ui(&keys(&[
            Key::Tab,
            Key::Char('/'),
            Key::Tab,
            Key::Tab,
            Key::Tab,
            Key::Enter,
        ]));
        assert_eq!(
            f.choose(&c),
            Answer::Ok(crate::ui::Chosen::Row(0)),
            "the list again: its row"
        );
        let mut f = ui(&keys(&[Key::Tab, Key::Tab, Key::Enter]));
        assert_eq!(
            f.choose(&c),
            Answer::Ok(crate::ui::Chosen::Row(0)),
            "OK, the field empty"
        );
        let mut f = ui(&keys(&[
            Key::Tab,
            Key::Char('/'),
            Key::Char('x'),
            Key::Tab,
            Key::Enter,
        ]));
        assert_eq!(
            f.choose(&c),
            Answer::Ok(crate::ui::Chosen::Typed("/x".into())),
            "OK with an address typed"
        );
        c.focus_field = true;
        c.value = "/y".into();
        let mut f = ui(&keys(&[Key::Enter]));
        assert_eq!(
            f.choose(&c),
            Answer::Ok(crate::ui::Chosen::Typed("/y".into())),
            "the focus in the field"
        );
    }

    #[test]
    fn a_password_is_typed_and_comes_back_as_a_secret() {
        let ks = [
            Key::Char('p'),
            Key::Char('w'),
            Key::Char('x'),
            Key::Backspace,
            Key::Space,
            Key::Char('s'),
            Key::Enter,
        ];
        let mut f = ui(&keys(&ks));
        match f.password(&Password::new(
            Chrome::ours("Repository", "The backup password"),
            o("Type it."),
        )) {
            Answer::Ok(s) => assert_eq!(s.expose(), b"pw s"),
            _ => panic!("no secret"),
        }
        let sent = String::from_utf8_lossy(&f.io.frames.concat()).to_string();
        assert!(!sent.contains("pw"), "no cell ever holds the secret");
        assert!(checked(&f).contains("[****"));
    }

    #[test]
    fn yes_no_and_message() {
        let q = Question::new(Chrome::ours("a", "b"), o("Sure?"));
        assert_eq!(ui(&keys(&[Key::Enter])).yes_no(&q), Answer::Ok(true));
        assert_eq!(
            ui(&keys(&[Key::Right, Key::Enter])).yes_no(&q),
            Answer::Ok(false)
        );
        assert_eq!(
            ui(&keys(&[Key::Enter])).message(&Message::new(Chrome::ours("a", "b"), o("Hi."))),
            Answer::Ok(())
        );
    }

    #[test]
    fn a_signal_or_hang_up_quits() {
        let mut f = ui(&[(5, Event::Signal(15))]);
        assert_eq!(f.menu(&menu()), Answer::Quit);
        assert_eq!(f.signal(), Some(15));
        let mut f = ui(&[]);
        assert_eq!(f.menu(&menu()), Answer::Quit);
        assert_eq!(f.signal(), None);
    }

    #[test]
    fn a_small_terminal_gets_the_notice_until_it_grows() {
        let small = Size {
            rows: 14,
            cols: 60,
            assumed: false,
        };
        let p = profile(Lines::Utf8, true, Caps::ALL);
        let script = [
            (10, Event::Key(Key::Down, 1)),
            (
                20,
                Event::Resize(Size {
                    rows: 24,
                    cols: 80,
                    assumed: false,
                }),
            ),
            (30, Event::Key(Key::Enter, 2)),
        ];
        let mut f = FullScreen::new(FakeIo::new(&script), &p, small);
        assert_eq!(
            f.menu(&menu()),
            Answer::Ok(0),
            "Down went to the notice, not the menu"
        );
        let first = String::from_utf8_lossy(&f.io.frames[0]).to_string();
        assert!(
            first.contains("This window is too small") && first.contains("60 columns and 14 rows")
        );
        let after = String::from_utf8_lossy(&f.io.frames.concat()).to_string();
        assert!(after.contains("A menu"), "the dialog after the resize");
        // p goes on in plain mode; Enter measures again.
        let mut f = FullScreen::new(
            FakeIo::new(&[(10, Event::Key(Key::Char('p'), 1))]),
            &p,
            small,
        );
        assert_eq!(f.menu(&menu()), Answer::Plain);
        let mut f = FullScreen::new(
            FakeIo::new(&[
                (10, Event::Key(Key::Enter, 1)),
                (20, Event::Key(Key::Enter, 2)),
            ]),
            &p,
            small,
        );
        f.io.size = Size {
            rows: 30,
            cols: 100,
            assumed: false,
        };
        assert_eq!(
            f.menu(&menu()),
            Answer::Ok(0),
            "Enter measured 100x30, then Enter picked"
        );
    }

    #[test]
    fn the_first_screen_takes_l_c_and_p() {
        let mut m = menu();
        m.chrome = m.chrome.first();
        let mut f = ui(&keys(&[Key::Char('L'), Key::Char('c'), Key::Char('P')]));
        assert_eq!(f.menu(&m), Answer::Plain);
        assert_eq!((f.profile.lines, f.profile.colour), (Lines::Dec, false));
        assert_eq!(f.io.profiles.len(), 2);
        // Elsewhere they do nothing.
        let mut f = ui(&keys(&[Key::Char('l'), Key::Char('p'), Key::Enter]));
        assert_eq!(f.menu(&menu()), Answer::Ok(0));
        assert_eq!(f.profile.lines, Lines::Utf8);
    }

    /// On a console that can't draw DEC (the Linux VT), L skips it.
    #[test]
    fn l_skips_what_the_console_cant_draw() {
        let mut m = menu();
        m.chrome = m.chrome.first();
        let mut f = ui(&keys(&[Key::Char('L'), Key::Char('P')]));
        f.profile.draws = LineSet::NO_DEC;
        assert_eq!(f.menu(&m), Answer::Plain);
        assert_eq!(f.profile.lines, Lines::Ascii);
    }

    #[test]
    fn a_waiting_dialog_is_redrawn_in_full_every_refresh() {
        let mut f = ui(&[(150_000, Event::Key(Key::Enter, 1))]);
        assert_eq!(f.menu(&menu()), Answer::Ok(0));
        let full: Vec<usize> =
            f.io.frames
                .iter()
                .map(Vec::len)
                .filter(|&n| n > 1500)
                .collect();
        assert_eq!(
            full.len(),
            3,
            "at 0, 60 and 120 s: {:?}",
            f.io.frames.iter().map(Vec::len).collect::<Vec<_>>()
        );
    }

    #[test]
    fn progress_ticks_to_done_with_small_steps() {
        let mut p = Progress::new(
            Chrome::ours("Restore", "Restoring lovelace"),
            o("Copying your files back."),
        );
        p.buttons = vec![Button::other("Cancel", Some('x'), 1)];
        let mut f = ui(&[]);
        f.io.script.push_back((1_000_000, Event::Key(Key::Esc, 1)));
        let mut n = 0u8;
        let mut tick = || {
            n += 1;
            if n > 20 {
                Tick::Done
            } else {
                Tick::At {
                    text: None,
                    pct: Some(n * 5),
                    line: o("of 61.2 GB"),
                    next_ms: 500,
                }
            }
        };
        assert_eq!(f.progress(&p, &mut tick), Answer::Ok(()));
        let screen = checked(&f);
        // Past the first frame and the first step, each update is small:
        // the bar's new cells, the figures, and the timer once a second.
        let sizes: Vec<usize> = f.io.frames.iter().map(Vec::len).collect();
        assert!(sizes[2..].iter().all(|&s| s < 60), "{sizes:?}");
        assert!(
            screen.contains("100 %") && screen.contains("0:09"),
            "the timer counts:\n{screen}"
        );
        // A button's letter leaves it, Enter doesn't.
        let mut f = ui(&keys(&[Key::Enter, Key::Char('x')]));
        let mut tick = || Tick::At {
            text: None,
            pct: None,
            line: o("running"),
            next_ms: 5,
        };
        assert_eq!(f.progress(&p, &mut tick), Answer::Button(1));
    }
}
