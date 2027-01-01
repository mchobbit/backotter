//! `bko-rescue --spike`: four cards drawn on the terminal layer (real raw
//! mode, FFI and events; its output deliberately not diffed by screen.rs,
//! so each card shows the sequences themselves), for RT3 to run on every
//! console and see what it does:
//!
//! 1. a dialog box with a title, a shadow and two buttons, one focused;
//! 2. a list of five items in a box three rows high, with scroll markers;
//! 3. a gauge from 0 to 100% over 10 s, twice a second, with the bytes
//!    each update took;
//! 4. a password field (`*` per key, Backspace), then the count typed.
//!
//! Under every card: the last 16 keys decoded and the size seen.  Keys
//! change the line style, colour and each sequence's fallback, so one run
//! shows a console in every profile.  `--spike panic` panics on purpose
//! after the first frame, to see the terminal come back.

use std::collections::VecDeque;
use std::io::{self, Write as _};
use std::time::{Duration, Instant};

use crate::term::event::{Event, Term};
use crate::term::keys::Key;
use crate::term::out::{Attr, Caps, Colour, Glyph, Lines, Out};
use crate::term::profile::Profile;
use crate::term::tty::{self, Size};

const GAUGE_STEP: Duration = Duration::from_millis(500);
const GAUGE_STEPS: u32 = 20;

/// How many keys the log under the cards keeps.
const KEYS_KEPT: usize = 16;
/// The password field counts no further than this.
const PW_MAX: usize = 1024;

/// The gauge's bar and, right of it, its percentage: columns of the canvas.
const BAR_COL: u16 = 16;
const BAR_LEN: u16 = 40;
const PCT_COL: u16 = 58;

const BG: Attr = Attr::colours(Colour::White, Colour::Blue);
const DLG: Attr = Attr::colours(Colour::Black, Colour::White);
const SHADOW: Attr = Attr { bg: Some(Colour::Black), ..Attr::PLAIN };

/// The box every card draws: rows 5-15, columns 11-70 of the canvas.
const BOX_TOP: u16 = 5;
const BOX_LEFT: u16 = 11;
const BOX_H: u16 = 11;
const BOX_W: u16 = 60;

const CARDS: [&str; 4] = ["a dialog", "a list", "a gauge", "a password"];
const ITEMS: [&str; 5] = [
    "item 1   the first of five",
    "item 2   the second",
    "item 3   the third",
    "item 4   the fourth",
    "item 5   the last",
];

/// Where the 80x24 canvas sits on the terminal: centred on a bigger one.
/// Canvas rows and columns count from 1, so `top + row` is the terminal's.
#[derive(Clone, Copy)]
struct Place {
    /// The terminal's rows above the canvas, and its columns to the left.
    top: u16,
    left: u16,
    /// All the terminal's rows, and all its columns.
    rows: u16,
    cols: u16,
}

impl Place {
    /// None when the terminal is too small for the canvas.
    fn new(s: Size) -> Option<Place> {
        (s.rows >= 24 && s.cols >= 80).then(|| Place {
            top: (s.rows - 24) / 2,
            left: (s.cols - 80) / 2,
            rows: s.rows,
            cols: s.cols,
        })
    }

    /// How many of `n` cells from canvas (`row`, `col`) may be written:
    /// the terminal's last cell never is, so no console scrolls.
    fn fit(&self, row: u16, col: u16, n: u16) -> u16 {
        let takes_last_cell = self.top + row == self.rows && self.left + col + n > self.cols;
        // No cells stay no cells.
        n.saturating_sub(u16::from(takes_last_cell))
    }
}

/// The list window is the widgets' own (RT6).
pub use crate::widgets::list::list_window;

/// One gauge update, from `from` steps to `to` (of GAUGE_STEPS): the
/// figures first, then only the bar's new cells, then the attributes back.
pub fn gauge_update(o: &mut Out, p_top: u16, p_left: u16, row: u16, from: u32, to: u32) {
    // autorewritten
    let filled = |steps: u32| (u32::from(BAR_LEN) * steps / GAUGE_STEPS) as u16;
    let (old, new) = (filled(from), filled(to));
    o.move_to(p_top + row, p_left + PCT_COL);
    o.attr(DLG);
    o.text(&format!("{:3}", to * 100 / GAUGE_STEPS));
    if new > old {
        o.move_to(p_top + row, p_left + BAR_COL + old);
        o.attr(DLG.reverse());
        o.spaces(usize::from(new - old));
        o.attr(DLG);
    }
}

struct Spike {
    o: Out,
    size: Size,
    /// Which of CARDS is shown, from 0.
    card: usize,
    /// The last KEYS_KEPT keys by name, a character typed for the password
    /// field as `*`.
    keys: VecDeque<String>,
    /// The card's last answer to Enter or Esc.
    note: String,
    /// The focused button: 0 is OK, 1 is Back.
    button: usize,
    /// The focused item, and the first one shown, from 0.
    list_sel: usize,
    list_top: usize,
    gauge_start: Instant,
    /// The steps on the screen, of GAUGE_STEPS.
    gauge_shown: u32,
    /// The bytes the last update took, and the most any took since the start.
    gauge_last: usize,
    gauge_most: usize,
    /// Only a count: the spike keeps no typed character.
    pw_count: usize,
    pw_focus: bool,
    /// The field was left by Esc or Tab in this read: the read's other
    /// characters are taken as typed too late (Alt+key, or an ESC in a
    /// fast passphrase), shown as `*` and never run as commands.
    left_field: bool,
    /// The read the last key came from.
    last_read: Option<u32>,
    /// What to draw next: everything, or only the card and the lines under it.
    full: bool,
    card_dirty: bool,
}

