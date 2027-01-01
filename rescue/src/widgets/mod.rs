//! Whiptail's widgets, drawn into a canvas, taking keys, doing no I/O
//! (docs/design/rescue-tui.md, "Widgets"; rescue-screens.md,
//! "Conventions").
//!
//! - A `Dialog` is the title line, one box with its title in the top
//!   border, a shadow in colour, its parts (text, a list, a field, a text
//!   view, a gauge) one under another, a notice line, the buttons row, and
//!   the key line.  The box is 76 columns (3 to 78), text runs 72, and
//!   lists have their own frame with 66 columns of text.
//! - Focus is reverse and bold on one list row, field or button.  Tab
//!   moves it between the parts that take it and each button in turn;
//!   Enter presses what has it (on a part, the dialog's OK); Esc is Back
//!   where there is a Back button; a button's letter presses it when the
//!   focus isn't in a field.
//! - A dialog's last text (under its list or fields, or a message's only
//!   one) is never cut: where it doesn't fit it scrolls (`View::of_text`).
//!   The focus never starts on it.  Tab reaches it, and Enter there goes on
//!   to a button; on a message's buttons Up and Down scroll it too.
//! - `FullScreen` (run.rs) is the runner: the poll loop, resizes, the
//!   periodic redraw, the too-small notice (D10), and `L`, `C` and `P` on
//!   the first screen.

pub mod cycle;
pub mod field;
pub mod gauge;
pub mod list;
pub mod run;
pub mod serials;
pub mod small;
pub mod view;
pub mod words;

pub use run::{FullScreen, Io};

use crate::screen::{BACKGROUND, COLS, Canvas, DIALOG, ROWS};
use crate::term::keys::Key;
use crate::term::out::Attr;
use crate::text::{self, CUT, Clean};
use crate::ui::{self, Act, Button, Chrome};

use cycle::Cycle;
use field::Field;
use gauge::Gauge;
use list::List;
use serials::Serials;
use view::View;
use words::Words;

/// The box: columns 3 to 78, rows 2 to 23 at most.
pub const BOX_LEFT: u16 = 2;
pub const BOX_W: u16 = 76;
/// Where text starts in the box, and how wide it runs.
pub const TEXT_COL: u16 = BOX_LEFT + 2;
pub const TEXT_W: u16 = 72;
/// The rows the box may take: 2 to 23 (from 1).
const AREA_TOP: u16 = 1;
const AREA_H: u16 = ROWS - 2;
/// The most rows of parts: the box less its borders, the blank rows
/// around the parts and the buttons row.
pub const MAX_BODY: u16 = 17;
/// The gap between buttons.
const BUTTON_GAP: u16 = 4;
/// Where a banner (`Chrome::banner`) starts in the title line, after
/// " BackOtter rescue" and three spaces.
const BANNER_COL: u16 = 20;
/// Cells of a radio list's "Try it here" field (the Keyboard screen).
pub const TRY_W: u16 = 40;
/// Cells of a passphrase's field (rescue-screens.md, "6. Passphrases").
pub const PASS_W: u16 = 48;
/// A sentinel `Act` for Question's No.
pub(crate) const NO: usize = usize::MAX;

/// Bold on the dialog: the notice line, and a menu's row when the focus
/// is elsewhere.
pub const NOTE: Attr = Attr {
    bold: true,
    ..DIALOG
};

pub enum Part {
    /// Wrapped at TEXT_W; a newline starts a paragraph.
    Text(Clean),
    /// Blank rows.
    Gap(u16),
    List(List),
    Field(Field),
    View(View),
    Gauge(Gauge),
    /// The recovery key's twelve word fields.
    Words(Words),
    /// Review's disks and their confirmation fields.
    Serials(Serials),
    /// Advanced's filesystems, each cycled by Space.
    Cycle(Cycle),
}

impl Part {
    fn takes_focus(&self) -> bool {
        !matches!(self, Part::Text(_) | Part::Gap(_) | Part::Gauge(_))
    }

    /// The dialog's own text, where it scrolls.
    fn is_text(&self) -> bool {
        matches!(self, Part::View(v) if v.text)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    None,
    Part(usize),
    Button(usize),
}

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Did {
    Nothing,
    Changed,
    /// A button was pressed, by its index.
    Press(usize),
    /// A letter no button has, for the runner (`L`, `C`, `P`), lower case.
    Letter(char),
    /// Enter on a menu's row: it is picked.
    Pick,
    /// Esc, where it is Back with no Back button drawn.
    Back,
}

pub struct Dialog {
    pub chrome: Chrome,
    pub parts: Vec<Part>,
    pub buttons: Vec<Button>,
    pub focus: Focus,
    /// A line above the buttons: why a button can't be pressed yet.
    pub notice: Option<Clean>,
    /// The button Esc presses when there is no Back (a question's No).
    pub esc: Option<usize>,
    /// Enter on a menu's list picks its row (`Ran::Act(Act::Ok)`),
    /// whatever the buttons are.
    pub pick: bool,
    /// Letters that act as a button does, with none drawn (a progress
    /// dialog's `hidden`).
    pub hidden: Vec<Button>,
    /// Esc is Back with no Back button (`Message::esc_back`).
    pub esc_back: bool,
    /// The button Enter goes on to from text that scrolls: the one the
    /// focus starts on (never a help's fix), else the first.
    start: usize,
    /// Rows each part takes, from the last layout.
    heights: Vec<u16>,
}

/// A button as drawn: `<  OK  >`, `< Back >`.  A label of one or two
/// cells, or a button alone, gets two spaces each side.
pub fn button_text(b: &Clean, alone: bool) -> Clean {
    let pad = if alone || b.width() <= 2 { "  " } else { " " };
    // The label is Clean already, and so is all we add.
    Clean::ours(&format!("<{pad}{}{pad}>", b.as_str()))
}

/// Text with no gap after it, when there is text.
fn bare_text(t: &Clean) -> Vec<Part> {
    if t.is_empty() {
        Vec::new()
    } else {
        vec![Part::Text(t.clone())]
    }
}

/// Text and a gap after it, when there is text.
fn text_part(t: &Clean) -> Vec<Part> {
    let mut parts = bare_text(t);
    if !parts.is_empty() {
        parts.push(Part::Gap(1));
    }
    parts
}

/// The usual dialog: `text`, what it is about, `after`, a gap between.
fn between_texts(text: &Clean, middle: Vec<Part>, after: &Clean) -> Vec<Part> {
    let mut parts = text_part(text);
    parts.extend(middle);
    parts.push(Part::Gap(1));
    parts.extend(text_part(after));
    parts
}

impl Dialog {
    pub fn new(chrome: Chrome, parts: Vec<Part>, buttons: Vec<Button>) -> Dialog {
        // autorewritten
        let mut d = Dialog {
            chrome,
            parts,
            buttons,
            focus: Focus::None,
            notice: None,
            esc: None,
            pick: false,
            hidden: Vec::new(),
            esc_back: false,
            start: 0,
            heights: Vec::new(),
        };
        // Trailing gaps would only push the buttons down.
        while matches!(d.parts.last(), Some(Part::Gap(_))) {
            d.parts.pop();
        }
        d.scroll_cut_text();
        d.focus = d.first_focus();
        d.layout();
        d
    }

    /// The last text scrolls where its end would be cut.  Not with a
    /// gauge: the text above that changes as it runs.
    fn scroll_cut_text(&mut self) {
        // autorewritten
        if self.parts.iter().any(|p| matches!(p, Part::Gauge(_))) {
            return;
        }
        self.layout();
        for (part, &rows) in self.parts.iter_mut().zip(&self.heights).rev() {
            if let Part::Text(t) = part {
                let whole = View::of_text(t);
                if whole.len() > usize::from(rows) {
                    *part = Part::View(whole);
                }
                return;
            }
        }
    }

    /// The first list, field or view, else the first button; text that
    /// scrolls only where there is nothing else.
    fn first_focus(&self) -> Focus {
        let first = |wanted: fn(&Part) -> bool| self.parts.iter().position(wanted);
        if let Some(i) = first(|p| p.takes_focus() && !p.is_text()) {
            Focus::Part(i)
        } else if !self.buttons.is_empty() {
            Focus::Button(0)
        } else {
            first(Part::is_text).map_or(Focus::None, Focus::Part)
        }
    }

    /// Start on button `b`, if there is one.
    fn start_on(&mut self, b: usize) {
        if b < self.buttons.len() {
            self.start = b;
            self.focus = Focus::Button(b);
        }
    }

    pub fn menu(m: &ui::Menu) -> Dialog {
        // autorewritten
        let list = Part::List(List::menu(&m.items, m.start));
        let parts = between_texts(&m.text, vec![list], &m.after);
        let mut d = Dialog::new(m.chrome.clone(), parts, m.buttons.clone());
        d.pick = true;
        d.notice = m.notice.clone();
        if let Some(b) = m.focus_button {
            d.start_on(b);
        }
        d
    }

    pub fn radio(r: &ui::Radio) -> Dialog {
        let list = Part::List(List::radio(&r.items, r.chosen));
        let mut parts = between_texts(&r.text, vec![list], &r.after);
        if let Some(label) = &r.try_it {
            let field = Field::text("", ui::INPUT_MAX).labelled(label.clone(), TRY_W);
            parts.push(Part::Field(field));
        }
        Dialog::new(r.chrome.clone(), parts, r.buttons.clone())
    }

    /// The list right under the text (no gap: the text names it), then
    /// `between`, the field and `after`.  The focus starts on the list,
    /// or in the field with `focus_field`.
    pub fn choose(c: &ui::Choose) -> Dialog {
        // autorewritten
        let field = Part::Field(Field::text(&c.value, ui::INPUT_MAX));
        let mut parts = bare_text(&c.text);
        parts.push(Part::List(List::radio(&c.items, c.chosen)));
        parts.push(Part::Gap(1));
        parts.extend(between_texts(&c.between, vec![field], &c.after));
        let mut d = Dialog::new(c.chrome.clone(), parts, c.buttons.clone());
        if c.focus_field {
            let field = d.parts.iter().position(|p| matches!(p, Part::Field(_)));
            d.focus = field.map_or(d.focus, Focus::Part);
        }
        d
    }

    pub fn input(i: &ui::Input) -> Dialog {
        let mut field = Field::text(&i.value, i.max.min(ui::INPUT_MAX));
        if let Some((label, width)) = &i.label {
            field = field.labelled(label.clone(), *width);
        }
        let parts = between_texts(&i.text, vec![Part::Field(field)], &i.after);
        let mut d = Dialog::new(i.chrome.clone(), parts, i.buttons.clone());
        d.notice = i.notice.clone();
        d
    }

    pub fn password(p: &ui::Password) -> Dialog {
        let field = Part::Field(Field::password());
        let parts = between_texts(&p.text, vec![field], &p.after);
        Dialog::new(p.chrome.clone(), parts, p.buttons.clone())
    }

    /// Fields of a passphrase, their labels padded to one width.
    pub fn passphrase(p: &ui::Passphrase) -> Dialog {
        // autorewritten
        let widest = p.labels.iter().map(Clean::width).max().unwrap_or(0);
        let field = |label: &Clean| {
            let pad = " ".repeat(widest - label.width());
            let label = label.join(&pad, &Clean::default());
            Part::Field(Field::password().labelled(label, PASS_W))
        };
        let fields = p.labels.iter().map(field).collect();
        let parts = between_texts(&p.text, fields, &p.after);
        let mut d = Dialog::new(p.chrome.clone(), parts, p.buttons.clone());
        d.notice = p.notice.clone();
        d
    }

    pub fn words(w: &ui::Words) -> Dialog {
        let parts = between_texts(&w.text, vec![Part::Words(Words::new())], &w.after);
        Dialog::new(w.chrome.clone(), parts, w.buttons.clone())
    }

