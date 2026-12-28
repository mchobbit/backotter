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
use crate::text::Clean;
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

/// The row of the dialog's list that is chosen.
fn row(d: &Dialog) -> Option<usize> {
    d.list()?.cur
}

/// What is in the dialog's text field.
fn typed_text(d: &Dialog) -> String {
    d.field().map(|f| f.value_text()).unwrap_or_default()
}

impl<I: Io> FullScreen<I> {
    /// Runs `d` until it is answered.  OK is never greyed out: `ok` gives
    /// its answer, or says why not, each time it is pressed, and the
    /// dialog goes on with that as its notice.
    fn ask<T>(
        &mut self,
        d: &mut Dialog,
        ok: impl FnMut(&mut Dialog) -> Result<T, Clean>,
    ) -> Answer<T> {
        self.ask_watched(d, &mut |_| {}, ok)
    }

    /// `ask`, telling `watch` of the dialog after each key that changed
    /// it.
    fn ask_watched<T>(
        &mut self,
        d: &mut Dialog,
        watch: &mut dyn FnMut(&Dialog),
        mut ok: impl FnMut(&mut Dialog) -> Result<T, Clean>,
    ) -> Answer<T> {
        // autorewritten
        let mut fresh = true;
        loop {
            match self.run_watched(d, None, fresh, Some(&mut *watch)) {
                Ran::Act(Act::Ok) => match ok(d) {
                    Ok(t) => return Answer::Ok(t),
                    Err(why) => d.notice = Some(why),
                },
                ran => return ran.answer(),
            }
            // A notice is a small change, not a new dialog.
            fresh = false;
        }
    }
}

// A dialog's secrets are wiped when it drops, whatever the answer: they
// are taken out of it, never copied.
impl<I: Io> Ui for FullScreen<I> {
    fn full_screen(&self) -> bool {
        true
    }

    fn menu(&mut self, m: &ui::Menu) -> Answer<usize> {
        let mut d = Dialog::menu(m);
        match self.run(&mut d, None, true) {
            // With no rows there is nothing to pick.
            Ran::Act(Act::Ok) => row(&d).map_or(Answer::Back, Answer::Ok),
            ran => ran.answer(),
        }
    }

    fn radio(&mut self, r: &ui::Radio) -> Answer<usize> {
        self.radio_live(r, &mut |_| {})
    }

    fn radio_live(&mut self, r: &ui::Radio, moved: &mut dyn FnMut(usize)) -> Answer<usize> {
        // autorewritten
        let mut d = Dialog::radio(r);
        let mut at = row(&d);
        let mut watch = |d: &Dialog| {
            let now = row(d);
            if now != at {
                at = now;
                if let Some(i) = now {
                    moved(i);
                }
            }
        };
        self.ask_watched(&mut d, &mut watch, |d| {
            let i = row(d).ok_or_else(|| r.none.clone())?;
            match r.blocked.iter().find(|(blocked, _)| *blocked == i) {
                Some((_, why)) => Err(why.clone()),
                None => Ok(i),
            }
        })
    }

    fn choose(&mut self, c: &ui::Choose) -> Answer<ui::Chosen> {
        self.ask(&mut Dialog::choose(c), |d| {
            let typed = typed_text(d);
            if !d.on_list() && !typed.trim().is_empty() {
                return Ok(ui::Chosen::Typed(typed));
            }
            row(d).map(ui::Chosen::Row).ok_or_else(|| c.none.clone())
        })
    }

    fn input(&mut self, i: &ui::Input) -> Answer<String> {
        self.ask(&mut Dialog::input(i), |d| Ok(typed_text(d)))
    }

    fn password(&mut self, p: &ui::Password) -> Answer<Secret> {
        self.ask(&mut Dialog::password(p), |d| {
            Ok(d.field_mut().map(|f| f.take_secret()).unwrap_or_default())
        })
    }

    fn passphrase(&mut self, p: &ui::Passphrase) -> Answer<Vec<Secret>> {
        self.ask(&mut Dialog::passphrase(p), |d| Ok(d.take_secrets()))
    }

    fn words(&mut self, w: &ui::Words) -> Answer<Secret> {
        self.ask(&mut Dialog::words(w), |d| match d.words_part() {
            Some(words) => words.take(),
            // Never: `Dialog::words` always has them.
            None => Err(Clean::default()),
        })
    }

    fn yes_no(&mut self, q: &ui::Question) -> Answer<bool> {
        match self.ask(&mut Dialog::question(q), |_| Ok(true)) {
            Answer::Button(NO) => Answer::Ok(false),
            answer => answer,
        }
    }

    fn message(&mut self, m: &ui::Message) -> Answer<()> {
        self.ask(&mut Dialog::message(m), |_| Ok(()))
    }

    fn view(&mut self, v: &ui::TextView) -> Answer<()> {
        self.ask(&mut Dialog::view(v), |_| Ok(()))
    }

    fn progress(&mut self, p: &ui::Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
        match self.run(&mut Dialog::progress(p), Some(tick), true) {
            Ran::Done | Ran::Act(Act::Ok) => Answer::Ok(()),
            ran => ran.answer(),
        }
    }

