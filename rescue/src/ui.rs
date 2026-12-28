//! The dialog API the app talks to (docs/design/rescue-tui.md, "Modules"):
//! the `Ui` trait, what each dialog shows, and what comes back.  The app
//! never touches the terminal.
//!
//! `widgets::FullScreen` and `plain::Plain` implement it for people,
//! `pipe::Pipe` for the graphical skin, and `Scripted` (a queue of
//! replies, a record of what was asked) for the app's tests.
//!
//! Every string a dialog shows is a `Clean`, so nothing unsanitised can
//! reach the screen or plain mode's lines.

use std::collections::VecDeque;

use crate::secret::Secret;
use crate::text::Clean;

/// What a dialog ended with.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer<T> {
    /// OK, or Enter on the body: the choice, the text, the secret.
    Ok(T),
    /// < Back >, or Esc where the dialog has a Back button.
    Back,
    /// `s` or < Shell >.
    Shell,
    /// Another button, by the number its `Act::Other` gave it.
    Button(usize),
    /// `P` on the first screen, or `p` on the too-small notice: go on in
    /// plain mode at this step.
    Plain,
    /// A signal or a hang-up: put the terminal back and exit.
    Quit,
}

impl<T> Answer<T> {
    /// `Ok`'s value through `f`; any other answer stays as it is.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Answer<U> {
        match self {
            Answer::Ok(value) => Answer::Ok(f(value)),
            Answer::Back => Answer::Back,
            Answer::Shell => Answer::Shell,
            Answer::Button(n) => Answer::Button(n),
            Answer::Plain => Answer::Plain,
            Answer::Quit => Answer::Quit,
        }
    }
}

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Ok,
    Back,
    Shell,
    /// Answers `Answer::Button` with this number.
    Other(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub label: Clean,
    /// Its letter, lower case, pressed when the focus isn't in a text
    /// field; either case works.  Shown on the key line.
    pub key: Option<char>,
    pub act: Act,
}

impl Button {
    pub fn new(label: &str, key: Option<char>, act: Act) -> Button {
        Button {
            label: Clean::ours(label),
            key: key.map(|c| c.to_ascii_lowercase()),
            act,
        }
    }

    pub fn ok() -> Button {
        Button::new("OK", None, Act::Ok)
    }

    /// Back: Esc presses it too.
    pub fn back() -> Button {
        Button::new("Back", None, Act::Back)
    }

    pub fn shell() -> Button {
        Button::new("Shell", Some('s'), Act::Shell)
    }

    pub fn other(label: &str, key: Option<char>, n: usize) -> Button {
        Button::new(label, key, Act::Other(n))
    }
}

/// What every dialog has around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chrome {
    /// The screen's name, at the right of the title line.
    pub screen: Clean,
    /// The title, in the box's top border (in plain mode, its first line).
    pub title: Clean,
    /// The key line; None makes one from the dialog's parts and buttons.
    pub keys: Option<Clean>,
    /// The first screen: `L`, `C` and `P` work (D4), and the key line
    /// says so.
    pub first: bool,
    /// A line on every screen, in the title line (in plain mode, before
    /// the title): a dry run's `DRY RUN: nothing will be written`
    /// (rescue-tui.md, "Dry run").  Empty for none.
    pub banner: Clean,
}

impl Chrome {
    pub fn new(screen: Clean, title: Clean) -> Chrome {
        Chrome {
            screen,
            title,
            keys: None,
            first: false,
            banner: Clean::default(),
        }
    }

    /// From our own strings.
    pub fn ours(screen: &str, title: &str) -> Chrome {
        Chrome::new(Clean::ours(screen), Clean::ours(title))
    }

    pub fn first(mut self) -> Chrome {
        self.first = true;
        self
    }
}

/// What OK says on a list with nothing chosen yet.
const PICK_FIRST: &str = "Pick one first: move to it with the arrows.";

/// A list of things to do.  Enter on the list picks the row with the
/// focus (`Answer::Ok`), whatever the buttons.
///
/// Each item is a tag and a description, the tags lined up.  A tag may
/// hold newlines: it then takes a row a line (the Disks overview's old
/// disks).
#[derive(Clone, Debug)]
pub struct Menu {
    pub chrome: Chrome,
    pub text: Clean,
    pub items: Vec<(Clean, Clean)>,
    /// The row the focus starts on.
    pub start: usize,
    /// The focus starts on this button instead of the list.
    pub focus_button: Option<usize>,
    pub after: Clean,
    /// Said on the row above the buttons: why a button didn't go on.
    pub notice: Option<Clean>,
    /// Plain mode's text in the place of `text`, the items and `after`,
    /// with `plain_items` as numbered choices among the buttons' letters
    /// (rescue-screens.md, "Plain mode", Disks).  None: as full screen.
    pub plain_text: Option<Clean>,
    pub plain_items: Vec<Clean>,
    pub buttons: Vec<Button>,
}

impl Menu {
    pub fn new(chrome: Chrome, text: Clean, items: Vec<(Clean, Clean)>) -> Menu {
        // autorewritten
        Menu {
            chrome,
            text,
            items,
            start: 0,
            focus_button: None,
            after: Clean::default(),
            notice: None,
            plain_text: None,
            plain_items: Vec::new(),
            buttons: vec![Button::ok(), Button::back()],
        }
    }
}

/// A list of one choice, where the choice follows the focus: the row
/// with the focus is the one marked `(*)` (rescue-screens.md,
/// "Conventions").
#[derive(Clone, Debug)]
pub struct Radio {
    pub chrome: Chrome,
    pub text: Clean,
    pub items: Vec<Clean>,
    /// The row marked at first.  With None nothing is marked until an
    /// arrow moves the focus onto a row, and OK says `none` until then.
    pub chosen: Option<usize>,
    pub none: Clean,
    pub after: Clean,
    /// A field under the list to try the choice in, with these words
    /// before it (the Keyboard screen's `Try it here:`); what is typed
    /// there is thrown away.
    pub try_it: Option<Clean>,
    /// Rows that can't be chosen, each with why (a machine whose settings
    /// fail their checksum): OK on one says why, as `none` does.
    pub blocked: Vec<(usize, Clean)>,
    /// Plain mode's rows, one line each, numbered among the buttons'
    /// letters (a disk's list); empty: `items`, a numbered line each.
    pub plain_items: Vec<Clean>,
    /// Plain mode: an empty line takes `chosen` (a much bigger disk's
    /// "keep the old sizes"); else an empty line asks again.
    pub empty_takes: bool,
    pub buttons: Vec<Button>,
}