    /// Review: the disks with their fields; the focus in the first.
    pub fn review(r: &ui::Review, typed: &[String]) -> Dialog {
        // autorewritten
        let mut parts;
        if r.rows.is_empty() {
            parts = text_part(&r.text);
        } else {
            // The list right under the text, as drawn: the fullest case
            // needs every row.
            let rows: Vec<_> = r.rows.iter().map(|x| (x.text.clone(), x.width)).collect();
            parts = bare_text(&r.text);
            parts.push(Part::Serials(Serials::new(&rows, typed)));
        }
        parts.extend(bare_text(&r.after));
        let mut d = Dialog::new(r.chrome.clone(), parts, r.buttons.clone());
        d.notice = r.notice.clone();
        d
    }

    pub fn cycle(c: &ui::Cycle) -> Dialog {
        let words = [c.as_was.clone(), c.changed.clone(), c.cant.clone()];
        let mut parts = text_part(&c.text);
        // No gap under it: the rows for its note are there.
        parts.push(Part::Cycle(Cycle::new(&c.rows, words)));
        parts.extend(bare_text(&c.after));
        Dialog::new(c.chrome.clone(), parts, c.buttons.clone())
    }

    pub fn question(q: &ui::Question) -> Dialog {
        // autorewritten
        let button = |label: &Clean, act| Button {
            label: label.clone(),
            key: None,
            act,
        };
        let mut buttons = vec![button(&q.yes, Act::Ok), button(&q.no, Act::Other(NO))];
        buttons.extend_from_slice(&q.buttons);
        let mut d = Dialog::new(q.chrome.clone(), vec![Part::Text(q.text.clone())], buttons);
        d.start_on(usize::from(q.no_first));
        d.esc = q.esc_no.then_some(1);
        d
    }

    pub fn message(m: &ui::Message) -> Dialog {
        let text = Part::Text(m.text.clone());
        let mut d = Dialog::new(m.chrome.clone(), vec![text], m.buttons.clone());
        d.esc_back = m.esc_back;
        d.start_on(m.focus);
        d
    }

    pub fn view(v: &ui::TextView) -> Dialog {
        let lines = Part::View(View::new(v.lines.clone()));
        Dialog::new(v.chrome.clone(), vec![lines], v.buttons.clone())
    }

    pub fn progress(p: &ui::Progress) -> Dialog {
        // autorewritten
        let mut parts = vec![
            Part::Text(p.text.clone()),
            Part::Gap(1),
            Part::Gauge(Gauge::new()),
            Part::Gap(1),
        ];
        parts.extend(bare_text(&p.after));
        let mut d = Dialog::new(p.chrome.clone(), parts, p.buttons.clone());
        d.hidden = p.hidden.clone();
        // No focus while the gauge runs: Enter does nothing until Tab
        // reaches a button, and no cursor is parked away from the bar.
        d.focus = Focus::None;
        d
    }
}

/// What the first part of a kind holds, from the parts' `iter()` or
/// `iter_mut()`.
macro_rules! first_part {
    ($parts:expr, $kind:ident) => {
        $parts.find_map(|p| match p {
            Part::$kind(x) => Some(x),
            _ => None,
        })
    };
}

impl Dialog {
    pub fn list(&self) -> Option<&List> {
        first_part!(self.parts.iter(), List)
    }

    /// Whether the focus is on a list.
    pub fn on_list(&self) -> bool {
        matches!(self.focus, Focus::Part(i) if matches!(self.parts.get(i), Some(Part::List(_))))
    }

    pub fn field(&self) -> Option<&Field> {
        first_part!(self.parts.iter(), Field)
    }

    pub fn field_mut(&mut self) -> Option<&mut Field> {
        first_part!(self.parts.iter_mut(), Field)
    }

    pub fn words_part(&self) -> Option<&Words> {
        first_part!(self.parts.iter(), Words)
    }

    pub fn cycle_part(&self) -> Option<&Cycle> {
        first_part!(self.parts.iter(), Cycle)
    }

    pub fn serials(&self) -> Option<&Serials> {
        first_part!(self.parts.iter(), Serials)
    }

    pub fn serials_mut(&mut self) -> Option<&mut Serials> {
        first_part!(self.parts.iter_mut(), Serials)
    }

    /// Put the focus on the disks' field `row` (Review's mismatch).
    pub fn focus_serial(&mut self, row: usize) {
        let disks = |p: &Part| matches!(p, Part::Serials(_));
        if let Some(i) = self.parts.iter().position(disks) {
            self.focus = Focus::Part(i);
        }
        if let Some(s) = self.serials_mut() {
            s.focus(row);
        }
    }

    /// Every password field's secret, in order, each left empty.
    pub fn take_secrets(&mut self) -> Vec<crate::secret::Secret> {
        self.parts
            .iter_mut()
            .filter_map(|p| match p {
                Part::Field(f) if f.is_password() => Some(f.take_secret()),
                _ => None,
            })
            .collect()
    }

    /// A ticker's news: new text above the gauge, the bar and its line.
    pub fn set_progress(&mut self, text: Option<Clean>, pct: Option<u8>, line: Clean) {
        // autorewritten
        // The first text is the one above the gauge; what is under it
        // stays.
        let above = first_part!(self.parts.iter_mut(), Text);
        if let (Some(above), Some(new)) = (above, text) {
            *above = new;
        }
        for p in &mut self.parts {
            if let Part::Gauge(g) = p {
                g.set(pct, line.clone());
            }
        }
    }

    pub fn set_elapsed(&mut self, secs: u64) {
        for p in &mut self.parts {
            if let Part::Gauge(g) = p {
                g.elapsed_s = secs;
            }
        }
    }
}

/// The rows a part asks the layout for.
enum Rows {
    /// Always these.
    Fixed(usize),
    /// The dialog's own text: its lines, as far as there is room.
    Text(usize),
    /// `lines` that scroll in a window, and the fixed rows `around` it.
    Window { lines: usize, around: usize },
}

impl Part {
    fn rows(&self) -> Rows {
        // autorewritten
        // A list's frame.
        const FRAME: usize = 2;
        let window = |lines, around| Rows::Window { lines, around };
        match self {
            Part::Text(t) => Rows::Text(text::wrap(t, usize::from(TEXT_W)).len()),
            Part::View(v) if v.text => Rows::Text(v.len()),
            Part::View(v) => window(v.len(), 0),
            Part::List(l) => window(l.lines_len(), FRAME),
            Part::Serials(s) => window(s.lines_len(), FRAME),
            // Its note goes under a blank row.
            Part::Cycle(c) => window(c.len(), FRAME + 1 + usize::from(cycle::NOTE_ROWS)),
            Part::Gap(n) => Rows::Fixed(usize::from(*n)),
            Part::Field(_) => Rows::Fixed(1),
            Part::Gauge(_) => Rows::Fixed(2),
            Part::Words(_) => Rows::Fixed(usize::from(words::HEIGHT)),
        }
    }

    /// The window rows that show any one item of a list whole.
    fn item_rows(&self) -> Option<usize> {
        match self {
            Part::List(l) => Some(l.need()),
            Part::Serials(s) => Some(s.need()),
            _ => None,
        }
    }

    /// Rows shown, of a part that scrolls.
    fn set_window(&mut self, rows: u16) {
        match self {
            Part::List(l) => l.window = rows,
            Part::Serials(s) => s.window = rows,
            Part::Cycle(c) => c.window = rows,
            Part::View(v) => v.window = rows,
            _ => {}
        }
    }
}

impl Dialog {
    /// A view's box has no blank row above its text.
    fn is_view(&self) -> bool {
        matches!(self.parts.first(), Some(Part::View(v)) if !v.text)
    }

    /// Give each part its rows.  Gaps, fields, gauges and the lists'
    /// frames are fixed.  Each list and the view keep their least rows (3,
    /// or fewer when shorter); text takes what is left, in order, and text
    /// past that is cut.  Then the lists and the view share the rest.  So
    /// unless the fixed rows and these least rows together take more than
    /// MAX_BODY, the parts fit in it, and a list's focused row is never
    /// under the buttons.
    /// A list whose items take several rows keeps enough to show any one
    /// of them whole, as long as the text above it stays whole and the
    /// text under it has two.  Text that scrolls takes its rows as text
    /// does, and always has one.
    fn layout(&mut self) {
        // autorewritten
        // An empty list has a row too.
        let least = |lines: usize| lines.clamp(1, 3);
        let asked: Vec<Rows> = self.parts.iter().map(Part::rows).collect();

        let (mut fixed, mut text) = (0, 0);
        let (mut windows, mut windows_least) = (0, 0);
        let (mut item, mut text_above) = (0, 0);
        for (part, rows) in self.parts.iter().zip(&asked) {
            match rows {
                Rows::Fixed(n) => fixed += n,
                Rows::Text(lines) => text += lines,
                Rows::Window { lines, around } => {
                    fixed += around;
                    windows += 1;
                    windows_least += least(*lines);
                }
            }
            if let Some(n) = part.item_rows() {
                (item, text_above) = (n, text);
            }
        }

        let free = usize::from(MAX_BODY).saturating_sub(fixed);
        // One item whole, beside the text above it and two rows under it.
        let text_under = (text - text_above).min(2);
        let item = item.min(free.saturating_sub(text_above + text_under));
        let mut text_room = free.saturating_sub(windows_least.max(item));
        let share = (free - text.min(text_room)) / windows.max(1);
        // The row other text leaves to the text that scrolls.
        let held = usize::from(self.parts.iter().any(Part::is_text));

        self.heights.clear();
        for (part, rows) in self.parts.iter_mut().zip(asked) {
            let (window, around) = match rows {
                Rows::Fixed(n) => (0, n),
                Rows::Text(lines) => {
                    let held = if part.is_text() { 0 } else { held };
                    let n = lines.min(text_room.saturating_sub(held));
                    text_room -= n;
                    (n, 0)
                }
                // More than its least only in a share that holds any least:
                // the windows take more than the text left them only where
                // their least rows do.
                Rows::Window { lines, around } => (lines.min(share).max(least(lines)), around),
            };
            // Both fit: a window is of MAX_BODY, a gap was a u16.
            part.set_window(window as u16);
            self.heights.push((window + around) as u16);
        }
    }

    /// The box's rows: borders, the blank row above the parts (none for a
    /// view), the parts, the blank or notice row, the buttons.
    fn box_h(&self) -> u16 {
        let above = u16::from(!self.is_view());
        let body = self.heights.iter().sum::<u16>().min(MAX_BODY);
        let under = if self.buttons.is_empty() { 1 } else { 2 };
        2 + above + body + under
    }

    /// The whole 80x24 screen.
    pub fn canvas(&mut self) -> Canvas {
        // autorewritten
        self.layout();
        let mut c = Canvas::standard();
        self.draw_title_line(&mut c);
        let h = self.box_h();
        let top = AREA_TOP + (AREA_H - h) / 2;
        self.draw_box(&mut c, top, h);
        let first_row = top + 1 + u16::from(!self.is_view());
        let border = top + h - 1;
        if self.buttons.is_empty() {
            self.draw_parts(&mut c, first_row, border);
        } else {
            let (notice_row, buttons_row) = (border - 2, border - 1);
            self.draw_parts(&mut c, first_row, notice_row);
            if let Some(n) = self.notice.clone().or_else(|| self.hint()) {
                c.text_in(notice_row, TEXT_COL, TEXT_W, &n, NOTE);
            }
            self.draw_buttons(&mut c, buttons_row);
        }
        let keys = match &self.chrome.keys {
            Some(keys) if !self.on_text() => keys.clone(),
            _ => self.key_line(),
        };
        let keys = Clean::ours(" ").join("", &keys);
        let keys = keys.truncate(usize::from(COLS) - 1);
        c.text(ROWS - 1, 0, &keys, BACKGROUND);
        c
    }

