//! Plain mode (docs/design/rescue-tui.md, "Plain mode"; rescue-screens.md,
//! "Plain mode"): the same `Ui` calls as numbered questions and answers,
//! one line at a time, for a screen reader, a dumb terminal or a serial
//! log.
//!
//! - No escape sequences at all, and nothing rewrites a line: every
//!   string is a `Clean`, and non-ASCII shows as `?` unless the locale
//!   is UTF-8.  Text wraps at 72 columns.
//! - Lines are read in cooked mode, at most 4 KiB each.  `ISIG` stays
//!   on, so Ctrl-C ends bko-rescue (the launcher starts it again).
//!   Reads wait in poll, so a signal caught meanwhile (`tty::Quiet`, or
//!   a caller that catches SIGINT, SIGHUP and SIGTERM while a child
//!   runs) ends the dialog with `Answer::Quit`.
//! - A password is read with echo, line editing and ISIG off
//!   (`tty::Quiet`), byte by byte into the `Secret`, never through a
//!   `String`: Backspace takes a character off, Ctrl-U empties it,
//!   Ctrl-C quits.  Nothing typed is shown.  A SIGHUP or SIGTERM then
//!   ends the program only once echo is back on.
//! - An empty line where text is typed shows the other choices, so no
//!   text or password can be taken for a command.
//! - Progress is one line per change of the text above the gauge, and a
//!   percentage line at most every 10 % or 60 s.

use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::mem::ManuallyDrop;
use std::time::Instant;

use crate::secret::Secret;
use crate::term::ffi;
use crate::term::out::Lines;
use crate::term::tty;
use crate::text::{self, Clean};
use crate::ui::{self, Act, Answer, Button, Chrome, Tick, Ui};

/// The longest line read; the rest of a longer one is dropped, and the
/// question asked again.
pub const LINE_MAX: usize = 4096;
/// Where plain mode wraps.
pub const WIDTH: usize = 72;
/// A percentage line at most this often, unless 10 % more is done.
pub const PCT_EVERY_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Byte {
    Got(u8),
    Timeout,
    Eof,
    /// A caught signal is waiting: the dialog ends, and what was typed
    /// of a line is dropped.
    Signal,
}

/// Where plain mode's lines go and its bytes come from.
pub trait Line {
    fn write(&mut self, s: &str) -> io::Result<()>;
    /// One byte, waiting at most `timeout_ms` (None: until one comes).
    fn read(&mut self, timeout_ms: Option<u64>) -> io::Result<Byte>;
    /// Echo and line editing off (for a password), or back on.
    fn quiet(&mut self, on: bool) -> io::Result<()>;
    fn now_ms(&mut self) -> u64;
}

/// fd 0 and stdout.  fd 0 is read a byte at a time, with no buffer of
/// ours, so a password's bytes go only into its `Secret`.
pub struct StdLine {
    input: ManuallyDrop<File>,
    start: Instant,
    quiet: Option<tty::Quiet>,
}

impl Default for StdLine {
    fn default() -> Self {
        StdLine::new()
    }
}

impl StdLine {
    pub fn new() -> StdLine {
        StdLine {
            input: ffi::stdin_file(),
            start: Instant::now(),
            quiet: None,
        }
    }