impl Spike {
    fn new(p: &Profile) -> Spike {
        // autorewritten
        Spike {
            o: Out::new(p.lines, p.colour, p.caps),
            size: tty::size(),
            card: 0,
            keys: VecDeque::new(),
            note: String::new(),
            button: 0,
            list_sel: 0,
            list_top: 0,
            gauge_start: Instant::now(),
            gauge_shown: 0,
            gauge_last: 0,
            gauge_most: 0,
            pw_count: 0,
            pw_focus: true,
            left_field: false,
            last_read: None,
            full: true,
            card_dirty: false,
        }
    }

    fn place(&self) -> Option<Place> {
        Place::new(self.size)
    }

    /// Write `n` cells of `text` (cut, or padded with spaces) at canvas
    /// (`row`, `col`) in `a`.
    fn put(&mut self, p: Place, row: u16, col: u16, a: Attr, text: &str, n: u16) {
        let n = usize::from(p.fit(row, col, n));
        let text: String = text.chars().take(n).collect();
        self.o.move_to(p.top + row, p.left + col);
        self.o.attr(a);
        self.o.text(&text);
        self.o.spaces(n - text.chars().count());
    }

    /// One event.  Returns the exit status when it ends the spike.
    fn event(&mut self, e: Event) -> Option<i32> {
        // autorewritten
        match e {
            Event::Key(k, read) => {
                // A new read is a new batch of keys.
                if self.last_read != Some(read) {
                    self.left_field = false;
                    self.last_read = Some(read);
                }
                self.key(k)
            }
            Event::Resize(size) => {
                self.size = size;
                self.full = true;
                None
            }
            Event::Tick => None,
            Event::Signal(sig) => Some(128 + sig),
            Event::Hangup => Some(0),
        }
    }

    /// One key: logged, then for the password field, a command, or the
    /// card.  Returns the exit status when it ends the spike.
    fn key(&mut self, k: Key) -> Option<i32> {
        // autorewritten
        let in_field = self.card == 3 && self.pw_focus;
        let typed = matches!(k, Key::Char(_) | Key::Space);
        let secret = typed && (in_field || self.left_field);
        self.keys.push_back(if secret { "*".to_string() } else { k.name() });
        if self.keys.len() > KEYS_KEPT {
            self.keys.pop_front();
        }
        self.card_dirty = true;
        match k {
            _ if in_field => self.field_key(k),
            // Typed too late: neither counted nor a command.
            _ if secret => {}
            Key::Char(c) => return self.command(c),
            _ => self.card_key(k),
        }
        None
    }

    /// A key while the password field has the focus.
    fn field_key(&mut self, k: Key) {
        // autorewritten
        match k {
            Key::Char(_) | Key::Space => self.pw_count = (self.pw_count + 1).min(PW_MAX),
            Key::Backspace => self.pw_count = self.pw_count.saturating_sub(1),
            Key::Enter => {
                self.note = format!("count typed: {}", self.pw_count);
                self.pw_count = 0;
            }
            Key::Esc | Key::Tab => {
                self.pw_focus = false;
                self.left_field = true;
            }
            _ => {}
        }
    }

    /// A character outside the field: the same command on every card.
    /// Returns the exit status for `q`.
    fn command(&mut self, c: char) -> Option<i32> {
        // autorewritten
        let (lines, colour, caps) = (self.o.lines, self.o.colour, self.o.caps);
        match c.to_ascii_lowercase() {
            'q' => return Some(0),
            c @ '1'..='4' => self.show(c as usize - '1' as usize),
            'n' => self.show((self.card + 1) % CARDS.len()),
            // Every style, whatever the console draws: the spike tries them.
            'l' => self.reprofile(lines.next(), colour, caps),
            'c' => self.reprofile(lines, !colour, caps),
            'j' => self.reprofile(lines, colour, Caps { joined_sgr: !caps.joined_sgr, ..caps }),
            'h' => {
                // Show the cursor before giving up hiding it.
                self.o.show_cursor();
                self.reprofile(lines, colour, Caps { hide_cursor: !caps.hide_cursor, ..caps });
            }
            'e' => self.reprofile(lines, colour, Caps { clear: !caps.clear, ..caps }),
            _ => {}
        }
        None
    }

    /// Any other key, which means something only to the card shown.
    fn card_key(&mut self, k: Key) {
        // autorewritten
        match (self.card, k) {
            (0, Key::Tab | Key::Left | Key::Right) => self.button = 1 - self.button,
            (0, Key::Enter) => self.note = format!("pressed {}", ["OK", "Back"][self.button]),
            (0, Key::Esc) => self.note = "Esc: Back".to_string(),
            (1, Key::Up) => self.list_sel = self.list_sel.saturating_sub(1),
            (1, Key::Down) => self.list_sel = (self.list_sel + 1).min(ITEMS.len() - 1),
            (1, Key::Enter) => self.note = format!("chose item {}", self.list_sel + 1),
            (2, Key::Space) => self.show(2),
            (3, Key::Enter | Key::Tab) => self.pw_focus = true,
            _ => {}
        }
    }

    /// Turn to a card, its note empty.  The gauge starts again, and the
    /// password field has the focus; the rest is as it was left.
    fn show(&mut self, card: usize) {
        // autorewritten
        self.card = card;
        self.note.clear();
        if card == 2 {
            self.gauge_start = Instant::now();
            self.gauge_shown = 0;
            self.gauge_last = 0;
            self.gauge_most = 0;
        }
        if card == 3 {
            self.pw_focus = true;
        }
        self.full = true;
    }