    /// The program's name, the banner, and the screen's name at the
    /// right, in the room they leave it.
    fn draw_title_line(&self, c: &mut Canvas) {
        // autorewritten
        c.text(0, 0, &Clean::ours(" BackOtter rescue"), BACKGROUND);
        let mut room = 56;
        if !self.chrome.banner.is_empty() {
            let after = usize::from(COLS - BANNER_COL);
            // At least 10 cells of the name stay, two spaces before them.
            let banner = self.chrome.banner.truncate(after - 12);
            c.text(0, BANNER_COL, &banner, BACKGROUND);
            room = after - banner.width() - 2;
        }
        let name = self.chrome.screen.truncate(room);
        c.text(0, COLS - name.width() as u16, &name, BACKGROUND);
    }

    /// The empty box, its title in the middle of the top border.
    fn draw_box(&self, c: &mut Canvas, top: u16, h: u16) {
        // autorewritten
        c.frame(top, BOX_LEFT, h, BOX_W, DIALOG);
        c.shadow(top, BOX_LEFT, h, BOX_W);
        if !self.chrome.title.is_empty() {
            let title = self.chrome.title.truncate(usize::from(BOX_W) - 6);
            let title = Clean::ours(" ")
                .join("", &title)
                .join("", &Clean::ours(" "));
            let col = BOX_LEFT + (BOX_W - title.width() as u16) / 2;
            c.text(top, col, &title, DIALOG);
        }
    }

    /// The parts from `row` on, those that start above `bottom`: fixed
    /// rows may be more than fit.
    fn draw_parts(&self, c: &mut Canvas, mut row: u16, bottom: u16) {
        // autorewritten
        for (i, (part, &height)) in self.parts.iter().zip(&self.heights).enumerate() {
            if row >= bottom {
                break;
            }
            let focused = self.focus == Focus::Part(i);
            match part {
                Part::Text(t) => {
                    let mut lines = text::wrap(t, usize::from(TEXT_W));
                    if lines.len() > usize::from(height) {
                        // Text cut by the layout ends in CUT.
                        lines.truncate(usize::from(height));
                        if let Some(l) = lines.last_mut() {
                            let mark = Clean::ours(&CUT.to_string());
                            *l = l.truncate(usize::from(TEXT_W) - 2).join(" ", &mark);
                        }
                    }
                    for (r, l) in (row..bottom).zip(&lines) {
                        c.text(r, TEXT_COL, l, DIALOG);
                    }
                }
                Part::Gap(_) => {}
                Part::List(l) => l.draw(c, row, focused),
                Part::Field(f) => f.draw(c, row, focused),
                Part::View(v) => v.draw(c, row, focused),
                Part::Gauge(g) => g.draw(c, row),
                Part::Words(w) => w.draw(c, row, focused),
                Part::Serials(s) => s.draw(c, row, focused),
                Part::Cycle(x) => x.draw(c, row, focused),
            }
            row += height;
        }
    }

    /// A notice that comes from a part's state: a password with a
    /// character that isn't ASCII.
    fn hint(&self) -> Option<Clean> {
        let odd = |p: &Part| matches!(p, Part::Field(f) if f.non_ascii());
        self.parts.iter().any(odd).then(|| {
            Clean::ours("A key typed isn't plain ASCII: the keyboard must match the password's.")
        })
    }

    /// The buttons, in the middle of `row`.
    fn draw_buttons(&self, c: &mut Canvas, row: u16) {
        // autorewritten
        let alone = self.buttons.len() == 1;
        let texts: Vec<Clean> = self
            .buttons
            .iter()
            .map(|b| button_text(&b.label.truncate(40), alone))
            .collect();
        let widths: u16 = texts.iter().map(|t| t.width() as u16).sum();
        let total = |gap: u16| widths + gap * (texts.len() as u16 - 1);
        // Many buttons: the gaps narrow until the row fits inside the box.
        let gap = (1..=BUTTON_GAP)
            .rev()
            .find(|&gap| total(gap) <= TEXT_W)
            .unwrap_or(1);
        let mut col = BOX_LEFT + BOX_W.saturating_sub(total(gap)) / 2;
        for (i, t) in texts.iter().enumerate() {
            if self.focus == Focus::Button(i) {
                c.text(row, col, t, DIALOG.focus());
                c.cursor = Some((row, col + 1));
            } else {
                c.text(row, col, t, DIALOG);
            }
            col += t.width() as u16 + gap;
        }
    }

    /// The key line made from the dialog: what the arrows do, Tab, Enter,
    /// the buttons' letters, Esc, and the first screen's keys.
    pub fn key_line(&self) -> Clean {
        // autoreviewed: original kept
        let mut k: Vec<String> = Vec::new();
        let mut lists = false;
        let on_text = self.on_text();
        let message = !on_text && self.message_text().is_some();
        if on_text {
            k.push("Arrows: line | Space: page".into());
        } else if message {
            k.push(
                if self.buttons.len() > 1 {
                    "Arrows: text and buttons"
                } else {
                    "Arrows: text"
                }
                .into(),
            );
        }
        for p in self.parts.iter().filter(|_| !on_text) {
            match p {
                // Said above, when the arrows move it.
                Part::View(v) if v.text => {}
                Part::List(l) if l.radio => {
                    k.push("Arrows: choose".into());
                    lists = true;
                }
                Part::List(_) => {
                    k.push("Arrows: move".into());
                    lists = true;
                }
                Part::View(_) => k.push("Arrows: line | Left/Right: sideways | Space: page".into()),
                Part::Cycle(_) => k.push("Arrows: row | Space: next type".into()),
                _ => {}
            }
        }
        let targets = self.parts.iter().filter(|p| p.takes_focus()).count() + self.buttons.len();
        if !message && (targets > 1 || (self.focus == Focus::None && targets > 0)) {
            k.push("Tab: next".into());
        }
        if !lists && self.buttons.len() > 1 && self.parts.iter().all(|p| !p.takes_focus()) {
            k.push("Left/Right: button".into());
        }
        // Enter presses the focused button, or the dialog's OK from a part.
        let enter = match self.focus {
            Focus::Button(i) => Some(i),
            Focus::Part(_) if on_text => None,
            Focus::Part(_) => self.default_button(),
            Focus::None => None,
        };
        if let Some(b) = enter.and_then(|i| self.buttons.get(i)) {
            k.push(format!("Enter: {}", b.label.as_str()));
        }
        for b in &self.buttons {
            if let Some(l) = b.key {
                k.push(format!("{l}: {}", b.label.as_str().to_lowercase()));
            }
        }
        if self.back().is_some() {
            k.push("Esc: back".into());
        } else if let Some(b) = self.esc.and_then(|i| self.buttons.get(i)) {
            k.push(format!("Esc: {}", b.label.as_str().to_lowercase()));
        }
        if self.chrome.first {
            k.push("L: lines | C: colour | P: plain".into());
        }
        // Too long for the row: the arrows' words go, then Tab's.
        let fits = |k: &[String]| k.join(" | ").chars().count() < usize::from(COLS) - 1;
        if !fits(&k) {
            for s in k
                .iter_mut()
                .filter(|s| s.starts_with("Arrows: ") && !s.contains('|'))
            {
                *s = "Arrows".into();
            }
        }
        for drop in ["Tab: next", "Left/Right: button"] {
            if !fits(&k) {
                k.retain(|s| s != drop);
            }
        }
        // The labels are Clean already, and so is all we add.
        Clean::line(&k.join(" | "), usize::from(COLS))
    }

    /// The button Enter presses from a part: the first OK, else the first.
    fn default_button(&self) -> Option<usize> {
        // autoreviewed: original kept
        if self.buttons.is_empty() {
            return None;
        }
        Some(
            self.buttons
                .iter()
                .position(|b| b.act == Act::Ok)
                .unwrap_or(0),
        )
    }

    fn back(&self) -> Option<usize> {
        self.buttons.iter().position(|b| b.act == Act::Back)
    }

    /// The parts and buttons Tab visits, in order.
    fn targets(&self) -> Vec<Focus> {
        // autoreviewed: original kept
        let mut v: Vec<Focus> = self
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.takes_focus())
            .map(|(i, _)| Focus::Part(i))
            .collect();
        v.extend((0..self.buttons.len()).map(Focus::Button));
        v
    }

    /// Whether the focus is on text that scrolls.
    fn on_text(&self) -> bool {
        matches!(self.focus, Focus::Part(i) if self.parts.get(i).is_some_and(Part::is_text))
    }