impl Radio {
    pub fn new(chrome: Chrome, text: Clean, items: Vec<Clean>, chosen: Option<usize>) -> Radio {
        // autorewritten
        Radio {
            chrome,
            text,
            items,
            chosen,
            none: Clean::ours(PICK_FIRST),
            after: Clean::default(),
            try_it: None,
            blocked: Vec::new(),
            plain_items: Vec::new(),
            empty_takes: false,
            buttons: vec![Button::ok(), Button::back()],
        }
    }
}

/// A list of one choice and a field to type instead, in one dialog (Type
/// a location with backups found: rescue-screens.md, "Type a location").
/// The list is a radio list as `Radio`'s; `between` comes after it, then
/// the field, then `after`.
///
/// OK, or Enter on the field, answers what was typed when the field holds
/// something and the focus isn't on the list; else the row chosen (it
/// says `none` when there is none).
#[derive(Clone, Debug)]
pub struct Choose {
    pub chrome: Chrome,
    pub text: Clean,
    pub items: Vec<Clean>,
    pub chosen: Option<usize>,
    pub none: Clean,
    pub between: Clean,
    /// What the field starts with.
    pub value: String,
    /// The focus starts in the field (what was typed wasn't taken), not
    /// on the list.
    pub focus_field: bool,
    pub after: Clean,
    pub buttons: Vec<Button>,
}

impl Choose {
    pub fn new(chrome: Chrome, text: Clean, items: Vec<Clean>, chosen: Option<usize>) -> Choose {
        // autorewritten
        Choose {
            chrome,
            text,
            items,
            chosen,
            none: Clean::ours(PICK_FIRST),
            between: Clean::default(),
            value: String::new(),
            focus_field: false,
            after: Clean::default(),
            buttons: vec![Button::ok(), Button::back()],
        }
    }
}

/// What a `Choose` answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chosen {
    Row(usize),
    Typed(String),
}

/// A row of a list whose Space cycles its choices (Advanced's
/// filesystems): the first choice is what it was.
#[derive(Clone, Debug)]
pub struct CycleRow {
    /// Before the choice: `/          ext4    ->  `.
    pub label: Clean,
    pub choices: Vec<Clean>,
    /// The choice it starts on.
    pub start: usize,
    /// Shown under the list while the row has the focus (why a type
    /// can't be had), wrapped.
    pub note: Clean,
}

/// A list of such rows; OK answers each one's choice.
#[derive(Clone, Debug)]
pub struct Cycle {
    pub chrome: Chrome,
    pub text: Clean,
    pub rows: Vec<CycleRow>,
    pub after: Clean,
    /// A row's state in words: on its first choice.
    pub as_was: Clean,
    /// The same, on another choice.
    pub changed: Clean,
    /// The same, with no other choice to have.
    pub cant: Clean,
    pub buttons: Vec<Button>,
}

/// The most a text box takes, in characters.
pub const INPUT_MAX: usize = 256;

/// One line of text: typing and Backspace only (D9).
#[derive(Clone, Debug)]
pub struct Input {
    pub chrome: Chrome,
    pub text: Clean,
    /// What the field starts with.
    pub value: String,
    /// At most INPUT_MAX.
    pub max: usize,
    /// Words before a shorter field on its row, and the field's width
    /// (`To make it, type YES:  [     ]`); None is the whole row.
    pub label: Option<(Clean, u16)>,
    pub after: Clean,
    /// Said on the row above the buttons (in plain mode, after the
    /// text): why OK didn't take what was typed.
    pub notice: Option<Clean>,
    pub buttons: Vec<Button>,
}

impl Input {
    pub fn new(chrome: Chrome, text: Clean) -> Input {
        // autorewritten
        Input {
            chrome,
            text,
            value: String::new(),
            max: INPUT_MAX,
            label: None,
            after: Clean::default(),
            notice: None,
            buttons: vec![Button::ok(), Button::back()],
        }
    }
}

/// A password: `*` per character (D8), typing and Backspace only.
#[derive(Clone, Debug)]
pub struct Password {
    pub chrome: Chrome,
    pub text: Clean,
    pub after: Clean,
    pub buttons: Vec<Button>,
}

impl Password {
    pub fn new(chrome: Chrome, text: Clean) -> Password {
        Password {
            chrome,
            text,
            after: Clean::default(),
            buttons: vec![Button::ok(), Button::back()],
        }
    }
}

/// The recovery key's twelve words, shown in clear, each completed from
/// BIP39's list after four letters (rescue-screens.md, "Recovery key").
/// OK answers them completed, one space between, as a `Secret`.
#[derive(Clone, Debug)]
pub struct Words {
    pub chrome: Chrome,
    pub text: Clean,
    /// Plain mode's text in `text`'s place: the words go on one line
    /// there.
    pub plain: Clean,
    pub after: Clean,
    pub buttons: Vec<Button>,
}

impl Words {
    pub fn new(chrome: Chrome, text: Clean, plain: Clean) -> Words {
        Words {
            chrome,
            text,
            plain,
            after: Clean::default(),
            buttons: vec![Button::ok(), Button::back()],
        }
    }
}

/// A passphrase, or a new one typed twice (rescue-screens.md, "6.
/// Passphrases"): a password field per label, `*` per character.  Enter
/// in a field moves to the next; OK answers every field's `Secret`, in
/// order, and the app checks they match.
#[derive(Clone, Debug)]
pub struct Passphrase {
    pub chrome: Chrome,
    pub text: Clean,
    /// Each field's words before it (`Passphrase:`, `Type it again:`).
    pub labels: Vec<Clean>,
    pub after: Clean,
    /// Why the last answer wasn't taken (they didn't match).
    pub notice: Option<Clean>,
    pub buttons: Vec<Button>,
}

impl Passphrase {
    pub fn new(chrome: Chrome, text: Clean, labels: Vec<Clean>) -> Passphrase {
        Passphrase {
            chrome,
            text,
            labels,
            after: Clean::default(),
            notice: None,
            buttons: vec![Button::ok(), Button::back()],
        }
    }
}