    /// Go on in another profile.  The new Out knows nothing of the
    /// terminal's state, so it sends its attributes in full; the bytes not
    /// yet written go first.
    fn reprofile(&mut self, lines: Lines, colour: bool, caps: Caps) {
        self.o.end();
        let unsent = self.o.take();
        self.o = Out::new(lines, colour, caps);
        self.o.buf = unsent;
        self.full = true;
    }
}

// Where each card has its focus, on the canvas: what draws it and `park`
// must agree.
const BUTTON_ROW: u16 = 13;
const BUTTONS: [&str; 2] = ["<  OK  >", "< Back >"];
const BUTTON_GAP: &str = "   ";
/// Both buttons and the gap between them, in the middle of the box.
const BUTTON_COLS: [u16; 2] = {
    let to_back = (BUTTONS[0].len() + BUTTON_GAP.len()) as u16;
    let ok = BOX_LEFT + (BOX_W - to_back - BUTTONS[1].len() as u16) / 2;
    [ok, ok + to_back]
};
const LIST_ROW: u16 = 9;
const LIST_COL: u16 = 17;
const LIST_H: u16 = 3;
const LIST_W: u16 = 48;
const GAUGE_ROW: u16 = 10;
const FIELD_ROW: u16 = 10;
const FIELD_COL: u16 = 24;
const FIELD_LEN: usize = 40;

/// How a part of a card looks, with the focus or without.
fn look(focused: bool) -> Attr {
    if focused {
        DLG.focus()
    } else {
        DLG
    }
}

impl Spike {
    /// Draw what `full` and `card_dirty` ask for, or, on a terminal too
    /// small for the canvas, the lines that say so.
    fn frame(&mut self) {
        // autorewritten
        if let Some(p) = self.place() {
            if self.full {
                self.wipe();
                self.draw_background(p);
            }
            if self.full || self.card_dirty {
                // The card last, so the dialog's attributes are left set for
                // the gauge's small updates.
                self.draw_info(p);
                self.draw_card(p);
            }
            self.park(p);
        } else {
            self.wipe();
            self.draw_too_small();
        }
        self.full = false;
        self.card_dirty = false;
    }

    /// An empty screen, and no cursor where it can hide.
    fn wipe(&mut self) {
        self.o.hide_cursor();
        if !self.o.clear() {
            self.blank();
        }
    }

    /// Spaces over the whole terminal, where `ESC [ 2 J` isn't used: all
    /// but its last cell, so no console scrolls.
    fn blank(&mut self) {
        let Size { rows, cols, .. } = self.size;
        self.o.attr(Attr::PLAIN);
        for row in 1..=rows {
            self.o.move_to(row, 1);
            self.o.spaces(usize::from(if row == rows { cols - 1 } else { cols }));
        }
    }

    fn draw_too_small(&mut self) {
        let Size { rows, cols, .. } = self.size;
        self.o.move_to(1, 1);
        self.o.attr(Attr::PLAIN);
        self.o.text(&format!("bko-rescue --spike needs 80x24; this terminal is {cols}x{rows}."));
        self.o.move_to(2, 1);
        self.o.text("Make it bigger, or press q to quit.");
    }

    /// The canvas in its colour, and the two lines at its top.
    fn draw_background(&mut self, p: Place) {
        // autorewritten
        for row in 1..=24 {
            self.put(p, row, 1, BG, "", 80);
        }
        let card = format!("spike: card {} of 4, {}", self.card + 1, CARDS[self.card]);
        self.label(p, 1, 1, BG, " BackOtter rescue");
        self.label(p, 1, 81 - card.len() as u16, BG, &card);
        let Caps { joined_sgr, hide_cursor, clear } = self.o.caps;
        let profile = format!(
            " lines {} | colour {} | sgr {} | cursor {} | clear {}",
            self.o.lines.name(),
            if self.o.colour { "on" } else { "off" },
            if joined_sgr { "joined" } else { "one-each" },
            if hide_cursor { "hide" } else { "park" },
            if clear { "2J" } else { "spaces" },
        );
        self.put(p, 2, 1, BG, &profile, 80);
    }

    /// The lines under the card: the keys, the size and what the keys do.
    fn draw_info(&mut self, p: Place) {
        // autorewritten
        // The newest keys: the 72 characters that fit after the heading, the
        // line's last cell left free.
        let keys = self.keys.make_contiguous().join(" ");
        let cut = keys.chars().count().saturating_sub(72);
        let newest: String = keys.chars().skip(cut).collect();
        self.put(p, 19, 1, BG, &format!(" keys: {newest}"), 80);

        let Size { rows, cols, assumed } = self.size;
        let size = if assumed {
            " size 0x0 (or unknown), taken as 80x24".to_string()
        } else {
            format!(" size {cols}x{rows}")
        };
        self.put(p, 20, 1, BG, &size, 80);

        let help = if self.card == 3 && self.pw_focus {
            " typing: any key | Backspace | Enter: the count | Esc or Tab: leave the field"
        } else {
            " 1-4 n: card | l: lines | c: colour | j: sgr | h: cursor | e: clear | q: quit"
        };
        self.put(p, 24, 1, BG, help, 80);
    }

    /// The box with its title and shadow (none in mono), and in it the card.
    fn draw_card(&mut self, p: Place) {
        // autorewritten
        self.draw_box(p, BOX_TOP, BOX_LEFT, BOX_H, BOX_W);
        let title = format!(" {} ", CARDS[self.card]);
        self.label(p, BOX_TOP, BOX_LEFT + (BOX_W - title.len() as u16) / 2, DLG, &title);
        if self.o.colour {
            self.draw_shadow(p);
        }
        match self.card {
            0 => self.draw_dialog(p),
            1 => self.draw_list(p),
            2 => self.draw_gauge(p),
            _ => self.draw_password(p),
        }
        if self.card != 2 {
            let note = self.note.clone();
            self.body(p, 14, &note);
        }
    }