    /// The part that is a message's text, where it scrolls: nothing else
    /// but the buttons takes the focus.
    fn message_text(&self) -> Option<usize> {
        let mut takers = self
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.takes_focus());
        let (i, p) = takers.next()?;
        (p.is_text() && takers.next().is_none()).then_some(i)
    }

    /// Whether the focus is in a text field, where letters are typed.
    pub fn typing(&self) -> bool {
        matches!(self.focus, Focus::Part(i) if matches!(self.parts.get(i), Some(Part::Field(_) | Part::Words(_) | Part::Serials(_))))
    }

    pub fn key(&mut self, k: Key) -> Did {
        self.layout();
        let did = self.key_inner(k);
        if did != Did::Nothing {
            self.notice = None;
        }
        did
    }

    fn key_inner(&mut self, k: Key) -> Did {
        // autoreviewed: original kept
        // A field takes every character, Space and Backspace.
        if let Focus::Part(i) = self.focus {
            let typed = match (&mut self.parts[i], k) {
                (Part::Field(f), Key::Char(_) | Key::Space | Key::Backspace) => Some(f.key(k)),
                (Part::Words(w), Key::Char(_) | Key::Space | Key::Backspace) => Some(w.key(k)),
                (Part::List(l), Key::Up | Key::Down) => Some(l.key(k)),
                (
                    Part::Serials(x),
                    Key::Char(_) | Key::Space | Key::Backspace | Key::Up | Key::Down,
                ) => Some(x.key(k)),
                (Part::Cycle(x), Key::Up | Key::Down | Key::Space) => Some(x.key(k)),
                (
                    Part::View(v),
                    Key::Up | Key::Down | Key::Left | Key::Right | Key::Space | Key::Backspace,
                ) => Some(v.key(k)),
                _ => None,
            };
            if let Some(changed) = typed {
                return if changed { Did::Changed } else { Did::Nothing };
            }
        }
        match k {
            Key::Tab => {
                if let Focus::Part(i) = self.focus {
                    if let Part::Serials(x) = &mut self.parts[i] {
                        if x.advance() {
                            return Did::Changed;
                        }
                    }
                }
                let t = self.targets();
                if t.is_empty() {
                    return Did::Nothing;
                }
                let at = t.iter().position(|f| *f == self.focus);
                self.focus = match at {
                    Some(i) => t[(i + 1) % t.len()],
                    None => t[0],
                };
                Did::Changed
            }
            Key::Enter => match self.focus {
                Focus::Button(i) => Did::Press(i),
                Focus::Part(i) => {
                    // A menu's row is picked; a field, or Review's
                    // fields, go to the next one, then on.
                    match &mut self.parts[i] {
                        Part::List(l) if self.pick && !l.radio => return Did::Pick,
                        Part::Serials(x) => {
                            if !x.advance() && !self.buttons.is_empty() {
                                self.focus = Focus::Button(0);
                            }
                            return Did::Changed;
                        }
                        // On to the button, never pressed from here: on
                        // Review only Enter on Restore itself starts.
                        Part::View(v) if v.text && !self.buttons.is_empty() => {
                            self.focus = Focus::Button(self.start);
                            return Did::Changed;
                        }
                        Part::Field(_) => {
                            if let Some(j) = self
                                .parts
                                .iter()
                                .enumerate()
                                .skip(i + 1)
                                .find(|(_, p)| matches!(p, Part::Field(_)))
                                .map(|(j, _)| j)
                            {
                                self.focus = Focus::Part(j);
                                return Did::Changed;
                            }
                        }
                        _ => {}
                    }
                    self.default_button().map_or(Did::Nothing, Did::Press)
                }
                Focus::None => Did::Nothing,
            },
            // Esc is Back; with no Back, the button the dialog names (a
            // question's No); in a text view with neither, it closes.
            Key::Esc => match self.back().or(self.esc) {
                Some(i) => Did::Press(i),
                None if self.esc_back => Did::Back,
                None if self.is_view() => self.default_button().map_or(Did::Nothing, Did::Press),
                None => Did::Nothing,
            },
            // A message's text, from its buttons: the focus stays, so
            // Enter is still the button's.
            Key::Up | Key::Down if matches!(self.focus, Focus::Button(_)) => {
                if let Some(Part::View(v)) = self.message_text().and_then(|i| self.parts.get_mut(i))
                {
                    if v.key(k) {
                        return Did::Changed;
                    }
                }
                Did::Nothing
            }
            Key::Left | Key::Right => match self.focus {
                Focus::Button(i) => {
                    let n = self.buttons.len();
                    self.focus = Focus::Button(if k == Key::Left {
                        (i + n - 1) % n
                    } else {
                        (i + 1) % n
                    });
                    Did::Changed
                }
                _ => Did::Nothing,
            },
            Key::Char(c) if c.is_ascii_alphabetic() => {
                let c = c.to_ascii_lowercase();
                match self.buttons.iter().position(|b| b.key == Some(c)) {
                    Some(i) => Did::Press(i),
                    None => Did::Letter(c),
                }
            }
            _ => Did::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::SHADOW;
    use crate::term::out::Lines;
    use crate::ui::{Choose, Input, Menu, Message, Passphrase, Password};
    use crate::ui::{Progress, Question, Radio, Review, TextView};

    const MORE_ABOVE: &str = "^ more above";
    const MORE_BELOW: &str = "v more below";

    fn o(s: &str) -> Clean {
        Clean::ours(s)
    }

    fn chrome() -> Chrome {
        Chrome::ours("Screen", "Title")
    }

    /// `what 0`, `what 1`, ... to `n` of them.
    fn numbered(what: &str, n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{what} {i}")).collect()
    }

    /// Those, as a text of a line each.
    fn text_of(what: &str, n: usize) -> Clean {
        o(&numbered(what, n).join("\n"))
    }

    fn items(n: usize) -> Vec<(Clean, Clean)> {
        (0..n)
            .map(|i| (o(&format!("item{i}")), o(&format!("the {i}th"))))
            .collect()
    }

    fn list_of(n: usize) -> Part {
        Part::List(List::menu(&items(n), 0))
    }

    fn cycle_rows(n: usize) -> Vec<ui::CycleRow> {
        let row = ui::CycleRow {
            label: o("/srv "),
            choices: vec![o("ext4"), o("XFS")],
            start: 1,
            note: o("Note."),
        };
        vec![row; n]
    }

    fn cycle_of(n: usize) -> Part {
        let words = [o("as it was"), o("changed"), o("can't")];
        Part::Cycle(Cycle::new(&cycle_rows(n), words))
    }

    fn other(label: &str) -> Button {
        Button::other(label, None, 1)
    }

    fn ok_back() -> Vec<Button> {
        vec![Button::ok(), Button::back()]
    }

    fn rows(c: &Canvas) -> Vec<String> {
        let dump = c.dump(Lines::Utf8, true);
        dump.lines().take(24).map(str::to_string).collect()
    }

    fn screen(d: &mut Dialog) -> Vec<String> {
        rows(&d.canvas())
    }

    fn shows(rows: &[String], what: &str) -> bool {
        rows.iter().any(|l| l.contains(what))
    }

    /// What the box holds, a line a row: borders left out, but for the
    /// left corner of a list's frame.
    fn inside(d: &mut Dialog) -> Vec<String> {
        let rows = screen(d);
        let border = |corner| rows.iter().position(|l| l.starts_with(corner));
        let (top, bottom) = (border("  ┌").unwrap(), border("  └").unwrap());
        rows[top + 1..bottom]
            .iter()
            .map(|l| l.replace(['│', '─', '┐', '┘'], " ").trim().to_string())
            .collect()
    }

    /// The same, less blank rows and the row of buttons.
    fn body(d: &mut Dialog) -> Vec<String> {
        let mut lines = inside(d);
        lines.retain(|l| !l.is_empty() && !l.starts_with('<'));
        lines
    }

    fn under_the_list(d: &mut Dialog) -> Vec<String> {
        let lines = body(d);
        let frame = lines.iter().rposition(|l| l == "└");
        lines[frame.map_or(0, |i| i + 1)..].to_vec()
    }

    fn keys(d: &Dialog) -> String {
        d.key_line().as_str().to_string()
    }

    fn press(d: &mut Dialog, k: Key, times: usize) {
        for _ in 0..times {
            assert_eq!(d.key(k), Did::Changed);
        }
    }

    fn press_to_the_end(d: &mut Dialog, k: Key) {
        let most = 200;
        let times = (0..most).take_while(|_| d.key(k) == Did::Changed).count();
        assert!(times < most, "{k:?} never ends");
    }

    // The screen.

    #[test]
    fn buttons_are_padded_as_the_mocks_draw_them() {
        // autorewritten
        for (label, alone, drawn) in [
            ("OK", false, "<  OK  >"),
            ("Yes", false, "< Yes >"),
            ("Back", false, "< Back >"),
            ("Close", true, "<  Close  >"),
            ("Type a location", false, "< Type a location >"),
        ] {
            assert_eq!(button_text(&o(label), alone).as_str(), drawn);
        }
    }

    #[test]
    fn the_box_sits_where_the_mocks_put_it() {
        // autorewritten
        // Machine's: 13 rows of parts, an 18-row box from row 4.
        let mut r = Radio::new(
            Chrome::ours("Machine", "Which machine is this?"),
            o("one\ntwo"),
            vec![o("a"), o("b"), o("c")],
            None,
        );
        r.after = o("three\nfour\n\nfive");
        r.buttons.push(Button::shell());
        let mut d = Dialog::radio(&r);
        let c = d.canvas();
        let shadowed = |row, col| c.get(row, col).unwrap().attr == SHADOW;
        assert!(!shadowed(3, 78) && shadowed(4, 78) && shadowed(21, 78));
        assert!(!shadowed(21, 2) && shadowed(21, 3));
        let rows = rows(&c);
        assert!(rows[0].starts_with(" BackOtter rescue  ") && rows[0].ends_with(" Machine"));
        let title = format!("  ┌{0} Which machine is this? {0}┐  ", "─".repeat(25));
        assert_eq!(rows[3], title);
        assert!(
            rows[4..20]
                .iter()
                .all(|l| l.starts_with("  │ ") && l.ends_with(" │  "))
        );
        assert_eq!(rows[20], format!("  └{}┘  ", "─".repeat(74)));
        let list_frame = "  │  ┌";
        assert!(rows[8].starts_with(list_frame), "{:?}", rows[8]);
        assert!(rows[9].starts_with("  │  │ ( ) a"), "{:?}", rows[9]);
        let buttons = format!(
            "  │{0}<  OK  >    < Back >    < Shell >{0} │  ",
            " ".repeat(20)
        );
        assert_eq!(rows[19], buttons);
        let keys = " Arrows: choose | Tab: next | Enter: OK | s: shell | Esc: back";
        assert_eq!(rows[23].trim_end(), keys);
    }

    #[track_caller]
    fn stacks(mut d: Dialog, want: &[&str]) {
        assert_eq!(inside(&mut d), want);
    }

    /// Each kind of dialog, its parts and the blank rows between them.
    #[test]
    fn every_dialog_stacks_its_parts() {
        // autorewritten
        let field = |cells| format!("[{}]", " ".repeat(cells));
        let (full, buttons) = (field(66), "<  OK  >    < Back >");
        let mut m = Menu::new(chrome(), o("Text."), items(2));
        m.after = o("After.");
        let (a, b) = ("item0  the 0th", "item1  the 1th");
        let want = ["", "Text.", "", "┌", a, b, "└", "", "After.", "", buttons];
        stacks(Dialog::menu(&m), &want);
        // No text, no gap for it.
        (m.text, m.after) = (o(""), o(""));
        stacks(Dialog::menu(&m), &["", "┌", a, b, "└", "", buttons]);

        let mut r = Radio::new(chrome(), o("Text."), vec![o("a"), o("b")], Some(1));
        r.after = o("After.");
        r.try_it = Some(o("Try it:"));
        let tried = format!("Try it:  {}", field(40));
        let (a, b) = ("( ) a", "(*) b");
        let want = [
            "", "Text.", "", "┌", a, b, "└", "", "After.", "", &tried, "", buttons,
        ];
        stacks(Dialog::radio(&r), &want);

        let mut c = Choose::new(chrome(), o("Text."), vec![o("a")], None);
        c.between = o("Or:");
        c.after = o("After.");
        c.value = "typed".into();
        let typed = format!("[typed{}]", " ".repeat(61));
        let want = [
            "", "Text.", "┌", a, "└", "", "Or:", "", &typed, "", "After.", "", buttons,
        ];
        stacks(Dialog::choose(&c), &want);

        let mut i = Input::new(chrome(), o("Text."));
        i.after = o("After.");
        stacks(
            Dialog::input(&i),
            &["", "Text.", "", &full, "", "After.", "", buttons],
        );
        i.label = Some((o("Name:"), 9));
        let named = format!("Name:  {}", field(9));
        stacks(
            Dialog::input(&i),
            &["", "Text.", "", &named, "", "After.", "", buttons],
        );

        let mut p = Password::new(chrome(), o("Text."));
        p.after = o("After.");
        stacks(
            Dialog::password(&p),
            &["", "Text.", "", &full, "", "After.", "", buttons],
        );

        let labels = vec![o("One:"), o("Again:")];
        let mut p = Passphrase::new(chrome(), o("Text."), labels);
        p.after = o("After.");
        let one = format!("One:    {}", field(48));
        let again = format!("Again:  {}", field(48));
        let want = ["", "Text.", "", &one, &again, "", "After.", "", buttons];
        stacks(Dialog::passphrase(&p), &want);

        let mut w = ui::Words::new(chrome(), o("Text."), o(""));
        w.after = o("After.");
        let lines = inside(&mut Dialog::words(&w));
        assert_eq!(lines[..3], ["", "Text.", ""]);
        let after = 3 + usize::from(words::HEIGHT);
        assert_eq!(lines[after..], ["", "After.", "", buttons]);

        // Review: nothing between the disks and the texts around them.
        let mut r = review(1, "After.");
        r.text = o("Text.");
        let lines = inside(&mut Dialog::review(&r, &["9".into()]));
        assert_eq!(lines[..3], ["", "Text.", "┌"]);
        assert!(lines[3].starts_with("ERASED") && lines[3].ends_with("[9     ]"));
        assert_eq!(lines[4..8], [&own_serial(0), "└", "After.", ""]);
        r.rows.clear();
        let lines = inside(&mut Dialog::review(&r, &[]));
        assert_eq!(lines[..5], ["", "Text.", "", "After.", ""]);

        // Under the rows, a blank one and three for a note.
        let c = ui::Cycle {
            chrome: chrome(),
            text: o("Text."),
            rows: cycle_rows(1),
            after: o("After."),
            as_was: o("as it was"),
            changed: o("changed"),
            cant: o("can't"),
            buttons: ok_back(),
        };
        let row = "/srv XFS      changed";
        let want = [
            "", "Text.", "", "┌", row, "└", "", "Note.", "", "", "After.", "", buttons,
        ];
        stacks(Dialog::cycle(&c), &want);

        let mut q = Question::new(chrome(), o("Text."));
        q.buttons = vec![Button::back()];
        let yes_no = "< Yes >    <  No  >    < Back >";
        stacks(Dialog::question(&q), &["", "Text.", "", yes_no]);

        // An empty text has its row where there is nothing else.
        let m = Message::new(chrome(), o(""));
        stacks(Dialog::message(&m), &["", "", "", "<  OK  >"]);

        let mut p = Progress::new(chrome(), o("Text."));
        p.after = o("After.");
        let bar = format!("{}   0 %", field(40));
        // The last blank row is the box's own.
        stacks(
            Dialog::progress(&p),
            &["", "Text.", "", &bar, "0:00", "", "After.", ""],
        );
        p.after = o("");
        stacks(Dialog::progress(&p), &["", "Text.", "", &bar, "0:00", ""]);
    }

    #[test]
    fn a_view_box_has_no_blank_row_above_its_text() {
        // autorewritten
        let lines = (0..40).map(|i| o(&format!("line {i}"))).collect();
        let mut d = Dialog::view(&TextView::new(chrome(), lines));
        let r = screen(&mut d);
        assert!(r[1].starts_with("  ┌"), "{:?}", r[1]);
        assert!(r[2].starts_with("  │ line 0 "), "{:?}", r[2]);
        assert!(r[17].starts_with("  │ line 15 "), "{:?}", r[17]);
        assert!(r[18].contains(MORE_BELOW), "{:?}", r[18]);
        assert!(r[20].contains("<  Close  >"));
        assert!(r[21].starts_with("  └"));
        assert_eq!(d.key(Key::Enter), Did::Press(0));
        assert_eq!(d.key(Key::Esc), Did::Press(0), "Esc closes it");
        let view = Part::View(View::new(vec![o("a")]));
        let mut d = Dialog::new(chrome(), vec![view], vec![]);
        assert_eq!(d.key(Key::Enter), Did::Nothing);
        assert_eq!(d.key(Key::Esc), Did::Nothing, "no button to press");
    }

    /// The title line: the banner gives way to at least 10 cells of the
    /// screen's name, the name to the banner.
    #[test]
    fn the_title_line_cuts_what_is_too_long() {
        // autorewritten
        let program = " BackOtter rescue";
        let long = "n".repeat(90);
        let cut = |cells: usize| format!("{}>", &long[..cells - 1]);
        for (banner, name, want) in [
            (
                "",
                &long[..56],
                format!("{program}{}{}", " ".repeat(7), &long[..56]),
            ),
            (
                "",
                &long[..57],
                format!("{program}{}{}", " ".repeat(7), cut(56)),
            ),
            (
                "DRY RUN",
                &long[..51],
                format!("{program}   DRY RUN  {}", &long[..51]),
            ),
            (
                "DRY RUN",
                &long[..52],
                format!("{program}   DRY RUN  {}", cut(51)),
            ),
            (
                &long[..48],
                &long[..10],
                format!("{program}   {}  {}", &long[..48], &long[..10]),
            ),
            (
                &long[..49],
                &long[..11],
                format!("{program}   {}  {}", cut(48), cut(10)),
            ),
        ] {
            let mut chrome = Chrome::ours(name, &long);
            chrome.banner = o(banner);
            let r = screen(&mut Dialog::message(&Message::new(chrome, o("x"))));
            assert_eq!(r[0], want);
            let title = r.iter().find(|l| l.starts_with("  ┌")).unwrap();
            assert_eq!(*title, format!("  ┌─ {} ─┐  ", cut(70)));
        }
    }

    #[test]
    fn many_buttons_narrow_their_gaps_to_fit_the_box() {
        // autorewritten
        #[track_caller]
        fn drawn(labels: &[&str], want: &str) {
            // autorewritten
            let mut m = Message::new(chrome(), o("x"));
            m.buttons = labels.iter().map(|l| other(l)).collect();
            let r = screen(&mut Dialog::message(&m));
            let row = r.iter().find(|l| l.contains('<')).unwrap();
            assert_eq!(row.trim_matches([' ', '│']), want);
            let inside: String = row.chars().skip(3).take(74).collect();
            let left = inside.len() - inside.trim_start().len();
            let right = inside.len() - inside.trim_end().len();
            assert!(left >= 1 && right - left <= 1, "in the middle: {row:?}");
            assert!(row.starts_with("  │") && row.ends_with("│  "), "{row:?}");
        }
        let long = "x".repeat(41);
        let cut = format!("{}>", &long[..39]);
        drawn(&[&long[..40]], &format!("<  {}  >", &long[..40]));
        drawn(&[&long], &format!("<  {cut}  >"));
        // 64 cells of buttons and two gaps, then a cell more each time.
        for (more, gap) in [(0, 4), (1, 3), (2, 3), (3, 2), (4, 2), (5, 1), (6, 1)] {
            let (a, b) = (&long[..20], &long[..12 + more]);
            let gap = " ".repeat(gap);
            let want = format!("< {a} >{gap}< {a} >{gap}< {b} >");
            drawn(&[a, a, b], &want);
        }
        drawn(
            &[
                "Network",
                "Try again",
                "Shell",
                "Report",
                "Raw output",
                "Back",
            ],
            "< Network > < Try again > < Shell > < Report > < Raw output > < Back >",
        );
        // Too many even so: they run on, a cell between.
        let mut m = Message::new(chrome(), o("x"));
        m.buttons = vec![other("Button"); 9];
        let r = screen(&mut Dialog::message(&m));
        assert!(shows(&r, &"< Button > ".repeat(7)), "{r:#?}");
    }

    /// The dialog's notice, else a password's hint, over the buttons.
    #[test]
    fn the_notice_goes_with_the_next_key_that_does_something() {
        // autorewritten
        let mut p = Passphrase::new(chrome(), o("x"), vec![o("One:"), o("Two:")]);
        p.notice = Some(o("They differ."));
        p.buttons.push(Button::shell());
        let mut d = Dialog::passphrase(&p);
        let said = |d: &mut Dialog| {
            let mut lines = inside(d);
            lines.remove(lines.len() - 2)
        };
        assert_eq!(said(&mut d), "They differ.");
        assert_eq!(d.key(Key::Backspace), Did::Nothing);
        assert_eq!(said(&mut d), "They differ.");
        assert_eq!(d.key(Key::Char('a')), Did::Changed);
        assert_eq!(said(&mut d), "");
        press(&mut d, Key::Char('é'), 1);
        let hint = "A key typed isn't plain ASCII: the keyboard must match the password's.";
        assert_eq!(said(&mut d), hint);

        press(&mut d, Key::Tab, 2);
        for (k, did) in [
            (Key::Char('s'), Did::Press(2)),
            (Key::Char('q'), Did::Letter('q')),
            (Key::Enter, Did::Press(0)),
            (Key::Esc, Did::Press(1)),
        ] {
            d.notice = Some(o("Why."));
            assert_eq!(said(&mut d), "Why.", "before the hint");
            assert_eq!(d.key(Key::Char('3')), Did::Nothing);
            assert!(d.notice.is_some());
            assert_eq!(d.key(k), did);
            assert_eq!(d.notice, None, "{k:?}");
        }

        let mut m = Menu::new(chrome(), o("x"), items(1));
        m.notice = Some(o("Why."));
        assert_eq!(said(&mut Dialog::menu(&m)), "Why.");
        let mut i = Input::new(chrome(), o("x"));
        i.notice = Some(o("Why."));
        assert_eq!(said(&mut Dialog::input(&i)), "Why.");
        let mut r = review(1, "");
        r.notice = Some(o("Why."));
        assert_eq!(said(&mut Dialog::review(&r, &[])), "Why.");
        // Bold, all along the text's 72 cells.
        let c = Dialog::review(&r, &[]).canvas();
        let row = rows(&c).iter().position(|l| l.contains("Why.")).unwrap() as u16;
        let bold = (0..COLS).filter(|&col| c.get(row, col).unwrap().attr.bold);
        assert!(bold.eq(TEXT_COL..TEXT_COL + TEXT_W));
        // With no buttons there is no row for it.
        let mut d = Dialog::progress(&Progress::new(chrome(), o("x")));
        d.notice = Some(o("Why."));
        assert!(!shows(&screen(&mut d), "Why."));
    }

    // The keys.

    #[test]
    fn tab_cycles_the_body_and_each_button() {
        // autorewritten
        let mut d = Dialog::menu(&Menu::new(chrome(), o("x"), items(3)));
        assert_eq!(d.focus, Focus::Part(2));
        for want in [Focus::Button(0), Focus::Button(1), Focus::Part(2)] {
            press(&mut d, Key::Tab, 1);
            assert_eq!(d.focus, want);
        }
        assert_eq!(d.key(Key::Right), Did::Nothing, "not from the list");
        press(&mut d, Key::Tab, 1);
        for (k, want) in [
            (Key::Right, 1),
            (Key::Right, 0),
            (Key::Left, 1),
            (Key::Left, 0),
        ] {
            press(&mut d, k, 1);
            assert_eq!(d.focus, Focus::Button(want), "{k:?} goes round");
        }
        let c = d.canvas();
        let (row, col) = c.cursor.unwrap();
        let focused = |col| c.get(row, col).map(|x| x.attr) == Some(DIALOG.focus());
        assert!(rows(&c)[usize::from(row)].contains("<  OK  >"));
        assert!(focused(col - 1) && focused(col + 6), "all of the button");
        assert!(!focused(col - 2) && !focused(col + 7), "and no more");
        press(&mut d, Key::Right, 1);
        assert_eq!(d.key(Key::Enter), Did::Press(1));

        // With three, the other way isn't the same.
        let buttons = vec![other("a"), other("b"), other("c")];
        let mut d = Dialog::new(chrome(), vec![], buttons);
        for (k, want) in [
            (Key::Left, 2),
            (Key::Left, 1),
            (Key::Right, 2),
            (Key::Right, 0),
        ] {
            press(&mut d, k, 1);
            assert_eq!(d.focus, Focus::Button(want));
        }

        // One target: round to itself.  None: nowhere.
        let mut d = Dialog::message(&Message::new(chrome(), o("x")));
        press(&mut d, Key::Tab, 1);
        assert_eq!(d.focus, Focus::Button(0));
        let mut d = Dialog::progress(&Progress::new(chrome(), o("x")));
        for k in [Key::Tab, Key::Enter, Key::Esc, Key::Up, Key::Left] {
            assert_eq!((d.key(k), d.focus), (Did::Nothing, Focus::None));
        }
    }

    #[test]
    fn enter_on_the_body_presses_ok_and_esc_presses_back() {
        // autorewritten
        let mut m = Menu::new(chrome(), o("x"), items(3));
        m.buttons = vec![Button::shell(), Button::ok(), Button::back()];
        let mut d = Dialog::menu(&m);
        for (k, did) in [
            // As its OK would.
            (Key::Enter, Did::Pick),
            (Key::Esc, Did::Press(2)),
            // Either case.
            (Key::Char('S'), Did::Press(0)),
            (Key::Char('s'), Did::Press(0)),
            (Key::Char('L'), Did::Letter('l')),
            // Letters only, never a jump to a row.
            (Key::Char('3'), Did::Nothing),
            (Key::Char('é'), Did::Nothing),
            (Key::Space, Did::Nothing),
        ] {
            assert_eq!(d.key(k), did, "{k:?}");
        }
        // A radio list's Enter is OK's, or the first button's.
        let mut r = Radio::new(chrome(), o("x"), vec![o("a")], Some(0));
        r.buttons = m.buttons.clone();
        assert_eq!(Dialog::radio(&r).key(Key::Enter), Did::Press(1));
        r.buttons = vec![Button::shell(), Button::back()];
        assert_eq!(Dialog::radio(&r).key(Key::Enter), Did::Press(0));
        r.buttons.clear();
        assert_eq!(Dialog::radio(&r).key(Key::Enter), Did::Nothing);
        // Only a menu's own list picks.
        let mut d = Dialog::new(chrome(), vec![list_of(2)], ok_back());
        assert_eq!(d.key(Key::Enter), Did::Press(0));

        // No Back button: Esc does nothing, unless the message asks.
        let mut m = Message::new(chrome(), o("hello"));
        let mut d = Dialog::message(&m);
        assert_eq!(d.key(Key::Esc), Did::Nothing);
        assert_eq!(d.key(Key::Enter), Did::Press(0));
        m.esc_back = true;
        assert_eq!(Dialog::message(&m).key(Key::Esc), Did::Back);
        m.buttons.push(Button::back());
        assert_eq!(Dialog::message(&m).key(Key::Esc), Did::Press(1));
    }

    #[test]
    fn letters_are_typed_in_a_field_and_commands_elsewhere() {
        // autorewritten
        let mut i = Input::new(chrome(), o("Where?"));
        i.buttons.push(Button::shell());
        i.max = 2;
        let mut d = Dialog::input(&i);
        assert!(d.typing());
        press(&mut d, Key::Char('s'), 1);
        assert_eq!(d.field().map(Field::value_text), Some("s".into()));
        press(&mut d, Key::Space, 1);
        // A full field's letter is no button's.
        assert_eq!(d.key(Key::Char('s')), Did::Nothing);
        press(&mut d, Key::Tab, 1);
        assert!(!d.typing());
        assert_eq!(d.key(Key::Char('s')), Did::Press(2));

        i.max = usize::MAX;
        i.value = "x".repeat(ui::INPUT_MAX + 1);
        let count = Dialog::input(&i).field().map(Field::count);
        assert_eq!(count, Some(ui::INPUT_MAX));

        let mut d = Dialog::words(&ui::Words::new(chrome(), o("x"), o("")));
        assert!(d.typing());
        press(&mut d, Key::Char('s'), 1);
        assert_eq!(d.words_part().map(|w| w.word(0)), Some("s"));
    }

    /// Enter goes through a passphrase's fields, then presses OK; each
    /// secret is taken once.
    #[test]
    fn enter_goes_to_the_next_field() {
        // autorewritten
        let labels = vec![o("One:"), o("Two:")];
        let mut d = Dialog::passphrase(&Passphrase::new(chrome(), o("x"), labels));
        let first = d.focus;
        press(&mut d, Key::Char('a'), 1);
        press(&mut d, Key::Enter, 1);
        assert_ne!(d.focus, first);
        press(&mut d, Key::Char('b'), 2);
        assert_eq!(d.key(Key::Enter), Did::Press(0));
        assert_eq!(d.field_mut().map(|f| f.count()), Some(1), "the first");
        let mut take = || -> Vec<Vec<u8>> {
            let secrets = d.take_secrets();
            secrets.iter().map(|s| s.expose().to_vec()).collect()
        };
        assert_eq!(take(), [b"a".to_vec(), b"bb".to_vec()]);
        assert_eq!(take(), [b"", b""]);
        let mut d = Dialog::input(&Input::new(chrome(), o("x")));
        assert!(d.take_secrets().is_empty(), "only a password's");
    }

    #[test]
    fn the_focus_starts_where_the_dialog_says() {
        // autorewritten
        let mut m = Menu::new(chrome(), o("x"), items(3));
        m.start = 1;
        for (button, focus) in [
            (None, Focus::Part(2)),
            (Some(1), Focus::Button(1)),
            (Some(2), Focus::Part(2)),
        ] {
            m.focus_button = button;
            let d = Dialog::menu(&m);
            assert_eq!(d.focus, focus, "{button:?}");
            assert_eq!(d.on_list(), focus == Focus::Part(2));
            assert_eq!(d.list().and_then(|l| l.cur), Some(1));
        }

        let mut c = Choose::new(chrome(), o("x"), vec![o("a")], Some(0));
        let d = Dialog::choose(&c);
        assert!(d.on_list() && !d.typing());
        c.focus_field = true;
        let d = Dialog::choose(&c);
        assert!(d.typing() && !d.on_list());

        // A message's button that isn't there: the first.
        let mut m = Message::new(chrome(), o("x"));
        m.buttons.push(Button::back());
        for (focus, starts) in [(1, 1), (2, 0)] {
            m.focus = focus;
            assert_eq!(Dialog::message(&m).focus, Focus::Button(starts));
        }

        // From text that scrolls, Enter goes to the button it started on.
        let mut m = Menu::new(chrome(), o("x"), items(3));
        m.after = text_of("line", 30);
        m.focus_button = Some(1);
        let mut d = Dialog::menu(&m);
        press(&mut d, Key::Tab, 2);
        assert!(d.on_text());
        press(&mut d, Key::Enter, 1);
        assert_eq!(d.focus, Focus::Button(1));

        // Text that scrolls only where there is nothing else.
        let long = Part::Text(text_of("line", 30));
        let d = Dialog::new(chrome(), vec![long], vec![]);
        assert!(d.on_text() && d.focus == Focus::Part(0));
    }

    #[test]
    fn a_question_starts_where_it_says() {
        // autorewritten
        let mut q = Question::new(chrome(), o("Sure?"));
        assert_eq!(Dialog::question(&q).focus, Focus::Button(0));
        q.no_first = true;
        let mut d = Dialog::question(&q);
        assert_eq!(d.focus, Focus::Button(1));
        assert_eq!(d.key(Key::Enter), Did::Press(1));
        assert_eq!(
            (d.buttons[0].act, d.buttons[1].act),
            (Act::Ok, Act::Other(NO))
        );
        assert_eq!(d.key(Key::Esc), Did::Nothing, "unless asked");

        q.no = o("Keep going");
        q.esc_no = true;
        let mut d = Dialog::question(&q);
        press(&mut d, Key::Left, 1);
        assert_eq!(d.key(Key::Esc), Did::Press(1), "wherever the focus is");
        assert!(keys(&d).ends_with(" | Esc: keep going"), "{}", keys(&d));
        q.buttons = vec![Button::back()];
        let mut d = Dialog::question(&q);
        assert_eq!(d.key(Key::Esc), Did::Press(2), "a Back button comes first");
        assert!(keys(&d).ends_with(" | Esc: back"), "{}", keys(&d));
    }

    #[test]
    fn progress_has_no_focus_until_tab() {
        // autorewritten
        let mut p = Progress::new(chrome(), o("stages"));
        p.buttons = vec![other("Cancel")];
        p.hidden = vec![Button::other("Log", Some('l'), 2)];
        let mut d = Dialog::progress(&p);
        assert_eq!(keys(&d), "Tab: next");
        assert_eq!(d.canvas().cursor, None);
        assert_eq!(d.key(Key::Enter), Did::Nothing, "Enter never asks to stop");
        assert_eq!(d.key(Key::Esc), Did::Nothing);
        assert_eq!(d.hidden, p.hidden);
        assert_eq!(d.key(Key::Char('l')), Did::Letter('l'), "the runner's");
        press(&mut d, Key::Tab, 1);
        assert_eq!(d.key(Key::Enter), Did::Press(0));
        assert!(d.canvas().cursor.is_some());
    }

    /// The ticker changes the text above the gauge, never the one under
    /// it.
    #[test]
    fn the_ticker_changes_the_text_above_the_gauge() {
        // autorewritten
        let mut p = Progress::new(chrome(), o("Stage 1"));
        p.after = o("Leave it on.");
        let mut d = Dialog::progress(&p);
        d.set_elapsed(61);
        let mut ticked = |text: Option<&str>, pct, line| {
            d.set_progress(text.map(o), pct, o(line));
            body(&mut d)
        };
        let half = format!("[{}]  50 %", " ".repeat(40));
        let timer = |line| format!("{line:67} 1:01");
        let want = ["Stage 1", &half, &timer("half"), "Leave it on."];
        assert_eq!(ticked(None, Some(50), "half"), want);
        let want = ["Stage 2", "more", &timer("no bar"), "Leave it on."];
        assert_eq!(ticked(Some("Stage 2\nmore"), None, "no bar"), want);
    }

    // The key line.

    #[test]
    fn the_key_line_names_what_enter_presses() {
        // autorewritten
        #[track_caller]
        fn enter(d: &Dialog, want: Option<&str>) {
            let keys = keys(d);
            let said = keys.split(" | ").find_map(|s| s.strip_prefix("Enter: "));
            assert_eq!(said, want, "{keys}");
        }
        let mut q = Question::new(chrome(), o("Sure?"));
        enter(&Dialog::question(&q), Some("Yes"));
        q.no_first = true;
        let mut d = Dialog::question(&q);
        enter(&d, Some("No"));
        press(&mut d, Key::Left, 1);
        enter(&d, Some("Yes"));
        assert!(screen(&mut d)[23].contains("Enter: Yes"));
        // From the list, the dialog's OK.
        let mut d = Dialog::menu(&Menu::new(chrome(), o("x"), items(3)));
        for said in ["OK", "OK", "Back"] {
            enter(&d, Some(said));
            press(&mut d, Key::Tab, 1);
        }
        // No focus: Enter does nothing.
        enter(
            &Dialog::progress(&Progress::new(chrome(), o("stages"))),
            None,
        );
    }

    #[test]
    fn the_key_line_says_what_each_part_takes() {
        // autorewritten
        #[track_caller]
        fn says(parts: Vec<Part>, buttons: Vec<Button>, want: &str) {
            assert_eq!(keys(&Dialog::new(chrome(), parts, buttons)), want);
        }
        let ok = || vec![Button::ok()];
        let radio = Part::List(List::radio(&[o("a")], None));
        let field = Part::Field(Field::password());
        says(
            vec![list_of(2)],
            ok(),
            "Arrows: move | Tab: next | Enter: OK",
        );
        says(
            vec![radio, field],
            ok_back(),
            "Arrows: choose | Tab: next | Enter: OK | Esc: back",
        );
        says(vec![cycle_of(0)], vec![], "Arrows: row | Space: next type");
        says(
            vec![Part::View(View::new(vec![o("a")]))],
            ok(),
            "Arrows: line | Left/Right: sideways | Space: page | Tab: next | Enter: OK",
        );
        let short = || vec![Part::Text(o("x"))];
        says(short(), ok(), "Enter: OK");
        says(
            short(),
            vec![Button::ok(), Button::shell()],
            "Tab: next | Left/Right: button | Enter: OK | s: shell",
        );
        let long = || vec![Part::Text(text_of("line", 30))];
        says(long(), vec![], "Arrows: line | Space: page");
        says(long(), ok(), "Arrows: text | Enter: OK");
        says(
            long(),
            ok_back(),
            "Arrows: text and buttons | Enter: OK | Esc: back",
        );

        let m = Message::new(chrome().first(), o("x"));
        let first = "Enter: OK | L: lines | C: colour | P: plain";
        assert_eq!(keys(&Dialog::message(&m)), first);
    }

    /// Too long for the row, it loses the arrows' words, then Tab's, then
    /// Left and Right's, and at last its end.
    #[test]
    fn a_long_key_line_gets_shorter() {
        // autorewritten
        let of = |part: Part, label: usize| {
            let long = Button::other(&"X".repeat(label), Some('x'), 1);
            let buttons = vec![Button::ok(), long, Button::back()];
            keys(&Dialog::new(chrome(), vec![part], buttons))
        };
        let end = |label| format!("Enter: OK | x: {} | Esc: back", "x".repeat(label));
        for (label, start) in [
            (24, "Arrows: move | Tab: next | "),
            (25, "Arrows | Tab: next | "),
            (30, "Arrows | Tab: next | "),
            (31, "Arrows | "),
            (44, "Arrows | "),
        ] {
            assert_eq!(of(list_of(1), label), format!("{start}{}", end(label)));
        }
        for (label, start) in [
            (18, "Tab: next | Left/Right: button | "),
            (19, "Left/Right: button | "),
            (30, "Left/Right: button | "),
            (31, ""),
        ] {
            let text = Part::Text(o("x"));
            assert_eq!(of(text, label), format!("{start}{}", end(label)));
        }
        let cut = of(list_of(1), 46);
        assert!(cut.len() == 80 && cut.ends_with(" | Esc: b>"), "{cut}");
        // An entry of several keys keeps its words.
        let view = Part::View(View::new(vec![o("a")]));
        let line = of(view, 20);
        let start = "Arrows: line | Left/Right: sideways | Space: page | Enter: OK | x: ";
        assert!(line.starts_with(start), "{line}");

        // A lower case letter that no console has.
        let odd = Button::other("İ", Some('x'), 1);
        let d = Dialog::new(chrome(), vec![], vec![odd]);
        assert_eq!(keys(&d), "Enter: İ | x: i?");

        // The dialog's own, cut a cell before the row's end.
        let mut m = Message::new(chrome(), o("x"));
        m.chrome.keys = Some(o(&"k".repeat(79)));
        let r = screen(&mut Dialog::message(&m));
        assert_eq!(r[23], format!(" {}> ", "k".repeat(77)));
    }

    // Rows for each part.

    fn heights(parts: Vec<Part>) -> Vec<u16> {
        Dialog::new(chrome(), parts, ok_back()).heights
    }

    #[test]
    fn lists_and_views_share_the_rows_text_leaves() {
        // autorewritten
        let text = |n| Part::Text(text_of("line", n));
        let view = |n| Part::View(View::new(vec![text_of("line", n)]));
        let field = || Part::Field(Field::password());
        // 17 rows, two of each list for its frame.
        assert_eq!(heights(vec![list_of(40)]), [17]);
        assert_eq!(heights(vec![list_of(5)]), [7]);
        assert_eq!(heights(vec![list_of(0)]), [3], "a row even when empty");
        assert_eq!(heights(vec![list_of(40), list_of(40)]), [8, 8]);
        // What one leaves of its share isn't the other's.
        assert_eq!(heights(vec![list_of(2), list_of(40)]), [4, 8]);
        assert_eq!(heights(vec![view(40), field(), list_of(40)]), [7, 1, 9]);
        assert_eq!(heights(vec![text(4), Part::Gap(2), view(40)]), [4, 2, 11]);
        // Least rows: 3, or fewer when shorter.
        assert_eq!(heights(vec![text(40), list_of(40)]), [12, 5]);
        assert_eq!(heights(vec![text(40), list_of(2), list_of(9)]), [8, 4, 5]);
        let disks = Part::Serials(Serials::new(&vec![(o("disk"), 6); 9], &[]));
        assert_eq!(heights(vec![text(40), disks]), [12, 5]);
        let words = Part::Words(Words::new());
        assert_eq!(
            heights(vec![text(40), words]),
            [17 - words::HEIGHT, words::HEIGHT]
        );
        // Advanced's list has four rows under its frame.
        assert_eq!(heights(vec![text(40), cycle_of(9)]), [8, 9]);
        assert_eq!(heights(vec![cycle_of(9), list_of(9)]), [10, 6]);
        let mut d = Dialog::new(chrome(), vec![cycle_of(9)], ok_back());
        assert_eq!(d.cycle_part().map(|c| c.window), Some(9));
        assert_eq!(body(&mut d).len(), 9 + 3);
        // The text that scrolls always has a row.
        assert_eq!(heights(vec![text(40), list_of(40), text(1)]), [11, 5, 1]);
        assert_eq!(heights(vec![text(3), field(), text(40)]), [3, 1, 13]);
        let scrolls = || Part::View(View::of_text(&text_of("line", 10)));
        assert_eq!(heights(vec![scrolls(), scrolls()]), [10, 7]);

        let gauge = || Part::Gauge(Gauge::new());
        assert_eq!(heights(vec![text(40), gauge(), text(9)]), [15, 2, 0]);
        let ends_in_gaps = vec![gauge(), text(9), Part::Gap(3), Part::Gap(1)];
        assert_eq!(heights(ends_in_gaps), [2, 9]);
    }

    /// Text that isn't the last, and a gauge's, is cut, and says so.
    #[test]
    fn text_cut_by_the_layout_ends_in_a_mark() {
        // autorewritten
        let long: Vec<String> = (10..50)
            .map(|i| format!("{i} {}", "w".repeat(69)))
            .collect();
        let long = || Part::Text(o(&long.join("\n")));
        let (list, gauge) = (list_of(40), Part::Gauge(Gauge::new()));
        for (parts, shown) in [
            (vec![long(), list, Part::Text(o("end"))], 11),
            (vec![long(), gauge], 15),
        ] {
            let mut d = Dialog::new(chrome(), parts, ok_back());
            let lines = inside(&mut d);
            assert_eq!(lines[0], "");
            let whole = |row| format!("{} {}", 9 + row, "w".repeat(69));
            assert_eq!(lines[shown - 1], whole(shown - 1));
            let cut = format!("{} {}> >", 9 + shown, "w".repeat(66));
            assert_eq!(lines[shown], cut);
        }
    }

    #[test]
    fn long_text_gives_way_to_the_list() {
        // autorewritten
        // A problem's text may be 2 KiB: here it wraps to well over 15
        // lines, above a radio list of 6 disks.
        let long = "The disk you picked is smaller than the one it was backed up from.  ";
        let disks = (0..6).map(|i| o(&format!("disk{i}  500 GB"))).collect();
        let mut r = Radio::new(chrome(), o(&long.repeat(16)), disks, Some(0));
        r.buttons.push(Button::shell());
        let mut d = Dialog::radio(&r);
        for down in 0..=5 {
            let rs = screen(&mut d);
            let bottom = rs.iter().position(|l| l.starts_with("  └")).unwrap();
            assert_eq!(rs[bottom], format!("  └{}┘  ", "─".repeat(74)));
            let buttons = "<  OK  >    < Back >    < Shell >";
            assert!(rs[bottom - 1].contains(buttons), "{:?}", rs[bottom - 1]);
            let clear = format!("  │{}│  ", " ".repeat(74));
            assert_eq!(rs[bottom - 2], clear, "the notice's row");
            assert!(rs[23].starts_with(" Arrows: choose"), "{:?}", rs[23]);
            let chosen = format!("(*) disk{down}");
            let at = rs.iter().position(|l| l.contains(&chosen));
            assert!(at.is_some_and(|at| at < bottom - 2), "{rs:#?}");
            assert!(shows(&rs, MORE_BELOW), "the text scrolls: {rs:#?}");
            assert!(d.heights.iter().sum::<u16>() <= MAX_BODY);
            d.key(Key::Down);
        }
    }

    #[test]
    fn a_long_list_shares_the_box_and_scrolls() {
        let mut d = Dialog::menu(&Menu::new(chrome(), o("x"), items(40)));
        let r = screen(&mut d);
        // 17 rows less the text, its gap, the frame: 13 list rows.
        assert_eq!(d.list().map(|l| l.window), Some(13));
        assert!(shows(&r, MORE_BELOW) && !shows(&r, MORE_ABOVE));
        press(&mut d, Key::Down, 20);
        let r = screen(&mut d);
        assert!(shows(&r, MORE_ABOVE) && shows(&r, "item20"));
    }

    /// Parts changed since the last screen have their rows by the next key.
    #[test]
    fn a_key_goes_by_the_parts_as_they_are() {
        let mut d = Dialog::message(&Message::new(chrome(), o("x")));
        d.parts = vec![Part::View(View::of_text(&text_of("line", 40)))];
        press_to_the_end(&mut d, Key::Down);
        assert_eq!(body(&mut d).last().unwrap(), "line 39");
        assert_eq!(body(&mut d).len(), 17, "the last page is full");
    }

    /// Fixed rows alone may be more than fit: cut at the buttons.
    #[test]
    fn a_dialog_of_too_many_rows_is_cut_at_its_buttons() {
        // autorewritten
        let labels = (0..30).map(|i| o(&format!("{i}:"))).collect();
        let fields = Dialog::passphrase(&Passphrase::new(chrome(), o("x"), labels));
        let parts = vec![Part::Text(o("x")), Part::Gap(40), list_of(3)];
        let gap = Dialog::new(chrome(), parts, ok_back());
        for mut d in [fields, gap] {
            let r = screen(&mut d);
            assert!(
                r[1].starts_with("  ┌") && r[22].starts_with("  └"),
                "{r:#?}"
            );
            assert_eq!(r[20], format!("  │{}│  ", " ".repeat(74)));
            assert!(r[21].contains("<  OK  >    < Back >"), "{r:#?}");
            press(&mut d, Key::Tab, 1);
        }
    }

    // Lists of disks, and the text around them.

    /// One old disk's list on a machine of many: three disks used already
    /// and the stick under it, four disks on offer, each a few rows.  The
    /// one chosen shows whole, to four rows (then its first four).
    #[test]
    fn the_disk_chosen_to_be_erased_shows_whole() {
        // autorewritten
        let text = "From the backup of nas:\n  Old disk 4: X, 500 GB, /srv\n  serial S9\n\n\
                    Put it on this disk of this computer.  The disk you pick is ERASED.";
        let after = "Already used: a\nAlready used: b\nAlready used: c\nNot offered: this stick";
        for tall in 1..=6 {
            let item = |i| o(&numbered(&format!("disk{i} row"), tall).join("\n  "));
            let mut r = Radio::new(chrome(), o(text), (0..4).map(item).collect(), Some(0));
            r.after = o(after);
            let mut d = Dialog::radio(&r);
            for (disk, k) in [
                (0, Key::Down),
                (1, Key::Down),
                (2, Key::Down),
                (3, Key::Up),
                (2, Key::Up),
                (1, Key::Up),
                (0, Key::Up),
            ] {
                let rs = screen(&mut d);
                let said = format!("disk {disk} of {tall} rows: {rs:#?}");
                assert!(shows(&rs, &format!("(*) disk{disk} row 0")), "{said}");
                for row in 0..tall.min(4) {
                    assert!(shows(&rs, &format!("disk{disk} row {row}")), "{said}");
                }
                assert!(shows(&rs, "The disk you pick is ERASED."), "{said}");
                let under = under_the_list(&mut d);
                assert_eq!(under[0], "Already used: a", "{said}");
                assert!(under.len() >= 2, "it keeps two rows: {said}");
                d.key(k);
            }
        }
    }

    /// Review's text above the list, six rows of it.
    const REVIEW_TEXT: &str = "Restore nas (Debian 13) from the backup of 22 Nov 2026 02:00 UTC+01:00, 61.2 GB.  Backed up from this computer.\n\nThese disks will be ERASED, then filled from the backup.  Type the last six characters of each serial.  Check it against the label on the disk if you can: that's how you know it is the right disk.";

    /// Review of N disks, AFTER under them.  Each takes two lines, its
    /// serial (`own_serial`) the second, as a long name and serial do.
    fn review(n: usize, after: &str) -> Review {
        // autorewritten
        let row = |i: usize| ui::SerialRow {
            text: o(&format!(
                "ERASED  1.00 TB  Samsung SSD 990 PRO 1TB\n{:40}{}",
                "",
                own_serial(i)
            )),
            expect: own_serial(i)[9..].to_string(),
            width: 6,
            ask: Clean::default(),
            wrong: o("That isn't the end of its serial."),
            confirmed: Clean::default(),
        };
        Review {
            chrome: Chrome::ours("Review", "Ready to restore"),
            text: o(REVIEW_TEXT),
            rows: (0..n).map(row).collect(),
            after: o(after),
            blocked: None,
            notice: None,
            plain: Clean::default(),
            buttons: vec![
                Button::new("Restore", None, Act::Ok),
                Button::other("Commands", Some('c'), 1),
                Button::back(),
            ],
        }
    }

    fn own_serial(i: usize) -> String {
        format!("S6Z1NJ0W1{i:06}")
    }

    /// Disk `i`'s field has the cursor, both the disk's lines show, and
    /// so does all the text above the list.
    #[track_caller]
    fn typing_for_disk(d: &mut Dialog, i: usize, said: &str) {
        // autorewritten
        let c = d.canvas();
        let rs = rows(&c);
        let field = usize::from(c.cursor.expect("the field typed into shows").0);
        assert!(rs[field].contains("Samsung"), "disk {i}, {said}: {rs:#?}");
        assert!(
            rs[field + 1].contains(&own_serial(i)),
            "disk {i}, {said}: {rs:#?}"
        );
        assert!(shows(&rs, "it is the right disk."), "{said}: {rs:#?}");
    }

    /// Three disks go back into their own machine, the lines under them
    /// more than fit: the disk whose serial is typed is on the screen with
    /// both its lines, the middle one too.
    #[test]
    fn the_disk_typed_for_shows_whole_on_review() {
        // autorewritten
        for n in 1..=6 {
            let after = "a line under the list\n".repeat(9);
            let mut d = Dialog::review(&review(n, &after), &[]);
            for i in 0..n {
                typing_for_disk(&mut d, i, &format!("{n} disks"));
                press(&mut d, Key::Enter, 1);
            }
            assert_eq!(d.focus, Focus::Button(0));
        }
    }

    /// OK on a serial that doesn't match goes back to its field.
    #[test]
    fn the_focus_goes_to_the_disk_that_doesnt_match() {
        // autorewritten
        let mut d = Dialog::review(&review(3, ""), &["a".into()]);
        let fields = d.focus;
        press(&mut d, Key::Tab, 3);
        assert_eq!(d.focus, Focus::Button(0));
        d.focus_serial(1);
        assert_eq!((d.focus, d.serials().map(|s| s.cur)), (fields, Some(1)));
        typing_for_disk(&mut d, 1, "the second");
        press(&mut d, Key::Char('b'), 1);
        // A disk that isn't there: the field that had the focus.
        d.focus = Focus::Button(0);
        d.focus_serial(3);
        assert_eq!((d.focus, d.serials().map(|s| s.cur)), (fields, Some(1)));
        let values = d.serials_mut().map(|s| std::mem::take(&mut s.values));
        assert_eq!(values.unwrap(), ["a", "b", ""]);

        let mut d = Dialog::message(&Message::new(chrome(), o("x")));
        d.focus_serial(0);
        assert_eq!(d.focus, Focus::Button(0), "no disks, no change");
        assert!(d.serials().is_none() && d.serials_mut().is_none());
    }

    /// Whatever the disks and however long the text under them, all of it
    /// can be read: it is all there, or Tab reaches it and it scrolls.
    #[test]
    fn everything_under_the_disks_can_be_read_on_review() {
        // autorewritten
        for n in [1, 2, 3, 4, 9, 30] {
            for long in (1..=12).chain([20, 40]) {
                let said = format!("{n} disks, {long} lines");
                let want = numbered("under the list", long);
                let mut d = Dialog::review(&review(n, &want.join("\n")), &[]);
                for i in 0..n {
                    typing_for_disk(&mut d, i, &said);
                    press(&mut d, Key::Tab, 1);
                }
                let first = under_the_list(&mut d);
                if first == want {
                    // It fits: Tab goes from the last field to the button.
                    assert_eq!(d.focus, Focus::Button(0), "{said}");
                    continue;
                }
                assert_eq!(first.last().unwrap(), MORE_BELOW, "{said}: {first:#?}");
                assert!(d.on_text() && !d.typing(), "{said}");
                assert!(d.canvas().cursor.is_some(), "{said}");
                // Down to its end, then up to its start.
                for (k, end) in [
                    (Key::Down, MORE_BELOW),
                    (Key::Up, MORE_ABOVE),
                    (Key::Space, MORE_BELOW),
                    (Key::Backspace, MORE_ABOVE),
                ] {
                    let mut seen = under_the_list(&mut d);
                    let mut presses = 0;
                    while d.key(k) == Did::Changed {
                        seen.extend(under_the_list(&mut d));
                        presses += 1;
                        assert!(presses <= long, "{k:?} never ends, {said}");
                    }
                    let last = under_the_list(&mut d);
                    assert!(!shows(&last, end), "{k:?}, {said}: {last:#?}");
                    for l in &want {
                        assert!(seen.contains(l), "{l:?}, {k:?}, {said}: {seen:#?}");
                    }
                }
                // Only Enter on Restore starts: here it goes on to it.
                press(&mut d, Key::Enter, 1);
                assert_eq!(d.focus, Focus::Button(0));
                assert_eq!(d.key(Key::Enter), Did::Press(0));
            }
        }
    }

    /// The text under a list with the focus: one of its markers has the
    /// focus's colours, the way on while there is one, and the key line
    /// says its keys.  Elsewhere the dialog's own key line stands.
    #[test]
    fn text_that_scrolls_shows_its_focus_and_its_keys() {
        // autorewritten
        let mut r = review(3, &"a line under the list\n".repeat(20));
        r.chrome.keys = Some(o("Type the serials"));
        let mut d = Dialog::review(&r, &[]);
        // Where the last such marker is, and its colours.
        let marker = |c: &Canvas, what: &str| {
            let row = rows(c).iter().rposition(|l| l.contains(what)).unwrap() as u16;
            (row, c.get(row, TEXT_COL).unwrap().attr)
        };
        let c = d.canvas();
        assert_eq!(marker(&c, MORE_BELOW).1, DIALOG, "the focus is in a field");
        assert_eq!(rows(&c)[23].trim_end(), " Type the serials");

        press(&mut d, Key::Tab, 3);
        press(&mut d, Key::Down, 1);
        let c = d.canvas();
        let (row, attr) = marker(&c, MORE_BELOW);
        assert_eq!((attr, c.cursor), (DIALOG.focus(), Some((row, TEXT_COL))));
        let keys = " Arrows: line | Space: page | Tab: next | c: commands | Esc: back";
        assert_eq!(rows(&c)[23].trim_end(), keys);
        assert_eq!(
            d.key(Key::Right),
            Did::Nothing,
            "nothing is off to the side"
        );
        press_to_the_end(&mut d, Key::Down);
        let c = d.canvas();
        // At the end, the way back.
        let (row, attr) = marker(&c, MORE_ABOVE);
        assert_eq!((attr, c.cursor), (DIALOG.focus(), Some((row, TEXT_COL))));

        // The buttons' letters work, and Tab goes on to them.
        assert_eq!(d.key(Key::Char('c')), Did::Press(1));
        press(&mut d, Key::Tab, 1);
        assert_eq!(d.focus, Focus::Button(0));
        assert_eq!(screen(&mut d)[23].trim_end(), " Type the serials");
    }

    /// The Disks overview and one old disk's list the same: what is under
    /// them scrolls, and Enter there never picks a disk nor presses OK.
    #[test]
    fn the_text_under_a_menu_and_a_radio_list_scrolls() {
        // autorewritten
        let mut m = Menu::new(chrome(), o("x"), items(3));
        m.after = text_of("line", 20);
        let mut r = Radio::new(chrome(), o("x"), vec![o("a"), o("b")], Some(0));
        r.after = m.after.clone();
        for mut d in [Dialog::menu(&m), Dialog::radio(&r)] {
            assert!(d.on_list(), "the list has the focus first");
            assert!(!keys(&d).contains("Space: page"), "{}", keys(&d));
            press(&mut d, Key::Tab, 1);
            assert_eq!(under_the_list(&mut d).last().unwrap(), MORE_BELOW);
            press_to_the_end(&mut d, Key::Down);
            assert_eq!(under_the_list(&mut d).last().unwrap(), "line 19");
            let chosen = d.list().and_then(|l| l.cur);
            assert_eq!(chosen, Some(0), "the arrows moved the text, not the list");
            press(&mut d, Key::Enter, 1);
            assert_eq!(d.focus, Focus::Button(0));
        }
        // A gauge's text changes as it runs: it never scrolls.
        let mut p = Progress::new(chrome(), o("stages"));
        p.after = text_of("line", 30);
        assert!(!Dialog::progress(&p).parts.iter().any(Part::takes_focus));
    }

    /// A message or a question too long for the box: the focus starts on
    /// the button it always does (a help's Try again, not its fix; a
    /// question's No) and Enter presses it, however far the arrows have
    /// scrolled the text.  Tab reaches the text too, and Enter there goes
    /// back to that button.  One that fits is as it was.
    #[test]
    fn a_long_message_scrolls_and_the_focus_stays_on_its_button() {
        // autorewritten
        for long in (1..=20).chain([40, 90]) {
            let want = numbered("line", long);
            let mut m = Message::new(chrome(), o(&want.join("\n")));
            m.buttons = vec![
                other("It may be erased"),
                other("Try again"),
                Button::shell(),
                Button::back(),
            ];
            m.focus = 1;
            let mut q = Question::new(chrome(), m.text.clone());
            q.no_first = true;
            q.buttons = vec![Button::back()];
            for (mut d, name) in [
                (Dialog::message(&m), "Try again"),
                (Dialog::question(&q), "No"),
            ] {
                // Where the cursor is, on the button that Enter presses.
                let on_its_button = |d: &mut Dialog| {
                    assert_eq!(d.focus, Focus::Button(1), "{name}, {long} lines");
                    assert_eq!(d.key(Key::Enter), Did::Press(1));
                    d.canvas().cursor
                };
                let cursor = on_its_button(&mut d);
                if long <= usize::from(MAX_BODY) {
                    assert_eq!(body(&mut d), want, "whole");
                    assert_eq!(d.key(Key::Down), Did::Nothing);
                    assert_eq!(d.key(Key::Up), Did::Nothing);
                    assert!(keys(&d).contains("Left/Right: button"), "{}", keys(&d));
                    let n = d.buttons.len();
                    for b in (2..n).chain([0, 1]) {
                        press(&mut d, Key::Tab, 1);
                        assert_eq!(d.focus, Focus::Button(b), "round the buttons");
                    }
                    continue;
                }
                let says = format!("Arrows: text and buttons | Enter: {name} | ");
                assert!(keys(&d).starts_with(&says), "{}", keys(&d));
                let mut read = body(&mut d);
                assert_eq!(read.pop().unwrap(), MORE_BELOW, "{long} lines");
                while d.key(Key::Down) == Did::Changed {
                    assert_eq!(on_its_button(&mut d), cursor);
                    read.extend(body(&mut d));
                }
                assert_eq!(body(&mut d).last(), want.last(), "its last words");
                for l in &want {
                    assert!(read.contains(l), "{l:?} of {long} never showed");
                }
                press_to_the_end(&mut d, Key::Up);
                assert_eq!(body(&mut d)[0], want[0]);
                // By Tab, past the last button; Enter goes back.
                let left = d.buttons.len() - 1;
                press(&mut d, Key::Tab, left);
                assert_eq!(d.focus, Focus::Part(0));
                press(&mut d, Key::Space, 1);
                assert_eq!(body(&mut d)[0], MORE_ABOVE, "a page");
                let says = "Arrows: line | Space: page | Tab: next | ";
                assert!(keys(&d).starts_with(says), "{}", keys(&d));
                // Never pressed from the text.
                press(&mut d, Key::Enter, 1);
                on_its_button(&mut d);
            }
        }
    }

    /// Long text above a field scrolls too; the focus still starts in the
    /// field, and what is typed goes there.
    #[test]
    fn long_text_above_a_field_leaves_the_focus_in_the_field() {
        // autorewritten
        let long = text_of("line", 30);
        let i = Input::new(chrome(), long.clone());
        let p = Password::new(chrome(), long);
        for mut d in [Dialog::input(&i), Dialog::password(&p)] {
            assert!(d.typing());
            for k in [Key::Char('s'), Key::Space, Key::Char('x')] {
                press(&mut d, k, 1);
            }
            assert_eq!(d.key(Key::Up), Did::Nothing);
            assert_eq!(d.key(Key::Down), Did::Nothing);
            assert!(shows(&screen(&mut d), MORE_BELOW));
            // Past the two buttons, round to the text.
            press(&mut d, Key::Tab, 2);
            assert_eq!(d.key(Key::Down), Did::Nothing, "the field is in the way");
            press(&mut d, Key::Tab, 1);
            assert!(d.on_text());
            press_to_the_end(&mut d, Key::Down);
            assert!(shows(&screen(&mut d), "line 29"), "its end");
            press(&mut d, Key::Enter, 1);
            assert_eq!(d.focus, Focus::Button(0));
            let typed = d.field().map(Field::count);
            assert_eq!(typed, Some(3), "in the field alone");
        }
    }
}