/// One disk on Review: its row, and what must be typed to confirm it.
#[derive(Clone, Debug)]
pub struct SerialRow {
    /// The row: `ERASED  1.00 TB  CT1000P3PSSD8  2318E6F3A9C1`.
    pub text: Clean,
    /// What confirms it, as `matches` compares (the serial's last six).
    pub expect: String,
    /// The field's cells.
    pub width: u16,
    /// Plain mode's question for it.
    pub ask: Clean,
    /// Said when what was typed isn't it.
    pub wrong: Clean,
    /// Plain mode's line once it is.
    pub confirmed: Clean,
}

/// Review (rescue-screens.md, "8. Review"): text, the disks to be written
/// each with a field for its confirmation, more text, the buttons.  OK
/// (Restore) answers only when every field matches its row, and nothing
/// blocks it; else it says why.  What was typed comes back in `typed` with
/// every answer, so Commands and Back keep it.
#[derive(Clone, Debug)]
pub struct Review {
    pub chrome: Chrome,
    pub text: Clean,
    pub rows: Vec<SerialRow>,
    pub after: Clean,
    /// Why OK can't be pressed (a problem the plan has), else None.
    pub blocked: Option<Clean>,
    pub notice: Option<Clean>,
    /// Plain mode's text in `text`'s, the rows' and `after`'s place (each
    /// serial spelled a character at a time, for a screen reader).
    pub plain: Clean,
    pub buttons: Vec<Button>,
}

/// Whether `typed` confirms `expect`: case and spaces aside.  A blank
/// `expect` can't be confirmed, not even by typing nothing.
pub fn matches(typed: &str, expect: &str) -> bool {
    !expect.trim().is_empty() && bare(typed).eq(bare(expect))
}

/// The characters `matches` compares.
fn bare(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
}

/// Yes or no.  `buttons` are any more after the two (a Back, a Shell).
#[derive(Clone, Debug)]
pub struct Question {
    pub chrome: Chrome,
    pub text: Clean,
    pub yes: Clean,
    pub no: Clean,
    /// The focus starts on No.
    pub no_first: bool,
    /// Esc presses No, where there is no Back button.
    pub esc_no: bool,
    pub buttons: Vec<Button>,
}

impl Question {
    pub fn new(chrome: Chrome, text: Clean) -> Question {
        // autoreviewed: original kept
        Question {
            chrome,
            text,
            yes: Clean::ours("Yes"),
            no: Clean::ours("No"),
            no_first: false,
            esc_no: false,
            buttons: Vec::new(),
        }
    }
}

/// Text and an OK.
#[derive(Clone, Debug)]
pub struct Message {
    pub chrome: Chrome,
    pub text: Clean,
    pub buttons: Vec<Button>,
    /// The button the focus starts on: a fix is never the default
    /// (rescue-screens.md, "Problems and their help").
    pub focus: usize,
    /// Esc answers Back with no < Back > drawn (a stage's help, whose
    /// buttons fill the row).
    pub esc_back: bool,
}

impl Message {
    pub fn new(chrome: Chrome, text: Clean) -> Message {
        Message {
            chrome,
            text,
            buttons: vec![Button::ok()],
            focus: 0,
            esc_back: false,
        }
    }
}

/// Lines that never wrap (the command plan, the log, raw output): a long
/// line is cut with `>`, and Left and Right scroll sideways.
#[derive(Clone, Debug)]
pub struct TextView {
    pub chrome: Chrome,
    pub lines: Vec<Clean>,
    pub buttons: Vec<Button>,
}

impl TextView {
    pub fn new(chrome: Chrome, lines: Vec<Clean>) -> TextView {
        TextView {
            chrome,
            lines,
            buttons: vec![Button::new("Close", None, Act::Ok)],
        }
    }
}

/// A gauge under some text.  Nothing has the focus at first, so Enter
/// does nothing until Tab reaches a button; buttons' letters work.
#[derive(Clone, Debug)]
pub struct Progress {
    pub chrome: Chrome,
    pub text: Clean,
    /// Text under the gauge, which the ticker never changes (Restore's
    /// "Leave the computer on"); in plain mode, said once after `text`.
    pub after: Clean,
    /// Keys that answer as a button does, with no button drawn (Restore's
    /// `l` for the log): full screen takes the letter when the focus isn't
    /// in a field; plain mode offers them among the buttons.
    pub hidden: Vec<Button>,
    pub buttons: Vec<Button>,
}

impl Progress {
    pub fn new(chrome: Chrome, text: Clean) -> Progress {
        Progress {
            chrome,
            text,
            after: Clean::default(),
            hidden: Vec::new(),
            buttons: Vec::new(),
        }
    }
}

/// What a progress dialog's ticker says each time it is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tick {
    At {
        /// New text above the gauge (the stages), or None to keep it.
        text: Option<Clean>,
        /// 0-100, or None for no bar (a timer only).
        pct: Option<u8>,
        /// The line under the bar.
        line: Clean,
        /// When to ask again.
        next_ms: u64,
    },
    Done,
}