    fn draw_dialog(&mut self, p: Place) {
        self.body(p, 7, "A dialog box with a title, a shadow and two buttons.");
        self.body(p, 8, "Tab, Left and Right move the focus; Enter presses.");
        self.body(p, 9, "Esc is Back.");
        let [ok, back] = BUTTON_COLS;
        self.label(p, BUTTON_ROW, ok, look(self.button == 0), BUTTONS[0]);
        self.label(p, BUTTON_ROW, back - BUTTON_GAP.len() as u16, DLG, BUTTON_GAP);
        self.label(p, BUTTON_ROW, back, look(self.button == 1), BUTTONS[1]);
    }

    fn draw_list(&mut self, p: Place) {
        // autorewritten
        self.body(p, 7, "Five items in a list three rows high: Up and Down.");
        self.draw_box(p, LIST_ROW - 1, LIST_COL - 1, LIST_H + 2, LIST_W + 2);
        let (first, count, above, below) =
            list_window(ITEMS.len(), usize::from(LIST_H), self.list_sel, self.list_top);
        self.list_top = first;
        let mut lines = Vec::new();
        if above {
            lines.push((DLG, "^ more above"));
        }
        for (i, item) in ITEMS.into_iter().enumerate().skip(first).take(count) {
            lines.push((look(i == self.list_sel), item));
        }
        if below {
            lines.push((DLG, "v more below"));
        }
        for (row, (a, text)) in (LIST_ROW..).zip(lines) {
            self.put(p, row, LIST_COL, a, text, LIST_W);
        }
    }

    fn draw_gauge(&mut self, p: Place) {
        self.body(p, 7, "0 to 100% over 10 s, twice a second. Space starts again.");
        self.body(p, 9, "Copying files back");
        self.put(p, GAUGE_ROW, BAR_COL, DLG, "", BAR_LEN);
        self.label(p, GAUGE_ROW, PCT_COL + 3, DLG, "%");
        gauge_update(&mut self.o, p.top, p.left, GAUGE_ROW, 0, self.gauge_shown);
        self.gauge_line(p);
    }

    fn gauge_line(&mut self, p: Place) {
        let line = format!("last update {} bytes, the most {} bytes", self.gauge_last, self.gauge_most);
        self.body(p, 12, &line);
    }

    fn draw_password(&mut self, p: Place) {
        self.body(p, 7, "Type: one * a key, Backspace removes one.");
        self.body(p, 8, "Enter shows the count; Esc or Tab leaves the field.");
        self.label(p, FIELD_ROW, 14, DLG, "Password:");
        let empty = if self.pw_focus { " " } else { "_" };
        let field = "*".repeat(self.stars()) + &empty.repeat(FIELD_LEN - self.stars());
        self.label(p, FIELD_ROW, FIELD_COL, look(self.pw_focus), &field);
    }

    /// The stars in the password field, which keeps a cell for the cursor.
    fn stars(&self) -> usize {
        self.pw_count.min(FIELD_LEN - 1)
    }

    /// The cursor at the focus, which is where it shows if it can't hide.
    fn park(&mut self, p: Place) {
        // autorewritten
        let (row, col) = match self.card {
            // Inside the button's bracket.
            0 => (BUTTON_ROW, BUTTON_COLS[self.button] + 2),
            1 => (LIST_ROW, LIST_COL),
            2 => (GAUGE_ROW, BAR_COL),
            _ => (FIELD_ROW, FIELD_COL + self.stars() as u16),
        };
        self.o.move_to(p.top + row, p.left + col);
        self.o.end();
    }

    /// A box of `h` rows and `w` columns, borders included, its top left
    /// corner at canvas (`top`, `left`).
    fn draw_box(&mut self, p: Place, top: u16, left: u16, h: u16, w: u16) {
        // autorewritten
        let o = &mut self.o;
        let inside = usize::from(w - 2);
        for r in 0..h {
            o.move_to(p.top + top + r, p.left + left);
            o.attr(DLG);
            if r == 0 {
                o.glyph(Glyph::TopLeft);
                o.glyphs(Glyph::Horiz, inside);
                o.glyph(Glyph::TopRight);
            } else if r == h - 1 {
                o.glyph(Glyph::BottomLeft);
                o.glyphs(Glyph::Horiz, inside);
                o.glyph(Glyph::BottomRight);
            } else {
                o.glyph(Glyph::Vert);
                o.spaces(inside);
                o.glyph(Glyph::Vert);
            }
        }
    }

    /// The card's shadow: a column to its right and a row under it, both
    /// starting one cell in.
    fn draw_shadow(&mut self, p: Place) {
        for r in 1..=BOX_H {
            self.put(p, BOX_TOP + r, BOX_LEFT + BOX_W, SHADOW, "", 1);
        }
        self.put(p, BOX_TOP + BOX_H, BOX_LEFT + 1, SHADOW, "", BOX_W - 1);
    }

    /// One row of text inside the card's box, over what was there.
    fn body(&mut self, p: Place, row: u16, text: &str) {
        self.put(p, row, BOX_LEFT + 2, DLG, text, BOX_W - 4);
    }

    /// `text` (ASCII) in just the cells it takes.
    fn label(&mut self, p: Place, row: u16, col: u16, a: Attr, text: &str) {
        self.put(p, row, col, a, text, text.len() as u16);
    }
}