    fn review(&mut self, r: &ui::Review, typed: &mut Vec<String>) -> Answer<()> {
        // autorewritten
        // The fields start as typed before for each row's same disk (the
        // app drops a value whose disk changed); a row is confirmed only
        // by what its own field holds.
        let mut d = Dialog::review(r, typed);
        let answer = self.ask(&mut d, |d| {
            if let Some(why) = &r.blocked {
                return Err(why.clone());
            }
            for (i, row) in r.rows.iter().enumerate() {
                let value = d.serials().and_then(|s| s.values.get(i));
                if !ui::matches(value.map_or("", String::as_str), &row.expect) {
                    d.focus_serial(i);
                    return Err(row.wrong.clone());
                }
            }
            Ok(())
        });
        // Back and Quit keep what was typed too.
        if let Some(s) = d.serials() {
            typed.clone_from(&s.values);
        }
        answer
    }

    fn cycle(&mut self, c: &ui::Cycle) -> Answer<Vec<usize>> {
        self.ask(&mut Dialog::cycle(c), |d| {
            Ok(d.cycle_part().map(|c| c.choice.clone()).unwrap_or_default())
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::term::out::{Caps, LineSet, Lines};
    use crate::testkit::{Checker, Rules};
    use crate::text::Clean;
    use crate::ui::{
        Button, Choose, Chosen, Chrome, Cycle, CycleRow, Input, Menu, Message, Passphrase,
        Password, Progress, Question, Radio, Review, SerialRow, TextView, Words,
    };
    use std::collections::VecDeque;

    /// Events at set times; time moves only as the runner waits.  With
    /// none left, a hang-up, or an error if `next_fails`.
    pub struct FakeIo {
        pub script: VecDeque<(u64, Event)>,
        pub now: u64,
        pub size: Size,
        pub frames: Vec<Vec<u8>>,
        pub profiles: Vec<Profile>,
        /// Until when each wait was to last.
        pub waits: Vec<u64>,
        pub next_fails: bool,
        /// Writes that work before one fails.
        pub writes_left: usize,
    }

    impl FakeIo {
        pub fn new(script: &[(u64, Event)]) -> FakeIo {
            // autorewritten
            FakeIo {
                script: script.iter().copied().collect(),
                now: 0,
                size: size(24, 80),
                frames: Vec::new(),
                profiles: Vec::new(),
                waits: Vec::new(),
                next_fails: false,
                writes_left: usize::MAX,
            }
        }
    }

    impl Io for FakeIo {
        fn next(&mut self, until: Option<u64>) -> io::Result<Event> {
            // autorewritten
            let until = until.expect("a wait always ends");
            self.waits.push(until);
            assert!(self.waits.len() < 1000, "the loop spins");
            let Some(&(at, event)) = self.script.front() else {
                return if self.next_fails {
                    Err(io::ErrorKind::BrokenPipe.into())
                } else {
                    Ok(Event::Hangup)
                };
            };
            // An event that waits already comes even when `until` is past.
            if at > until && at > self.now {
                self.now = self.now.max(until);
                return Ok(Event::Tick);
            }
            self.script.pop_front();
            self.now = self.now.max(at);
            if let Event::Resize(s) = event {
                self.size = s;
            }
            Ok(event)
        }
        fn queued(&self) -> bool {
            self.script.front().is_some_and(|&(at, _)| at <= self.now)
        }
        fn now_ms(&mut self) -> u64 {
            self.now
        }
        fn measure(&mut self) -> Size {
            self.size
        }
        fn write(&mut self, b: &[u8]) -> io::Result<()> {
            if self.writes_left == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            self.writes_left -= 1;
            self.frames.push(b.to_vec());
            Ok(())
        }
        fn set_profile(&mut self, p: &Profile) {
            self.profiles.push(p.clone());
        }
    }

    pub fn profile(lines: Lines, colour: bool, caps: Caps) -> Profile {
        // autorewritten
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

    fn size(rows: u16, cols: u16) -> Size {
        Size {
            rows,
            cols,
            assumed: false,
        }
    }

    fn key(at: u64, k: Key) -> (u64, Event) {
        (at, Event::Key(k, 1))
    }

    /// Each key 10 ms after the one before.
    fn keys(ks: &[Key]) -> Vec<(u64, Event)> {
        (1..).zip(ks).map(|(i, &k)| key(i * 10, k)).collect()
    }

    /// The keys that type `s`.
    fn typing(s: &str) -> Vec<Key> {
        s.chars()
            .map(|c| if c == ' ' { Key::Space } else { Key::Char(c) })
            .collect()
    }

    fn ui_sized(script: &[(u64, Event)], size: Size) -> FullScreen<FakeIo> {
        let p = profile(Lines::Utf8, true, Caps::ALL);
        FullScreen::new(FakeIo::new(script), &p, size)
    }

    fn ui(script: &[(u64, Event)]) -> FullScreen<FakeIo> {
        ui_sized(script, size(24, 80))
    }

    /// A terminal where these keys are pressed, one at a time.
    fn pressed(ks: &[Key]) -> FullScreen<FakeIo> {
        ui(&keys(ks))
    }

    fn o(s: &str) -> Clean {
        Clean::ours(s)
    }

    fn chrome() -> Chrome {
        Chrome::ours("Test", "A dialog")
    }

    fn menu() -> Menu {
        let items = (0..5).map(|i| (o(&format!("m{i}")), o("x"))).collect();
        Menu::new(Chrome::ours("Test", "A menu"), o("Pick one."), items)
    }

    fn radio(chosen: Option<usize>) -> Radio {
        let items = vec![o("a"), o("b"), o("c")];
        Radio::new(chrome(), o("Pick."), items, chosen)
    }

    /// A progress dialog with a Cancel button, 1, on `x`.
    fn progress() -> Progress {
        let mut p = Progress::new(
            Chrome::ours("Restore", "Restoring lovelace"),
            o("Copying your files back."),
        );
        p.buttons = vec![Button::other("Cancel", Some('x'), 1)];
        p
    }

    fn step(pct: Option<u8>, next_ms: u64) -> Tick {
        Tick::At {
            text: None,
            pct,
            line: o("of 61.2 GB"),
            next_ms,
        }
    }

    fn sent(f: &FullScreen<FakeIo>) -> String {
        String::from_utf8_lossy(&f.io.frames.concat()).into_owned()
    }

    fn lens(f: &FullScreen<FakeIo>) -> Vec<usize> {
        f.io.frames.iter().map(Vec::len).collect()
    }

    /// Which of the frames sent are full ones.
    fn full(f: &FullScreen<FakeIo>) -> Vec<usize> {
        let lens = lens(f);
        (0..lens.len()).filter(|&i| lens[i] > 1500).collect()
    }

    /// Every frame sent is allowed for the profile; the screen they
    /// leave, as text.
    fn checked(f: &FullScreen<FakeIo>) -> String {
        // autorewritten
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

    // The loop.

    #[test]
    fn a_menu_moves_and_enter_picks() {
        // autorewritten
        let mut f = pressed(&[
            Key::Down,
            Key::Down,
            Key::Up,
            Key::Down,
            Key::Down,
            Key::Enter,
        ]);
        assert_eq!(f.menu(&menu()), Answer::Ok(3));
        checked(&f);
        assert_eq!(lens(&f).len(), 6, "one before each key");
        // One full frame, then small diffs.
        assert_eq!(full(&f), [0]);
        assert!(lens(&f)[1..].iter().all(|&n| n < 200), "{:?}", lens(&f));
    }

    #[test]
    fn keys_that_came_together_are_drawn_once() {
        let mut f = ui(&[
            key(10, Key::Down),
            key(10, Key::Down),
            key(10, Key::Down),
            key(20, Key::Enter),
        ]);
        assert_eq!(f.menu(&menu()), Answer::Ok(3));
        assert_eq!(lens(&f).len(), 2, "at 0 and after the three");
    }

    #[test]
    fn a_waiting_dialog_is_redrawn_in_full_every_refresh() {
        let mut f = ui(&[key(150_000, Key::Enter)]);
        assert_eq!(f.menu(&menu()), Answer::Ok(0));
        assert_eq!(f.io.waits, [60_000, 120_000, 180_000]);
        assert_eq!(full(&f), [0, 1, 2], "at 0, 60 and 120 s: {:?}", lens(&f));
    }

    /// The time runs from the last full frame, whatever made it full, and
    /// on from one dialog to the next; a small one doesn't put it off.
    #[test]
    fn the_refresh_counts_from_the_last_full_frame() {
        // autorewritten
        let mut f = ui(&[
            key(10_000, Key::Down),
            key(20_000, Key::Enter),
            (30_000, Event::Resize(size(30, 100))),
            key(40_000, Key::Enter),
        ]);
        assert_eq!(f.menu(&menu()), Answer::Ok(1));
        assert_eq!(f.menu(&menu()), Answer::Ok(0));
        assert_eq!(f.io.waits, [60_000, 60_000, 80_000, 90_000]);
        assert_eq!(full(&f), [0, 2, 3]);
        // A refused OK is no new start.
        let mut f = ui(&[key(70_000, Key::Enter), key(80_000, Key::Esc)]);
        assert_eq!(f.radio(&radio(None)), Answer::Back);
        assert_eq!(f.io.waits, [60_000, 120_000, 120_000]);
        assert_eq!(full(&f), [0, 1]);
    }

    #[test]
    fn a_refresh_of_nothing_is_once_a_second() {
        let mut f = ui(&[key(1500, Key::Enter)]);
        f.profile.refresh_s = 0;
        assert_eq!(f.menu(&menu()), Answer::Ok(0));
        assert_eq!(f.io.waits, [1000, 2000]);
    }

    /// A redraw that falls due while keys are queued comes once they are
    /// handled.
    #[test]
    fn a_redraw_due_waits_for_the_queued_keys() {
        let mut f = ui(&[
            key(60_000, Key::Down),
            key(60_000, Key::Down),
            key(60_010, Key::Enter),
        ]);
        assert_eq!(f.menu(&menu()), Answer::Ok(2));
        assert_eq!(full(&f), [0, 1]);
        assert_eq!(f.io.waits, [60_000, 60_000, 120_000]);
    }

    #[test]
    fn a_signal_or_hang_up_quits() {
        let mut f = ui(&[(5, Event::Signal(15))]);
        assert_eq!(f.menu(&menu()), Answer::Quit);
        assert_eq!(f.signal(), Some(15));
        let mut f = ui(&[]);
        assert_eq!(f.menu(&menu()), Answer::Quit);
        assert_eq!(f.signal(), None);
        assert!(f.error().is_none());
    }

    /// The app may still ask something before it sees the signal: that
    /// runs, and the signal stays until a newer one.
    #[test]
    fn a_signal_outlives_the_next_dialogs() {
        // autorewritten
        let mut f = ui(&[
            (5, Event::Signal(15)),
            key(10, Key::Enter),
            (15, Event::Signal(1)),
        ]);
        assert_eq!(f.menu(&menu()), Answer::Quit);
        assert_eq!(f.menu(&menu()), Answer::Ok(0));
        assert_eq!(f.signal(), Some(15));
        assert_eq!(f.menu(&menu()), Answer::Quit);
        assert_eq!(f.signal(), Some(1));
    }

    #[test]
    fn an_error_quits_and_is_kept() {
        // autorewritten
        let kind = |f: &FullScreen<FakeIo>| f.error().map(io::Error::kind);
        let mut f = pressed(&[Key::Down, Key::Enter]);
        f.io.writes_left = 1;
        assert_eq!(f.menu(&menu()), Answer::Quit);
        assert_eq!(kind(&f), Some(io::ErrorKind::WriteZero));
        assert_eq!(f.signal(), None);
        // The next dialog runs, and a newer error takes its place.
        f.io.writes_left = usize::MAX;
        assert_eq!(f.menu(&menu()), Answer::Ok(0));
        assert_eq!(kind(&f), Some(io::ErrorKind::WriteZero));
        f.io.next_fails = true;
        assert_eq!(f.menu(&menu()), Answer::Quit);
        assert_eq!(kind(&f), Some(io::ErrorKind::BrokenPipe));
    }

    #[test]
    fn a_small_terminal_gets_the_notice_until_it_grows() {
        // autorewritten
        let small = size(14, 60);
        let script = [
            key(10, Key::Down),
            (20, Event::Resize(size(24, 80))),
            key(30, Key::Enter),
        ];
        let mut f = ui_sized(&script, small);
        assert_eq!(
            f.menu(&menu()),
            Answer::Ok(0),
            "Down went to the notice, not the menu"
        );
        let first = String::from_utf8_lossy(&f.io.frames[0]);
        assert!(
            first.contains("This window is too small") && first.contains("60 columns and 14 rows")
        );
        assert!(sent(&f).contains("A menu"), "the dialog after the resize");

        // One row or one column too few is too small.
        for s in [size(23, 80), size(24, 79)] {
            let mut f = ui_sized(&keys(&[Key::Enter]), s);
            assert_eq!(f.menu(&menu()), Answer::Quit, "{s:?}");
        }

        // Enter measures again.
        let mut f = ui_sized(&keys(&[Key::Enter, Key::Enter]), small);
        f.io.size = size(30, 100);
        assert_eq!(
            f.menu(&menu()),
            Answer::Ok(0),
            "Enter measured 100x30, then Enter picked"
        );
    }

    #[test]
    fn the_notice_takes_p_and_s_and_no_other_key() {
        // autorewritten
        let on_notice = |ks: &[Key]| ui_sized(&keys(ks), size(14, 60)).menu(&menu());
        // The menu has no Shell button, and isn't the first screen.
        for c in ['p', 'P'] {
            assert_eq!(on_notice(&[Key::Char(c)]), Answer::Plain);
        }
        for c in ['s', 'S'] {
            assert_eq!(on_notice(&[Key::Char(c)]), Answer::Shell);
        }
        let others = [Key::Esc, Key::Tab, Key::Char('l'), Key::Char('x')];
        assert_eq!(on_notice(&others), Answer::Quit, "the hang-up after them");
    }

    #[test]
    fn the_first_screen_takes_l_c_and_p() {
        // autorewritten
        let mut m = menu();
        m.chrome = m.chrome.first();
        let mut f = pressed(&[Key::Char('L'), Key::Char('c'), Key::Char('P')]);
        assert_eq!(f.menu(&m), Answer::Plain);
        let style = |p: &Profile| (p.lines, p.colour);
        assert_eq!(style(&f.profile), (Lines::Dec, false));
        let told: Vec<_> = f.io.profiles.iter().map(style).collect();
        assert_eq!(told, [(Lines::Dec, true), (Lines::Dec, false)]);
        assert_eq!(full(&f), [0, 1, 2], "each change is drawn in full");
        // Elsewhere they do nothing.
        let mut f = pressed(&[Key::Char('l'), Key::Char('c'), Key::Char('p'), Key::Enter]);
        assert_eq!(f.menu(&menu()), Answer::Ok(0));
        assert_eq!(style(&f.profile), (Lines::Utf8, true));
        assert!(f.io.profiles.is_empty());
    }

    /// On a console that can't draw DEC (the Linux VT), L skips it.
    #[test]
    fn l_skips_what_the_console_cant_draw() {
        let mut m = menu();
        m.chrome = m.chrome.first();
        let mut f = pressed(&[Key::Char('L'), Key::Char('P')]);
        f.profile.draws = LineSet::NO_DEC;
        assert_eq!(f.menu(&m), Answer::Plain);
        assert_eq!(f.profile.lines, Lines::Ascii);
    }

    // Progress: the ticker and the timer.

    #[test]
    fn progress_ticks_to_done_with_small_steps() {
        // autorewritten
        let mut f = ui(&[key(1_000_000, Key::Esc)]);
        let mut n = 0u8;
        let mut tick = || {
            n += 1;
            if n > 20 {
                Tick::Done
            } else {
                step(Some(n * 5), 500)
            }
        };
        assert_eq!(f.progress(&progress(), &mut tick), Answer::Ok(()));
        let screen = checked(&f);
        // Past the first frame and the first step, each update is small:
        // the bar's new cells, the figures, and the timer once a second.
        let sizes = lens(&f);
        assert!(sizes[2..].iter().all(|&s| s < 60), "{sizes:?}");
        assert!(
            screen.contains("100 %") && screen.contains("0:09"),
            "the timer counts:\n{screen}"
        );
    }

    #[test]
    fn a_ticker_done_at_once_draws_nothing() {
        let mut f = ui(&[(0, Event::Signal(15))]);
        assert_eq!(
            f.progress(&progress(), &mut || Tick::Done),
            Answer::Ok(()),
            "Done comes before the signal"
        );
        assert!(f.io.frames.is_empty());
        assert_eq!(f.signal(), None);
    }

    /// The timer counts from this dialog's start, and wakes the loop on
    /// its own seconds however long the ticker sleeps.
    #[test]
    fn the_timer_wakes_the_loop_each_second() {
        // autorewritten
        let mut f = ui(&[key(5300, Key::Enter), key(7500, Key::Char('x'))]);
        assert_eq!(f.menu(&menu()), Answer::Ok(0));
        let mut asked = 0;
        let mut tick = || {
            asked += 1;
            step(None, 60_000)
        };
        assert_eq!(f.progress(&progress(), &mut tick), Answer::Button(1));
        assert_eq!(asked, 1);
        assert_eq!(f.io.waits[1..], [6300, 7300, 8300]);
        assert!(checked(&f).contains("0:02"));
    }

    #[test]
    fn a_ticker_is_asked_every_10_ms_at_most() {
        let mut f = ui(&[key(25, Key::Char('x'))]);
        let mut asked = 0;
        let mut tick = || {
            asked += 1;
            step(None, 0)
        };
        assert_eq!(f.progress(&progress(), &mut tick), Answer::Button(1));
        assert_eq!((asked, &f.io.waits[..]), (3, &[10, 20, 30][..]));
    }

    #[test]
    fn a_ticker_goes_on_under_the_notice() {
        // autorewritten
        let mut f = ui_sized(&[], size(14, 60));
        f.io.script.push_back(key(1_000_000, Key::Enter));
        let mut left = 3;
        let mut tick = || {
            left -= 1;
            if left == 0 {
                Tick::Done
            } else {
                step(None, 100)
            }
        };
        assert_eq!(f.progress(&progress(), &mut tick), Answer::Ok(()));
        assert_eq!(f.io.now, 200);
    }

    #[test]
    fn progress_is_left_by_a_letter_drawn_or_hidden() {
        // autorewritten
        let run = |p: &Progress, ks: &[Key]| pressed(ks).progress(p, &mut || step(None, 5));
        let mut p = progress();
        // Nothing has the focus: Enter does nothing.
        assert_eq!(run(&p, &[Key::Enter, Key::Char('x')]), Answer::Button(1));
        assert_eq!(run(&p, &[Key::Char('l')]), Answer::Quit);
        p.hidden = vec![
            Button::other("Log", Some('l'), 2),
            Button::other("Log again", Some('l'), 3),
            Button::other("Hidden by Cancel", Some('x'), 4),
        ];
        assert_eq!(run(&p, &[Key::Char('L')]), Answer::Button(2));
        assert_eq!(run(&p, &[Key::Char('x')]), Answer::Button(1));
        // The first screen's own letters come after a hidden one.
        p.chrome = p.chrome.first();
        assert_eq!(run(&p, &[Key::Char('l')]), Answer::Button(2));
        assert_eq!(run(&p, &[Key::Char('p')]), Answer::Plain);
        p.buttons = vec![Button::ok()];
        assert_eq!(run(&p, &[Key::Tab, Key::Enter]), Answer::Ok(()));
    }

    // Each dialog's answers.

    #[test]
    fn esc_backs_out_and_buttons_answer() {
        // autorewritten
        assert_eq!(pressed(&[Key::Esc]).menu(&menu()), Answer::Back);
        let mut m = menu();
        m.buttons.push(Button::shell());
        m.buttons.push(Button::other("Keyboard", Some('k'), 7));
        assert_eq!(pressed(&[Key::Char('s')]).menu(&m), Answer::Shell);
        assert_eq!(pressed(&[Key::Char('K')]).menu(&m), Answer::Button(7));
        assert_eq!(
            pressed(&[Key::Tab, Key::Tab, Key::Enter]).menu(&m),
            Answer::Back
        );
        assert_eq!(
            pressed(&[Key::Down, Key::Tab, Key::Enter]).menu(&m),
            Answer::Ok(1),
            "OK picks the current row too"
        );
    }

    #[test]
    fn a_menu_of_nothing_goes_back() {
        let m = Menu::new(chrome(), o("No disks."), Vec::new());
        assert_eq!(pressed(&[Key::Enter]).menu(&m), Answer::Back);
        assert_eq!(pressed(&[Key::Tab, Key::Enter]).menu(&m), Answer::Back);
    }

    #[test]
    fn a_radio_with_nothing_chosen_says_why_ok_waits() {
        // autorewritten
        let mut f = pressed(&[Key::Enter, Key::Tab, Key::Enter, Key::Enter]);
        assert_eq!(f.radio(&radio(None)), Answer::Quit);
        assert!(checked(&f).contains("Pick one first"), "said again");
        assert_eq!(full(&f), [0], "the notice is a small change");
        let mut f = pressed(&[Key::Enter, Key::Enter, Key::Down, Key::Down, Key::Enter]);
        assert_eq!(f.radio(&radio(None)), Answer::Ok(1));
        assert!(sent(&f).contains("Pick one first"));
        assert!(
            !checked(&f).contains("Pick one first"),
            "a key takes it away"
        );
    }

    #[test]
    fn a_blocked_row_says_why_ok_waits() {
        // autorewritten
        let mut r = radio(Some(1));
        r.blocked = vec![
            (0, o("Not a.")),
            (1, o("Bad checksum.")),
            (1, o("Never said.")),
        ];
        let mut f = pressed(&[Key::Enter]);
        assert_eq!(f.radio(&r), Answer::Quit);
        assert!(checked(&f).contains("Bad checksum."));
        assert_eq!(full(&f), [0]);
        assert_eq!(
            pressed(&[Key::Enter, Key::Down, Key::Enter]).radio(&r),
            Answer::Ok(2)
        );
    }

    #[test]
    fn a_live_radio_tells_each_row_once() {
        // autorewritten
        let mut r = radio(Some(0));
        r.try_it = Some(o("Try it here:"));
        r.blocked = vec![(1, o("Not b."))];
        let told = |r: &Radio, ks: &[Key]| {
            let mut rows = Vec::new();
            let mut f = pressed(ks);
            let answer = f.radio_live(r, &mut |i| rows.push(i));
            checked(&f);
            (answer, rows)
        };
        // Not the row it starts on, nor its row again for a key typed to
        // try it, or once OK was refused.
        assert_eq!(told(&r, &[Key::Tab, Key::Esc]), (Answer::Back, vec![]));
        let ks = [
            Key::Up,
            Key::Down,
            Key::Enter,
            Key::Tab,
            Key::Char('q'),
            Key::Enter,
            Key::Tab,
            Key::Tab,
            Key::Tab,
            Key::Down,
            Key::Down,
            Key::Enter,
        ];
        assert_eq!(told(&r, &ks), (Answer::Ok(2), vec![1, 2]));
        let ks = [Key::Down, Key::Down, Key::Up, Key::Esc];
        assert_eq!(told(&r, &ks), (Answer::Back, vec![1, 2, 1]));
        r.chosen = None;
        let ks = [Key::Enter, Key::Down, Key::Enter];
        assert_eq!(told(&r, &ks), (Answer::Ok(0), vec![0]));
    }

    /// Type a location with backups found: Enter on the list takes the
    /// row; typing in the field and Enter takes the address; Enter on a
    /// row with something typed still takes the row; OK with an empty
    /// field takes the row.
    #[test]
    fn a_list_and_a_field_answer_a_row_or_what_was_typed() {
        // autorewritten
        let mut c = Choose::new(
            Chrome::ours("Machine", "Where is the backup?"),
            o("Found:"),
            vec![o("disk a"), o("disk b")],
            Some(0),
        );
        c.between = o("Or type:");
        c.buttons = vec![Button::ok(), Button::shell()];
        let row = |i| Answer::Ok(Chosen::Row(i));
        let typed = |s: &str| Answer::Ok(Chosen::Typed(s.into()));
        let choose = |c: &Choose, ks: &[Key]| pressed(ks).choose(c);

        let mut f = pressed(&[Key::Down, Key::Enter]);
        assert_eq!(f.choose(&c), row(1));
        assert!(
            checked(&f).contains("(*) disk b"),
            "the choice follows the focus"
        );
        assert_eq!(
            choose(&c, &[Key::Enter]),
            row(0),
            "the first row chosen at the start"
        );
        assert_eq!(
            choose(&c, &[Key::Tab, Key::Char('/'), Key::Char('s'), Key::Enter]),
            typed("/s"),
            "s is typed in the field, not Shell"
        );
        let back_to_the_list = [
            Key::Tab,
            Key::Char('/'),
            Key::Tab,
            Key::Tab,
            Key::Tab,
            Key::Enter,
        ];
        assert_eq!(
            choose(&c, &back_to_the_list),
            row(0),
            "the list again: its row"
        );
        assert_eq!(
            choose(&c, &[Key::Tab, Key::Tab, Key::Enter]),
            row(0),
            "OK, the field empty"
        );
        assert_eq!(
            choose(&c, &[Key::Tab, Key::Space, Key::Enter]),
            row(0),
            "only a space typed"
        );
        assert_eq!(
            choose(
                &c,
                &[
                    Key::Tab,
                    Key::Char('/'),
                    Key::Char('x'),
                    Key::Tab,
                    Key::Enter
                ]
            ),
            typed("/x"),
            "OK with an address typed"
        );
        c.focus_field = true;
        c.value = "/y ".into();
        assert_eq!(
            choose(&c, &[Key::Enter]),
            typed("/y "),
            "the focus in the field, the text as it was typed"
        );
        c.value.clear();
        c.chosen = None;
        let mut f = pressed(&[Key::Enter]);
        assert_eq!(f.choose(&c), Answer::Quit);
        assert!(checked(&f).contains("Pick one first"));
        assert_eq!(full(&f), [0]);
    }

    #[test]
    fn an_input_answers_what_was_typed() {
        let mut i = Input::new(chrome(), o("Type it."));
        assert_eq!(pressed(&[Key::Enter]).input(&i), Answer::Ok(String::new()));
        i.value = " a".into();
        let ks = [Key::Char('b'), Key::Space, Key::Enter];
        assert_eq!(pressed(&ks).input(&i), Answer::Ok(" ab ".into()));
        assert_eq!(pressed(&[Key::Esc]).input(&i), Answer::Back);
    }

    #[test]
    fn a_password_is_typed_and_comes_back_as_a_secret() {
        // autorewritten
        let ks = [
            Key::Char('p'),
            Key::Char('w'),
            Key::Char('x'),
            Key::Backspace,
            Key::Space,
            Key::Char('s'),
            Key::Enter,
        ];
        let mut f = pressed(&ks);
        match f.password(&Password::new(
            Chrome::ours("Repository", "The backup password"),
            o("Type it."),
        )) {
            Answer::Ok(s) => assert_eq!(s.expose(), b"pw s"),
            _ => panic!("no secret"),
        }
        assert!(!sent(&f).contains("pw"), "no cell ever holds the secret");
        assert!(checked(&f).contains("[****"));
    }

    #[test]
    fn a_passphrase_answers_each_field_in_order() {
        // autorewritten
        let labels = vec![o("Passphrase:"), o("Type it again:")];
        let p = Passphrase::new(chrome(), o("A new one."), labels);
        let ks = [
            typing("one"),
            vec![Key::Enter],
            typing("two"),
            vec![Key::Enter],
        ]
        .concat();
        match pressed(&ks).passphrase(&p) {
            Answer::Ok(s) => {
                let s: Vec<_> = s.iter().map(Secret::expose).collect();
                assert_eq!(s, [b"one", b"two"]);
            }
            _ => panic!("no secrets"),
        }
        assert!(matches!(pressed(&[Key::Esc]).passphrase(&p), Answer::Back));
    }

    #[test]
    fn the_words_say_what_is_missing_then_answer() {
        // autorewritten
        let w = Words::new(chrome(), o("Type them."), o(""));
        let mut f = pressed(&[Key::Enter]);
        assert!(matches!(f.words(&w), Answer::Quit));
        assert!(checked(&f).contains("word 1 is empty"));
        assert_eq!(full(&f), [0]);

        let mut ks = vec![Key::Enter];
        ks.extend(typing(&"abandon ".repeat(11)));
        ks.extend(typing("abou"));
        ks.push(Key::Enter);
        match pressed(&ks).words(&w) {
            Answer::Ok(s) => {
                let want = "abandon ".repeat(11) + "about";
                assert_eq!(s.expose(), want.as_bytes());
            }
            _ => panic!("no words"),
        }
        assert!(matches!(pressed(&[Key::Esc]).words(&w), Answer::Back));
    }

    #[test]
    fn yes_no_message_and_view() {
        // autorewritten
        let mut q = Question::new(chrome(), o("Sure?"));
        assert_eq!(pressed(&[Key::Enter]).yes_no(&q), Answer::Ok(true));
        assert_eq!(
            pressed(&[Key::Right, Key::Enter]).yes_no(&q),
            Answer::Ok(false)
        );
        q.buttons = vec![Button::back(), Button::other("Why", Some('w'), 0)];
        assert_eq!(pressed(&[Key::Esc]).yes_no(&q), Answer::Back);
        assert_eq!(pressed(&[Key::Char('w')]).yes_no(&q), Answer::Button(0));

        let mut m = Message::new(chrome(), o("Hi."));
        assert_eq!(pressed(&[Key::Enter]).message(&m), Answer::Ok(()));
        m.esc_back = true;
        assert_eq!(pressed(&[Key::Esc]).message(&m), Answer::Back);

        let mut v = TextView::new(chrome(), vec![o("one"), o("two")]);
        assert_eq!(pressed(&[Key::Enter]).view(&v), Answer::Ok(()));
        v.buttons.push(Button::shell());
        assert_eq!(pressed(&[Key::Char('s')]).view(&v), Answer::Shell);
    }

    fn review() -> Review {
        // autorewritten
        let row = |text: &str, expect: &str, wrong: &str| SerialRow {
            text: o(text),
            expect: expect.into(),
            width: 8,
            ask: o(""),
            wrong: o(wrong),
            confirmed: o(""),
        };
        Review {
            chrome: chrome(),
            text: o("These disks are erased."),
            rows: vec![
                row("disk one", "AB1", "Not disk one's."),
                row("disk two", "CD2", "Not disk two's."),
            ],
            after: o(""),
            blocked: None,
            notice: None,
            plain: o(""),
            buttons: vec![Button::new("Restore", None, Act::Ok), Button::back()],
        }
    }

    fn values(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// Enter goes through the fields to Restore; the first row that is
    /// wrong gets the focus, so typing goes on there.
    #[test]
    fn review_needs_every_row_confirmed() {
        // autorewritten
        let r = review();
        let ks = [
            typing("ab1"),
            vec![Key::Enter],
            typing("CD"),
            vec![Key::Enter, Key::Enter],
        ]
        .concat();
        let mut typed = Vec::new();
        let mut f = pressed(&ks);
        assert_eq!(f.review(&r, &mut typed), Answer::Quit);
        let screen = checked(&f);
        assert!(screen.contains("Not disk two's.") && !screen.contains("Not disk one's."));
        assert_eq!(full(&f), [0]);
        assert_eq!(typed, values(&["ab1", "CD"]));

        let ks = [ks, vec![Key::Char('2'), Key::Enter, Key::Enter]].concat();
        typed.clear();
        assert_eq!(pressed(&ks).review(&r, &mut typed), Answer::Ok(()));
        assert_eq!(typed, values(&["ab1", "CD2"]));

        // Both wrong: the first is said, and its field has the focus.
        let ks = [Key::Enter, Key::Enter, Key::Enter, Key::Char('x')];
        let mut typed = Vec::new();
        let mut f = pressed(&ks);
        assert_eq!(f.review(&r, &mut typed), Answer::Quit);
        assert!(sent(&f).contains("Not disk one's."));
        assert_eq!(typed, values(&["x", ""]));
    }

    #[test]
    fn review_hands_back_what_was_typed_with_every_answer() {
        // autorewritten
        for (last, answer) in [
            ((90, Event::Hangup), Answer::Quit),
            ((90, Event::Signal(15)), Answer::Quit),
            (key(90, Key::Esc), Answer::Back),
        ] {
            let mut typed = values(&["AB"]);
            let script = [key(10, Key::Char('1')), last];
            assert_eq!(ui(&script).review(&review(), &mut typed), answer);
            assert_eq!(typed, values(&["AB1", ""]));
        }
    }

    #[test]
    fn review_never_passes_a_blocked_plan_or_an_unknown_serial() {
        // autorewritten
        let to_restore = [Key::Enter, Key::Enter, Key::Enter];
        let mut r = review();
        r.blocked = Some(o("The plan has a problem."));
        let mut typed = values(&["AB1", "wrong"]);
        let mut f = pressed(&to_restore);
        assert_eq!(f.review(&r, &mut typed), Answer::Quit);
        assert!(
            checked(&f).contains("The plan has a problem."),
            "before any row"
        );

        let mut r = review();
        r.rows[1].expect = " ".into();
        for value in ["", " "] {
            let mut typed = values(&["AB1", value]);
            assert_eq!(
                pressed(&to_restore).review(&r, &mut typed),
                Answer::Quit,
                "nothing to confirm it by"
            );
        }
    }

    #[test]
    fn a_review_of_no_disks_leaves_typed_alone() {
        let mut r = review();
        r.rows.clear();
        let mut typed = values(&["kept"]);
        assert_eq!(
            pressed(&[Key::Enter]).review(&r, &mut typed),
            Answer::Ok(())
        );
        assert_eq!(typed, values(&["kept"]));
    }

    #[test]
    fn a_cycle_answers_each_rows_choice() {
        // autorewritten
        let row = |start| CycleRow {
            label: o("/  "),
            choices: vec![o("ext4"), o("xfs"), o("btrfs")],
            start,
            note: o(""),
        };
        let c = Cycle {
            chrome: chrome(),
            text: o("Filesystems."),
            rows: vec![row(0), row(2)],
            after: o(""),
            as_was: o("as it was"),
            changed: o("changed"),
            cant: o("can't"),
            buttons: vec![Button::ok(), Button::back()],
        };
        assert_eq!(pressed(&[Key::Enter]).cycle(&c), Answer::Ok(vec![0, 2]));
        let ks = [Key::Space, Key::Down, Key::Space, Key::Space, Key::Enter];
        assert_eq!(pressed(&ks).cycle(&c), Answer::Ok(vec![1, 1]));
        assert_eq!(pressed(&[Key::Space, Key::Esc]).cycle(&c), Answer::Back);
    }

    /// The app hands the terminal back before a shell by this.
    #[test]
    fn it_is_full_screen() {
        assert!(ui(&[]).full_screen());
    }
}
