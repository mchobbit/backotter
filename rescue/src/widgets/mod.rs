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

/// Text and a gap after it, when there is text.
fn text_part(parts: &mut Vec<Part>, t: &Clean) {
    if !t.is_empty() {
        parts.push(Part::Text(t.clone()));
        parts.push(Part::Gap(1));
    }
}

impl Dialog {
    pub fn new(chrome: Chrome, parts: Vec<Part>, buttons: Vec<Button>) -> Dialog {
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
        self.layout();
        let Some(i) = self.parts.iter().rposition(|p| matches!(p, Part::Text(_))) else {
            return;
        };
        if self.parts.iter().any(|p| matches!(p, Part::Gauge(_))) {
            return;
        }
        if let Part::Text(t) = &self.parts[i] {
            let v = View::of_text(t);
            if v.len() > usize::from(self.heights[i]) {
                self.parts[i] = Part::View(v);
            }
        }
    }

    /// The first list, field or view, else the first button; text that
    /// scrolls only where there is nothing else.
    fn first_focus(&self) -> Focus {
        match self
            .parts
            .iter()
            .position(|p| p.takes_focus() && !p.is_text())
        {
            Some(i) => Focus::Part(i),
            None if self.buttons.is_empty() => self
                .parts
                .iter()
                .position(Part::is_text)
                .map_or(Focus::None, Focus::Part),
            None => Focus::Button(0),
        }
    }

    pub fn menu(m: &ui::Menu) -> Dialog {
        let mut parts = Vec::new();
        text_part(&mut parts, &m.text);
        parts.push(Part::List(List::menu(&m.items, m.start)));
        parts.push(Part::Gap(1));
        text_part(&mut parts, &m.after);
        let mut d = Dialog::new(m.chrome.clone(), parts, m.buttons.clone());
        d.pick = true;
        d.notice = m.notice.clone();
        if let Some(b) = m.focus_button.filter(|&b| b < d.buttons.len()) {
            d.start = b;
            d.focus = Focus::Button(b);
        }
        d
    }

    pub fn radio(r: &ui::Radio) -> Dialog {
        let mut parts = Vec::new();
        text_part(&mut parts, &r.text);
        parts.push(Part::List(List::radio(&r.items, r.chosen)));
        parts.push(Part::Gap(1));
        text_part(&mut parts, &r.after);
        if let Some(l) = &r.try_it {
            parts.push(Part::Field(
                Field::text("", ui::INPUT_MAX).labelled(l.clone(), TRY_W),
            ));
            parts.push(Part::Gap(1));
        }
        Dialog::new(r.chrome.clone(), parts, r.buttons.clone())
    }

    /// The list right under the text (no gap: the text names it), then
    /// `between`, the field and `after`.  The focus starts on the list,
    /// or in the field with `focus_field`.
    pub fn choose(c: &ui::Choose) -> Dialog {
        let mut parts = Vec::new();
        if !c.text.is_empty() {
            parts.push(Part::Text(c.text.clone()));
        }
        parts.push(Part::List(List::radio(&c.items, c.chosen)));
        parts.push(Part::Gap(1));
        text_part(&mut parts, &c.between);
        parts.push(Part::Field(Field::text(&c.value, ui::INPUT_MAX)));
        parts.push(Part::Gap(1));
        text_part(&mut parts, &c.after);
        let mut d = Dialog::new(c.chrome.clone(), parts, c.buttons.clone());
        if c.focus_field {
            if let Some(i) = d.parts.iter().position(|p| matches!(p, Part::Field(_))) {
                d.focus = Focus::Part(i);
            }
        }
        d
    }

    pub fn input(i: &ui::Input) -> Dialog {
        let mut parts = Vec::new();
        text_part(&mut parts, &i.text);
        let mut f = Field::text(&i.value, i.max.min(ui::INPUT_MAX));
        if let Some((l, w)) = &i.label {
            f = f.labelled(l.clone(), *w);
        }
        parts.push(Part::Field(f));
        parts.push(Part::Gap(1));
        text_part(&mut parts, &i.after);
        let mut d = Dialog::new(i.chrome.clone(), parts, i.buttons.clone());
        d.notice = i.notice.clone();
        d
    }

    pub fn password(p: &ui::Password) -> Dialog {
        let mut parts = Vec::new();
        text_part(&mut parts, &p.text);
        parts.push(Part::Field(Field::password()));
        parts.push(Part::Gap(1));
        text_part(&mut parts, &p.after);
        Dialog::new(p.chrome.clone(), parts, p.buttons.clone())
    }

    /// Fields of a passphrase, their labels padded to one width.
    pub fn passphrase(p: &ui::Passphrase) -> Dialog {
        let mut parts = Vec::new();
        text_part(&mut parts, &p.text);
        let w = p.labels.iter().map(Clean::width).max().unwrap_or(0);
        for l in &p.labels {
            let label = l.join(&" ".repeat(w - l.width()), &Clean::default());
            parts.push(Part::Field(Field::password().labelled(label, PASS_W)));
        }
        parts.push(Part::Gap(1));
        text_part(&mut parts, &p.after);
        let mut d = Dialog::new(p.chrome.clone(), parts, p.buttons.clone());
        d.notice = p.notice.clone();
        d
    }

    pub fn words(w: &ui::Words) -> Dialog {
        let mut parts = Vec::new();
        text_part(&mut parts, &w.text);
        parts.push(Part::Words(Words::new()));
        parts.push(Part::Gap(1));
        text_part(&mut parts, &w.after);
        Dialog::new(w.chrome.clone(), parts, w.buttons.clone())
    }

    /// Review: the disks with their fields; the focus in the first.
    pub fn review(r: &ui::Review, typed: &[String]) -> Dialog {
        let mut parts = Vec::new();
        let rows: Vec<(Clean, u16)> = r.rows.iter().map(|x| (x.text.clone(), x.width)).collect();
        // The list right under the text, as drawn: the fullest case needs
        // every row.
        if rows.is_empty() {
            text_part(&mut parts, &r.text);
        } else if !r.text.is_empty() {
            parts.push(Part::Text(r.text.clone()));
        }
        if !rows.is_empty() {
            parts.push(Part::Serials(Serials::new(&rows, typed)));
        }
        if !r.after.is_empty() {
            parts.push(Part::Text(r.after.clone()));
            parts.push(Part::Gap(1));
        }
        let mut d = Dialog::new(r.chrome.clone(), parts, r.buttons.clone());
        d.notice = r.notice.clone();
        d
    }