impl Spike {
    /// The gauge's due step, drawn with only what changed.
    fn gauge_tick(&mut self) {
        // autorewritten
        // No look at the clock where no step can be due.
        if self.card != 2 || self.gauge_shown >= GAUGE_STEPS {
            return;
        }
        let steps = (self.gauge_start.elapsed().as_millis() / GAUGE_STEP.as_millis()) as u32;
        let due = steps.min(GAUGE_STEPS);
        if due <= self.gauge_shown {
            return;
        }
        let Some(p) = self.place() else { return };
        let before = self.o.buf.len();
        gauge_update(&mut self.o, p.top, p.left, GAUGE_ROW, self.gauge_shown, due);
        self.gauge_last = self.o.buf.len() - before;
        self.gauge_most = self.gauge_most.max(self.gauge_last);
        self.gauge_shown = due;
        self.gauge_line(p);
        self.park(p);
    }

    /// How long until the gauge's next step, while it runs and can be drawn:
    /// on a terminal too small a due step stays due.
    fn gauge_wait(&self) -> Option<Duration> {
        (self.card == 2 && self.gauge_shown < GAUGE_STEPS && self.place().is_some()).then(|| {
            let next = self.gauge_start + GAUGE_STEP * (self.gauge_shown + 1);
            next.saturating_duration_since(Instant::now())
        })
    }

    /// What is due on the screen once the keys are handled.
    fn update(&mut self) {
        if self.full || self.card_dirty {
            self.frame();
        }
        self.gauge_tick();
    }

    /// The bytes that put the screen back.
    fn close(&mut self) {
        self.o.show_cursor();
        self.o.attr(Attr::PLAIN);
        if !self.o.clear() {
            self.blank();
        }
        self.o.end();
    }
}

/// How the spike ends, besides `q`: a panic on purpose a second after the
/// first frame, or, after `q`, five seconds more in the normal terminal
/// (for pty-test.py: a SIGTERM or SIGHUP then must end it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Quit,
    Panic,
    Linger,
}

/// Run the spike on fd 0 and 1.  Returns the exit status.
pub fn run(p: &Profile, end: End) -> i32 {
    run_inner(p, end).unwrap_or_else(|e| {
        tty::restore();
        eprintln!("bko-rescue --spike: {e}");
        1
    })
}