/// What shows the dialogs: a method shows one, waits, and says what it
/// ended with.
pub trait Ui {
    fn menu(&mut self, d: &Menu) -> Answer<usize>;
    fn radio(&mut self, d: &Radio) -> Answer<usize>;
    fn input(&mut self, d: &Input) -> Answer<String>;
    fn password(&mut self, d: &Password) -> Answer<Secret>;
    fn yes_no(&mut self, d: &Question) -> Answer<bool>;
    fn message(&mut self, d: &Message) -> Answer<()>;
    fn view(&mut self, d: &TextView) -> Answer<()>;
    fn progress(&mut self, d: &Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()>;
    fn words(&mut self, d: &Words) -> Answer<Secret>;

    /// A radio list that reports each row the focus moves to, as it
    /// moves (the Keyboard screen applies a layout so its "Try it
    /// here" field tests it).  Where nothing can be tried as the focus
    /// moves (plain mode, the tests), it is `radio`.
    fn radio_live(&mut self, d: &Radio, _moved: &mut dyn FnMut(usize)) -> Answer<usize> {
        self.radio(d)
    }

    /// Whether the dialogs are full screen: the shell needs the terminal
    /// handed back first, and the keyboard can be tried as it changes.
    fn full_screen(&self) -> bool {
        false
    }

    /// The fields' secrets, in order.  A Ui that never shows it (the
    /// demo's) quits; so with the three below.
    fn passphrase(&mut self, _d: &Passphrase) -> Answer<Vec<Secret>> {
        Answer::Quit
    }

    /// Review's typed confirmation: what was typed, in and out, a value
    /// a row.
    /// What comes in was typed for that row's same disk (the app drops a
    /// value whose disk changed, review.rs `typed_for`), so a row whose
    /// value matches is confirmed already.
    fn review(&mut self, _d: &Review, _typed: &mut Vec<String>) -> Answer<()> {
        Answer::Quit
    }

    /// Each row's choice, on OK.
    fn cycle(&mut self, _d: &Cycle) -> Answer<Vec<usize>> {
        Answer::Quit
    }

    /// A row of the list, or what was typed in the field.
    fn choose(&mut self, _d: &Choose) -> Answer<Chosen> {
        Answer::Quit
    }
}

/// A reply the scripted Ui gives.  Its Debug never shows a secret's
/// bytes, only how many.
#[derive(Clone, PartialEq, Eq)]
pub enum Reply {
    /// A menu's or radio list's row.
    Pick(usize),
    Text(String),
    Secret(Vec<u8>),
    /// A passphrase dialog's fields.
    Secrets(Vec<Vec<u8>>),
    /// Review's fields, then Restore (the app checks them).
    Serials(Vec<String>),
    /// A cycle list's choices, then OK.
    Choices(Vec<usize>),
    Yes,
    No,
    /// A message, a view, or a progress run to its end.
    Ok,
    Back,
    Shell,
    Button(usize),
    Plain,
    Quit,
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // autoreviewed: original kept
        match self {
            Reply::Pick(i) => write!(f, "Pick({i})"),
            Reply::Text(s) => write!(f, "Text({s:?})"),
            Reply::Secret(b) => write!(f, "Secret(<{} bytes>)", b.len()),
            Reply::Secrets(v) => write!(
                f,
                "Secrets({:?})",
                v.iter()
                    .map(|b| format!("<{} bytes>", b.len()))
                    .collect::<Vec<_>>()
            ),
            Reply::Serials(v) => write!(f, "Serials({v:?})"),
            Reply::Choices(v) => write!(f, "Choices({v:?})"),
            Reply::Yes => f.write_str("Yes"),
            Reply::No => f.write_str("No"),
            Reply::Ok => f.write_str("Ok"),
            Reply::Back => f.write_str("Back"),
            Reply::Shell => f.write_str("Shell"),
            Reply::Button(n) => write!(f, "Button({n})"),
            Reply::Plain => f.write_str("Plain"),
            Reply::Quit => f.write_str("Quit"),
        }
    }
}

/// The Ui for the app's tests: each dialog takes the next reply, and is
/// recorded as (kind, title).  A reply of the wrong kind, or none left,
/// is a test failure (a panic).
#[derive(Default)]
pub struct Scripted {
    pub replies: VecDeque<Reply>,
    pub asked: Vec<(&'static str, String)>,
    /// The rows the focus moves over on each radio that is told of them
    /// (`radio_live`), in turn, before its reply.
    pub moves: VecDeque<Vec<usize>>,
}

impl Scripted {
    pub fn new(replies: impl IntoIterator<Item = Reply>) -> Scripted {
        Scripted {
            replies: replies.into_iter().collect(),
            ..Scripted::default()
        }
    }

    fn next<T>(
        &mut self,
        kind: &'static str,
        c: &Chrome,
        ok: impl FnOnce(Reply) -> Option<T>,
    ) -> Answer<T> {
        // autoreviewed: original kept
        self.asked.push((kind, c.title.as_str().to_string()));
        let r = match self.replies.pop_front() {
            Some(r) => r,
            None => panic!(
                "scripted Ui: no reply left for {kind} {:?}",
                c.title.as_str()
            ),
        };
        match r {
            Reply::Back => Answer::Back,
            Reply::Shell => Answer::Shell,
            Reply::Button(n) => Answer::Button(n),
            Reply::Plain => Answer::Plain,
            Reply::Quit => Answer::Quit,
            other => {
                let what = format!("{other:?}");
                match ok(other) {
                    Some(t) => Answer::Ok(t),
                    None => panic!(
                        "scripted Ui: {what} isn't a reply to {kind} {:?}",
                        c.title.as_str()
                    ),
                }
            }
        }
    }
}

impl Ui for Scripted {
    fn menu(&mut self, d: &Menu) -> Answer<usize> {
        let n = d.items.len();
        self.next("menu", &d.chrome, |r| match r {
            Reply::Pick(i) if i < n => Some(i),
            _ => None,
        })
    }

    fn radio(&mut self, d: &Radio) -> Answer<usize> {
        let n = d.items.len();
        self.next("radio", &d.chrome, |r| match r {
            Reply::Pick(i) if i < n => Some(i),
            _ => None,
        })
    }

    fn input(&mut self, d: &Input) -> Answer<String> {
        let max = d.max.min(INPUT_MAX);
        self.next("input", &d.chrome, |r| match r {
            Reply::Text(s) if s.chars().count() <= max => Some(s),
            _ => None,
        })
    }

    fn password(&mut self, d: &Password) -> Answer<Secret> {
        self.next("password", &d.chrome, |r| match r {
            Reply::Secret(mut b) => {
                let s = Secret::from_bytes(&b);
                crate::secret::wipe(&mut b);
                Some(s)
            }
            _ => None,
        })
    }

    fn yes_no(&mut self, d: &Question) -> Answer<bool> {
        self.next("yes_no", &d.chrome, |r| match r {
            Reply::Yes => Some(true),
            Reply::No => Some(false),
            _ => None,
        })
    }

    fn message(&mut self, d: &Message) -> Answer<()> {
        self.next("message", &d.chrome, |r| (r == Reply::Ok).then_some(()))
    }

    fn view(&mut self, d: &TextView) -> Answer<()> {
        self.next("view", &d.chrome, |r| (r == Reply::Ok).then_some(()))
    }

    /// `Ok` runs the ticker to its end (at most 100,000 calls); any other
    /// reply asks it once first.
    fn progress(&mut self, d: &Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
        let to_end = self.replies.front() == Some(&Reply::Ok);
        let calls = if to_end { 100_000 } else { 1 };
        for _ in 0..calls {
            if tick() == Tick::Done {
                break;
            }
        }
        self.next("progress", &d.chrome, |r| (r == Reply::Ok).then_some(()))
    }

    fn words(&mut self, d: &Words) -> Answer<Secret> {
        self.next("words", &d.chrome, |r| match r {
            Reply::Secret(mut b) => {
                let s = Secret::from_bytes(&b);
                crate::secret::wipe(&mut b);
                Some(s)
            }
            _ => None,
        })
    }