    pub fn cycle(c: &ui::Cycle) -> Dialog {
        let mut parts = Vec::new();
        text_part(&mut parts, &c.text);
        parts.push(Part::Cycle(Cycle::new(
            &c.rows,
            [c.as_was.clone(), c.changed.clone(), c.cant.clone()],
        )));
        text_part(&mut parts, &c.after);
        Dialog::new(c.chrome.clone(), parts, c.buttons.clone())
    }

    pub fn question(q: &ui::Question) -> Dialog {
        let mut buttons = vec![
            Button {
                label: q.yes.clone(),
                key: None,
                act: Act::Ok,
            },
            Button {
                label: q.no.clone(),
                key: None,
                act: Act::Other(NO),
            },
        ];
        buttons.extend(q.buttons.iter().cloned());
        let mut d = Dialog::new(q.chrome.clone(), vec![Part::Text(q.text.clone())], buttons);
        d.start = usize::from(q.no_first);
        d.focus = Focus::Button(d.start);
        if q.esc_no {
            d.esc = Some(1);
        }
        d
    }

    pub fn message(m: &ui::Message) -> Dialog {
        let mut d = Dialog::new(
            m.chrome.clone(),
            vec![Part::Text(m.text.clone())],
            m.buttons.clone(),
        );
        d.esc_back = m.esc_back;
        if m.focus < d.buttons.len() {
            d.start = m.focus;
            d.focus = Focus::Button(m.focus);
        }
        d
    }

    pub fn view(v: &ui::TextView) -> Dialog {
        Dialog::new(
            v.chrome.clone(),
            vec![Part::View(View::new(v.lines.clone()))],
            v.buttons.clone(),
        )
    }

    pub fn progress(p: &ui::Progress) -> Dialog {
        let mut parts = vec![
            Part::Text(p.text.clone()),
            Part::Gap(1),
            Part::Gauge(Gauge::new()),
        ];
        if !p.after.is_empty() {
            parts.push(Part::Gap(1));
            parts.push(Part::Text(p.after.clone()));
            parts.push(Part::Gap(1));
        }
        let mut d = Dialog::new(p.chrome.clone(), parts, p.buttons.clone());
        d.hidden = p.hidden.clone();
        // No focus while the gauge runs: Enter does nothing until Tab
        // reaches a button, and no cursor is parked away from the bar.
        d.focus = Focus::None;
        d
    }

    pub fn list(&self) -> Option<&List> {
        self.parts.iter().find_map(|p| match p {
            Part::List(l) => Some(l),
            _ => None,
        })
    }

    /// Whether the focus is on a list.
    pub fn on_list(&self) -> bool {
        matches!(self.focus, Focus::Part(i) if matches!(self.parts.get(i), Some(Part::List(_))))
    }

    pub fn field(&self) -> Option<&Field> {
        self.parts.iter().find_map(|p| match p {
            Part::Field(f) => Some(f),
            _ => None,
        })
    }

    pub fn field_mut(&mut self) -> Option<&mut Field> {
        self.parts.iter_mut().find_map(|p| match p {
            Part::Field(f) => Some(f),
            _ => None,
        })
    }

    pub fn words_part(&self) -> Option<&Words> {
        self.parts.iter().find_map(|p| match p {
            Part::Words(w) => Some(w),
            _ => None,
        })
    }

    pub fn cycle_part(&self) -> Option<&Cycle> {
        self.parts.iter().find_map(|p| match p {
            Part::Cycle(x) => Some(x),
            _ => None,
        })
    }

    pub fn serials(&self) -> Option<&Serials> {
        self.parts.iter().find_map(|p| match p {
            Part::Serials(x) => Some(x),
            _ => None,
        })
    }

    pub fn serials_mut(&mut self) -> Option<&mut Serials> {
        self.parts.iter_mut().find_map(|p| match p {
            Part::Serials(x) => Some(x),
            _ => None,
        })
    }