fn run_inner(p: &Profile, end: End) -> io::Result<i32> {
    // autorewritten
    let mut term = Term::open(p)?;
    let mut s = Spike::new(p);
    s.size = term.events.size();
    s.frame();
    term.write(&s.o.take())?;
    if end == End::Panic {
        std::thread::sleep(Duration::from_secs(1));
        panic!("bko-rescue --spike panic: a panic on purpose, to see the terminal come back");
    }
    let code = loop {
        let until = s.gauge_wait().map(|d| term.events.now_ms() + d.as_millis() as u64);
        if let Some(code) = s.event(term.events.next(until)?) {
            break code;
        }
        // What a signal or a panic resets for.
        term.raw().set_reset(s.o.lines, s.o.caps);
        // Draw once the keys that came together are all handled.
        if !term.events.queued() {
            s.update();
            term.write(&s.o.take())?;
        }
    };
    s.close();
    term.write(&s.o.take())?;
    // The terminal is put back before anything is printed.
    drop(term);
    println!("bko-rescue --spike: done");
    if end == End::Linger && code == 0 {
        io::stdout().flush()?;
        std::thread::sleep(Duration::from_secs(5));
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::profile::{decide, Facts};
    use crate::testkit::{escape, Checker, Rules};

    // Screens are written as `Console::rows` gives them.  A mark stands
    // before the first cell of a new look and takes no cell itself: `$` the
    // background, `#` the dialog, `@` the focus, `=` the gauge's bar, `!`
    // the shadow, `&` plain, `?` any other.

    const DIALOG: &str = "
$ BackOtter rescue                                   spike: card 1 of 4, a dialog
$ lines utf8 | colour on | sgr joined | cursor hide | clear 2J
$
$
$          #┌──────────────────────── a dialog ────────────────────────┐$
$          #│                                                          │! $
$          #│ A dialog box with a title, a shadow and two buttons.     │! $
$          #│ Tab, Left and Right move the focus; Enter presses.       │! $
$          #│ Esc is Back.                                             │! $
$          #│                                                          │! $
$          #│                                                          │! $
$          #│                                                          │! $
$          #│                   @<  OK  >#   < Back >                    │! $
$          #│                                                          │! $
$          #└──────────────────────────────────────────────────────────┘! $
$           !                                                            $
$
$
$ keys: x
$ size 80x24
$
$
$
$ 1-4 n: card | l: lines | c: colour | j: sgr | h: cursor | e: clear | q: quit  &
";

    /// A spike, and what its terminal shows: every cell an `x` before the
    /// first frame.
    struct Console {
        s: Spike,
        c: Checker,
        /// What the last `draw` sent, as `escape` writes it.
        sent: String,
    }

    impl Console {
        fn new(lines: Lines, colour: bool, caps: Caps, rows: u16, cols: u16) -> Console {
            // autorewritten
            // The spike looks at nothing else of a profile.
            let p = Profile { lines, colour, caps, ..decide(&Facts::gather(true, None, None)) };
            let mut s = Spike::new(&p);
            assert_eq!((s.o.lines, s.o.colour, s.o.caps), (lines, colour, caps), "the profile");
            s.size = Size { rows, cols, assumed: false };
            let mut c = Checker::new(Rules { lines, colour, caps, rows, cols });
            c.foreign('x', false);
            let mut t = Console { s, c, sent: String::new() };
            t.draw();
            t
        }

        /// `update`, with its bytes shown, each one the profile may send.
        fn draw(&mut self) {
            self.s.update();
            let (bytes, o) = (self.s.o.take(), &self.s.o);
            // `h` still shows the cursor by the profile it leaves.
            let caps = Caps { hide_cursor: true, ..o.caps };
            self.c.r = Rules { lines: o.lines, colour: o.colour, caps, ..self.c.r };
            self.c.feed(&bytes);
            self.sent = escape(&bytes);
            assert_eq!(self.c.result(), Ok(()), "sent:\n{}", self.sent);
        }

        /// Keys by name, each a read of its own, but `Esc+q` came in one.
        /// The gauge stands still.
        fn press(&mut self, keys: &str) {
            // autorewritten
            use Key::*;
            let named = [Up, Down, Left, Right, Tab, Enter, Esc, Space, Backspace];
            for read in keys.split(' ') {
                let number = self.s.last_read.map_or(1, |n| n + 1);
                for name in read.split('+') {
                    let key = named.into_iter().find(|k| k.name() == name);
                    let key = key.unwrap_or_else(|| Char(name.parse().unwrap()));
                    assert_eq!(self.s.event(Event::Key(key, number)), None, "{name} of {keys}");
                }
                self.s.gauge_start = Instant::now() + Duration::from_secs(3600);
                self.draw();
            }
        }

        /// What `update` sends when the gauge shows `shown` steps, `ms` after
        /// its start.
        fn gauge(&mut self, shown: u32, ms: u64) -> &str {
            // autorewritten
            loop {
                self.s.gauge_shown = shown;
                let start = Instant::now() - Duration::from_millis(ms);
                self.s.gauge_start = start;
                self.draw();
                // Once more if the machine was so slow that the next step fell due.
                if ms >= 10_000 || start.elapsed() < Duration::from_millis(ms / 500 * 500 + 500) {
                    return &self.sent;
                }
            }
        }

        /// An empty line, then rows `from` to `to`, less the spaces at their
        /// ends.
        fn rows(&self, from: u16, to: u16) -> String {
            // autorewritten
            let mono = Attr::PLAIN;
            let looks = [BG, DLG, DLG.focus(), DLG.reverse(), SHADOW, mono, mono.focus(), mono.reverse()];
            let mut text = "\n".to_string();
            for row in from..=to {
                let mut last = None;
                for (ch, a) in (1..=self.c.r.cols).filter_map(|col| self.c.shown(row, col)) {
                    if last != Some(a) {
                        let look = looks.iter().position(|&look| look == a);
                        text.push(look.map_or('?', |i| char::from(b"$#@=!&@="[i])));
                        last = Some(a);
                    }
                    text.push(ch);
                }
                text = text.trim_end_matches(' ').to_string() + "\n";
            }
            text
        }

        /// `row` in UTF-8, less the spaces around it: what stands after its
        /// `n`th border, or, where it has none, all of it but its first mark
        /// and the plain last cell.
        fn row(&self, row: u16, n: usize) -> String {
            let text = self.rows(row, row);
            text.split('│').nth(n).unwrap_or(&text[2..]).trim_matches([' ', '&', '\n']).to_string()
        }

        /// What `row` shows, in the card's box if it is there, after `keys`.
        fn after(&mut self, keys: &str, row: u16, want: &str) {
            self.press(keys);
            same(&format!("row {row} after {keys}"), &self.row(row, 1), want);
        }
    }

    fn console() -> Console {
        Console::new(Lines::Utf8, true, Caps::ALL, 24, 80)
    }

    fn same(what: &str, got: &str, want: &str) {
        assert!(got == want, "{what}\ngot:\n{got}\nwant:\n{want}");
    }

    #[test]
    fn a_whole_screen() {
        let mut t = console();
        t.press("x");
        same("the dialog", &t.rows(1, 24), DIALOG);
        t.draw();
        same("nothing more is due", &t.sent, "\n");
    }

    /// `draw` checks the bytes against the profile.  And the pass criterion:
    /// each gauge update under 40 bytes, after a frame left the dialog's
    /// attributes set.
    #[test]
    fn every_profile_draws_its_cards_and_small_gauge_updates() {
        // autorewritten
        for lines in [Lines::Utf8, Lines::Dec, Lines::Ascii] {
            for colour in [true, false] {
                for caps in [Caps::ALL, Caps::NONE] {
                    let mut t = Console::new(lines, colour, caps, 26, 84);
                    t.press("1 2 4 3");
                    same(&format!("above the canvas, {lines:?} {colour} {caps:?}"), &t.rows(1, 1), "\n&\n");
                    let shadow = if colour { SHADOW } else { Attr::PLAIN };
                    assert_eq!(t.c.shown(7, 73), Some((' ', shadow)), "right of the box, {lines:?} {caps:?}");
                    for step in 0..GAUGE_STEPS {
                        gauge_update(&mut t.s.o, 1, 2, 10, step, step + 1);
                        let n = t.s.o.take().len();
                        assert!(n < 40, "{lines:?} colour {colour} {caps:?} step {step}: {n} bytes");
                    }
                }
            }
        }
    }

    #[test]
    fn the_canvas_is_in_the_middle() {
        // autorewritten
        let mut s = console().s;
        // The canvas's first cell, then the cursor on its row 13, column 33.
        for (rows, cols, first, cursor) in
            [(33, 103, "5;12", "17;44"), (65535, 65535, "32756;32728", "32768;32760")]
        {
            s.event(Event::Resize(Size { rows, cols, assumed: false }));
            s.update();
            let sent = escape(&s.o.take());
            let first = format!("\\e[?25l\\e[0m\\e[2J\n\\e[{first}H\\e[37;44m  ");
            assert!(sent.starts_with(&first), "{cols}x{rows}: no {first:?} at the start of {sent}");
            let last = format!("\n\\e[{cursor}H\n");
            assert!(sent.ends_with(&last), "{cols}x{rows}: no {last:?} at the end of {sent}");
        }
    }

    #[test]
    fn a_terminal_too_small_and_the_end() {
        // autorewritten
        for (caps, small, end) in [
            (Caps::ALL, "\\e[?25l\\e[0m\\e[2J", "\\e[?25h\\e[0m\\e[2J\\e(B\n"),
            (Caps::NONE, "\\e[0m\n\\e[1;1H   \n\\e[2;1H  ", "\\e[0m\n\\e[1;1H   \n\\e[2;1H  \\e(B\n"),
        ] {
            let mut s = Console::new(Lines::Dec, true, caps, 24, 80).s;
            s.event(Event::Resize(Size { rows: 2, cols: 3, assumed: false }));
            s.update();
            let want = "\n\\e[1;1Hbko-rescue --spike needs 80x24; this terminal is 3x2.
\\e[2;1HMake it bigger, or press q to quit.\n";
            same(&format!("too small, {caps:?}"), &escape(&s.o.take()), &(small.to_string() + want));
            s.o.attr(DLG);
            s.o.glyph(Glyph::Vert);
            s.o.take();
            s.close();
            same(&format!("the end, {caps:?}"), &escape(&s.o.take()), end);
        }
        let fits = |rows, cols| Place::new(Size { rows, cols, assumed: false }).is_some();
        assert_eq!([fits(24, 80), fits(23, 80), fits(24, 79)], [true, false, false], "80x24 is the smallest");
    }

    #[test]
    fn put_cuts_or_pads_its_text() {
        let mut s = console().s;
        let p = s.place().unwrap();
        s.put(p, 24, 77, BG, "é\x1bcde", 4);
        s.put(p, 5, 3, SHADOW, "é", 3);
        let want = "\\e[24;77H\\e[37;44m\\xc3\\xa9?c\n\\e[5;3H\\e[0;40m\\xc3\\xa9  \n";
        same("cut before the last cell, ESC as `?`; then padded", &escape(&s.o.take()), want);
    }

    #[test]
    fn the_gauge_draws_only_its_new_cells() {
        // autorewritten
        let mut t = Console::new(Lines::Utf8, true, Caps::ALL, 28, 82);
        t.press("3");
        t.s.gauge_most = 99;
        let want = r"\e[12;59H 45
\e[12;23H\e[7m            \e[0;30;47m
\e[14;14Hlast update 45 bytes, the most 99 bytes                 
\e[12;17H
";
        same("from step 3 to 9", t.gauge(3, 4900), want);
        t.press("x");
        let row = "& $          #│    =                  #                         45%        │! $         &";
        same("the bar, drawn again", t.rows(12, 12).trim(), row);
        // A frame goes before the update, but only the update's 73 bytes count.
        (t.s.card_dirty, t.s.gauge_most) = (true, 40);
        t.gauge(0, 60_000);
        assert_eq!((t.s.gauge_shown, t.s.gauge_last, t.s.gauge_most), (20, 73, 73), "shown, last, most");

        for (what, shown, ms) in [("the end", 20, 60_000), ("no step", 0, 400), ("step 9", 9, 4900)] {
            same(&format!("nothing more after {what}"), t.gauge(shown, ms), "\n");
        }
        t.press("1");
        same("nothing on another card", t.gauge(0, 60_000), "\n");
        t.press("3");
        t.s.size.rows = 23;
        same("nothing where the canvas doesn't fit", t.gauge(0, 60_000), "\n");
        assert_eq!(t.s.gauge_shown, 0, "a step not drawn is still due");
    }

    #[test]
    fn the_gauge_waits_for_its_next_step() {
        // autorewritten
        let mut s = console().s;
        assert_eq!(s.gauge_wait(), None, "on the dialog");
        s.show(2);
        (s.gauge_shown, s.gauge_last, s.gauge_most) = (2, 31, 38);
        let third = s.gauge_start + Duration::from_millis(1500);
        let left = || third.saturating_duration_since(Instant::now());
        let (most, wait, least) = (left(), s.gauge_wait().unwrap(), left());
        assert!(least <= wait && wait <= most, "{wait:?} isn't from {least:?} to {most:?}");
        s.gauge_start -= Duration::from_secs(5);
        assert_eq!(s.gauge_wait(), Some(Duration::ZERO), "overdue");

        let before = Instant::now();
        s.event(Event::Key(Key::Space, 1));
        assert!(s.gauge_start >= before, "Space starts it again");
        assert_eq!((s.gauge_shown, s.gauge_last, s.gauge_most), (0, 0, 0), "shown, last, most");
        s.gauge_shown = 20;
        assert_eq!(s.gauge_wait(), None, "at the end");

        // Nothing is drawn on a terminal too small, so nothing is waited for.
        s.show(2);
        s.gauge_start -= Duration::from_secs(5);
        for (rows, wait) in [(23, None), (24, Some(Duration::ZERO))] {
            s.event(Event::Resize(Size { rows, cols: 80, assumed: false }));
            assert_eq!(s.gauge_wait(), wait, "overdue, on {rows} rows");
        }
        s.update();
        assert!(s.gauge_shown >= 10, "big again, it goes on: {}", s.gauge_shown);
    }

    #[test]
    fn what_each_card_makes_of_its_keys() {
        // autorewritten
        let mut t = console();
        for (keys, row, want, cursor) in [
            ("Tab", 13, "<  OK  >   @< Back >#", "13;44"),
            ("Tab", 13, "@<  OK  >#   < Back >", "13;33"),
            ("Left Up Down Space BS x Enter", 14, "pressed Back", "13;44"),
            ("Right Enter", 14, "pressed OK", "13;33"),
            ("Esc", 14, "Esc: Back", "13;33"),
            ("1", 14, "", "13;33"),
            ("2", 7, "Five items in a list three rows high: Up and Down.", "9;17"),
            ("0", 8, "┌────────────────────────────────────────────────┐", "9;17"),
            ("5", 12, "└────────────────────────────────────────────────┘", "9;17"),
            ("Down Enter", 14, "chose item 2", "9;17"),
            ("3", 7, "0 to 100% over 10 s, twice a second. Space starts again.", "10;16"),
            ("Enter", 9, "Copying files back", "10;16"),
            ("Up", 12, "last update 0 bytes, the most 0 bytes", "10;16"),
            ("4", 7, "Type: one * a key, Backspace removes one.", "10;24"),
            ("a é", 8, "Enter shows the count; Esc or Tab leaves the field.", "10;26"),
            ("Space 1 q x BS", 10, "Password: @*****                                   #", "10;29"),
            ("BS BS BS BS BS BS b Up", 10, "Password: @*                                       #", "10;25"),
            ("c Esc BS Space", 10, "Password: **______________________________________", "10;26"),
            ("Tab Enter", 14, "count typed: 2", "10;24"),
        ] {
            t.after(keys, row, want);
            assert_eq!(t.sent.lines().last(), Some(&*format!("\\e[{cursor}H")), "the cursor after {keys}");
        }
        t.s.pw_count = 1023;
        t.after("a a", 10, "Password: @*************************************** #");
        assert_eq!(t.sent.lines().last(), Some("\\e[10;63H"), "the cursor in the full field");
        t.after("Enter", 14, "count typed: 1024");
    }

    #[test]
    fn the_list_scrolls_with_markers() {
        // autorewritten
        let mut t = console();
        t.press("2 Up");
        for (keys, want) in [
            ("Down", ["item 1   the first of five", "@item 2   the second", "v more below"]),
            ("Down", ["^ more above", "@item 3   the third", "v more below"]),
            ("Down", ["^ more above", "@item 4   the fourth", "item 5   the last"]),
            ("Down Down", ["^ more above", "item 4   the fourth", "@item 5   the last"]),
            ("Up Up Up", ["^ more above", "@item 2   the second", "v more below"]),
            ("Up Up", ["@item 1   the first of five", "item 2   the second", "v more below"]),
        ] {
            t.press(keys);
            let got = [9, 10, 11].map(|row| t.row(row, 2).trim_end_matches([' ', '#']).to_string());
            assert_eq!(got, want, "after {keys}");
        }
    }

    #[test]
    fn the_lines_above_the_card() {
        // autorewritten
        let mut t = console();
        t.after("n", 1, "BackOtter rescue                                     spike: card 2 of 4, a list");
        t.after("N", 1, "BackOtter rescue                                    spike: card 3 of 4, a gauge");
        t.after("l", 2, "lines dec | colour on | sgr joined | cursor hide | clear 2J");
        t.after("L c", 2, "lines ascii | colour off | sgr joined | cursor hide | clear 2J");
        t.after("j h e", 2, "lines ascii | colour off | sgr one-each | cursor park | clear spaces");
        t.after("l C H E", 2, "lines utf8 | colour on | sgr one-each | cursor hide | clear 2J");
        t.after("J", 2, "lines utf8 | colour on | sgr joined | cursor hide | clear 2J");
        t.after("n", 1, "BackOtter rescue                                 spike: card 4 of 4, a password");
    }

    #[test]
    fn the_lines_under_the_card() {
        // autorewritten
        let mut t = console();
        t.after("x a é d f g i k m o p r s t u v w Y", 19, "keys: é d f g i k m o p r s t u v w Y");
        let cut = format!("keys: nter {}é", "Enter ".repeat(11));
        t.after(&("Enter ".repeat(15) + "é"), 19, &cut);
        // What comes in one read with the Esc is no command.
        let log = "keys: 4 * Esc * * Up * Tab * Tab * Esc Enter * Esc n";
        t.after("4 a+Esc+q+Space+Up+3 Tab n Tab+c Esc+Enter+b Esc n", 19, log);
        assert_eq!((t.s.card, t.s.pw_count, t.s.o.colour), (0, 3, true), "card, count, colour");
        t.press("4 Esc 4");
        t.after("z", 24, "typing: any key | Backspace | Enter: the count | Esc or Tab: leave the field");
        assert_eq!(t.s.pw_count, 4, "typed in the field again");
        t.after("Esc", 24, "1-4 n: card | l: lines | c: colour | j: sgr | h: cursor | e: clear | q: quit");
        t.s.size.assumed = true;
        t.after("x", 20, "size 0x0 (or unknown), taken as 80x24");
    }

    /// The bytes not yet sent stay, the cursor is shown while it still can
    /// be, and nothing is taken as known of the terminal.
    #[test]
    fn a_new_profile_goes_on_where_the_old_one_was() {
        let mut s = Console::new(Lines::Dec, true, Caps::ALL, 24, 80).s;
        s.o.glyph(Glyph::Vert);
        s.event(Event::Key(Key::Char('h'), 1));
        s.update();
        let (sent, want) = (escape(&s.o.take()), "\\e(0x\\e[?25h\\e(B\\e[0m\\e[2J\n\\e[1;1H\\e[37;44m ");
        assert!(sent.starts_with(want), "no {want:?} at the start of {sent}");
    }

    #[test]
    fn what_ends_it() {
        let mut s = console().s;
        for (e, status) in [(Event::Tick, None), (Event::Signal(15), Some(143)), (Event::Hangup, Some(0))] {
            assert_eq!(s.event(e), status, "{e:?}");
        }
        for c in ['q', 'Q'] {
            assert_eq!(s.event(Event::Key(Key::Char(c), 1)), Some(0), "{c}");
        }
    }
}