    fn passphrase(&mut self, d: &Passphrase) -> Answer<Vec<Secret>> {
        // autoreviewed: original kept
        let n = d.labels.len();
        self.next("passphrase", &d.chrome, |r| match r {
            Reply::Secrets(mut v) if v.len() == n => {
                let s = v.iter().map(|b| Secret::from_bytes(b)).collect();
                for b in &mut v {
                    crate::secret::wipe(b);
                }
                Some(s)
            }
            _ => None,
        })
    }

    fn review(&mut self, d: &Review, typed: &mut Vec<String>) -> Answer<()> {
        // autoreviewed: original kept
        let n = d.rows.len();
        let mut got: Option<Vec<String>> = None;
        let a = self.next("review", &d.chrome, |r| match r {
            Reply::Serials(v) if v.len() == n => {
                got = Some(v);
                Some(())
            }
            _ => None,
        });
        if let Some(v) = got {
            *typed = v;
        }
        a
    }

    fn cycle(&mut self, d: &Cycle) -> Answer<Vec<usize>> {
        let n = d.rows.len();
        self.next("cycle", &d.chrome, |r| match r {
            Reply::Choices(v) if v.len() == n => Some(v),
            _ => None,
        })
    }

    /// `Pick` a row, or `Text` typed in the field.
    fn choose(&mut self, d: &Choose) -> Answer<Chosen> {
        let n = d.items.len();
        self.next("choose", &d.chrome, |r| match r {
            Reply::Pick(i) if i < n => Some(Chosen::Row(i)),
            Reply::Text(s) if s.chars().count() <= INPUT_MAX => Some(Chosen::Typed(s)),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Debug;
    use std::panic;

    use super::*;

    const KINDS: [&str; 13] = [
        "menu",
        "radio",
        "input",
        "password",
        "yes_no",
        "message",
        "view",
        "progress",
        "words",
        "passphrase",
        "review",
        "cycle",
        "choose",
    ];

    fn chrome() -> Chrome {
        Chrome::ours("Screen", "Say \"when\"")
    }

    fn blank() -> Clean {
        Clean::default()
    }

    fn text() -> Clean {
        Clean::ours("Some text")
    }

    fn ok_back() -> Vec<Button> {
        vec![Button::ok(), Button::back()]
    }

    fn rows(n: usize) -> Vec<Clean> {
        vec![Clean::ours("row"); n]
    }

    fn menu(n: usize) -> Menu {
        Menu::new(chrome(), blank(), vec![(Clean::ours("tag"), blank()); n])
    }

    fn radio(n: usize) -> Radio {
        Radio::new(chrome(), blank(), rows(n), None)
    }

    fn choose(n: usize) -> Choose {
        Choose::new(chrome(), blank(), rows(n), None)
    }

    fn input(max: usize) -> Input {
        Input {
            max,
            ..Input::new(chrome(), blank())
        }
    }

    fn passphrase(n: usize) -> Passphrase {
        Passphrase::new(chrome(), blank(), rows(n))
    }

    fn progress() -> Progress {
        Progress::new(chrome(), blank())
    }

    fn review(n: usize) -> Review {
        // autorewritten
        let row = SerialRow {
            text: blank(),
            expect: "a9c1".into(),
            width: 6,
            ask: blank(),
            wrong: blank(),
            confirmed: blank(),
        };
        Review {
            chrome: chrome(),
            text: blank(),
            rows: vec![row; n],
            after: blank(),
            blocked: None,
            notice: None,
            plain: blank(),
            buttons: vec![],
        }
    }

    fn cycle(n: usize) -> Cycle {
        // autorewritten
        let row = CycleRow {
            label: blank(),
            choices: rows(1),
            start: 0,
            note: blank(),
        };
        Cycle {
            chrome: chrome(),
            text: blank(),
            rows: vec![row; n],
            after: blank(),
            as_was: blank(),
            changed: blank(),
            cant: blank(),
            buttons: vec![],
        }
    }

    fn working() -> Tick {
        Tick::At {
            text: None,
            pct: Some(10),
            line: blank(),
            next_ms: 500,
        }
    }

    /// Show the dialog of this kind, with two rows where it has rows.
    fn show(ui: &mut dyn Ui, kind: &str) -> Answer<()> {
        // autorewritten
        match kind {
            "menu" => ui.menu(&menu(2)).map(drop),
            "radio" => ui.radio(&radio(2)).map(drop),
            "input" => ui.input(&input(9)).map(drop),
            "password" => ui.password(&Password::new(chrome(), blank())).map(drop),
            "yes_no" => ui.yes_no(&Question::new(chrome(), blank())).map(drop),
            "message" => ui.message(&Message::new(chrome(), blank())),
            "view" => ui.view(&TextView::new(chrome(), vec![])),
            "progress" => ui.progress(&progress(), &mut || Tick::Done),
            "words" => ui.words(&Words::new(chrome(), blank(), blank())).map(drop),
            "passphrase" => ui.passphrase(&passphrase(2)).map(drop),
            "review" => ui.review(&review(2), &mut vec![]),
            "cycle" => ui.cycle(&cycle(2)).map(drop),
            "choose" => ui.choose(&choose(2)).map(drop),
            _ => unreachable!("{kind}"),
        }
    }

    fn panic_text<T>(f: impl FnOnce() -> T) -> String {
        match panic::catch_unwind(panic::AssertUnwindSafe(f)) {
            Ok(_) => panic!("it didn't panic"),
            Err(e) => *e.downcast::<String>().expect("the panic's text"),
        }
    }

    fn refuses<T>(reply: Reply, ask: impl FnOnce(&mut Scripted) -> Answer<T>) {
        let mut ui = Scripted::new([reply]);
        let text = panic_text(|| ask(&mut ui));
        assert!(text.contains("isn't a reply to"), "{text}");
    }

    fn exposed(answer: Answer<Secret>) -> Vec<u8> {
        match answer {
            Answer::Ok(secret) => secret.expose().to_vec(),
            _ => panic!("not a secret"),
        }
    }

    #[test]
    fn map_changes_only_ok() {
        assert_eq!(Answer::Ok(2).map(|x| x * 2), Answer::Ok(4));
        let same = |answer: Answer<u8>| answer.map(|_| -> u8 { panic!("called") });
        assert_eq!(same(Answer::Back), Answer::Back);
        assert_eq!(same(Answer::Shell), Answer::Shell);
        assert_eq!(same(Answer::Button(7)), Answer::Button(7));
        assert_eq!(same(Answer::Plain), Answer::Plain);
        assert_eq!(same(Answer::Quit), Answer::Quit);
    }

    #[test]
    fn buttons_have_their_label_letter_and_act() {
        // autorewritten
        let button = |label: &str, key, act| Button {
            label: Clean::ours(label),
            key,
            act,
        };
        assert_eq!(Button::ok(), button("OK", None, Act::Ok));
        assert_eq!(Button::back(), button("Back", None, Act::Back));
        assert_eq!(Button::shell(), button("Shell", Some('s'), Act::Shell));
        assert_eq!(
            Button::other("Log", Some('L'), 4),
            button("Log", Some('l'), Act::Other(4))
        );
        // Only ASCII letters are lowered.
        assert_eq!(Button::new("x", Some('É'), Act::Ok).key, Some('É'));
    }

    #[test]
    fn chrome_starts_plain() {
        // autorewritten
        let c = Chrome::ours("Disks", "Which disk?");
        assert_eq!(
            c,
            Chrome {
                screen: Clean::ours("Disks"),
                title: Clean::ours("Which disk?"),
                keys: None,
                first: false,
                banner: blank(),
            }
        );
        let first = Chrome {
            first: true,
            ..c.clone()
        };
        assert_eq!(c.first(), first);
    }

    #[test]
    #[cfg(debug_assertions)]
    fn an_unclean_screen_name_is_told_before_the_title() {
        let text = panic_text(|| Chrome::ours("screen\x07", "title\x07"));
        assert!(text.contains("screen"), "{text}");
    }

    /// The dialogs have no `==`; their Debug names every field.
    fn assert_same<T: Debug>(got: T, want: T) {
        assert_eq!(format!("{got:?}"), format!("{want:?}"));
    }

    #[test]
    fn lists_start_with_their_defaults() {
        // autorewritten
        let pick_first = || Clean::ours("Pick one first: move to it with the arrows.");
        let items = vec![(Clean::ours("a"), Clean::ours("first"))];
        assert_same(
            Menu::new(chrome(), text(), items.clone()),
            Menu {
                chrome: chrome(),
                text: text(),
                items,
                start: 0,
                focus_button: None,
                after: blank(),
                notice: None,
                plain_text: None,
                plain_items: vec![],
                buttons: ok_back(),
            },
        );
        assert_same(
            Radio::new(chrome(), text(), rows(2), Some(1)),
            Radio {
                chrome: chrome(),
                text: text(),
                items: rows(2),
                chosen: Some(1),
                none: pick_first(),
                after: blank(),
                try_it: None,
                blocked: vec![],
                plain_items: vec![],
                empty_takes: false,
                buttons: ok_back(),
            },
        );
        assert_same(
            Choose::new(chrome(), text(), rows(2), Some(1)),
            Choose {
                chrome: chrome(),
                text: text(),
                items: rows(2),
                chosen: Some(1),
                none: pick_first(),
                between: blank(),
                value: String::new(),
                focus_field: false,
                after: blank(),
                buttons: ok_back(),
            },
        );
    }

    #[test]
    fn fields_start_with_their_defaults() {
        // autorewritten
        assert_same(
            Input::new(chrome(), text()),
            Input {
                chrome: chrome(),
                text: text(),
                value: String::new(),
                max: 256,
                label: None,
                after: blank(),
                notice: None,
                buttons: ok_back(),
            },
        );
        assert_same(
            Password::new(chrome(), text()),
            Password {
                chrome: chrome(),
                text: text(),
                after: blank(),
                buttons: ok_back(),
            },
        );
        assert_same(
            Words::new(chrome(), text(), Clean::ours("On one line")),
            Words {
                chrome: chrome(),
                text: text(),
                plain: Clean::ours("On one line"),
                after: blank(),
                buttons: ok_back(),
            },
        );
        assert_same(
            Passphrase::new(chrome(), text(), rows(2)),
            Passphrase {
                chrome: chrome(),
                text: text(),
                labels: rows(2),
                after: blank(),
                notice: None,
                buttons: ok_back(),
            },
        );
    }

    #[test]
    fn questions_and_text_start_with_their_defaults() {
        // autorewritten
        assert_same(
            Question::new(chrome(), text()),
            Question {
                chrome: chrome(),
                text: text(),
                yes: Clean::ours("Yes"),
                no: Clean::ours("No"),
                no_first: false,
                esc_no: false,
                buttons: vec![],
            },
        );
        assert_same(
            Message::new(chrome(), text()),
            Message {
                chrome: chrome(),
                text: text(),
                buttons: vec![Button::ok()],
                focus: 0,
                esc_back: false,
            },
        );
        assert_same(
            TextView::new(chrome(), rows(2)),
            TextView {
                chrome: chrome(),
                lines: rows(2),
                buttons: vec![Button::new("Close", None, Act::Ok)],
            },
        );
        assert_same(
            Progress::new(chrome(), text()),
            Progress {
                chrome: chrome(),
                text: text(),
                after: blank(),
                hidden: vec![],
                buttons: vec![],
            },
        );
    }

    #[test]
    fn a_serial_matches_whatever_its_case_and_spaces() {
        // autorewritten
        for (typed, expect) in [
            ("f3a9c1", "F3A9C1"),
            (" F3 a9\tc1\n", "f3A9C1"),
            ("f3a9c1", "F3A9 C1"),
            ("f3\u{a0}a9c1", "f3a9c1"),
            ("é", "É"),
            ("k", "\u{212a}"), // the Kelvin sign
        ] {
            assert!(matches(typed, expect), "{typed:?} {expect:?}");
        }
        for (typed, expect) in [
            ("", "f3a9c1"),
            ("f3a9c", "f3a9c1"),
            ("f3a9c11", "f3a9c1"),
            ("f3a9c2", "f3a9c1"),
            ("f3\u{200b}a9c1", "f3a9c1"), // a zero-width space is no space
            ("ss", "ß"),
            // A character at a time: a last sigma isn't told from others.
            ("ας", "ΑΣ"),
            // Nothing to confirm by: nothing confirms it.
            ("", ""),
            (" ", " \t"),
            ("a", ""),
        ] {
            assert!(!matches(typed, expect), "{typed:?} {expect:?}");
        }
    }

    /// Only the methods every Ui must have.
    struct Least;

    impl Ui for Least {
        fn menu(&mut self, _: &Menu) -> Answer<usize> {
            Answer::Back
        }
        fn radio(&mut self, d: &Radio) -> Answer<usize> {
            Answer::Ok(d.items.len())
        }
        fn input(&mut self, _: &Input) -> Answer<String> {
            Answer::Back
        }
        fn password(&mut self, _: &Password) -> Answer<Secret> {
            Answer::Back
        }
        fn yes_no(&mut self, _: &Question) -> Answer<bool> {
            Answer::Back
        }
        fn message(&mut self, _: &Message) -> Answer<()> {
            Answer::Back
        }
        fn view(&mut self, _: &TextView) -> Answer<()> {
            Answer::Back
        }
        fn progress(&mut self, _: &Progress, _: &mut dyn FnMut() -> Tick) -> Answer<()> {
            Answer::Back
        }
        fn words(&mut self, _: &Words) -> Answer<Secret> {
            Answer::Back
        }
    }

    #[test]
    fn a_ui_quits_the_dialogs_it_never_shows() {
        // autorewritten
        let mut ui = Least;
        for kind in ["passphrase", "cycle", "choose"] {
            assert_eq!(show(&mut ui, kind), Answer::Quit, "{kind}");
        }
        let mut typed = vec!["kept".to_string()];
        assert_eq!(ui.review(&review(1), &mut typed), Answer::Quit);
        assert_eq!(typed, ["kept"]);
        assert!(!ui.full_screen());
        let mut moved = |row| panic!("moved to {row}");
        assert_eq!(ui.radio_live(&radio(5), &mut moved), Answer::Ok(5));
    }

    #[test]
    fn a_replys_debug_shows_all_but_a_secrets_bytes() {
        // autorewritten
        for (reply, shown) in [
            (Reply::Pick(3), "Pick(3)"),
            (Reply::Text("a\"b".into()), r#"Text("a\"b")"#),
            (Reply::Secret(b"hunter2".to_vec()), "Secret(<7 bytes>)"),
            (
                Reply::Secrets(vec![b"x".to_vec(), vec![]]),
                r#"Secrets(["<1 bytes>", "<0 bytes>"])"#,
            ),
            (Reply::Serials(vec!["a9c1".into()]), r#"Serials(["a9c1"])"#),
            (Reply::Choices(vec![0, 2]), "Choices([0, 2])"),
            (Reply::Yes, "Yes"),
            (Reply::No, "No"),
            (Reply::Ok, "Ok"),
            (Reply::Back, "Back"),
            (Reply::Shell, "Shell"),
            (Reply::Button(7), "Button(7)"),
            (Reply::Plain, "Plain"),
            (Reply::Quit, "Quit"),
        ] {
            assert_eq!(format!("{reply:?}"), shown);
            // One line, also inside something printed with `{:#?}`.
            assert_eq!(format!("{reply:#?}"), shown);
        }
    }

    #[test]
    fn scripted_replies_in_order_and_records_what_was_asked() {
        // autorewritten
        let mut ui = Scripted::new([
            Reply::Pick(1),
            Reply::Back,
            Reply::Text("x".into()),
            Reply::Secret(b"pw".to_vec()),
            Reply::Yes,
            Reply::No,
            Reply::Secret(b"twelve words".to_vec()),
            Reply::Choices(vec![9, 0]),
            Reply::Pick(1),
            Reply::Text("y".into()),
            Reply::Shell,
        ]);
        let question = Question::new(Chrome::ours("Disks", "Erase it?"), blank());
        assert_eq!(ui.menu(&menu(2)), Answer::Ok(1));
        assert_eq!(ui.menu(&menu(2)), Answer::Back);
        assert_eq!(ui.input(&input(9)), Answer::Ok("x".to_string()));
        let password = Password::new(chrome(), blank());
        assert_eq!(exposed(ui.password(&password)), b"pw");
        assert_eq!(ui.yes_no(&question), Answer::Ok(true));
        assert_eq!(ui.yes_no(&question), Answer::Ok(false));
        let words = Words::new(chrome(), blank(), blank());
        assert_eq!(exposed(ui.words(&words)), b"twelve words");
        assert_eq!(ui.cycle(&cycle(2)), Answer::Ok(vec![9, 0]));
        assert_eq!(ui.choose(&choose(2)), Answer::Ok(Chosen::Row(1)));
        let typed = Chosen::Typed("y".to_string());
        assert_eq!(ui.choose(&choose(2)), Answer::Ok(typed));

        assert_eq!(ui.replies, [Reply::Shell]);
        let when = "Say \"when\"".to_string();
        let erase = "Erase it?".to_string();
        assert_eq!(
            ui.asked,
            [
                ("menu", when.clone()),
                ("menu", when.clone()),
                ("input", when.clone()),
                ("password", when.clone()),
                ("yes_no", erase.clone()),
                ("yes_no", erase),
                ("words", when.clone()),
                ("cycle", when.clone()),
                ("choose", when.clone()),
                ("choose", when),
            ]
        );
    }

    #[test]
    fn every_dialog_can_be_left() {
        // autorewritten
        for kind in KINDS {
            let mut ui = Scripted::new([
                Reply::Back,
                Reply::Shell,
                Reply::Button(99),
                Reply::Plain,
                Reply::Quit,
            ]);
            assert_eq!(show(&mut ui, kind), Answer::Back, "{kind}");
            assert_eq!(show(&mut ui, kind), Answer::Shell, "{kind}");
            assert_eq!(show(&mut ui, kind), Answer::Button(99), "{kind}");
            assert_eq!(show(&mut ui, kind), Answer::Plain, "{kind}");
            assert_eq!(show(&mut ui, kind), Answer::Quit, "{kind}");
            assert!(ui.asked.iter().all(|(asked, _)| *asked == kind), "{kind}");
        }
    }

    #[test]
    fn a_dialog_takes_only_its_own_replies() {
        // autorewritten
        let replies = [
            (Reply::Pick(1), &["menu", "radio", "choose"][..]),
            (Reply::Text("x".into()), &["input", "choose"]),
            (Reply::Secret(b"hunter2".to_vec()), &["password", "words"]),
            (
                Reply::Secrets(vec![b"hunter2".to_vec(); 2]),
                &["passphrase"],
            ),
            (Reply::Serials(vec!["x".into(); 2]), &["review"]),
            (Reply::Choices(vec![0; 2]), &["cycle"]),
            (Reply::Yes, &["yes_no"]),
            (Reply::No, &["yes_no"]),
            (Reply::Ok, &["message", "view", "progress"]),
        ];
        for (reply, takers) in replies {
            for kind in KINDS {
                let mut ui = Scripted::new([reply.clone(), Reply::Back]);
                if takers.contains(&kind) {
                    assert_eq!(show(&mut ui, kind), Answer::Ok(()), "{kind} {reply:?}");
                } else {
                    // The reply's Debug: no secret's bytes.
                    assert_eq!(
                        panic_text(|| show(&mut ui, kind)),
                        format!(r#"scripted Ui: {reply:?} isn't a reply to {kind} "Say \"when\"""#)
                    );
                }
                // Asked and used up, even by the wrong dialog.
                assert_eq!(ui.asked, [(kind, "Say \"when\"".to_string())]);
                assert_eq!(ui.replies, [Reply::Back]);
            }
        }
    }

    #[test]
    fn running_out_of_replies_fails_the_test() {
        for kind in KINDS {
            let mut ui = Scripted::default();
            assert_eq!(
                panic_text(|| show(&mut ui, kind)),
                format!(r#"scripted Ui: no reply left for {kind} "Say \"when\"""#)
            );
            assert_eq!(ui.asked, [(kind, "Say \"when\"".to_string())]);
        }
    }

    #[test]
    fn a_pick_must_be_one_of_the_rows() {
        for n in [0, 2] {
            refuses(Reply::Pick(n), |ui| ui.menu(&menu(n)));
            refuses(Reply::Pick(n), |ui| ui.radio(&radio(n)));
            refuses(Reply::Pick(n), |ui| ui.choose(&choose(n)));
        }
    }

    #[test]
    fn typed_text_must_fit_its_field() {
        // autorewritten
        // The field's own limit, but never more than INPUT_MAX, counted in
        // characters: each of these is two bytes.
        for (max, fits) in [(0, 0), (3, 3), (INPUT_MAX, 256), (1000, 256)] {
            let text = "é".repeat(fits);
            let mut ui = Scripted::new([Reply::Text(text.clone())]);
            assert_eq!(ui.input(&input(max)), Answer::Ok(text));
            let long = "é".repeat(fits + 1);
            refuses(Reply::Text(long), |ui| ui.input(&input(max)));
        }
        let text = "é".repeat(256);
        let mut ui = Scripted::new([Reply::Text(text.clone())]);
        assert_eq!(ui.choose(&choose(0)), Answer::Ok(Chosen::Typed(text)));
        refuses(Reply::Text("é".repeat(257)), |ui| ui.choose(&choose(0)));
    }

    #[test]
    fn a_passphrase_dialog_takes_a_secret_a_field() {
        // autorewritten
        let secrets = Reply::Secrets(vec![b"one".to_vec(), b"two".to_vec()]);
        let mut ui = Scripted::new([secrets.clone()]);
        let Answer::Ok(got) = ui.passphrase(&passphrase(2)) else {
            panic!("not the secrets");
        };
        let got: Vec<&[u8]> = got.iter().map(Secret::expose).collect();
        assert_eq!(got, [b"one", b"two"]);
        refuses(secrets.clone(), |ui| ui.passphrase(&passphrase(1)));
        refuses(secrets, |ui| ui.passphrase(&passphrase(3)));
    }

    #[test]
    fn a_cycle_list_takes_a_choice_a_row() {
        refuses(Reply::Choices(vec![0; 2]), |ui| ui.cycle(&cycle(1)));
        refuses(Reply::Choices(vec![0; 2]), |ui| ui.cycle(&cycle(3)));
    }

    #[test]
    fn review_replaces_what_was_typed_only_when_it_is_answered() {
        // autorewritten
        let serials = |n| Reply::Serials(vec!["new".to_string(); n]);
        let mut ui = Scripted::new([Reply::Back, serials(1), serials(3), serials(2)]);
        // Longer than the rows, to see that none of it stays.
        let old = vec!["old".to_string(); 3];
        let mut typed = old.clone();
        assert_eq!(ui.review(&review(2), &mut typed), Answer::Back);
        assert_eq!(typed, old);
        for _ in 0..2 {
            panic_text(|| ui.review(&review(2), &mut typed));
            assert_eq!(typed, old);
        }
        assert_eq!(ui.review(&review(2), &mut typed), Answer::Ok(()));
        assert_eq!(typed, ["new", "new"]);
    }

    #[test]
    fn scripted_progress_runs_the_ticker_to_its_end() {
        // autorewritten
        let mut ui = Scripted::new([Reply::Ok, Reply::Button(3)]);
        let mut calls = 0;
        let mut tick = || {
            calls += 1;
            match calls {
                5 => Tick::Done,
                _ => working(),
            }
        };
        assert_eq!(ui.progress(&progress(), &mut tick), Answer::Ok(()));
        // Any other reply asks it once.
        assert_eq!(ui.progress(&progress(), &mut tick), Answer::Button(3));
        assert_eq!(calls, 6);
    }

    #[test]
    fn scripted_progress_gives_up_on_a_ticker_with_no_end() {
        let mut ui = Scripted::new([Reply::Ok]);
        let mut calls = 0;
        let mut tick = || {
            calls += 1;
            working()
        };
        assert_eq!(ui.progress(&progress(), &mut tick), Answer::Ok(()));
        assert_eq!(calls, 100_000);
    }

    #[test]
    fn scripted_progress_ticks_before_it_takes_a_reply() {
        let mut ui = Scripted::new([Reply::Ok]);
        let mut tick = || panic!("the ticker's own");
        let shown = panic::AssertUnwindSafe(|| ui.progress(&progress(), &mut tick));
        assert!(panic::catch_unwind(shown).is_err());
        assert_eq!((ui.asked.len(), ui.replies.len()), (0, 1));
    }

    #[test]
    fn a_scripted_radio_live_is_a_radio() {
        let mut ui = Scripted::new([Reply::Pick(1)]);
        ui.moves.push_back(vec![0, 1]);
        let mut moved = |row| panic!("moved to {row}");
        assert_eq!(ui.radio_live(&radio(2), &mut moved), Answer::Ok(1));
        assert_eq!(ui.asked[0].0, "radio");
        assert_eq!(ui.moves, [[0, 1]], "left for the Ui around it");
    }
}