    /// Wait in poll a second at a time, never in read, which glibc's
    /// signal() (SA_RESTART) would restart after a caught signal.  A
    /// caught signal waiting is `Byte::Signal`: with echo off the caller
    /// turns echo back on, and then the signal ends the program
    /// (`tty::Quiet`); the demo's restore page catches them while the
    /// fake runs, and cleans up first.  With no handler, nothing is ever
    /// pending: the signal has ended the program already.
    fn read_polled(&mut self, timeout_ms: Option<u64>) -> io::Result<Byte> {
        // autorewritten
        let start = self.now_ms();
        loop {
            if ffi::signal_pending() {
                return Ok(Byte::Signal);
            }
            let left = match timeout_ms {
                Some(t) => t.saturating_sub(self.now_ms().saturating_sub(start)),
                None => u64::MAX,
            };
            if left == 0 {
                return Ok(Byte::Timeout);
            }
            match ffi::poll_in(0, left.min(1000) as i32) {
                Ok(true) => return self.read_byte(),
                Ok(false) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }

    fn read_byte(&mut self) -> io::Result<Byte> {
        // autorewritten
        let mut b = [0];
        loop {
            match self.input.read(&mut b) {
                Ok(0) => return Ok(Byte::Eof),
                Ok(_) => return Ok(Byte::Got(b[0])),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                // EIO: the terminal went away.
                Err(e) if e.raw_os_error() == Some(5) => return Ok(Byte::Eof),
                Err(e) => return Err(e),
            }
        }
    }
}

impl Line for StdLine {
    fn write(&mut self, s: &str) -> io::Result<()> {
        let mut o = io::stdout().lock();
        o.write_all(s.as_bytes())?;
        o.flush()
    }

    fn read(&mut self, timeout_ms: Option<u64>) -> io::Result<Byte> {
        self.read_polled(timeout_ms)
    }

    fn quiet(&mut self, on: bool) -> io::Result<()> {
        use std::io::IsTerminal as _;
        if !on {
            self.quiet = None;
        } else if self.quiet.is_none() && io::stdin().is_terminal() {
            self.quiet = Some(tty::Quiet::enter()?);
        }
        Ok(())
    }

    fn now_ms(&mut self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// A line read.
enum Read {
    Line(String),
    TooLong,
    Timeout,
    Eof,
}

/// What a choice prompt got.
enum Pick {
    /// A number, counted from 0.
    Num(usize),
    /// One of the lettered choices, by its index.
    Choice(usize),
    Quit,
}

/// A lettered choice: its letter, its words, and what it does.
struct Opt {
    key: char,
    label: Clean,
    act: Act,
}

/// Plain mode on a `Line`.
pub struct Plain<L: Line> {
    line: L,
    lines: Lines,
    started: bool,
    /// Bytes of a line not yet ended (a progress dialog reads with
    /// timeouts), and one past LINE_MAX when it is too long.
    pending: Vec<u8>,
    /// A CR ended the last line: drop the LF after it.
    after_cr: bool,
    error: Option<io::Error>,
}

/// Letters plain mode gives buttons: their own, then b for Back, s for
/// Shell, o for OK, else the first free letter of the label, else any.
/// A button that finds no letter free is left out.
fn letters(buttons: &[Button], taken: &[char]) -> Vec<Opt> {
    // autorewritten
    let mut used = taken.to_vec();
    used.extend(buttons.iter().filter_map(|b| b.key));
    let mut opts = Vec::new();
    for b in buttons {
        let usual = match b.act {
            Act::Back => Some('b'),
            Act::Shell => Some('s'),
            Act::Ok => Some('o'),
            Act::Other(_) => None,
        };
        let label = b.label.chars().map(|c| c.to_ascii_lowercase());
        let free = usual
            .into_iter()
            .chain(label.filter(char::is_ascii_lowercase))
            .chain('a'..='z')
            .find(|c| !used.contains(c));
        let Some(key) = b.key.or(free) else { continue };
        used.push(key);
        opts.push(Opt {
            key,
            label: lower_first(&b.label),
            act: b.act,
        });
    }
    opts
}

/// `letters` for every button but OK, which a row's number or the text
/// typed stands for.
fn letters_but_ok(buttons: &[Button], taken: &[char]) -> Vec<Opt> {
    let others: Vec<Button> = buttons
        .iter()
        .filter(|b| b.act != Act::Ok)
        .cloned()
        .collect();
    letters(&others, taken)
}

/// A button's label as a choice: "Use recovery key instead" reads "use
/// recovery key instead"; "OK" stays as it is.
fn lower_first(label: &Clean) -> Clean {
    if !label.chars().any(char::is_lowercase) {
        return label.clone();
    }
    let mut rest = label.chars();
    let first = rest.next().into_iter().flat_map(char::to_lowercase);
    Clean::line(&first.chain(rest).collect::<String>(), usize::MAX)
}

impl<L: Line> Plain<L> {
    /// `lines` is the profile's: UTF-8 shows the letters `Clean` keeps,
    /// anything else shows them as `?`.
    pub fn new(line: L, lines: Lines) -> Plain<L> {
        Plain {
            line,
            lines,
            started: false,
            pending: Vec::new(),
            after_cr: false,
            error: None,
        }
    }

    pub fn line(&mut self) -> &mut L {
        &mut self.line
    }

    pub fn into_line(self) -> L {
        self.line
    }

    /// The error that ended a dialog with `Answer::Quit`, if one did.
    pub fn error(&self) -> Option<&io::Error> {
        self.error.as_ref()
    }

    fn out(&mut self, s: &str) -> io::Result<()> {
        self.line.write(s)
    }

    /// One `Clean` line as this terminal shows it.
    fn shown(&self, c: &Clean) -> String {
        let lines = self.lines;
        c.chars().map(|ch| text::shown(ch, lines)).collect()
    }

    /// Text, wrapped at WIDTH, a line each.
    fn say(&mut self, t: &Clean) -> io::Result<()> {
        // autorewritten
        if t.is_empty() {
            return Ok(());
        }
        let mut s = String::new();
        for line in text::wrap(t, WIDTH) {
            s += &self.shown(&line);
            s += "\n";
        }
        self.out(&s)
    }

    /// The first line ever, then the dialog's title.
    fn header(&mut self, c: &Chrome) -> io::Result<()> {
        if !self.started {
            self.started = true;
            self.out("BackOtter rescue (plain mode)\n")?;
        }
        self.say(&c.banner)?;
        self.say(&c.title)
    }

    /// The next line, its control characters dropped.  After a timeout
    /// the next call goes on with what was typed of it.
    fn read_line(&mut self, timeout: Option<u64>) -> io::Result<Read> {
        // autorewritten
        loop {
            let b = match self.line.read(timeout)? {
                Byte::Got(b) => b,
                Byte::Timeout => return Ok(Read::Timeout),
                Byte::Signal => {
                    self.pending.clear();
                    return Ok(Read::Eof);
                }
                Byte::Eof if self.pending.is_empty() => return Ok(Read::Eof),
                // A last line with no newline.
                Byte::Eof => b'\n',
            };
            let after_cr = std::mem::take(&mut self.after_cr);
            match b {
                b'\n' if after_cr => {}
                b'\n' | b'\r' => {
                    self.after_cr = b == b'\r';
                    let typed = std::mem::take(&mut self.pending);
                    if typed.len() > LINE_MAX {
                        return Ok(Read::TooLong);
                    }
                    let mut line = String::from_utf8_lossy(&typed).into_owned();
                    line.retain(|c| !c.is_control());
                    return Ok(Read::Line(line));
                }
                // One byte past LINE_MAX is enough to tell.
                _ if self.pending.len() > LINE_MAX => {}
                _ => self.pending.push(b),
            }
        }
    }

    /// The password's bytes, with echo off, and whether more were typed
    /// than a `Secret` holds; None for Ctrl-C, Ctrl-D on an empty line,
    /// or the end of input.
    fn read_secret(&mut self) -> io::Result<Option<(Secret, bool)>> {
        // autorewritten
        const CTRL_C: u8 = 0x03;
        const CTRL_D: u8 = 0x04;
        const CTRL_U: u8 = 0x15;
        const BACKSPACE: u8 = 0x08;
        const DEL: u8 = 0x7f;
        let mut secret = Secret::new();
        let mut too_long = false;
        loop {
            let b = match self.line.read(None)? {
                Byte::Got(b) => b,
                Byte::Timeout => continue,
                Byte::Eof | Byte::Signal => return Ok(None),
            };
            let after_cr = std::mem::take(&mut self.after_cr);
            match b {
                b'\n' if after_cr => {}
                b'\n' | b'\r' => {
                    self.after_cr = b == b'\r';
                    return Ok(Some((secret, too_long)));
                }
                CTRL_C => return Ok(None),
                CTRL_D if secret.is_empty() => return Ok(None),
                CTRL_U => {
                    secret.clear();
                    too_long = false;
                }
                BACKSPACE | DEL => {
                    secret.pop_char();
                }
                0x00..=0x1f => {}
                _ => {
                    if !secret.push_byte(b) {
                        too_long = true;
                    }
                }
            }
        }
    }

    fn act<T>(a: Act) -> Answer<T> {
        match a {
            Act::Back => Answer::Back,
            Act::Shell => Answer::Shell,
            Act::Other(n) => Answer::Button(n),
            // OK is each dialog's own to answer.
            Act::Ok => Answer::Quit,
        }
    }

    /// A dialog's answer: Quit for an error, which `error` then tells.
    fn done<T>(&mut self, r: io::Result<Answer<T>>) -> Answer<T> {
        r.unwrap_or_else(|e| {
            self.error = Some(e);
            Answer::Quit
        })
    }

    /// The lettered choices on lines of their own, then `Choose [...]: `,
    /// until a choice comes.  An empty or wrong line asks again.
    fn choose(&mut self, numbers: usize, opts: &[Opt]) -> io::Result<Pick> {
        self.choose_flow(&[], numbers, opts, None)
    }

    /// `choose`, with NUMBERED choices before the lettered ones, in the
    /// same flowing lines (a disk's list: `1) WDC ...   2) ...   b)
    /// back`).  An empty line is EMPTY's number when there is one.
    fn choose_flow(
        &mut self,
        numbered: &[Clean],
        numbers: usize,
        opts: &[Opt],
        empty: Option<usize>,
    ) -> io::Result<Pick> {
        // autoreviewed: original kept
        let mut items: Vec<String> = numbered
            .iter()
            .enumerate()
            .map(|(i, l)| format!(" {}) {}", i + 1, self.shown(l)))
            .collect();
        items.extend(
            opts.iter()
                .map(|o| format!(" {}) {}", o.key, self.shown(&o.label))),
        );
        let mut line = String::from(" ");
        let mut block = String::new();
        for item in items {
            if line.len() > 1 && line.chars().count() + 2 + item.chars().count() > WIDTH {
                block.push_str(&line);
                block.push('\n');
                line = String::from(" ");
            }
            if line.len() > 1 {
                line.push_str("  ");
            }
            line.push_str(&item);
        }
        if line.len() > 1 {
            block.push_str(&line);
            block.push('\n');
        }
        self.out(&block)?;
        self.ask(numbers.max(numbered.len()), opts, empty)
    }

    /// `Choose [...]: ` until a choice comes.
    fn ask(&mut self, numbers: usize, opts: &[Opt], empty: Option<usize>) -> io::Result<Pick> {
        // autoreviewed: original kept
        let mut keys: Vec<String> = Vec::new();
        match numbers {
            0 => {}
            1 => keys.push("1".into()),
            n => keys.push(format!("1-{n}")),
        }
        keys.extend(opts.iter().map(|o| o.key.to_string()));
        let prompt = format!("Choose [{}]: ", keys.join(", "));
        loop {
            self.out(&prompt)?;
            let got = match self.read_line(None)? {
                Read::Line(s) => s,
                Read::TooLong => String::new(),
                Read::Eof => return Ok(Pick::Quit),
                Read::Timeout => continue,
            };
            let a = got.trim().to_lowercase();
            if a.is_empty() {
                if let Some(i) = empty {
                    return Ok(Pick::Num(i));
                }
                continue;
            }
            if let Ok(n) = a.parse::<usize>() {
                if (1..=numbers).contains(&n) {
                    return Ok(Pick::Num(n - 1));
                }
            }
            let mut cs = a.chars();
            if let (Some(c), None) = (cs.next(), cs.next()) {
                if let Some(i) = opts.iter().position(|o| o.key == c) {
                    return Ok(Pick::Choice(i));
                }
            }
            self.out(&format!("Type one of {}.\n", keys.join(", ")))?;
        }
    }

    /// Text, then numbered rows among the buttons' letters in flowing
    /// lines; a blocked row says why and asks again.
    #[allow(clippy::too_many_arguments)]
    fn flowing(
        &mut self,
        chrome: &Chrome,
        text: &Clean,
        rows: &[Clean],
        notice: Option<&Clean>,
        buttons: &[Button],
        empty: Option<usize>,
        blocked: &[(usize, Clean)],
    ) -> io::Result<Answer<usize>> {
        // autoreviewed: original kept
        self.header(chrome)?;
        self.say(text)?;
        if let Some(n) = notice {
            self.say(n)?;
        }
        let others: Vec<Button> = buttons
            .iter()
            .filter(|b| b.act != Act::Ok)
            .cloned()
            .collect();
        let opts = letters(&others, &[]);
        let mut pick = self.choose_flow(rows, rows.len(), &opts, empty)?;
        loop {
            return Ok(match pick {
                Pick::Num(i) => match blocked.iter().find(|(b, _)| *b == i) {
                    Some((_, why)) => {
                        self.say(why)?;
                        pick = self.ask(rows.len(), &opts, empty)?;
                        continue;
                    }
                    None => Answer::Ok(i),
                },
                Pick::Choice(i) => Plain::<L>::act(opts[i].act),
                Pick::Quit => Answer::Quit,
            });
        }
    }

    /// A numbered list: rows already laid out.
    fn list(
        &mut self,
        chrome: &Chrome,
        text: &Clean,
        rows: &[Clean],
        after: &Clean,
        buttons: &[Button],
    ) -> io::Result<Answer<usize>> {
        // autoreviewed: original kept
        self.header(chrome)?;
        self.say(text)?;
        let mut s = String::new();
        for (i, r) in rows.iter().enumerate() {
            // A row's further lines under its first.
            let lines: Vec<String> = r.lines().iter().map(|l| self.shown(l)).collect();
            s.push_str(&format!("  {}) {}\n", i + 1, lines.join("\n     ")));
        }
        self.out(&s)?;
        self.say(after)?;
        let others: Vec<Button> = buttons
            .iter()
            .filter(|b| b.act != Act::Ok)
            .cloned()
            .collect();
        let opts = letters(&others, &[]);
        Ok(match self.choose(rows.len(), &opts)? {
            Pick::Num(i) => Answer::Ok(i),
            Pick::Choice(i) => Plain::<L>::act(opts[i].act),
            Pick::Quit => Answer::Quit,
        })
    }

    /// After an empty line where text is typed: the other choices, and
    /// `t` to type again.  None means type again.
    fn other_choices<T>(&mut self, buttons: &[Button]) -> io::Result<Option<Answer<T>>> {
        // autoreviewed: original kept
        let others: Vec<Button> = buttons
            .iter()
            .filter(|b| b.act != Act::Ok)
            .cloned()
            .collect();
        let mut opts = letters(&others, &['t']);
        opts.push(Opt {
            key: 't',
            label: Clean::ours("type it again"),
            act: Act::Ok,
        });
        Ok(match self.choose(0, &opts)? {
            Pick::Choice(i) if opts[i].act == Act::Ok => None,
            Pick::Choice(i) => Some(Plain::<L>::act(opts[i].act)),
            Pick::Num(_) => None,
            Pick::Quit => Some(Answer::Quit),
        })
    }

    /// Text and buttons: Enter alone when OK is the only one.
    fn buttons_only(&mut self, buttons: &[Button]) -> io::Result<Answer<()>> {
        // autoreviewed: original kept
        if buttons.len() <= 1 {
            loop {
                self.out("Press Enter to go on: ")?;
                match self.read_line(None)? {
                    Read::Eof => return Ok(Answer::Quit),
                    Read::Timeout => continue,
                    _ => {
                        return Ok(if buttons.is_empty() || buttons[0].act == Act::Ok {
                            Answer::Ok(())
                        } else {
                            Plain::<L>::act(buttons[0].act)
                        });
                    }
                }
            }
        }
        let opts = letters(buttons, &[]);
        Ok(match self.choose(0, &opts)? {
            Pick::Choice(i) if opts[i].act == Act::Ok => Answer::Ok(()),
            Pick::Choice(i) => Plain::<L>::act(opts[i].act),
            Pick::Num(_) | Pick::Quit => Answer::Quit,
        })
    }

    fn out_too_long(&mut self, max: usize, unit: &str) -> io::Result<()> {
        self.out(&format!(
            "That's longer than {max} {unit}: type it again.\n"
        ))
    }

    fn input_inner(&mut self, d: &ui::Input) -> io::Result<Answer<String>> {
        // autorewritten
        self.header(&d.chrome)?;
        self.say(&d.text)?;
        self.say(&d.after)?;
        if let Some(n) = &d.notice {
            self.say(n)?;
        }
        let max = d.max.min(ui::INPUT_MAX);
        let has_others = d.buttons.iter().any(|b| b.act != Act::Ok);
        loop {
            self.out("> ")?;
            match self.read_line(None)? {
                Read::Eof => return Ok(Answer::Quit),
                Read::Timeout => {}
                Read::Line(s) if s.is_empty() && has_others => {
                    if let Some(a) = self.other_choices(&d.buttons)? {
                        return Ok(a);
                    }
                }
                Read::Line(s) if s.chars().count() <= max => return Ok(Answer::Ok(s)),
                Read::Line(_) | Read::TooLong => self.out_too_long(max, "characters")?,
            }
        }
    }

    /// A list and a field in one (`Choose`): the rows numbered, `t` to
    /// type instead, the other buttons' letters.  An empty line takes the
    /// row chosen; after `t`, an empty line asks again.
    fn choose_inner(&mut self, d: &ui::Choose) -> io::Result<Answer<ui::Chosen>> {
        // autorewritten
        const TYPE: Act = Act::Other(usize::MAX - 1);
        self.header(&d.chrome)?;
        self.say(&d.text)?;
        self.out_rows(&d.items)?;
        self.say(&d.between)?;
        self.say(&d.after)?;
        let mut opts = vec![Opt {
            key: 't',
            label: Clean::ours("type the address"),
            act: TYPE,
        }];
        opts.extend(letters_but_ok(&d.buttons, &['t']));
        let chosen = d.chosen.filter(|&i| i < d.items.len());
        loop {
            match self.choose_flow(&[], d.items.len(), &opts, chosen)? {
                Pick::Num(i) => return Ok(Answer::Ok(ui::Chosen::Row(i))),
                Pick::Choice(i) if opts[i].act == TYPE => {}
                Pick::Choice(i) => return Ok(Self::act(opts[i].act)),
                Pick::Quit => return Ok(Answer::Quit),
            }
            self.out("> ")?;
            match self.read_line(None)? {
                Read::Eof => return Ok(Answer::Quit),
                Read::Line(s) if !s.trim().is_empty() && s.chars().count() <= ui::INPUT_MAX => {
                    return Ok(Answer::Ok(ui::Chosen::Typed(s)));
                }
                // No address in it: back to the choices.
                Read::Line(_) | Read::TooLong | Read::Timeout => {}
            }
        }
    }

    /// Rows, a numbered line each, never wrapped.
    fn out_rows(&mut self, rows: &[Clean]) -> io::Result<()> {
        let mut s = String::new();
        for (i, r) in rows.iter().enumerate() {
            s.push_str(&format!("  {}) {}\n", i + 1, self.shown(r)));
        }
        self.out(&s)
    }

    /// PROMPT, then `read_secret` with echo off.
    fn ask_secret(&mut self, prompt: &str) -> io::Result<Option<(Secret, bool)>> {
        // autorewritten
        // Quiet before the prompt, so nothing typed after it echoes.
        self.line.quiet(true)?;
        let got = self.out(prompt).and_then(|()| self.read_secret());
        // Echo back on whatever happened, then the newline the unechoed
        // Enter didn't print.
        let back = self.line.quiet(false);
        let got = got?;
        back?;
        self.out("\n")?;
        Ok(got)
    }

    fn password_inner(&mut self, d: &ui::Password) -> io::Result<Answer<Secret>> {
        // autorewritten
        self.header(&d.chrome)?;
        self.say(&d.text)?;
        self.say(&d.after)?;
        let has_others = d.buttons.iter().any(|b| b.act != Act::Ok);
        loop {
            match self.ask_secret("> ")? {
                None => return Ok(Answer::Quit),
                Some((_, true)) => self.out_too_long(crate::secret::CAP, "bytes")?,
                Some((s, false)) if s.is_empty() && has_others => {
                    if let Some(a) = self.other_choices(&d.buttons)? {
                        return Ok(a);
                    }
                }
                Some((s, false)) => {
                    if s.non_ascii() {
                        self.out("That has a character that isn't plain ASCII: the keyboard must match the password's.\n")?;
                    }
                    return Ok(Answer::Ok(s));
                }
            }
        }
    }

    /// A secret per label.  One too long, or the other choices left with
    /// `t`, starts again from the first label.
    fn passphrase_inner(&mut self, d: &ui::Passphrase) -> io::Result<Answer<Vec<Secret>>> {
        // autorewritten
        self.header(&d.chrome)?;
        self.say(&d.text)?;
        self.say(&d.after)?;
        if let Some(n) = &d.notice {
            self.say(n)?;
        }
        let has_others = d.buttons.iter().any(|b| b.act != Act::Ok);
        'again: loop {
            let mut got = Vec::new();
            for label in &d.labels {
                let prompt = self.shown(label) + " ";
                match self.ask_secret(&prompt)? {
                    None => return Ok(Answer::Quit),
                    Some((_, true)) => {
                        self.out_too_long(crate::secret::CAP, "bytes")?;
                        continue 'again;
                    }
                    Some((s, false)) if s.is_empty() && got.is_empty() && has_others => {
                        if let Some(a) = self.other_choices(&d.buttons)? {
                            return Ok(a);
                        }
                        continue 'again;
                    }
                    Some((s, false)) => got.push(s),
                }
            }
            return Ok(Answer::Ok(got));
        }
    }

    /// The recovery key on one line, read back numbered, then tried or
    /// typed again (rescue-screens.md, "Plain mode").  The words echo:
    /// they are read off paper, and shown in clear on the screen too.
    fn words_inner(&mut self, d: &ui::Words) -> io::Result<Answer<Secret>> {
        // autorewritten
        self.header(&d.chrome)?;
        self.say(if d.plain.is_empty() {
            &d.text
        } else {
            &d.plain
        })?;
        self.say(&d.after)?;
        let has_others = d.buttons.iter().any(|b| b.act != Act::Ok);
        let mut opts = vec![
            Opt {
                key: 'y',
                label: Clean::ours("these are right, try them"),
                act: Act::Ok,
            },
            Opt {
                key: 'n',
                label: Clean::ours("type them again"),
                act: Act::Other(usize::MAX),
            },
        ];
        opts.extend(letters_but_ok(&d.buttons, &['y', 'n']));
        loop {
            self.out("> ")?;
            let typed = match self.read_secret()? {
                None => return Ok(Answer::Quit),
                Some((_, true)) => {
                    self.out_too_long(crate::secret::CAP, "bytes")?;
                    continue;
                }
                Some((s, false)) => s,
            };
            if typed.is_empty() {
                if has_others {
                    if let Some(a) = self.other_choices(&d.buttons)? {
                        return Ok(a);
                    }
                }
                continue;
            }
            let words = match self.whole_words(typed) {
                Ok(words) => words,
                Err(why) => {
                    self.out(&why)?;
                    continue;
                }
            };
            self.out_words(&words)?;
            match self.choose(0, &opts)? {
                Pick::Choice(0) => {
                    let mut key = Secret::new();
                    for (i, w) in words.iter().enumerate() {
                        if i > 0 {
                            key.push_byte(b' ');
                        }
                        for b in w.bytes() {
                            key.push_byte(b);
                        }
                    }
                    return Ok(Answer::Ok(key));
                }
                Pick::Choice(1) => {}
                Pick::Choice(i) => return Ok(Self::act(opts[i].act)),
                Pick::Num(_) | Pick::Quit => return Ok(Answer::Quit),
            }
        }
    }

    /// The key's words from what was typed, each completed; or a line
    /// that says what is wrong: the first word that is none, else how
    /// many there are.
    fn whole_words(&self, typed: Secret) -> Result<Vec<&'static str>, String> {
        // autorewritten
        use crate::bip39::{self, COUNT, Typed};
        // Split at white space and commas, lower case, as bko-holt reads
        // them; numbers before a word are left out (and the nothing
        // between two blanks).
        let parts = typed
            .expose()
            .split(|b| b.is_ascii_whitespace() || *b == b',')
            .filter(|w| !w.iter().all(u8::is_ascii_digit));
        let mut words = Vec::new();
        let mut wrong = None;
        for (i, part) in parts.enumerate() {
            let part = String::from_utf8_lossy(part).to_lowercase();
            match bip39::typed(&part) {
                Typed::Whole(w) | Typed::Completes(w) => words.push(w),
                _ => {
                    wrong.get_or_insert_with(|| self.wrong_word(i + 1, &part));
                }
            }
            crate::secret::wipe(&mut part.into_bytes());
        }
        drop(typed);
        match wrong {
            Some(why) => Err(why),
            None if words.len() == COUNT => Ok(words),
            None => Err(format!(
                "That's {} words; the key has {COUNT}.  Type them again.\n",
                words.len()
            )),
        }
    }

    fn wrong_word(&self, n: usize, word: &str) -> String {
        let shown = self.shown(&Clean::line(word, 16));
        let starting = crate::bip39::starting(word);
        if starting.is_empty() {
            return format!("Word {n}, {shown}, isn't the start of any recovery word.\n");
        }
        let some = starting[..starting.len().min(3)].join(", ");
        format!("Word {n}, {shown}, is the start of more than one word: {some}.\n")
    }

    /// The words read back, numbered, four to a line.
    fn out_words(&mut self, words: &[&str]) -> io::Result<()> {
        // autorewritten
        let mut s = String::from("You typed:\n");
        for (row, four) in words.chunks(4).enumerate() {
            for (i, w) in four.iter().enumerate() {
                s.push_str(&format!("{:>3} {w:<9}", row * 4 + i + 1));
            }
            s.truncate(s.trim_end().len());
            s.push('\n');
        }
        // Shown in clear by design, but not left in memory after, even
        // when it couldn't be written.
        let written = self.out(&s);
        crate::secret::wipe(&mut s.into_bytes());
        written
    }

    fn review_inner(&mut self, d: &ui::Review, typed: &mut Vec<String>) -> io::Result<Answer<()>> {
        // autorewritten
        self.header(&d.chrome)?;
        self.say(&d.plain)?;
        if let Some(n) = &d.notice {
            self.say(n)?;
        }
        typed.resize(d.rows.len(), String::new());
        for (row, typed) in d.rows.iter().zip(typed) {
            // Typed before for this row's same disk (the app keeps a value
            // only while its row's disk is unchanged): not asked again.
            if ui::matches(typed, &row.expect) {
                continue;
            }
            loop {
                self.out(&(self.shown(&row.ask) + " "))?;
                let got = match self.read_line(None)? {
                    Read::Line(s) => s,
                    Read::TooLong | Read::Timeout => continue,
                    Read::Eof => return Ok(Answer::Quit),
                };
                let got = got.trim();
                if got.eq_ignore_ascii_case("b") {
                    return Ok(Answer::Back);
                }
                if ui::matches(got, &row.expect) {
                    *typed = got.to_string();
                    self.say(&row.confirmed)?;
                    break;
                }
                self.say(&row.wrong)?;
            }
        }
        let opts = letters(&d.buttons, &[]);
        loop {
            let act = match self.choose(0, &opts)? {
                Pick::Choice(i) => opts[i].act,
                Pick::Num(_) | Pick::Quit => return Ok(Answer::Quit),
            };
            match (act, &d.blocked) {
                (Act::Ok, Some(why)) => self.say(why)?,
                (Act::Ok, None) => return Ok(Answer::Ok(())),
                _ => return Ok(Self::act(act)),
            }
        }
    }

    /// The rows with what each is set to; a row's number shows its
    /// choices, then the rows again.
    fn cycle_inner(&mut self, d: &ui::Cycle) -> io::Result<Answer<Vec<usize>>> {
        // autorewritten
        self.header(&d.chrome)?;
        self.say(&d.text)?;
        // Each row's choice; a start past its choices is the first.
        let mut chosen = Vec::new();
        for r in &d.rows {
            let in_range = r.start < r.choices.len();
            chosen.push(if in_range { r.start } else { 0 });
        }
        let opts = letters(&d.buttons, &[]);
        loop {
            let mut s = String::new();
            for (i, (row, &at)) in d.rows.iter().zip(&chosen).enumerate() {
                let state = match (row.choices.len(), at) {
                    (0 | 1, _) => &d.cant,
                    (_, 0) => &d.as_was,
                    _ => &d.changed,
                };
                let choice = row.choices.get(at).cloned().unwrap_or_default();
                s.push_str(&format!(
                    "  {}) {}{}  {}\n",
                    i + 1,
                    self.shown(&row.label),
                    self.shown(&choice),
                    self.shown(state)
                ));
            }
            self.out(&s)?;
            self.say(&d.after)?;
            let picked = match self.choose(d.rows.len(), &opts)? {
                Pick::Num(i) => i,
                Pick::Choice(i) if opts[i].act == Act::Ok => return Ok(Answer::Ok(chosen)),
                Pick::Choice(i) => return Ok(Self::act(opts[i].act)),
                Pick::Quit => return Ok(Answer::Quit),
            };
            let row = &d.rows[picked];
            self.say(&row.note)?;
            if row.choices.len() < 2 {
                continue;
            }
            let back = [Opt {
                key: 'b',
                label: Clean::ours("back"),
                act: Act::Back,
            }];
            let pick = self.choose_flow(&row.choices, row.choices.len(), &back, None)?;
            if let Pick::Num(i) = pick {
                chosen[picked] = i;
            }
        }
    }

    fn progress_inner(
        &mut self,
        d: &ui::Progress,
        tick: &mut dyn FnMut() -> Tick,
    ) -> io::Result<Answer<()>> {
        // autorewritten
        self.header(&d.chrome)?;
        self.say(&d.text)?;
        self.say(&d.after)?;
        let opts = letters(&[&d.buttons[..], &d.hidden].concat(), &[]);
        if !opts.is_empty() {
            let keys: Vec<String> = opts
                .iter()
                .map(|o| format!("{} and Enter to {}", o.key, self.shown(&o.label)))
                .collect();
            self.say(&Clean::line(&format!("Type {}.", keys.join(", or ")), 1024))?;
        }
        let mut stages = text::wrap(&d.text, WIDTH);
        // The percentage and the line last written, and when.
        let mut last: Option<(u8, Clean, u64)> = None;
        loop {
            let now = self.line.now_ms();
            let Tick::At {
                text: new_text,
                pct,
                line,
                next_ms,
            } = tick()
            else {
                return Ok(Answer::Ok(()));
            };
            if let Some(t) = new_text {
                let new = text::wrap(&t, WIDTH);
                for (i, l) in new.iter().enumerate() {
                    if stages.get(i) != Some(l) {
                        self.out(&(self.shown(l) + "\n"))?;
                    }
                }
                stages = new;
            }
            let due = last.as_ref().is_none_or(|(last_pct, last_line, at)| {
                let waited = now.saturating_sub(*at) >= PCT_EVERY_MS;
                match pct {
                    Some(p) => {
                        p / 10 > last_pct / 10
                            || (p == 100 && *last_pct != 100)
                            || (waited && p != *last_pct)
                    }
                    None => waited && line != *last_line,
                }
            });
            if due && (pct.is_some() || !line.is_empty()) {
                let shown = self.shown(&line);
                self.out(&match pct {
                    Some(p) if shown.is_empty() => format!("    {p} %\n"),
                    Some(p) => format!("    {p} %: {shown}\n"),
                    None => format!("    {shown}\n"),
                })?;
                last = Some((pct.unwrap_or(0), line, now));
            }
            if let Some(a) = self.command_until(now + next_ms.max(10), &opts)? {
                return Ok(a);
            }
        }
    }

    /// Wait until the clock says UNTIL, the next tick's time: the answer
    /// of a command typed meanwhile, or None.
    fn command_until(&mut self, until: u64, opts: &[Opt]) -> io::Result<Option<Answer<()>>> {
        // autorewritten
        loop {
            let now = self.line.now_ms();
            if now >= until {
                return Ok(None);
            }
            let typed = match self.read_line(Some(until - now))? {
                Read::Line(s) => s.trim().to_lowercase(),
                Read::TooLong | Read::Timeout => continue,
                Read::Eof => return Ok(Some(Answer::Quit)),
            };
            if typed.len() != 1 {
                continue;
            }
            if let Some(o) = opts.iter().find(|o| typed.starts_with(o.key)) {
                return Ok(Some(match o.act {
                    Act::Ok => Answer::Ok(()),
                    act => Self::act(act),
                }));
            }
        }
    }
}

impl<L: Line> Ui for Plain<L> {
    fn menu(&mut self, d: &ui::Menu) -> Answer<usize> {
        let r = self.menu_inner(d);
        self.done(r)
    }

    fn radio(&mut self, d: &ui::Radio) -> Answer<usize> {
        let r = self.radio_inner(d);
        self.done(r)
    }

    fn input(&mut self, d: &ui::Input) -> Answer<String> {
        let r = self.input_inner(d);
        self.done(r)
    }

    fn password(&mut self, d: &ui::Password) -> Answer<Secret> {
        let r = self.password_inner(d);
        self.done(r)
    }

    fn yes_no(&mut self, d: &ui::Question) -> Answer<bool> {
        let r = self.yes_no_inner(d);
        self.done(r)
    }

    fn message(&mut self, d: &ui::Message) -> Answer<()> {
        let r = self.message_inner(d);
        self.done(r)
    }

    fn view(&mut self, d: &ui::TextView) -> Answer<()> {
        let r = self.view_inner(d);
        self.done(r)
    }

    fn progress(&mut self, d: &ui::Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
        let r = self.progress_inner(d, tick);
        self.done(r)
    }

    fn passphrase(&mut self, d: &ui::Passphrase) -> Answer<Vec<Secret>> {
        let r = self.passphrase_inner(d);
        self.done(r)
    }

    fn review(&mut self, d: &ui::Review, typed: &mut Vec<String>) -> Answer<()> {
        let r = self.review_inner(d, typed);
        self.done(r)
    }

    fn cycle(&mut self, d: &ui::Cycle) -> Answer<Vec<usize>> {
        let r = self.cycle_inner(d);
        self.done(r)
    }

    fn choose(&mut self, d: &ui::Choose) -> Answer<ui::Chosen> {
        let r = self.choose_inner(d);
        self.done(r)
    }

    fn words(&mut self, d: &ui::Words) -> Answer<Secret> {
        let r = self.words_inner(d);
        self.done(r)
    }
}

/// The dialogs that only put `flowing`, `list`, `choose` or
/// `buttons_only` to use.
impl<L: Line> Plain<L> {
    fn menu_inner(&mut self, d: &ui::Menu) -> io::Result<Answer<usize>> {
        // autorewritten
        if let Some(text) = &d.plain_text {
            let notice = d.notice.as_ref();
            return self.flowing(
                &d.chrome,
                text,
                &d.plain_items,
                notice,
                &d.buttons,
                None,
                &[],
            );
        }
        // The descriptions start two past the widest tag.
        let widest = d.items.iter().map(|(tag, _)| tag.width()).max();
        let column = widest.unwrap_or(0) + 2;
        let rows: Vec<Clean> = d
            .items
            .iter()
            .map(|(tag, what)| {
                if what.is_empty() {
                    tag.clone()
                } else {
                    tag.join(&" ".repeat(column - tag.width()), what)
                }
            })
            .collect();
        self.list(&d.chrome, &d.text, &rows, &d.after, &d.buttons)
    }

    fn radio_inner(&mut self, d: &ui::Radio) -> io::Result<Answer<usize>> {
        // autorewritten
        if !d.plain_items.is_empty() {
            let text = if d.after.is_empty() {
                d.text.clone()
            } else {
                d.text.join("\n", &d.after)
            };
            let empty = d.chosen.filter(|_| d.empty_takes);
            return self.flowing(
                &d.chrome,
                &text,
                &d.plain_items,
                None,
                &d.buttons,
                empty,
                &d.blocked,
            );
        }
        loop {
            let answer = self.list(&d.chrome, &d.text, &d.items, &d.after, &d.buttons)?;
            let blocked = d.blocked.iter().find(|(i, _)| answer == Answer::Ok(*i));
            let Some((_, why)) = blocked else {
                return Ok(answer);
            };
            self.out(&(self.shown(why) + "\n"))?;
        }
    }

    fn yes_no_inner(&mut self, d: &ui::Question) -> io::Result<Answer<bool>> {
        // autorewritten
        self.header(&d.chrome)?;
        self.say(&d.text)?;
        let mut opts = vec![
            Opt {
                key: 'y',
                label: lower_first(&d.yes),
                act: Act::Ok,
            },
            Opt {
                key: 'n',
                label: lower_first(&d.no),
                act: Act::Other(usize::MAX),
            },
        ];
        opts.extend(letters(&d.buttons, &['y', 'n']));
        Ok(match self.choose(0, &opts)? {
            Pick::Choice(0) => Answer::Ok(true),
            Pick::Choice(1) => Answer::Ok(false),
            Pick::Choice(i) => Self::act(opts[i].act),
            Pick::Num(_) | Pick::Quit => Answer::Quit,
        })
    }

    fn message_inner(&mut self, d: &ui::Message) -> io::Result<Answer<()>> {
        self.header(&d.chrome)?;
        self.say(&d.text)?;
        self.buttons_only(&d.buttons)
    }

    /// Every line, whole: plain mode never cuts.
    fn view_inner(&mut self, d: &ui::TextView) -> io::Result<Answer<()>> {
        self.header(&d.chrome)?;
        let mut s = String::new();
        for l in d.lines.iter().flat_map(Clean::lines) {
            s.push_str(&self.shown(&l));
            s.push('\n');
        }
        self.out(&s)?;
        self.buttons_only(&d.buttons)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::secret::CAP;
    use crate::ui::{
        Choose, Chosen, Cycle, CycleRow, Input, Menu, Message, Passphrase, Password, Progress,
        Question, Radio, Review, SerialRow, TextView, Words,
    };
    use std::collections::VecDeque;

    pub enum In {
        Bytes(Vec<u8>),
        Pause(u64),
    }

    /// Typed bytes, pauses, and what was written.  Time moves only as
    /// reads wait.  With nothing left, the end of input.
    #[derive(Default)]
    pub struct FakeLine {
        pub input: VecDeque<u8>,
        pub pauses: VecDeque<(usize, u64)>,
        pub out: String,
        pub now: u64,
        pub quiet: Vec<bool>,
        pub is_quiet: bool,
        /// What was written while quiet was on.
        pub out_quiet: String,
        read: usize,
    }

    impl FakeLine {
        pub fn new(script: Vec<In>) -> FakeLine {
            let mut f = FakeLine::default();
            for i in script {
                match i {
                    In::Bytes(b) => f.input.extend(b),
                    In::Pause(ms) => f.pauses.push_back((f.input.len() + f.read, ms)),
                }
            }
            f
        }

        pub fn typed(s: &str) -> FakeLine {
            FakeLine::new(vec![In::Bytes(s.as_bytes().to_vec())])
        }
    }

    impl Line for FakeLine {
        fn write(&mut self, s: &str) -> io::Result<()> {
            self.out.push_str(s);
            if self.is_quiet {
                self.out_quiet.push_str(s);
            }
            Ok(())
        }
        fn read(&mut self, timeout_ms: Option<u64>) -> io::Result<Byte> {
            // autorewritten
            if let Some(&(at, ms)) = self.pauses.front() {
                if at == self.read {
                    match timeout_ms {
                        Some(t) if t < ms => {
                            self.now += t;
                            self.pauses[0].1 -= t;
                            return Ok(Byte::Timeout);
                        }
                        _ => {
                            self.now += ms;
                            self.pauses.pop_front();
                        }
                    }
                }
            }
            match self.input.pop_front() {
                Some(b) => {
                    self.read += 1;
                    Ok(Byte::Got(b))
                }
                None => match timeout_ms {
                    Some(t) if !self.pauses.is_empty() => {
                        self.now += t;
                        Ok(Byte::Timeout)
                    }
                    _ => Ok(Byte::Eof),
                },
            }
        }
        fn quiet(&mut self, on: bool) -> io::Result<()> {
            self.quiet.push(on);
            self.is_quiet = on;
            Ok(())
        }
        fn now_ms(&mut self) -> u64 {
            self.now
        }
    }

    /// Its bytes and events, then `Eof` or `Signal` for ever.  Every call
    /// is noted, and the one numbered `fails` (from 1) is an error.
    struct LogLine {
        input: VecDeque<Byte>,
        end: Byte,
        calls: Vec<String>,
        fails: usize,
    }

    impl LogLine {
        fn new(typed: &str, end: Byte, fails: usize) -> LogLine {
            LogLine {
                input: typed.bytes().map(Byte::Got).collect(),
                end,
                calls: Vec::new(),
                fails,
            }
        }

        fn call(&mut self, what: String) -> io::Result<()> {
            self.calls.push(what);
            if self.calls.len() == self.fails {
                return Err(io::Error::other(format!("call {} failed", self.fails)));
            }
            Ok(())
        }
    }

    impl Line for LogLine {
        fn write(&mut self, s: &str) -> io::Result<()> {
            self.call(format!("write {s}"))
        }
        fn read(&mut self, timeout_ms: Option<u64>) -> io::Result<Byte> {
            self.call(format!("read {timeout_ms:?}"))?;
            Ok(self.input.pop_front().unwrap_or(self.end))
        }
        fn quiet(&mut self, on: bool) -> io::Result<()> {
            self.call(format!("quiet {on}"))
        }
        fn now_ms(&mut self) -> u64 {
            0
        }
    }

    fn o(s: &str) -> Clean {
        Clean::ours(s)
    }

    /// Every dialog's title here is `T`.
    fn title() -> Chrome {
        Chrome::ours("Screen", "T")
    }

    fn plain(s: &str) -> Plain<FakeLine> {
        Plain::new(FakeLine::typed(s), Lines::Utf8)
    }

    fn out(p: Plain<FakeLine>) -> String {
        let s = p.into_line().out;
        assert!(
            !s.contains('\x1b') && !s.contains('\r'),
            "no escape sequences, nothing rewritten: {s:?}"
        );
        s
    }

    /// The answer to one dialog with TYPED at it, and what it wrote after
    /// the program's first line.
    fn ask<T>(typed: &str, dialog: impl FnOnce(&mut Plain<FakeLine>) -> T) -> (T, String) {
        let mut p = plain(typed);
        let answer = dialog(&mut p);
        let s = out(p);
        let rest = s.strip_prefix("BackOtter rescue (plain mode)\n");
        (answer, rest.expect("the first line").to_string())
    }

    /// A secret answer, in clear.
    fn clear(a: Answer<Secret>) -> Answer<String> {
        a.map(|s| String::from_utf8_lossy(s.expose()).into_owned())
    }

    fn machines() -> Menu {
        // autorewritten
        let items = vec![
            (
                o("lovelace"),
                o("newest backup 2026-11-04, the stick's copy is 3 days old"),
            ),
            (o("babbage"), o("newest backup 2026-10-30")),
        ];
        let mut m = Menu::new(Chrome::ours("Machine", "Machine"), Clean::default(), items);
        m.buttons.push(ui::Button::shell());
        m
    }

    #[test]
    fn a_menu_as_rescue_tui_md_draws_it() {
        // autorewritten
        let mut p = plain("2\n");
        assert_eq!(p.menu(&machines()), Answer::Ok(1));
        assert_eq!(
            out(p),
            "BackOtter rescue (plain mode)\nMachine\n\
             \x20 1) lovelace  newest backup 2026-11-04, the stick's copy is 3 days old\n\
             \x20 2) babbage   newest backup 2026-10-30\n\
             \x20 b) back   s) shell\n\
             Choose [1-2, b, s]: "
        );
    }

    /// `plain_text` stands for the text, the items and `after`, and only
    /// then is the notice said.
    #[test]
    fn a_menu_with_a_plain_text_of_its_own() {
        // autorewritten
        let mut m = machines();
        m.notice = Some(o("Why not."));
        assert!(!ask("1\n", |p| p.menu(&m)).1.contains("Why not."));
        m.plain_text = Some(o("Two disks."));
        m.plain_items = vec![o("change disk 1"), o("change disk 2"), o("change both")];
        assert_eq!(
            ask("3\n", |p| p.menu(&m)),
            (
                Answer::Ok(2),
                "Machine\nTwo disks.\nWhy not.\n\
                 \x20 1) change disk 1   2) change disk 2   3) change both   b) back\n\
                 \x20 s) shell\nChoose [1-3, b, s]: "
                    .to_string()
            )
        );
    }

    /// Type a location with backups found: a row's number, Enter for the
    /// row chosen, or `t` and the address.
    #[test]
    fn a_list_and_a_field_take_a_number_or_t_and_an_address() {
        // autorewritten
        let mut c = Choose::new(
            title(),
            o("Found:"),
            vec![o("disk a"), o("disk b")],
            Some(0),
        );
        c.between = o("Or type:");
        c.after = o("After.");
        c.buttons = vec![Button::ok(), Button::shell()];
        let answer = |c: &Choose, typed: &str| ask(typed, |p| Ui::choose(p, c)).0;
        let typed = |s: &str| Answer::Ok(Chosen::Typed(s.to_string()));
        assert_eq!(answer(&c, "2\n"), Answer::Ok(Chosen::Row(1)));
        assert_eq!(answer(&c, "\n"), Answer::Ok(Chosen::Row(0)));
        assert_eq!(answer(&c, "s\n"), Answer::Shell);
        assert_eq!(answer(&c, "t\n"), Answer::Quit, "the end of input");
        let choices = "  t) type the address   s) shell\nChoose [1-2, t, s]: ";
        assert_eq!(
            ask("t\n \nt\n/srv/x \n", |p| Ui::choose(p, &c)),
            (
                typed("/srv/x "),
                format!(
                    "T\nFound:\n  1) disk a\n  2) disk b\nOr type:\nAfter.\n\
                     {choices}> {choices}> "
                )
            ),
            "a blank address: the choices again"
        );
        let (fits, long) = ("é".repeat(ui::INPUT_MAX), "é".repeat(ui::INPUT_MAX + 1));
        assert_eq!(answer(&c, &format!("t\n{long}\nt\n{fits}\n")), typed(&fits));
        let long = "x".repeat(LINE_MAX + 1);
        assert_eq!(
            answer(&c, &format!("t\n{long}\n2\n")),
            Answer::Ok(Chosen::Row(1))
        );
        // `t` is always the field, whatever letters the buttons want.
        c.buttons = vec![Button::other("Tell", Some('t'), 1)];
        assert_eq!(answer(&c, "t\nx\n"), typed("x"));
        c.chosen = Some(2);
        assert_eq!(
            answer(&c, "\n2\n"),
            Answer::Ok(Chosen::Row(1)),
            "no such row"
        );
    }

    #[test]
    fn wrong_and_empty_answers_ask_again() {
        // autorewritten
        let (a, s) = ask("\n9\nx\n0\n  B \n", |p| p.menu(&machines()));
        assert_eq!(a, Answer::Back);
        assert_eq!(s.matches("Choose [1-2, b, s]: ").count(), 5);
        assert_eq!(s.matches("Type one of 1-2, b, s.\n").count(), 3, "{s}");
        let answer = |typed: &str| ask(typed, |p| p.menu(&machines())).0;
        assert_eq!(answer("s\n"), Answer::Shell);
        assert_eq!(answer("01\n"), Answer::Ok(0));
        assert_eq!(answer("99999999999999999999999\n2\n"), Answer::Ok(1));
        assert_eq!(answer("2"), Answer::Ok(1), "a last line with no newline");
        assert_eq!(answer(""), Answer::Quit, "the end of input");
    }

    /// LINE_MAX bytes are a (wrong) answer; one more, and nothing is said.
    #[test]
    fn a_line_longer_than_4_kib_is_asked_again() {
        for (len, told) in [(LINE_MAX, 1), (LINE_MAX + 1, 0), (LINE_MAX + 10, 0)] {
            let (a, s) = ask(&format!("{}\n1\n", "x".repeat(len)), |p| {
                p.menu(&machines())
            });
            assert_eq!(a, Answer::Ok(0));
            assert_eq!(s.matches("Choose").count(), 2);
            assert_eq!(s.matches("Type one of").count(), told, "{len}");
        }
    }

    /// The LF of a CR LF is no line of its own, though another dialog
    /// reads it, or a password's quiet reading.
    #[test]
    fn a_cr_lf_ends_one_line() {
        // autorewritten
        let mut p = plain("2\r\n1\r\npw\r\n\n2\n");
        assert_eq!(p.menu(&machines()), Answer::Ok(1));
        assert_eq!(p.menu(&machines()), Answer::Ok(0));
        let pw = Password::new(title(), o("x"));
        assert_eq!(clear(p.password(&pw)), Answer::Ok("pw".to_string()));
        assert_eq!(p.menu(&machines()), Answer::Ok(1));
        let s = out(p);
        assert_eq!(s.matches("Choose").count(), 4, "one empty line: {s}");
        assert_eq!(s.matches("BackOtter").count(), 1, "said once");
    }

    #[test]
    fn a_radio_list_and_its_buttons() {
        // autorewritten
        let mut r = Radio::new(title(), o("Pick one."), vec![o("a"), o("b")], Some(0));
        r.after = o("After.");
        r.blocked = vec![(0, o("Not a."))];
        r.buttons = vec![
            Button::ok(),
            Button::other("Type a location instead", None, 3),
            Button::other("Keyboard", Some('k'), 4),
        ];
        let whole = "T\nPick one.\n  1) a\n  2) b\nAfter.\n  \
                     t) type a location instead   k) keyboard\nChoose [1-2, t, k]: ";
        assert_eq!(
            ask("t\n", |p| p.radio(&r)),
            (Answer::Button(3), whole.to_string())
        );
        // The Kelvin sign is a K too.
        assert_eq!(ask("\u{212a}\n", |p| p.radio(&r)).0, Answer::Button(4));
        assert_eq!(
            ask("1\n\n2\n", |p| p.radio(&r)),
            (
                Answer::Ok(1),
                format!("{whole}Not a.\n{whole}Choose [1-2, t, k]: ")
            ),
            "a blocked row: why, and the list again; an empty line takes nothing"
        );
    }

    /// Rows among the letters (`plain_items`): only the question again
    /// after a blocked one, and Enter takes the row chosen if it may.
    #[test]
    fn a_radio_list_in_flowing_lines() {
        // autorewritten
        let mut r = Radio::new(title(), o("Pick one."), vec![o("long a")], Some(0));
        r.plain_items = vec![o("a"), o("b")];
        r.after = o("After.");
        r.blocked = vec![(0, o("Not a."))];
        let start = "T\nPick one.\nAfter.\n  1) a   2) b   b) back\nChoose [1-2, b]: ";
        assert_eq!(
            ask("\n2\n", |p| p.radio(&r)),
            (Answer::Ok(1), format!("{start}Choose [1-2, b]: "))
        );
        r.empty_takes = true;
        assert_eq!(
            ask("\n\nb\n", |p| p.radio(&r)),
            (
                Answer::Back,
                start.to_string() + &"Not a.\nChoose [1-2, b]: ".repeat(2)
            )
        );
        r.blocked.clear();
        assert_eq!(ask("\n", |p| p.radio(&r)).0, Answer::Ok(0));
        // A number comes before a button's own digit.
        r.buttons = vec![
            Button::other("x", Some('2'), 7),
            Button::other("y", Some('3'), 8),
        ];
        assert_eq!(ask("2\n", |p| p.radio(&r)).0, Answer::Ok(1));
        assert_eq!(ask("3\n", |p| p.radio(&r)).0, Answer::Button(8));
    }

    /// Own letters first, a later button's too; then b, s and o; then the
    /// label's, then any.  The choices fill 72 columns, and no more.
    #[test]
    fn the_buttons_letters() {
        // autorewritten
        let mut m = Message::new(title(), Clean::default());
        m.buttons = vec![
            Button::other("Keyboard", Some('k'), 1),
            Button::other("Kill it", None, 2),
            Button::back(),
            Button::new("Shell", None, Act::Shell),
            Button::ok(),
            Button::other("OK", None, 3),
            Button::other("Ink", Some('i'), 4),
        ];
        let line = "  k) keyboard   l) kill it   b) back   s) shell   o) OK   a) OK   i) ink";
        assert_eq!(line.len(), WIDTH);
        let choose = "Choose [k, l, b, s, o, a, i]: ";
        assert_eq!(
            ask("a\n", |p| p.message(&m)),
            (Answer::Button(3), format!("T\n{line}\n{choose}"))
        );
        assert_eq!(ask("o\n", |p| p.message(&m)).0, Answer::Ok(()));
        m.buttons[6].label = o("Inks");
        let line = line.replace("   i) ink", "\n  i) inks");
        assert_eq!(
            ask("i\n", |p| p.message(&m)),
            (Answer::Button(4), format!("T\n{line}\n{choose}"))
        );
        // More buttons than letters: those with none left can't be picked.
        m.buttons = (0..30).map(|n| Button::other("Z", None, n)).collect();
        m.buttons.push(Button::other("Quiet", Some('q'), 99));
        assert_eq!(ask("z\n", |p| p.message(&m)).0, Answer::Button(0));
        assert_eq!(ask("y\n", |p| p.message(&m)).0, Answer::Button(24));
        assert_eq!(ask("q\n", |p| p.message(&m)).0, Answer::Button(99));
    }

    #[test]
    fn text_is_typed_and_an_empty_line_shows_the_choices() {
        // autorewritten
        let mut i = Input::new(title(), o("Type the address."));
        i.after = o("After.");
        i.notice = Some(o("Not that one."));
        let answer = |i: &Input, typed: &str| ask(typed, |p| p.input(i)).0;
        let ok = |s: &str| Answer::Ok(s.to_string());
        assert_eq!(answer(&i, "sftp://nas.local/x\n"), ok("sftp://nas.local/x"));
        assert_eq!(
            ask("\nt\nb\n\nb\n", |p| p.input(&i)),
            (
                ok("b"),
                "T\nType the address.\nAfter.\nNot that one.\n\
                 >   b) back   t) type it again\nChoose [b, t]: > "
                    .to_string()
            ),
            "t types again, and b is then text"
        );
        assert_eq!(answer(&i, "\nb\n"), Answer::Back);
        assert_eq!(answer(&i, "\n"), Answer::Quit);
        assert_eq!(answer(&i, " \n"), ok(" "), "blanks are text, and kept");
        // CR LF is one line end; control characters are dropped.
        assert_eq!(answer(&i, "a\x07\tb\u{9b}\r\n"), ok("ab"));
        let mut p = Plain::new(
            FakeLine::new(vec![In::Bytes(b"a\xffb\n".to_vec())]),
            Lines::Utf8,
        );
        assert_eq!(p.input(&i), ok("a\u{fffd}b"));
        // Too long, by characters: `max`, and never over INPUT_MAX.
        i.max = 3;
        let (a, s) = ask("abcd\néée\n", |p| p.input(&i));
        assert_eq!(a, ok("éée"));
        assert!(s.ends_with("> That's longer than 3 characters: type it again.\n> "));
        i.max = 1000;
        let long = "x".repeat(LINE_MAX + 1);
        let (a, s) = ask(&format!("{long}\n{}\nx\n", &long[..257]), |p| p.input(&i));
        assert_eq!(a, ok("x"));
        assert_eq!(s.matches("longer than 256 characters").count(), 2);
        // Nothing to choose but OK: an empty line is the answer.
        i.buttons = vec![Button::ok()];
        assert_eq!(answer(&i, "\n"), ok(""));
    }

    #[test]
    fn a_password_is_read_quietly_byte_by_byte() {
        // autorewritten
        let mut pw = Password::new(
            title(),
            o("Type the backup password, or press Enter alone for other choices:"),
        );
        let mut p = plain("hunterX\x7f2\r\n");
        assert_eq!(clear(p.password(&pw)), Answer::Ok("hunter2".to_string()));
        let f = p.into_line();
        assert_eq!(f.quiet, [true, false]);
        assert!(!f.out.contains("hunter"));
        assert_eq!(f.out_quiet, "> ", "only the prompt while quiet");
        assert!(f.out.ends_with("> \n"));

        let answer = |pw: &Password, typed: &str| {
            let (a, s) = ask(typed, |p| p.password(pw));
            (clear(a), s)
        };
        let ok = |s: &str| Answer::Ok(s.to_string());
        // Ctrl-U empties it, Backspace takes a whole character; Ctrl-D in
        // the middle and other control characters are nothing.
        assert_eq!(answer(&pw, "abc\x15dé\x08e\x04\x01\x1bf\n").0, ok("def"));
        let (a, s) = answer(&pw, "dé\n");
        assert_eq!(a, ok("dé"));
        assert!(s.ends_with(
            "> \nThat has a character that isn't plain ASCII: \
             the keyboard must match the password's.\n"
        ));
        for quit in ["abc\x03", "\x04", "abc"] {
            let mut p = plain(quit);
            assert_eq!(clear(p.password(&pw)), Answer::Quit, "{quit:?}");
            let f = p.into_line();
            assert_eq!(f.quiet, [true, false], "echo back on");
            assert!(f.out.ends_with("> \n"));
        }
        // An empty line: the other choices, b goes back.
        let (a, s) = answer(&pw, "\nt\n\nb\n");
        assert_eq!(a, Answer::Back);
        let choices = "> \n  b) back   t) type it again\nChoose [b, t]: ";
        assert!(s.ends_with(&choices.repeat(2)), "{s}");
        // Too long: asked again, unless Ctrl-U emptied it.  Backspace
        // can't mend it: what didn't fit is gone.
        let full = "x".repeat(CAP);
        assert_eq!(answer(&pw, &format!("{full}\n")).0, ok(&full));
        assert_eq!(
            answer(&pw, &format!("{full}y\x7fz\nok\n")),
            (
                ok("ok"),
                format!(
                    "T\n{}\n> \nThat's longer than 1024 bytes: type it again.\n> \n",
                    pw.text.as_str()
                )
            )
        );
        let (a, s) = answer(&pw, &format!("{full}y\x15ok\n"));
        assert_eq!(a, ok("ok"));
        assert!(!s.contains("longer"));
        // Nothing to choose but OK: an empty password is the answer.
        pw.buttons = vec![Button::ok()];
        assert_eq!(answer(&pw, "\n").0, ok(""));
    }

    #[test]
    fn passphrases_a_label_each() {
        // autorewritten
        let mut d = Passphrase::new(title(), o("x"), vec![o("New:"), o("Again:")]);
        d.after = o("After.");
        d.notice = Some(o("They differ."));
        let answer = |d: &Passphrase, typed: &str| {
            let (a, s) = ask(typed, |p| p.passphrase(d));
            let clear = |s: &Secret| String::from_utf8_lossy(s.expose()).into_owned();
            (a.map(|v| v.iter().map(clear).collect::<Vec<_>>()), s)
        };
        let ok = |a: &str, b: &str| Answer::Ok(vec![a.to_string(), b.to_string()]);
        let intro = "T\nx\nAfter.\nThey differ.\n";
        assert_eq!(
            answer(&d, "ab\ncd\n"),
            (ok("ab", "cd"), format!("{intro}New: \nAgain: \n"))
        );
        // Only the first one's empty line shows the other choices.
        assert_eq!(answer(&d, "ab\n\n").0, ok("ab", ""));
        assert_eq!(answer(&d, "\nb\n").0, Answer::Back);
        assert_eq!(answer(&d, "ab\n\x03").0, Answer::Quit);
        assert_eq!(
            answer(&d, "\nt\nab\ncd\n"),
            (
                ok("ab", "cd"),
                format!(
                    "{intro}New: \n  b) back   t) type it again\nChoose [b, t]: \
                     New: \nAgain: \n"
                )
            )
        );
        // A second one too long: both again.
        let long = "x".repeat(CAP + 1);
        assert_eq!(
            answer(&d, &format!("ab\n{long}\ncd\nef\n")),
            (
                ok("cd", "ef"),
                format!(
                    "{intro}New: \nAgain: \nThat's longer than 1024 bytes: type it again.\n\
                     New: \nAgain: \n"
                )
            )
        );
        let mut p = plain("ab\ncd\n");
        p.passphrase(&d);
        let f = p.into_line();
        assert_eq!(f.quiet, [true, false, true, false]);
        assert_eq!(f.out_quiet, "New: Again: ");
        d.labels.clear();
        assert_eq!(answer(&d, "").0, Answer::Ok(vec![]));
    }

    #[test]
    fn recovery_words_are_completed_and_read_back() {
        // autorewritten
        let mut d = Words::new(title(), o("full screen's"), o("Type the 12 words."));
        d.after = o("After.");
        let answer = |d: &Words, typed: &str| {
            let (a, s) = ask(typed, |p| p.words(d));
            (clear(a), s)
        };
        let typed = "1 ABAN, abil 3 able  abou,abov abse abso abst absu abus acce acci\n";
        let choose = "  y) these are right, try them   n) type them again   b) back\n\
                      Choose [y, n, b]: ";
        let key = "abandon ability able about above absent \
                   absorb abstract absurd abuse access accident";
        let read_back = format!(
            "You typed:\n\
             \x20 1 abandon    2 ability    3 able       4 about\n\
             \x20 5 above      6 absent     7 absorb     8 abstract\n\
             \x20 9 absurd    10 abuse     11 access    12 accident\n{choose}"
        );
        assert_eq!(
            answer(&d, &format!("{typed}n\n{typed}y\n")),
            (
                Answer::Ok(key.to_string()),
                format!("T\nType the 12 words.\nAfter.\n> {read_back}> {read_back}")
            )
        );
        assert_eq!(answer(&d, &format!("{typed}b\n")).0, Answer::Back);
        assert_eq!(answer(&d, &format!("{typed}\x03")).0, Answer::Quit);
        d.buttons.push(Button::other("Nay", None, 1));
        assert_eq!(answer(&d, &format!("{typed}a\n")).0, Answer::Button(1));
        d.buttons.pop();
        // What is wrong with a line: its first wrong word, else how many.
        for (line, why) in [
            (
                "zoo zoo",
                "That's 2 words; the key has 12.  Type them again.",
            ),
            (
                &"zoo ".repeat(13),
                "That's 13 words; the key has 12.  Type them again.",
            ),
            ("7", "That's 0 words; the key has 12.  Type them again."),
            (
                "1. zoo",
                "Word 1, 1., isn't the start of any recovery word.",
            ),
            (
                "1 zoo 2 quax th",
                "Word 2, quax, isn't the start of any recovery word.",
            ),
            (
                "th quax",
                "Word 1, th, is the start of more than one word: thank, that, theme.",
            ),
            (
                "abcdefghijklmnopq",
                "Word 1, abcdefghijklmno>, isn't the start of any recovery word.",
            ),
        ] {
            let (a, s) = answer(&d, &format!("{line}\n"));
            assert_eq!(a, Answer::Quit);
            assert!(s.ends_with(&format!("> {why}\n> ")), "{s}");
        }
        let (_, s) = answer(&d, &format!("{}\n", "x".repeat(CAP + 1)));
        assert!(s.ends_with("> That's longer than 1024 bytes: type it again.\n> "));
        // An empty line shows the other choices, if there are any.
        let (a, s) = answer(&d, "\nb\n");
        assert_eq!(a, Answer::Back);
        assert!(s.ends_with(">   b) back   t) type it again\nChoose [b, t]: "));
        d.buttons = vec![Button::ok()];
        d.plain = Clean::default();
        assert_eq!(
            answer(&d, "\n"),
            (Answer::Quit, "T\nfull screen's\nAfter.\n> > ".to_string())
        );
        // The words are read off paper: echo stays on.
        let mut p = plain(&format!("{typed}y\n"));
        p.words(&d);
        assert!(p.into_line().quiet.is_empty());
    }

    #[test]
    fn yes_no_message_and_view() {
        // autorewritten
        let mut q = Question::new(title(), o("Sure?"));
        assert_eq!(
            ask("n\n", |p| p.yes_no(&q)),
            (
                Answer::Ok(false),
                "T\nSure?\n  y) yes   n) no\nChoose [y, n]: ".to_string()
            )
        );
        // y and n are the two answers', whatever else there is.
        q.buttons = vec![Button::other("Yell", Some('y'), 1), Button::back()];
        assert_eq!(ask("y\n", |p| p.yes_no(&q)).0, Answer::Ok(true));
        assert_eq!(ask("b\n", |p| p.yes_no(&q)).0, Answer::Back);

        let mut m = Message::new(title(), o("All back."));
        assert_eq!(
            ask("what is typed\n", |p| p.message(&m)),
            (
                Answer::Ok(()),
                "T\nAll back.\nPress Enter to go on: ".to_string()
            )
        );
        assert_eq!(ask("", |p| p.message(&m)).0, Answer::Quit);
        m.buttons.clear();
        assert_eq!(ask("\n", |p| p.message(&m)).0, Answer::Ok(()));
        m.buttons = vec![Button::back()];
        let long = "x".repeat(LINE_MAX + 1);
        assert_eq!(ask(&format!("{long}\n"), |p| p.message(&m)).0, Answer::Back);

        let long = "x".repeat(300);
        let v = TextView::new(title(), vec![o(&long), o("two\n\nthree")]);
        assert_eq!(
            ask("\n", |p| p.view(&v)),
            (
                Answer::Ok(()),
                format!("T\n{long}\ntwo\n\nthree\nPress Enter to go on: ")
            ),
            "never cut in plain mode"
        );
    }

    #[test]
    fn the_banner_comes_first_and_text_wraps_at_72_columns() {
        // autorewritten
        let mut m = Message::new(title(), o(&format!("{} end", "x".repeat(WIDTH - 3))));
        m.chrome.banner = o("DRY RUN");
        assert_eq!(
            ask("\n", |p| p.message(&m)).1,
            format!(
                "DRY RUN\nT\n{}\nend\nPress Enter to go on: ",
                "x".repeat(WIDTH - 3)
            )
        );
    }

    #[test]
    fn hostile_strings_and_ascii_locales() {
        // autorewritten
        let m = Message::new(title(), Clean::text("evil\x1b[2J\u{9b}31m and Łódź", 100));
        for (lines, city) in [
            (Lines::Utf8, "Łódź"),
            (Lines::Dec, "??d?"),
            (Lines::Ascii, "??d?"),
        ] {
            let mut p = Plain::new(FakeLine::typed("\n"), lines);
            p.message(&m);
            let s = out(p);
            assert!(s.contains(&format!("evil?[2J?31m and {city}\n")), "{s}");
        }
    }

    /// Random bytes at every question: never a panic, never a control
    /// byte or escape out, every answer one the dialog has.
    #[test]
    fn random_input_never_gets_out() {
        // autorewritten
        use crate::testkit::{Rng, fuzz_cases};
        let mut rng = Rng::new(0x9e37);
        let bytes: &[u8] = b"0123456789bsyntoq \n\r\x1b\x7f\x03\x15\x04\x9b\xc3\xa9[";
        for _ in 0..fuzz_cases(100_000) / 50 {
            let n = rng.below(40) as usize;
            let input: Vec<u8> = (0..n).map(|_| *rng.pick(bytes)).collect();
            let mut p = Plain::new(FakeLine::new(vec![In::Bytes(input)]), Lines::Utf8);
            match rng.below(4) {
                0 => {
                    if let Answer::Ok(i) = p.menu(&machines()) {
                        assert!(i < 2);
                    }
                }
                1 => {
                    let _ = p.password(&Password::new(Chrome::ours("a", "b"), o("x")));
                }
                2 => {
                    if let Answer::Ok(s) = p.input(&Input::new(Chrome::ours("a", "b"), o("x"))) {
                        assert!(!s.chars().any(char::is_control), "{s:?}");
                    }
                }
                _ => {
                    let _ = p.yes_no(&Question::new(Chrome::ours("a", "b"), o("x")));
                }
            }
            let f = p.into_line();
            assert!(
                f.out
                    .bytes()
                    .all(|b| b == b'\n' || (0x20..0x7f).contains(&b) || b >= 0x80),
                "{:?}",
                f.out
            );
            assert!(!f.out.contains('\u{9b}'));
            assert_eq!(
                f.quiet.iter().filter(|&&q| q).count(),
                f.quiet.iter().filter(|&&q| !q).count(),
                "echo always back on"
            );
        }
    }

    #[test]
    fn a_signal_quits_and_drops_a_half_typed_line() {
        // autorewritten
        let signalled = |typed: &str| Plain::new(LogLine::new(typed, Byte::Signal, 0), Lines::Utf8);
        let mut p = signalled("2");
        assert_eq!(
            p.menu(&machines()),
            Answer::Quit,
            "the 2 isn't taken as a line"
        );
        assert!(p.error().is_none(), "a signal is no error");
        p.line().input.extend([Byte::Got(b'1'), Byte::Got(b'\n')]);
        assert_eq!(p.menu(&machines()), Answer::Ok(0), "nor kept: 21");
        let mut p = signalled("abc");
        assert_eq!(
            clear(p.password(&Password::new(title(), o("x")))),
            Answer::Quit
        );
        let mut d = Progress::new(title(), o("x"));
        d.buttons = vec![Button::other("Cancel", Some('c'), 1)];
        assert_eq!(signalled("c").progress(&d, &mut running), Answer::Quit);
    }

    /// Each call of a password dialog failing in turn: it ends there, but
    /// for echo, which goes back on once it was off.
    #[test]
    fn an_error_quits_and_leaves_echo_on() {
        // autorewritten
        let ask = |fails: usize| {
            let mut p = Plain::new(LogLine::new("a\n", Byte::Eof, fails), Lines::Utf8);
            let answer = clear(p.password(&Password::new(title(), o("x"))));
            let error = p.error().map(io::Error::to_string);
            (answer, error, p.into_line().calls)
        };
        let whole = [
            "write BackOtter rescue (plain mode)\n",
            "write T\n",
            "write x\n",
            "quiet true",
            "write > ",
            "read None",
            "read None",
            "quiet false",
            "write \n",
        ];
        assert_eq!(
            ask(0),
            (
                Answer::Ok("a".to_string()),
                None,
                whole.map(String::from).to_vec()
            )
        );
        for fails in 1..=whole.len() {
            let mut calls = whole[..fails].to_vec();
            if (5..=7).contains(&fails) {
                calls.push("quiet false");
            }
            let (answer, error, got) = ask(fails);
            assert_eq!(answer, Answer::Quit);
            assert_eq!(error, Some(format!("call {fails} failed")));
            assert_eq!(got, calls);
        }
    }

    /// The program's first line isn't tried again, and the error stays
    /// for the exit code.
    #[test]
    fn after_an_error_the_next_dialog_goes_on() {
        let mut p = Plain::new(LogLine::new("2\n", Byte::Eof, 1), Lines::Utf8);
        assert_eq!(p.menu(&machines()), Answer::Quit);
        assert_eq!(p.menu(&machines()), Answer::Ok(1));
        assert!(p.error().is_some());
        assert_eq!(p.into_line().calls[1], "write Machine\n");
    }

    #[test]
    fn review_asks_for_each_serial() {
        // autorewritten
        let row = |n: u8, expect: &str| SerialRow {
            text: o("full screen's"),
            expect: expect.to_string(),
            width: 6,
            ask: o(&format!("Disk {n}?")),
            wrong: o("No."),
            confirmed: o(&format!("Disk {n} confirmed.")),
        };
        let mut d = Review {
            chrome: title(),
            text: o("full screen's"),
            rows: vec![row(1, "F3A9C1"), row(2, "7HPL")],
            after: o("full screen's"),
            blocked: None,
            notice: Some(o("Notice.")),
            plain: o("Two disks."),
            buttons: vec![
                Button::other("Restore", None, 1),
                Button::ok(),
                Button::back(),
            ],
        };
        let answer = |d: &Review, before: &[&str], typed: &str| {
            let mut serials: Vec<String> = before.iter().map(|s| s.to_string()).collect();
            let (a, s) = ask(typed, |p| p.review(d, &mut serials));
            (a, serials, s)
        };
        let choose = "  r) restore   o) OK   b) back\nChoose [r, o, b]: ";
        assert_eq!(
            answer(&d, &[], "x\n f3 a9C1 \n7hpl\no\n"),
            (
                Answer::Ok(()),
                vec!["f3 a9C1".to_string(), "7hpl".to_string()],
                format!(
                    "T\nTwo disks.\nNotice.\nDisk 1? No.\nDisk 1? Disk 1 confirmed.\n\
                     Disk 2? Disk 2 confirmed.\n{choose}"
                )
            )
        );
        // One that matches already isn't asked for; what doesn't match
        // stays; a value past the rows goes.
        let (a, serials, s) = answer(&d, &["f3a9c1", "old", "more"], "x\n B \n");
        assert_eq!(a, Answer::Back);
        assert_eq!(serials, ["f3a9c1", "old"]);
        assert!(s.ends_with("Notice.\nDisk 2? No.\nDisk 2? "), "{s}");
        // Too long: asked again without a word.
        let long = "x".repeat(LINE_MAX + 1);
        let (_, _, s) = answer(&d, &["f3a9c1"], &format!("{long}\n"));
        assert!(s.ends_with("Notice.\nDisk 2? Disk 2? "), "{s}");
        // Blocked: OK says why, the other buttons work.
        d.blocked = Some(o("Too small."));
        let (a, _, s) = answer(&d, &["f3a9c1", "7hpl"], "o\nr\n");
        assert_eq!(a, Answer::Button(1));
        assert!(s.ends_with(&format!("{choose}Too small.\n{choose}")), "{s}");
        // Back comes before a match, and nothing confirms an empty one.
        d.rows = vec![row(1, "b")];
        assert_eq!(answer(&d, &[], "b\n").0, Answer::Back);
        d.rows = vec![row(1, "")];
        assert!(answer(&d, &[""], "\n").2.ends_with("Disk 1? No.\nDisk 1? "));
    }

    #[test]
    fn a_cycle_list_changes_a_row_at_a_time() {
        // autorewritten
        let row = |label: &str, choices: &[&str], start: usize| CycleRow {
            label: o(label),
            choices: choices.iter().map(|c| o(c)).collect(),
            start,
            note: o(&format!("Note on {label}")),
        };
        let mut d = Cycle {
            chrome: title(),
            text: o("Filesystems."),
            rows: vec![
                row("/ ", &["ext4", "btrfs"], 2),
                row("/srv ", &["xfs", "ext4"], 1),
                row("/boot ", &["ext2"], 0),
                row("swap", &[], 0),
            ],
            after: o("After."),
            as_was: o("as it was"),
            changed: o("changed"),
            cant: o("fixed"),
            buttons: vec![Button::ok(), Button::shell()],
        };
        let rows = |root: &str| {
            format!(
                "  1) / {root}\n  2) /srv ext4  changed\n  3) /boot ext2  fixed\n\
                 \x20 4) swap  fixed\nAfter.\n  o) OK   s) shell\nChoose [1-4, o, s]: "
            )
        };
        let as_was = rows("ext4  as it was");
        assert_eq!(
            ask("1\n2\n3\no\n", |p| p.cycle(&d)),
            (
                Answer::Ok(vec![1, 1, 0, 0]),
                format!(
                    "T\nFilesystems.\n{as_was}Note on /\n\
                     \x20 1) ext4   2) btrfs   b) back\nChoose [1-2, b]: {0}Note on /boot\n{0}",
                    rows("btrfs  changed")
                )
            )
        );
        let kept = Answer::Ok(vec![0, 1, 0, 0]);
        assert_eq!(
            ask("1\nb\no\n", |p| p.cycle(&d)).0,
            kept,
            "back changes nothing"
        );
        assert_eq!(ask("s\n", |p| p.cycle(&d)).0, Answer::Shell);
        d.rows.clear();
        assert_eq!(ask("o\n", |p| p.cycle(&d)).0, Answer::Ok(vec![]));
    }

    /// A tick with no percentage, for ever.
    fn running() -> Tick {
        Tick::At {
            text: None,
            pct: None,
            line: o("running"),
            next_ms: 1000,
        }
    }

    /// What a progress dialog writes under its title for these lines, one
    /// every EVERY_MS, with nothing typed; and the time it took.
    fn progress_lines(every_ms: u64, ticks: &[(Option<u8>, &str)]) -> (String, u64) {
        // autorewritten
        let mut ticks = ticks.iter();
        let mut tick = || match ticks.next() {
            Some(&(pct, line)) => Tick::At {
                text: None,
                pct,
                line: o(line),
                next_ms: every_ms,
            },
            None => Tick::Done,
        };
        let mut p = Plain::new(FakeLine::new(vec![In::Pause(1_000_000)]), Lines::Utf8);
        let d = Progress::new(title(), Clean::default());
        assert_eq!(p.progress(&d, &mut tick), Answer::Ok(()));
        let now = p.line().now;
        let s = out(p);
        let (_, lines) = s.split_once("T\n").expect("the title");
        (lines.to_string(), now)
    }

    #[test]
    fn progress_is_a_line_per_stage_and_10_percent() {
        // autorewritten
        let mut d = Progress::new(title(), o("[>] Make partitions\n[ ] Copy your files back"));
        d.after = o("Leave it on.");
        d.buttons = vec![Button::other("Cancel", Some('c'), 1)];
        d.hidden = vec![Button::other("Show the log", None, 2)];
        let mut n = 0u32;
        let mut tick = || {
            n += 1;
            let text = match n {
                3 => Some("[x] Make partitions\n[>] Copy your files back"),
                4 => Some("[x] Make partitions\n[x] Copy your files back"),
                5 => Some("[x] Make partitions"),
                6 => Some("[x] Make partitions\n[x] Make partitions"),
                7 => return Tick::Done,
                _ => None,
            };
            Tick::At {
                text: text.map(o),
                pct: Some(1),
                line: o("of 61.2 GB"),
                next_ms: 1000,
            }
        };
        let mut p = Plain::new(FakeLine::new(vec![In::Pause(1_000_000)]), Lines::Utf8);
        assert_eq!(p.progress(&d, &mut tick), Answer::Ok(()));
        assert!(
            out(p).ends_with(
                "T\n[>] Make partitions\n[ ] Copy your files back\nLeave it on.\n\
                 Type c and Enter to cancel, or s and Enter to show the log.\n\
                 \x20   1 %: of 61.2 GB\n\
                 [x] Make partitions\n[>] Copy your files back\n[x] Copy your files back\n\
                 [x] Make partitions\n"
            ),
            "unchanged lines aren't printed again"
        );

        // Each ten passed, and 100 %, at once; and a tick waits 10 ms at
        // least.
        let ticks = [5, 9, 10, 19, 11, 35, 99, 98, 100, 100, 99].map(|p| (Some(p), ""));
        assert_eq!(
            progress_lines(0, &ticks),
            (
                "    5 %\n    10 %\n    35 %\n    99 %\n    100 %\n".to_string(),
                110
            )
        );
        // Any other value (or line, with no percentage) after 60 s.
        let ticks = [50, 41, 40, 40, 40, 40, 42].map(|p| (Some(p), "x"));
        assert_eq!(
            progress_lines(PCT_EVERY_MS / 2, &ticks).0,
            "    50 %: x\n    40 %: x\n    42 %: x\n"
        );
        let ticks = ["", "a", "b", "b", "b", "b", "", "c", "d"].map(|line| (None, line));
        assert_eq!(
            progress_lines(PCT_EVERY_MS / 2, &ticks).0,
            "    a\n    b\n    c\n",
            "never an empty one"
        );
        assert_eq!(
            progress_lines(PCT_EVERY_MS - 1, &[(None, "a"), (None, "b")]).0,
            "    a\n"
        );
        assert_eq!(
            progress_lines(PCT_EVERY_MS, &[(None, "a"), (None, "b")]).0,
            "    a\n    b\n"
        );
    }

    #[test]
    fn commands_are_typed_while_it_runs() {
        // autorewritten
        let mut d = Progress::new(title(), o("x"));
        d.buttons = vec![Button::other("Cancel", Some('c'), 1), Button::ok()];
        d.hidden = vec![Button::other("Log", None, 2)];
        let answer = |typed: &str| {
            let script = vec![In::Pause(3500), In::Bytes(typed.as_bytes().to_vec())];
            let mut p = Plain::new(FakeLine::new(script), Lines::Utf8);
            let a = p.progress(&d, &mut running);
            let s = out(p);
            assert!(
                s.ends_with("to log.\n    running\n"),
                "no word of a wrong one: {s}"
            );
            a
        };
        let long = "c".repeat(LINE_MAX + 1);
        assert_eq!(answer("c\n"), Answer::Button(1));
        assert_eq!(
            answer(&format!("\ncc\nx\n{long}\n L \n")),
            Answer::Button(2)
        );
        assert_eq!(answer("o\n"), Answer::Ok(()));
        assert_eq!(answer("x\n"), Answer::Quit, "the end of input");
    }

    /// Done answers before any reading, and half a line typed meanwhile
    /// is the start of the next dialog's.
    #[test]
    fn a_line_half_typed_goes_on_in_the_next_dialog() {
        // autorewritten
        let script = vec![
            In::Bytes(b"0".to_vec()),
            In::Pause(1500),
            In::Bytes(b"2\n".to_vec()),
        ];
        let mut p = Plain::new(FakeLine::new(script), Lines::Utf8);
        let d = Progress::new(title(), o("x"));
        let mut ticks = [running(), Tick::Done, Tick::Done].into_iter();
        let mut tick = || ticks.next().unwrap();
        assert_eq!(p.progress(&d, &mut tick), Answer::Ok(()));
        assert_eq!(p.progress(&d, &mut tick), Answer::Ok(()));
        assert_eq!(p.line().now, 1000);
        assert_eq!(p.menu(&machines()), Answer::Ok(1));
        assert!(!out(p).contains("Type one of"));
    }

    /// Stdin may be anything here: only what never reads it.  (A signal
    /// another test caught comes before the timeout.)
    #[test]
    fn a_wait_of_nothing_reads_nothing() {
        let mut l = StdLine::new();
        let got = l.read(Some(0)).unwrap();
        assert!(matches!(got, Byte::Timeout | Byte::Signal), "{got:?}");
    }
}