    /// Put the focus on part `i`'s field `row` (Review's mismatch).
    pub fn focus_serial(&mut self, row: usize) {
        if let Some(i) = self
            .parts
            .iter()
            .position(|p| matches!(p, Part::Serials(_)))
        {
            if let Part::Serials(s) = &mut self.parts[i] {
                s.focus(row);
            }
            self.focus = Focus::Part(i);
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
        let mut first = true;
        for p in &mut self.parts {
            match p {
                // The text above the gauge; what is under it stays.
                Part::Text(t) if first => {
                    first = false;
                    if let Some(n) = &text {
                        *t = n.clone();
                    }
                }
                Part::Gauge(g) => g.set(pct, line.clone()),
                _ => {}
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

    /// A view's box has no blank row above its text.
    fn is_view(&self) -> bool {
        matches!(self.parts.first(), Some(Part::View(v)) if !v.text)
    }

    /// Give each part its rows.  Gaps, fields, gauges and the lists'
    /// frames are fixed.  Each list and the view keep their least rows (3,
    /// or fewer when shorter); text takes what is left, in order, and text
    /// past that is cut.  Then the lists and the view share the rest.  So
    /// the parts never take more than MAX_BODY rows, and a list's focused
    /// row is never under the buttons.
    /// A list whose items take several rows keeps enough to show any one
    /// of them whole, as long as the text above it stays whole and the
    /// text under it has two.  Text that scrolls takes its rows as text
    /// does, and always has one.
    fn layout(&mut self) {
        let lines =
            |t: &Clean| u16::try_from(text::wrap(t, usize::from(TEXT_W)).len()).unwrap_or(u16::MAX);
        let len = |n: usize| u16::try_from(n).unwrap_or(u16::MAX);
        let least = |n: u16| n.clamp(1, 3);
        let mut fixed = 0u16;
        let mut text_want = 0u16;
        let mut flex_least = 0u16;
        let mut flexible = 0u16;
        // A list's rows to show any one item whole, and the text above it.
        let mut need = (0u16, 0u16);
        let mut scrolls = 0u16;
        for p in &self.parts {
            match p {
                Part::Text(t) => text_want = text_want.saturating_add(lines(t)),
                Part::View(v) if v.text => {
                    text_want = text_want.saturating_add(len(v.len()));
                    scrolls = 1;
                }
                Part::Gap(n) => fixed = fixed.saturating_add(*n),
                Part::Field(_) => fixed = fixed.saturating_add(1),
                Part::Gauge(_) => fixed = fixed.saturating_add(2),
                Part::Words(_) => fixed = fixed.saturating_add(words::HEIGHT),
                Part::List(l) => {
                    fixed = fixed.saturating_add(2);
                    flexible += 1;
                    flex_least += least(len(l.lines_len()));
                    need = (len(l.need()), text_want);
                }
                Part::Serials(x) => {
                    fixed = fixed.saturating_add(2);
                    flexible += 1;
                    flex_least += least(len(x.lines_len()));
                    need = (len(x.need()), text_want);
                }
                Part::Cycle(x) => {
                    fixed = fixed.saturating_add(3 + cycle::NOTE_ROWS);
                    flexible += 1;
                    flex_least += least(len(x.len()));
                }
                Part::View(v) => {
                    flexible += 1;
                    flex_least += least(len(v.len()));
                }
            }
        }
        let (rows, above) = need;
        let beside = fixed
            .saturating_add(above)
            .saturating_add(text_want.saturating_sub(above).min(2));
        let whole = rows.min(MAX_BODY.saturating_sub(beside));
        let mut text_room = MAX_BODY.saturating_sub(fixed.saturating_add(flex_least.max(whole)));
        let text_used = text_want.min(text_room);
        let mut left = MAX_BODY.saturating_sub(fixed.saturating_add(text_used));
        let share = left.checked_div(flexible).unwrap_or(0);
        // The least rows of the lists and view still to come: what one
        // may take never eats into theirs.
        let mut least_after = flex_least;
        let mut give = |n: u16, left: &mut u16| {
            let min = least(n);
            least_after -= min;
            let room = left.saturating_sub(least_after);
            let rows = n.min(share.max(1)).min(room).max(min);
            *left = left.saturating_sub(rows);
            rows
        };
        let mut heights = Vec::new();
        for p in &mut self.parts {
            let h = match p {
                Part::Text(t) => {
                    let h = lines(t).min(text_room.saturating_sub(scrolls));
                    text_room -= h;
                    h
                }
                Part::View(v) if v.text => {
                    let h = len(v.len()).min(text_room);
                    text_room -= h;
                    v.window = h;
                    h
                }
                Part::Gap(n) => *n,
                Part::Field(_) => 1,
                Part::Gauge(_) => 2,
                Part::Words(_) => words::HEIGHT,
                Part::List(l) => {
                    let rows = give(len(l.lines_len()), &mut left);
                    l.window = rows;
                    rows + 2
                }
                Part::Serials(x) => {
                    let rows = give(len(x.lines_len()), &mut left);
                    x.window = rows;
                    rows + 2
                }
                Part::Cycle(x) => {
                    let rows = give(len(x.len()), &mut left);
                    x.window = rows;
                    rows + 3 + cycle::NOTE_ROWS
                }
                Part::View(v) => {
                    let rows = give(len(v.len()), &mut left);
                    v.window = rows;
                    rows
                }
            };
            heights.push(h);
        }
        self.heights = heights;
    }

    /// The box's rows: borders, the blank row above the parts (none for a
    /// view), the parts, the blank or notice row, the buttons.
    fn box_h(&self) -> u16 {
        let body: u16 = self.heights.iter().sum::<u16>().min(MAX_BODY);
        let top_gap = u16::from(!self.is_view());
        let buttons = if self.buttons.is_empty() { 0 } else { 2 };
        2 + top_gap + body + buttons + u16::from(buttons == 0)
    }

    /// The whole 80x24 screen.
    pub fn canvas(&mut self) -> Canvas {
        self.layout();
        let mut c = Canvas::standard();
        let o = Clean::ours;
        c.text(0, 0, &o(" BackOtter rescue"), BACKGROUND);
        let mut room = 56;
        if !self.chrome.banner.is_empty() {
            let b = self
                .chrome
                .banner
                .truncate(usize::from(COLS) - BANNER_COL as usize - 12);
            c.text(0, BANNER_COL, &b, BACKGROUND);
            room = usize::from(COLS) - BANNER_COL as usize - b.width() - 2;
        }
        let name = self.chrome.screen.truncate(room);
        c.text(0, COLS - name.width() as u16, &name, BACKGROUND);
        let h = self.box_h().min(AREA_H);
        let top = AREA_TOP + (AREA_H - h) / 2;
        c.frame(top, BOX_LEFT, h, BOX_W, DIALOG);
        c.shadow(top, BOX_LEFT, h, BOX_W);
        if !self.chrome.title.is_empty() {
            let t = Clean::ours(" ")
                .join("", &self.chrome.title.truncate(usize::from(BOX_W) - 6))
                .join(" ", &Clean::default());
            c.text(top, BOX_LEFT + (BOX_W - t.width() as u16) / 2, &t, DIALOG);
        }
        // The parts.
        let last = top + h - 1;
        let bottom = if self.buttons.is_empty() {
            last
        } else {
            last - 2
        };
        let mut row = top + 1 + u16::from(!self.is_view());
        for (i, p) in self.parts.iter().enumerate() {
            let ph = self.heights[i];
            if row >= bottom {
                break;
            }
            let focused = self.focus == Focus::Part(i);
            match p {
                Part::Text(t) => {
                    let w = text::wrap(t, usize::from(TEXT_W));
                    let shown = usize::from(ph).min(w.len());
                    for (k, l) in w.iter().take(shown).enumerate() {
                        let r = row + k as u16;
                        if r >= bottom {
                            break;
                        }
                        // Text cut by the layout ends in CUT.
                        if k + 1 == shown && shown < w.len() {
                            let cut = l
                                .truncate(usize::from(TEXT_W) - 2)
                                .join(" ", &Clean::ours(&CUT.to_string()));
                            c.text(r, TEXT_COL, &cut, DIALOG);
                        } else {
                            c.text(r, TEXT_COL, l, DIALOG);
                        }
                    }
                }
                Part::Gap(_) => {}
                Part::List(l) => l.draw(&mut c, row, focused),
                Part::Field(f) => f.draw(&mut c, row, focused),
                Part::View(v) => v.draw(&mut c, row, focused),
                Part::Gauge(g) => g.draw(&mut c, row),
                Part::Words(w) => w.draw(&mut c, row, focused),
                Part::Serials(x) => x.draw(&mut c, row, focused),
                Part::Cycle(x) => x.draw(&mut c, row, focused),
            }
            row += ph;
        }
        // The notice, on the row above the buttons.
        if let Some(n) = self.notice.clone().or_else(|| self.hint()) {
            if !self.buttons.is_empty() && last >= 3 {
                c.text_in(last - 2, TEXT_COL, TEXT_W, &n, NOTE);
            }
        }
        if !self.buttons.is_empty() {
            self.draw_buttons(&mut c, last - 1);
        }
        let keys = self
            .chrome
            .keys
            .clone()
            .filter(|_| !self.on_text())
            .unwrap_or_else(|| self.key_line());
        c.text(
            ROWS - 1,
            0,
            &o(" ").join("", &keys).truncate(usize::from(COLS) - 1),
            BACKGROUND,
        );
        c
    }

    /// A notice that comes from a part's state: a password with a
    /// character that isn't ASCII.
    fn hint(&self) -> Option<Clean> {
        self.parts.iter().find_map(|p| match p {
            Part::Field(f) if f.non_ascii() => Some(Clean::ours(
                "A key typed isn't plain ASCII: the keyboard must match the password's.",
            )),
            _ => None,
        })
    }

    fn draw_buttons(&self, c: &mut Canvas, row: u16) {
        let alone = self.buttons.len() == 1;
        let texts: Vec<Clean> = self
            .buttons
            .iter()
            .map(|b| button_text(&b.label.truncate(40), alone))
            .collect();
        let widths: u16 = texts.iter().map(|t| t.width() as u16).sum::<u16>();
        let between = texts.len() as u16 - 1;
        // Many buttons: the gaps narrow until the row fits inside the box.
        let gap = (1..=BUTTON_GAP)
            .rev()
            .find(|g| widths + g * between <= BOX_W - 4)
            .unwrap_or(1);
        let total = widths + gap * between;
        let mut col = BOX_LEFT + BOX_W.saturating_sub(total) / 2;
        for (i, t) in texts.iter().enumerate() {
            let a = if self.focus == Focus::Button(i) {
                DIALOG.focus()
            } else {
                DIALOG
            };
            c.text(row, col, t, a);
            if self.focus == Focus::Button(i) {
                c.cursor = Some((row, col + 1));
            }
            col += t.width() as u16 + gap;
        }
    }

    /// The key line made from the dialog: what the arrows do, Tab, Enter,
    /// the buttons' letters, Esc, and the first screen's keys.
    pub fn key_line(&self) -> Clean {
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
    use crate::term::out::Lines;
    use crate::ui::{Menu, Message, Progress, Question, Radio, TextView};

    fn o(s: &str) -> Clean {
        Clean::ours(s)
    }

    fn items(n: usize) -> Vec<(Clean, Clean)> {
        (0..n)
            .map(|i| (o(&format!("item{i}")), o(&format!("the {i}th"))))
            .collect()
    }

    fn rows(c: &Canvas) -> Vec<String> {
        c.dump(Lines::Utf8, true)
            .lines()
            .take(24)
            .map(|s| s.to_string())
            .collect()
    }

    #[test]
    fn buttons_are_padded_as_the_mocks_draw_them() {
        assert_eq!(button_text(&o("OK"), false).as_str(), "<  OK  >");
        assert_eq!(button_text(&o("Back"), false).as_str(), "< Back >");
        assert_eq!(button_text(&o("Close"), true).as_str(), "<  Close  >");
        assert_eq!(
            button_text(&o("Type a location"), false).as_str(),
            "< Type a location >"
        );
    }

    #[test]
    fn the_box_sits_where_the_mocks_put_it() {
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
        let rows = rows(&c);
        assert!(
            rows[3].starts_with("  ┌") && rows[3].ends_with("┐  "),
            "{:?}",
            rows[3]
        );
        assert!(rows[20].starts_with("  └"), "{:?}", rows[20]);
        assert!(rows[0].starts_with(" BackOtter rescue") && rows[0].ends_with("Machine"));
        assert!(
            rows[8].starts_with("  │  ┌"),
            "the list's own frame at column 6: {:?}",
            rows[8]
        );
        assert!(rows[9].starts_with("  │  │ ( ) a"), "{:?}", rows[9]);
        assert!(
            rows[19].contains("<  OK  >    < Back >    < Shell >"),
            "{:?}",
            rows[19]
        );
        assert!(
            rows[23].starts_with(" Arrows: choose | Tab: next | Enter: OK | s: shell | Esc: back"),
            "{:?}",
            rows[23]
        );
    }

    #[test]
    fn many_buttons_narrow_their_gaps_to_fit_the_box() {
        let mut m = Message::new(Chrome::ours("a", "Problem"), o("x"));
        m.buttons = [
            "Network",
            "Try again",
            "Shell",
            "Report",
            "Raw output",
            "Back",
        ]
        .iter()
        .map(|l| Button::other(l, None, 1))
        .collect();
        let r = rows(&Dialog::message(&m).canvas());
        let row = r.iter().find(|l| l.contains("< Network >")).unwrap();
        assert!(
            row.starts_with("  │") && row.trim_end().ends_with('│'),
            "inside the box: {row:?}"
        );
        assert!(
            row.contains("< Network > < Try again > < Shell > < Report > < Raw output > < Back >")
                || row.contains("< Network >  < Try again >"),
            "{row:?}"
        );
    }

    #[test]
    fn tab_cycles_the_body_and_each_button() {
        let mut d = Dialog::menu(&Menu::new(Chrome::ours("a", "b"), o("x"), items(3)));
        assert_eq!(d.focus, Focus::Part(2));
        for want in [Focus::Button(0), Focus::Button(1), Focus::Part(2)] {
            assert_eq!(d.key(Key::Tab), Did::Changed);
            assert_eq!(d.focus, want);
        }
        d.key(Key::Tab);
        assert_eq!(d.key(Key::Right), Did::Changed);
        assert_eq!(d.focus, Focus::Button(1));
        assert_eq!(d.key(Key::Right), Did::Changed);
        assert_eq!(d.focus, Focus::Button(0), "Right wraps");
        assert_eq!(d.key(Key::Left), Did::Changed);
        assert_eq!(d.focus, Focus::Button(1));
        assert_eq!(d.key(Key::Enter), Did::Press(1));
    }

    #[test]
    fn enter_on_the_body_presses_ok_and_esc_presses_back() {
        let mut m = Menu::new(Chrome::ours("a", "b"), o("x"), items(3));
        m.buttons = vec![Button::shell(), Button::ok(), Button::back()];
        let mut d = Dialog::menu(&m);
        assert_eq!(
            d.key(Key::Enter),
            Did::Pick,
            "a menu's row is picked, as its OK would"
        );
        assert_eq!(d.key(Key::Esc), Did::Press(2));
        assert_eq!(d.key(Key::Char('S')), Did::Press(0), "either case");
        assert_eq!(d.key(Key::Char('L')), Did::Letter('l'));
        assert_eq!(
            d.key(Key::Char('3')),
            Did::Nothing,
            "letters only, never a jump to a row"
        );
        // No Back button: Esc does nothing.
        let mut d = Dialog::message(&Message::new(Chrome::ours("a", "b"), o("hello")));
        assert_eq!(d.key(Key::Esc), Did::Nothing);
        assert_eq!(d.key(Key::Enter), Did::Press(0));
    }

    #[test]
    fn letters_are_typed_in_a_field_and_commands_elsewhere() {
        let mut i = ui::Input::new(Chrome::ours("a", "b"), o("Where?"));
        i.buttons.push(Button::shell());
        let mut d = Dialog::input(&i);
        assert!(d.typing());
        assert_eq!(d.key(Key::Char('s')), Did::Changed);
        assert_eq!(d.field().map(|f| f.value_text()), Some("s".to_string()));
        d.key(Key::Tab);
        assert_eq!(d.key(Key::Char('s')), Did::Press(2));
    }

    #[test]
    fn a_question_starts_where_it_says() {
        let mut q = Question::new(Chrome::ours("a", "b"), o("Sure?"));
        let d = Dialog::question(&q);
        assert_eq!(d.focus, Focus::Button(0));
        q.no_first = true;
        let mut d = Dialog::question(&q);
        assert_eq!(d.focus, Focus::Button(1));
        assert_eq!(d.key(Key::Enter), Did::Press(1));
        assert_eq!(d.buttons[1].act, Act::Other(NO));
        assert_eq!(
            d.key(Key::Esc),
            Did::Nothing,
            "Esc does nothing unless asked"
        );
        q.no = o("Keep going");
        q.esc_no = true;
        let mut d = Dialog::question(&q);
        d.key(Key::Left);
        assert_eq!(
            d.key(Key::Esc),
            Did::Press(1),
            "Esc is No wherever the focus is"
        );
        assert!(
            d.key_line().as_str().ends_with("Esc: keep going"),
            "{}",
            d.key_line().as_str()
        );
        q.buttons = vec![Button::back()];
        let mut d = Dialog::question(&q);
        assert_eq!(d.key(Key::Esc), Did::Press(2), "a Back button comes first");
    }

    #[test]
    fn the_key_line_names_what_enter_presses() {
        let enter = |d: &Dialog| {
            let k = d.key_line();
            k.as_str()
                .split(" | ")
                .find(|s| s.starts_with("Enter: "))
                .map(str::to_string)
        };
        let mut q = Question::new(Chrome::ours("a", "b"), o("Sure?"));
        assert_eq!(enter(&Dialog::question(&q)).as_deref(), Some("Enter: Yes"));
        q.no_first = true;
        let mut d = Dialog::question(&q);
        assert_eq!(
            enter(&d).as_deref(),
            Some("Enter: No"),
            "the focus is on No"
        );
        d.key(Key::Left);
        assert_eq!(
            enter(&d).as_deref(),
            Some("Enter: Yes"),
            "it follows Left and Right"
        );
        let r = rows(&d.canvas());
        assert!(
            r[23].contains("Enter: Yes"),
            "and the canvas's key line: {:?}",
            r[23]
        );
        let mut d = Dialog::menu(&Menu::new(Chrome::ours("a", "b"), o("x"), items(3)));
        assert_eq!(
            enter(&d).as_deref(),
            Some("Enter: OK"),
            "from the list, the dialog's OK"
        );
        d.key(Key::Tab);
        assert_eq!(enter(&d).as_deref(), Some("Enter: OK"));
        d.key(Key::Tab);
        assert_eq!(enter(&d).as_deref(), Some("Enter: Back"));
        let p = Progress::new(Chrome::ours("Restore", "Restoring"), o("stages"));
        assert_eq!(
            enter(&Dialog::progress(&p)),
            None,
            "no focus: Enter does nothing"
        );
    }

    #[test]
    fn long_text_gives_way_to_the_list() {
        // A problem's text may be 2 KiB: here it wraps to well over 15
        // lines, above a radio list of 6 disks.
        let long =
            o(&"The disk you picked is smaller than the one it was backed up from.  ".repeat(16));
        let disks: Vec<Clean> = (0..6).map(|i| o(&format!("disk{i}  500 GB"))).collect();
        let mut r = Radio::new(Chrome::ours("Disks", "Which disk?"), long, disks, Some(0));
        r.buttons.push(Button::shell());
        let mut d = Dialog::radio(&r);
        for down in 0..=5 {
            let rs = rows(&d.canvas());
            let bottom = rs
                .iter()
                .position(|l| l.starts_with("  └"))
                .expect("the bottom border");
            assert!(
                rs[bottom].trim_end().ends_with('┘'),
                "the border is whole: {:?}",
                rs[bottom]
            );
            assert!(
                rs[bottom - 1].contains("<  OK  >    < Back >    < Shell >"),
                "{:?}",
                rs[bottom - 1]
            );
            let notice: String = rs[bottom - 2].chars().skip(3).collect();
            assert!(
                rs[bottom - 2].starts_with("  │") && notice.trim() == "│",
                "the notice row is clear: {:?}",
                rs[bottom - 2]
            );
            assert!(
                rs[23].starts_with(" Arrows: choose"),
                "the key line: {:?}",
                rs[23]
            );
            let chosen = format!("(*) disk{down}");
            let at = rs
                .iter()
                .position(|l| l.contains(&chosen))
                .expect("the chosen row shows");
            assert!(at < bottom - 2, "above the buttons: row {at}");
            let cut = |l: &String| {
                l.chars()
                    .skip(usize::from(TEXT_COL))
                    .take(usize::from(TEXT_W))
                    .collect::<String>()
                    .trim_end()
                    .ends_with(" >")
            };
            assert!(rs.iter().any(cut), "the text is cut with >");
            assert!(d.heights.iter().sum::<u16>() <= MAX_BODY);
            d.key(Key::Down);
        }
    }

    /// Review's text above the list, six rows of it.
    const REVIEW_TEXT: &str = "Restore nas (Debian 13) from the backup of 22 Nov 2026 02:00 UTC+01:00, 61.2 GB.  Backed up from this computer.\n\nThese disks will be ERASED, then filled from the backup.  Type the last six characters of each serial.  Check it against the label on the disk if you can: that's how you know it is the right disk.";

    /// Review of N disks, AFTER under them.  Each takes two lines, its
    /// serial (`own_serial`) the second, as a long name and serial do.
    fn review(n: usize, after: &str) -> ui::Review {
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
        ui::Review {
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

    /// Three disks go back into their own machine, the lines under them
    /// more than fit: the disk whose serial is typed is on the screen with
    /// both its lines, the middle one too.
    #[test]
    fn the_disk_typed_for_shows_whole_on_review() {
        for n in 1..=6 {
            let mut d = Dialog::review(&review(n, &"a line under the list\n".repeat(9)), &[]);
            for i in 0..n {
                let c = d.canvas();
                let rs = rows(&c);
                let field = c
                    .cursor
                    .map(|(r, _)| usize::from(r))
                    .expect("the field typed into shows");
                assert!(
                    rs[field].contains("Samsung") && rs[field + 1].contains(&own_serial(i)),
                    "disk {i} of {n}: {rs:#?}"
                );
                assert!(
                    rs.iter().any(|l| l.contains("it is the right disk.")),
                    "the text above the list stays whole: {rs:#?}"
                );
                d.key(Key::Enter);
            }
            assert_eq!(d.focus, Focus::Button(0));
        }
    }

    /// The rows between the list's frame and the buttons.
    fn under_the_list(rs: &[String]) -> Vec<String> {
        let from = rs
            .iter()
            .rposition(|l| l.contains("└─") && l.starts_with("  │"))
            .map_or(0, |i| i + 1);
        let to = rs
            .iter()
            .position(|l| l.contains("< Back >"))
            .expect("the buttons");
        rs[from..to]
            .iter()
            .map(|l| {
                l.chars()
                    .skip(usize::from(TEXT_COL))
                    .take(usize::from(TEXT_W))
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .filter(|l| !l.is_empty())
            .collect()
    }

    /// Whatever the disks and however long the text under them, all of it
    /// can be read: it is all there, or Tab reaches it and it scrolls.
    #[test]
    fn everything_under_the_disks_can_be_read_on_review() {
        for n in [1, 2, 3, 4, 9, 30] {
            for long in (1..=12).chain([20, 40]) {
                let want: Vec<String> = (0..long)
                    .map(|i| format!("line {i} under the list"))
                    .collect();
                let mut d = Dialog::review(&review(n, &want.join("\n")), &[]);
                for i in 0..n {
                    let c = d.canvas();
                    let rs = rows(&c);
                    let field = c
                        .cursor
                        .map(|(r, _)| usize::from(r))
                        .expect("the field typed into shows");
                    assert!(
                        rs[field + 1].contains(&own_serial(i)),
                        "disk {i} of {n}, {long} lines: {rs:#?}"
                    );
                    assert!(
                        rs.iter().any(|l| l.contains("it is the right disk.")),
                        "the text above the list: {rs:#?}"
                    );
                    assert_eq!(d.key(Key::Tab), Did::Changed);
                }
                let first = under_the_list(&rows(&d.canvas()));
                if first == want {
                    // It fits: Tab goes from the last field to the button.
                    assert_eq!(d.focus, Focus::Button(0), "{n} disks, {long} lines");
                    continue;
                }
                assert_eq!(
                    first.last().map(String::as_str),
                    Some("v more below"),
                    "{n} disks, {long} lines: {first:#?}"
                );
                assert!(
                    d.canvas().cursor.is_some() && !d.typing(),
                    "the focus is on the text"
                );
                // Down to its end, then up to its start.
                for (k, end) in [
                    (Key::Down, "v more below"),
                    (Key::Up, "^ more above"),
                    (Key::Space, "v more below"),
                    (Key::Backspace, "^ more above"),
                ] {
                    let mut seen = std::collections::BTreeSet::new();
                    let mut presses = 0;
                    loop {
                        let shown = under_the_list(&rows(&d.canvas()));
                        seen.extend(shown.iter().cloned());
                        if d.key(k) == Did::Nothing {
                            assert!(
                                !shown.iter().any(|l| l == end),
                                "{k:?} went on to the end: {shown:#?}"
                            );
                            break;
                        }
                        presses += 1;
                        assert!(presses <= long, "{k:?} never ends");
                    }
                    for l in &want {
                        assert!(
                            seen.contains(l),
                            "{l:?} never showed, {n} disks, {long} lines, {k:?}: {seen:#?}"
                        );
                    }
                }
                // Only Enter on Restore starts: here it goes on to it.
                assert_eq!(d.key(Key::Enter), Did::Changed);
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
        let mut r = review(3, &"a line under the list\n".repeat(20));
        r.chrome.keys = Some(o("Type the serials"));
        let mut d = Dialog::review(&r, &[]);
        let marker = |c: &Canvas, t: &str| {
            let r = rows(c)
                .iter()
                .rposition(|l| l.contains(t))
                .unwrap_or_else(|| panic!("no {t:?}: {:#?}", rows(c))) as u16;
            (r, c.get(r, TEXT_COL).map(|x| x.attr))
        };
        let c = d.canvas();
        assert_eq!(
            marker(&c, "v more below").1,
            Some(DIALOG),
            "the focus is in a field"
        );
        assert!(
            rows(&c)[23].starts_with(" Type the serials "),
            "{:?}",
            rows(&c)[23]
        );
        for _ in 0..3 {
            d.key(Key::Tab);
        }
        d.key(Key::Down);
        let c = d.canvas();
        let (at, attr) = marker(&c, "v more below");
        assert_eq!(
            (attr, c.cursor),
            (Some(DIALOG.focus()), Some((at, TEXT_COL)))
        );
        assert!(
            rows(&c)[23]
                .starts_with(" Arrows: line | Space: page | Tab: next | c: commands | Esc: back  "),
            "{:?}",
            rows(&c)[23]
        );
        assert_eq!(
            d.key(Key::Right),
            Did::Nothing,
            "wrapped: nothing is off to the side"
        );
        while d.key(Key::Down) == Did::Changed {}
        let c = d.canvas();
        let above = marker(&c, "^ more above");
        assert_eq!(
            (above.1, c.cursor),
            (Some(DIALOG.focus()), Some((above.0, TEXT_COL))),
            "at the end, the way back"
        );
        // The buttons' letters work, and Tab goes on to them.
        assert_eq!(d.key(Key::Char('c')), Did::Press(1));
        d.key(Key::Tab);
        assert_eq!(d.focus, Focus::Button(0));
        assert!(rows(&d.canvas())[23].starts_with(" Type the serials "));
    }

    /// The Disks overview and one old disk's list the same: what is under
    /// them scrolls, and Enter there never picks a disk nor presses OK.
    #[test]
    fn the_text_under_a_menu_and_a_radio_list_scrolls() {
        let after = (0..20)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut m = Menu::new(Chrome::ours("Disks", "b"), o("x"), items(3));
        m.after = o(&after);
        let mut r = Radio::new(
            Chrome::ours("Disks", "b"),
            o("x"),
            vec![o("a"), o("b")],
            Some(0),
        );
        r.after = o(&after);
        for mut d in [Dialog::menu(&m), Dialog::radio(&r)] {
            assert!(d.on_list(), "the list has the focus first");
            assert!(
                !d.key_line().as_str().contains("Space: page"),
                "{}",
                d.key_line().as_str()
            );
            d.key(Key::Tab);
            assert_eq!(
                under_the_list(&rows(&d.canvas()))
                    .last()
                    .map(String::as_str),
                Some("v more below")
            );
            while d.key(Key::Down) == Did::Changed {}
            assert_eq!(
                under_the_list(&rows(&d.canvas()))
                    .last()
                    .map(String::as_str),
                Some("line 19")
            );
            assert_eq!(
                d.list().and_then(|l| l.cur),
                Some(0),
                "the arrows moved the text, not the list"
            );
            assert_eq!(
                (d.key(Key::Enter), d.focus),
                (Did::Changed, Focus::Button(0))
            );
        }
        // A gauge's text changes as it runs: as before.
        let mut p = Progress::new(Chrome::ours("a", "b"), o("stages"));
        p.after = o(&"a line\n".repeat(30));
        assert!(!Dialog::progress(&p).parts.iter().any(Part::takes_focus));
    }

    /// A message or a question too long for the box: the focus starts on
    /// the button it always does (a help's Try again, not its fix; a
    /// question's No) and Enter presses it, however far the arrows have
    /// scrolled the text.  Tab reaches the text too, and Enter there goes
    /// back to that button.  One that fits is as it was.
    #[test]
    fn a_long_message_scrolls_and_the_focus_stays_on_its_button() {
        for long in (1..=20).chain([40, 90]) {
            let want: Vec<String> = (0..long).map(|i| format!("line {i} of the help")).collect();
            let mut m = Message::new(Chrome::ours("Review", "Problem"), o(&want.join("\n")));
            m.buttons = vec![
                Button::other("It may be erased", None, 40),
                Button::other("Try again", None, 41),
                Button::shell(),
                Button::back(),
            ];
            m.focus = 1;
            let mut q = Question::new(Chrome::ours("Review", "Erase it?"), o(&want.join("\n")));
            q.no_first = true;
            q.buttons = vec![Button::back()];
            for (mut d, name) in [
                (Dialog::message(&m), "Try again"),
                (Dialog::question(&q), "No"),
            ] {
                let body = |d: &mut Dialog| -> Vec<String> {
                    let rs = rows(&d.canvas());
                    let from = rs
                        .iter()
                        .position(|l| l.starts_with("  \u{250c}"))
                        .expect("the box")
                        + 1;
                    let to = rs
                        .iter()
                        .position(|l| l.contains("< Back >"))
                        .expect("the buttons");
                    rs[from..to]
                        .iter()
                        .map(|l| l.replace('\u{2502}', " ").trim().to_string())
                        .filter(|l| !l.is_empty())
                        .collect()
                };
                let start = |d: &mut Dialog| {
                    assert_eq!(d.focus, Focus::Button(1), "{long} lines");
                    assert_eq!(
                        d.key(Key::Enter),
                        Did::Press(1),
                        "{long} lines: Enter is {name}"
                    );
                    d.canvas().cursor
                };
                let at = start(&mut d);
                if long <= usize::from(MAX_BODY) {
                    assert_eq!(body(&mut d), want, "whole");
                    assert_eq!(
                        (d.key(Key::Down), d.key(Key::Up)),
                        (Did::Nothing, Did::Nothing)
                    );
                    assert!(
                        d.key_line().as_str().contains("Left/Right: button"),
                        "{}",
                        d.key_line().as_str()
                    );
                    let n = d.buttons.len();
                    for b in (2..n).chain([0, 1]) {
                        d.key(Key::Tab);
                        assert_eq!(d.focus, Focus::Button(b), "Tab goes round the buttons");
                    }
                    continue;
                }
                assert!(
                    d.key_line()
                        .as_str()
                        .starts_with(&format!("Arrows: text and buttons | Enter: {name} | ")),
                    "{}",
                    d.key_line().as_str()
                );
                let mut read = body(&mut d);
                assert_eq!(read.pop().as_deref(), Some("v more below"), "{long} lines");
                while d.key(Key::Down) == Did::Changed {
                    assert_eq!(start(&mut d), at, "the focus and the cursor stay");
                    read.extend(body(&mut d).into_iter().filter(|l| l.starts_with("line ")));
                }
                assert_eq!(body(&mut d).last(), want.last(), "its last words");
                read.sort();
                read.dedup();
                assert_eq!(read.len(), long, "every line showed");
                while d.key(Key::Up) == Did::Changed {}
                assert_eq!(body(&mut d)[0], want[0]);
                // By Tab, past the last button; Enter goes back.
                let mut tabs = 0;
                while d.focus != Focus::Part(0) {
                    assert_eq!(d.key(Key::Tab), Did::Changed);
                    tabs += 1;
                    assert!(tabs < 9, "Tab never reaches the text");
                }
                assert_eq!(d.key(Key::Space), Did::Changed, "a page");
                assert_eq!(body(&mut d)[0], "^ more above");
                assert!(
                    d.key_line()
                        .as_str()
                        .starts_with("Arrows: line | Space: page | Tab: next | "),
                    "{}",
                    d.key_line().as_str()
                );
                assert_eq!(
                    d.key(Key::Enter),
                    Did::Changed,
                    "never pressed from the text"
                );
                start(&mut d);
            }
        }
    }

    /// Long text above a field scrolls too; the focus still starts in the
    /// field, and what is typed goes there.
    #[test]
    fn long_text_above_a_field_leaves_the_focus_in_the_field() {
        let long = o(&(0..30)
            .map(|i| format!("line {i}."))
            .collect::<Vec<_>>()
            .join("\n"));
        let i = ui::Input::new(Chrome::ours("a", "b"), long.clone());
        let p = ui::Password::new(Chrome::ours("a", "b"), long);
        for mut d in [Dialog::input(&i), Dialog::password(&p)] {
            assert!(matches!(d.focus, Focus::Part(i) if matches!(d.parts[i], Part::Field(_))));
            let field = d.focus;
            for k in [Key::Char('s'), Key::Space, Key::Char('x')] {
                assert_eq!(d.key(k), Did::Changed);
            }
            assert_eq!(
                (d.key(Key::Up), d.key(Key::Down)),
                (Did::Nothing, Did::Nothing)
            );
            assert!(rows(&d.canvas()).iter().any(|l| l.contains("v more below")));
            while !d.on_text() {
                assert_eq!(d.key(Key::Tab), Did::Changed);
                assert_ne!(d.focus, field, "Tab never reaches the text");
            }
            while d.key(Key::Down) == Did::Changed {}
            assert!(
                rows(&d.canvas()).iter().any(|l| l.contains("line 29.")),
                "its end"
            );
            assert_eq!(
                (d.key(Key::Enter), d.focus),
                (Did::Changed, Focus::Button(0))
            );
            assert_eq!(
                d.field().map(Field::count),
                Some(3),
                "typed in the field alone"
            );
        }
    }

    /// One old disk's list on a machine of many: three disks used already
    /// and the stick under it, four disks on offer, each a few rows.  The
    /// one chosen shows whole, to four rows (then its first four).
    #[test]
    fn the_disk_chosen_to_be_erased_shows_whole() {
        for tall in 1..=6 {
            let item = |i: usize| {
                (0..tall)
                    .map(|k| format!("disk{i} row {k}"))
                    .collect::<Vec<_>>()
                    .join("\n  ")
            };
            let mut r = Radio::new(
                Chrome::ours("Disks", "Where does it go?"),
                o(
                    "From the backup of nas:\n  Old disk 4: X, 500 GB, /srv\n  serial S9\n\nPut it on this disk of this computer.  The disk you pick is ERASED.",
                ),
                (0..4).map(|i| o(&item(i))).collect(),
                Some(0),
            );
            r.after =
                o("Already used: a\nAlready used: b\nAlready used: c\nNot offered: this stick");
            let mut d = Dialog::radio(&r);
            for (i, k) in [
                (0, Key::Down),
                (1, Key::Down),
                (2, Key::Down),
                (3, Key::Up),
                (2, Key::Up),
                (1, Key::Up),
                (0, Key::Up),
            ] {
                let rs = rows(&d.canvas());
                let shows = |t: &str| rs.iter().any(|l| l.contains(t));
                assert!(
                    shows(&format!("(*) disk{i} row 0")),
                    "disk {i} of {tall} rows: {rs:#?}"
                );
                for row in 0..tall.min(4) {
                    assert!(
                        shows(&format!("disk{i} row {row}")),
                        "disk {i} of {tall} rows, row {row}: {rs:#?}"
                    );
                }
                assert!(
                    shows("The disk you pick is ERASED."),
                    "the text above the list stays whole: {rs:#?}"
                );
                assert!(
                    shows("Already used: a"),
                    "the text under it keeps two rows: {rs:#?}"
                );
                d.key(k);
            }
        }
    }

    #[test]
    fn progress_has_no_focus_until_tab() {
        let mut p = Progress::new(Chrome::ours("Restore", "Restoring"), o("stages"));
        p.buttons = vec![Button::other("Cancel", None, 1)];
        let mut d = Dialog::progress(&p);
        assert_eq!(d.key(Key::Enter), Did::Nothing, "Enter never asks to stop");
        assert_eq!(d.key(Key::Esc), Did::Nothing);
        d.key(Key::Tab);
        assert_eq!(d.key(Key::Enter), Did::Press(0));
        assert!(d.canvas().cursor.is_some());
    }

    #[test]
    fn a_long_list_shares_the_box_and_scrolls() {
        let mut d = Dialog::menu(&Menu::new(Chrome::ours("a", "b"), o("x"), items(40)));
        let c = d.canvas();
        let r = rows(&c);
        // 17 rows less the text, its gap, the frame: 13 list rows.
        assert_eq!(d.list().map(|l| l.window), Some(13));
        assert!(r.iter().any(|l| l.contains("v more below")));
        assert!(!r.iter().any(|l| l.contains("^ more above")));
        for _ in 0..20 {
            d.key(Key::Down);
        }
        let r = rows(&d.canvas());
        assert!(
            r.iter().any(|l| l.contains("^ more above")) && r.iter().any(|l| l.contains("item20"))
        );
    }

    #[test]
    fn a_view_box_has_no_blank_row_above_its_text() {
        let lines: Vec<Clean> = (0..40).map(|i| o(&format!("line {i}"))).collect();
        let mut d = Dialog::view(&TextView::new(
            Chrome::ours("Review", "Every command, in order"),
            lines,
        ));
        let r = rows(&d.canvas());
        assert!(r[1].starts_with("  ┌"), "{:?}", r[1]);
        assert!(r[2].starts_with("  │ line 0"), "{:?}", r[2]);
        assert!(r[18].contains("v more below"), "{:?}", r[18]);
        assert!(r[20].contains("<  Close  >"));
        assert!(r[21].starts_with("  └"));
    }
}
