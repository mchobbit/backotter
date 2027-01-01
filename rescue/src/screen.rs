//! The screen buffer: cells, the 80x24 canvas, and diffed redraw
//! (docs/design/rescue-tui.md, "Screen buffer and redraw").
//!
//! - A cell is a character or a line glyph, and its attributes.  Widgets
//!   draw into a `Canvas` and never touch the terminal; text goes in only
//!   as `Clean`, so an unsanitised string can't reach the screen.
//! - `Screen` keeps what is on the terminal and, for each frame, sends
//!   only the runs of cells that changed: a move, the attribute changes and
//!   the glyphs, with DEC's charset switched only around line glyphs.  On
//!   a slow serial line (9600 baud, as an older DragonFly stick's) that is
//!   what makes the screen usable.
//! - A full redraw at the start, after a resize or a profile change, and
//!   whenever the caller says (each new dialog, and every `refresh_s`).
//! - The canvas is centred on a bigger terminal, the margin filled with
//!   the background.  The terminal's last cell is never written, so no
//!   console scrolls.
//! - `Canvas::dump` is the golden-screen form: the glyph rows, then the
//!   attribute rows, then a legend of the letters.

use crate::term::out::{Attr, Caps, Colour, Glyph, Lines, Out};
use crate::term::tty::Size;
use crate::text::{self, Clean};

pub const ROWS: u16 = 24;
pub const COLS: u16 = 80;

/// Whiptail's palette: white on blue behind, black on grey dialogs, a
/// black shadow.  Focus is reverse and bold (`Attr::focus`), in colour
/// and in mono.  RT3 saw it on every console; in mono, and on NetBSD's
/// genfb in colour, the bold can make the focus low contrast (open
/// question 6 in the plan).
pub const BACKGROUND: Attr = Attr::colours(Colour::White, Colour::Blue);
pub const DIALOG: Attr = Attr::colours(Colour::Black, Colour::White);
pub const SHADOW: Attr = Attr {
    fg: None,
    bg: Some(Colour::Black),
    bold: false,
    reverse: false,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ch {
    /// A character of a `Clean` (one cell wide), or a space.
    Text(char),
    Line(Glyph),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: Ch,
    pub attr: Attr,
}

impl Cell {
    pub const fn blank(attr: Attr) -> Cell {
        Cell {
            ch: Ch::Text(' '),
            attr,
        }
    }
}

/// A grid of cells, rows and columns from 0.  Drawing off its edge is
/// clipped.  `cursor` is where the cursor goes when the console can't
/// hide it: the focused field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canvas {
    rows: u16,
    cols: u16,
    /// Row by row.
    cells: Vec<Cell>,
    pub cursor: Option<(u16, u16)>,
}

impl Canvas {
    pub fn new(rows: u16, cols: u16, attr: Attr) -> Canvas {
        Canvas {
            rows,
            cols,
            cells: vec![Cell::blank(attr); usize::from(rows) * usize::from(cols)],
            cursor: None,
        }
    }

    /// The 80x24 canvas, all background.
    pub fn standard() -> Canvas {
        Canvas::new(ROWS, COLS, BACKGROUND)
    }

    pub fn rows(&self) -> u16 {
        self.rows
    }

    pub fn cols(&self) -> u16 {
        self.cols
    }

    /// Where a cell is in `cells`; None off the edge.
    fn idx(&self, row: u16, col: u16) -> Option<usize> {
        (row < self.rows && col < self.cols)
            .then(|| usize::from(row) * usize::from(self.cols) + usize::from(col))
    }

    pub fn get(&self, row: u16, col: u16) -> Option<Cell> {
        self.idx(row, col).map(|i| self.cells[i])
    }

    fn set(&mut self, row: u16, col: u16, ch: Ch, attr: Attr) {
        if let Some(i) = self.idx(row, col) {
            self.cells[i] = Cell { ch, attr };
        }
    }

    /// The same character or line glyph over `h` rows and `w` columns.
    fn draw(&mut self, row: u16, col: u16, h: u16, w: u16, ch: Ch, attr: Attr) {
        for r in row..row.saturating_add(h) {
            for c in col..col.saturating_add(w) {
                self.set(r, c, ch, attr);
            }
        }
    }

    /// Spaces over `h` rows and `w` columns.
    pub fn fill(&mut self, row: u16, col: u16, h: u16, w: u16, attr: Attr) {
        self.draw(row, col, h, w, Ch::Text(' '), attr);
    }

    /// Text at (`row`, `col`), up to its first newline (the rest is
    /// another line, the caller's to place).  Returns the cells written,
    /// counted off the bottom edge too.
    pub fn text(&mut self, row: u16, col: u16, t: &Clean, attr: Attr) -> u16 {
        let mut n = 0;
        for (c, ch) in (col..self.cols).zip(t.chars().take_while(|&ch| ch != '\n')) {
            self.set(row, c, Ch::Text(ch), attr);
            n += 1;
        }
        n
    }

    /// Text in exactly `w` cells: padded with spaces, or cut with `>`.
    pub fn text_in(&mut self, row: u16, col: u16, w: u16, t: &Clean, attr: Attr) {
        let first = t.lines().into_iter().next().unwrap_or_default();
        let n = self.text(row, col, &first.truncate(usize::from(w)), attr);
        self.fill(row, col + n, 1, w - n, attr);
    }

    /// `n` line glyphs across.
    pub fn hline(&mut self, row: u16, col: u16, n: u16, g: Glyph, attr: Attr) {
        self.draw(row, col, 1, n, Ch::Line(g), attr);
    }

    /// `n` line glyphs down.
    pub fn vline(&mut self, row: u16, col: u16, n: u16, g: Glyph, attr: Attr) {
        self.draw(row, col, n, 1, Ch::Line(g), attr);
    }

    pub fn glyph(&mut self, row: u16, col: u16, g: Glyph, attr: Attr) {
        self.set(row, col, Ch::Line(g), attr);
    }

    /// A box `h` x `w` with its inside blank, all in `attr`.  Nothing is
    /// drawn when it is too small for its four corners.
    pub fn frame(&mut self, row: u16, col: u16, h: u16, w: u16, attr: Attr) {
        // autorewritten
        if h < 2 || w < 2 {
            return;
        }
        let (bottom, right) = (row + h - 1, col + w - 1);
        self.glyph(row, col, Glyph::TopLeft, attr);
        self.hline(row, col + 1, w - 2, Glyph::Horiz, attr);
        self.glyph(row, right, Glyph::TopRight, attr);
        self.vline(row + 1, col, h - 2, Glyph::Vert, attr);
        self.fill(row + 1, col + 1, h - 2, w - 2, attr);
        self.vline(row + 1, right, h - 2, Glyph::Vert, attr);
        self.glyph(bottom, col, Glyph::BottomLeft, attr);
        self.hline(bottom, col + 1, w - 2, Glyph::Horiz, attr);
        self.glyph(bottom, right, Glyph::BottomRight, attr);
    }

    /// New attributes over an area, the glyphs kept: a shadow, or focus
    /// moved to a row.
    pub fn recolour(&mut self, row: u16, col: u16, h: u16, w: u16, attr: Attr) {
        for r in row..row.saturating_add(h) {
            for c in col..col.saturating_add(w) {
                if let Some(i) = self.idx(r, c) {
                    self.cells[i].attr = attr;
                }
            }
        }
    }

    /// A shadow one column right and one row down of the box at (`row`,
    /// `col`), `h` x `w`.  Colour only: in mono it shows as nothing.
    pub fn shadow(&mut self, row: u16, col: u16, h: u16, w: u16) {
        self.recolour(row + 1, col + w, h, 1, SHADOW);
        self.recolour(row + h, col + 1, 1, w, SHADOW);
    }

    /// The golden-screen form, as a profile shows it: one line per row of
    /// glyphs (DEC's line glyphs drawn as UTF-8's, which look the same,
    /// ASCII's as `+-|`; characters as `text::shown` lets them through),
    /// a blank line, one line per row of attribute letters (as sent: no
    /// colours in mono), a blank line, and a legend of the letters used.
    pub fn dump(&self, lines: Lines, colour: bool) -> String {
        // autorewritten
        let cols = usize::from(self.cols);
        let mut glyphs = String::new();
        let mut letters = String::new();
        let mut used = Vec::new(); // for the legend
        for r in 0..usize::from(self.rows) {
            for cell in &self.cells[r * cols..][..cols] {
                glyphs.push(match cell.ch {
                    Ch::Text(ch) => text::shown(ch, lines),
                    Ch::Line(g) if lines == Lines::Ascii => char::from(g.ascii()),
                    Ch::Line(g) => g.utf8(),
                });
                let sent = if colour {
                    cell.attr
                } else {
                    Attr {
                        fg: None,
                        bg: None,
                        ..cell.attr
                    }
                };
                letters.push(letter(sent, &mut used));
            }
            glyphs.push('\n');
            letters.push('\n');
        }
        used.sort_by_key(|&(l, _)| l);
        let mut dump = format!("{glyphs}\n{letters}\n");
        for (l, a) in used {
            dump.push_str(&format!("{l} {}\n", sgr(a)));
        }
        dump
    }
}

/// The attribute letters of a dump.  Others get digits, in order of first
/// appearance, and the legend says what each is.
const LETTERS: &[(Attr, char)] = &[
    (Attr::PLAIN, 'p'),
    (Attr::PLAIN.focus(), 'P'),
    (Attr::PLAIN.reverse(), 'R'),
    (bold(Attr::PLAIN), 'o'),
    (BACKGROUND, 'b'),
    (BACKGROUND.focus(), 'B'),
    (DIALOG, 'd'),
    (DIALOG.focus(), 'D'),
    (DIALOG.reverse(), 'r'),
    (bold(DIALOG), 'h'),
    (SHADOW, 's'),
];

const fn bold(a: Attr) -> Attr {
    Attr { bold: true, ..a }
}

/// The letter of `a`, noted in `used` when it first appears.  After ten
/// others the digits start again at 0, and the legend has a line for each.
fn letter(a: Attr, used: &mut Vec<(char, Attr)>) -> char {
    // autorewritten
    if let Some(&(l, _)) = used.iter().find(|(_, u)| *u == a) {
        return l;
    }
    let l = match LETTERS.iter().find(|(known, _)| *known == a) {
        Some(&(_, l)) => l,
        None => {
            let others = used.iter().filter(|(l, _)| l.is_ascii_digit()).count();
            char::from(b'0' + (others % 10) as u8)
        }
    };
    used.push((l, a));
    l
}

/// An attribute as SGR parameters, as `Out` sends it in full.
pub fn sgr(a: Attr) -> String {
    // autorewritten
    let mut s = String::from("0");
    if a.bold {
        s.push_str(";1");
    }
    if a.reverse {
        s.push_str(";7");
    }
    if let Some(fg) = a.fg {
        s.push_str(&format!(";{}", 30 + fg as u8));
    }
    if let Some(bg) = a.bg {
        s.push_str(&format!(";{}", 40 + bg as u8));
    }
    s
}

/// Unchanged cells between two changed runs on a row that are written
/// again rather than moved over: a move is 6-8 bytes.
const JOIN_GAP: u16 = 4;

/// What is on the terminal, and the frames that bring it to a canvas.
pub struct Screen {
    out: Out,
    term: Size,
    /// The canvas on the terminal now, and where (top, left, from 0).
    /// None before the first frame.
    shown: Option<(Canvas, u16, u16)>,
    /// The next frame writes every cell, not only what changed.
    full: bool,
    /// The next full frame clears the screen first, where the console
    /// clears: the first frame, after a resize, and after something else
    /// wrote to the terminal.  The terminal's last cell is never written,
    /// so only a clear empties it.  Where the console doesn't clear, that
    /// one cell may keep what was there.
    wipe: bool,
    /// The cursor's place, from 1; None when unknown (after the last
    /// column, or before the first frame).
    at: Option<(u16, u16)>,
    /// The attributes of the terminal around a smaller canvas.  A change
    /// shows at the next full frame.
    pub margin: Attr,
}

impl Screen {
    pub fn new(lines: Lines, colour: bool, caps: Caps, term: Size) -> Screen {
        // autorewritten
        Screen {
            out: Out::new(lines, colour, caps),
            term,
            shown: None,
            full: true,
            wipe: true,
            at: None,
            margin: BACKGROUND,
        }
    }

    pub fn lines(&self) -> Lines {
        self.out.lines
    }

    pub fn colour(&self) -> bool {
        self.out.colour
    }

    pub fn caps(&self) -> Caps {
        self.out.caps
    }

    pub fn size(&self) -> Size {
        self.term
    }

    /// A new profile: the next frame is a full one.  A cursor the old
    /// caps hid is shown first when the new ones don't hide it, or it
    /// would stay hidden after exit too.
    pub fn set_profile(&mut self, lines: Lines, colour: bool, caps: Caps) {
        if self.out.caps.hide_cursor && !caps.hide_cursor {
            self.out.show_cursor();
        }
        // What the old `Out` had to say goes out with the next frame.
        let pending = self.out.take();
        self.out = Out::new(lines, colour, caps);
        self.out.buf = pending;
        self.full = true;
    }

    /// The terminal's size now; a change means a full redraw.
    pub fn resize(&mut self, s: Size) {
        if s != self.term {
            self.term = s;
            self.full = true;
            self.wipe = true;
        }
    }

    /// The next frame is a full one: a new dialog, or the periodic
    /// redraw.
    pub fn invalidate(&mut self) {
        self.full = true;
    }

    /// Something else wrote to the terminal (a child's output, a kernel
    /// message): the next frame is a full one, and clears the screen
    /// first where the console clears.
    pub fn written_over(&mut self) {
        self.full = true;
        self.wipe = true;
    }

    /// Whether the next frame is a full one (the runner's periodic
    /// redraw counts from it).
    pub fn pending_full(&self) -> bool {
        self.full
    }

    /// Whether a canvas of `rows` x `cols` fits the terminal.
    pub fn fits(&self, rows: u16, cols: u16) -> bool {
        self.term.rows >= rows && self.term.cols >= cols
    }

    /// Where a canvas goes: centred, or at the top left when it doesn't
    /// fit (and is clipped).
    fn place(&self, c: &Canvas) -> (u16, u16) {
        (
            self.term.rows.saturating_sub(c.rows) / 2,
            self.term.cols.saturating_sub(c.cols) / 2,
        )
    }

    /// The terminal's last cell, from 1, which is never written.
    fn last(&self) -> (u16, u16) {
        (self.term.rows, self.term.cols)
    }

    fn goto(&mut self, row: u16, col: u16) {
        if self.at != Some((row, col)) {
            self.out.move_to(row, col);
            self.at = Some((row, col));
        }
    }

    /// One cell at the cursor, which is at (`row`, `col`).
    fn put(&mut self, row: u16, col: u16, cell: Cell) {
        // autoreviewed: original kept
        if (row, col) == self.last() {
            // Skipped; the cursor stays, so the next write moves.
            self.at = None;
            return;
        }
        let want = self.out.effective(cell.attr);
        // A space looks the same in any foreground and in bold: keep the
        // attributes the terminal has, when only those differ.
        let same_look = cell.ch == Ch::Text(' ')
            && self
                .out
                .current()
                .is_some_and(|c| c.bg == want.bg && c.reverse == want.reverse && !want.reverse);
        if !same_look {
            self.out.attr(want);
        }
        match cell.ch {
            Ch::Text(c) => self.out.char(c),
            Ch::Line(g) => self.out.glyph(g),
        }
        self.at = (col < self.term.cols).then_some((row, col + 1));
    }

    /// The bytes that bring the terminal to `want`.  Empty when nothing
    /// changed.
    pub fn frame(&mut self, want: &Canvas) -> Vec<u8> {
        // autoreviewed: original kept
        let (top, left) = self.place(want);
        let same_place = matches!(&self.shown, Some((c, t, l)) if c.rows == want.rows && c.cols == want.cols && *t == top && *l == left);
        if self.full || !same_place {
            self.full_frame(want, top, left);
        } else if let Some((old, _, _)) = self.shown.take() {
            self.diff_frame(&old, want, top, left);
        }
        if !self.out.caps.hide_cursor {
            if let Some((r, c)) = want.cursor {
                if r < want.rows
                    && c < want.cols
                    && top + r < self.term.rows
                    && left + c < self.term.cols
                {
                    self.goto(top + r + 1, left + c + 1);
                }
            }
        }
        self.out.end();
        self.shown = Some((want.clone(), top, left));
        self.full = false;
        self.wipe = false;
        self.out.take()
    }

    fn full_frame(&mut self, want: &Canvas, top: u16, left: u16) {
        // autoreviewed: original kept
        // Something else may have written: send everything in full.
        self.out.forget();
        self.at = None;
        self.out.hide_cursor();
        let (rows, cols) = (self.term.rows, self.term.cols);
        let margins = rows > want.rows || cols > want.cols;
        // ESC [ 2 J clears in whatever background a console uses, so the
        // margin is left to it only when the margin is plain; else the
        // margin is spaces.  A wipe clears too, whatever the margin, and
        // every cell is written again but the last, which keeps the
        // console's clear colour.
        let plain_margin = margins && self.out.effective(self.margin) == Attr::PLAIN;
        let sent_clear = (self.wipe || plain_margin) && self.out.clear();
        if sent_clear {
            self.at = None;
        }
        let cleared = sent_clear && plain_margin;
        let margin = Cell::blank(self.margin);
        for r in 0..rows {
            let in_rows = r >= top && r - top < want.rows;
            if !in_rows && cleared {
                continue;
            }
            let (from, to) = if cleared {
                (left, (left + want.cols).min(cols))
            } else {
                (0, cols)
            };
            if from >= to {
                continue;
            }
            self.goto(r + 1, from + 1);
            for c in from..to {
                let in_cols = c >= left && c - left < want.cols;
                let cell = match (in_rows && in_cols)
                    .then(|| want.get(r - top, c - left))
                    .flatten()
                {
                    Some(cell) => cell,
                    None => margin,
                };
                self.put(r + 1, c + 1, cell);
            }
        }
    }

    /// Whether two cells look the same on this profile: the same glyph in
    /// the same attributes as sent, or spaces with the same background
    /// and no reverse (a space shows no foreground and no bold).
    fn looks_same(&self, a: Option<Cell>, b: Option<Cell>) -> bool {
        let (Some(a), Some(b)) = (a, b) else {
            return a == b;
        };
        let (x, y) = (self.out.effective(a.attr), self.out.effective(b.attr));
        a.ch == b.ch
            && (x == y || (a.ch == Ch::Text(' ') && x.bg == y.bg && !x.reverse && !y.reverse))
    }

    fn diff_frame(&mut self, old: &Canvas, want: &Canvas, top: u16, left: u16) {
        // autoreviewed: original kept
        for r in 0..want.rows.min(self.term.rows.saturating_sub(top)) {
            let cols = want.cols.min(self.term.cols.saturating_sub(left));
            let changed = |s: &Screen, c: u16| !s.looks_same(old.get(r, c), want.get(r, c));
            let mut c = 0;
            while c < cols {
                if !changed(self, c) {
                    c += 1;
                    continue;
                }
                // A run: changed cells, joined across short gaps.
                let start = c;
                let mut end = c + 1;
                let mut gap = 0;
                let mut i = end;
                while i < cols {
                    if changed(self, i) {
                        end = i + 1;
                        gap = 0;
                    } else {
                        gap += 1;
                        if gap > JOIN_GAP {
                            break;
                        }
                    }
                    i += 1;
                }
                self.goto(top + r + 1, left + start + 1);
                for k in start..end {
                    if let Some(cell) = want.get(r, k) {
                        self.put(top + r + 1, left + k + 1, cell);
                    }
                }
                c = end;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Checker, Rng, Rules};

    const S80: Size = size(24, 80);
    const RED_ON_GREEN: Attr = Attr::colours(Colour::Red, Colour::Green);

    const fn size(rows: u16, cols: u16) -> Size {
        Size {
            rows,
            cols,
            assumed: false,
        }
    }

    fn ours(s: &str) -> Clean {
        Clean::ours(s)
    }

    /// A checker for a new terminal of the screen's size and profile.
    fn checker(scr: &Screen) -> Checker {
        Checker::new(Rules {
            lines: scr.lines(),
            colour: scr.colour(),
            caps: scr.caps(),
            rows: scr.size().rows,
            cols: scr.size().cols,
        })
    }

    fn checked(scr: &Screen, frames: &[&[u8]]) {
        let mut ck = checker(scr);
        for f in frames {
            ck.feed(f);
        }
        assert_eq!(ck.result(), Ok(()));
    }

    /// The next frame as text, `\e` for ESC: a mismatch can be read.
    fn sent(s: &mut Screen, c: &Canvas) -> String {
        String::from_utf8(s.frame(c))
            .unwrap()
            .replace('\x1b', "\\e")
    }

    fn has_clear(f: &[u8]) -> bool {
        f.windows(4).any(|w| w == b"\x1b[2J")
    }

    /// The glyph rows of a plain canvas after `draw`.
    fn drawn(rows: u16, cols: u16, draw: impl Fn(&mut Canvas)) -> String {
        let mut c = Canvas::new(rows, cols, Attr::PLAIN);
        draw(&mut c);
        let dump = c.dump(Lines::Ascii, true);
        dump[..usize::from(rows) * usize::from(cols + 1)].to_string()
    }

    // The canvas.

    #[test]
    fn canvas_drawing_clips_and_pads() {
        // autorewritten
        let mut c = Canvas::new(3, 10, Attr::PLAIN);
        assert_eq!((c.rows(), c.cols(), c.cursor), (3, 10, None));
        assert_eq!(c.text(0, 7, &ours("abcdef"), DIALOG), 3);
        c.text_in(1, 0, 5, &ours("toolong"), DIALOG);
        c.text_in(2, 0, 5, &ours("ab"), DIALOG);
        c.frame(0, 0, 0, 5, DIALOG);
        c.hline(5, 0, 3, Glyph::Horiz, DIALOG);
        c.vline(0, 10, 3, Glyph::Vert, DIALOG);
        c.glyph(3, 0, Glyph::Vert, DIALOG);
        let d = c.dump(Lines::Utf8, true);
        assert!(d.starts_with("       abc\ntool>     \nab        \n"), "{d}");
        assert_eq!(c.get(2, 4), Some(Cell::blank(DIALOG)));
        assert_eq!(c.get(2, 5), Some(Cell::blank(Attr::PLAIN)));
        assert_eq!((c.get(3, 0), c.get(0, 10)), (None, None));
    }

    #[test]
    fn text_stops_at_a_newline_and_counts_off_the_bottom_too() {
        // autorewritten
        let mut c = Canvas::new(2, 5, BACKGROUND);
        assert_eq!(c.text(0, 1, &ours("ab\ncd"), DIALOG), 2);
        assert_eq!(c.text(0, 0, &ours("\nab"), DIALOG), 0);
        assert!(c.dump(Lines::Ascii, true).starts_with(" ab  \n     \n"));
        let before = c.clone();
        assert_eq!(c.text(9, 0, &ours("abc"), DIALOG), 3);
        assert_eq!(c.text(9, 3, &ours("abc"), DIALOG), 2);
        assert_eq!(c.text(0, 5, &ours("abc"), DIALOG), 0);
        assert_eq!(c.text(0, u16::MAX, &ours("abc"), DIALOG), 0);
        assert_eq!(c, before);
    }

    #[test]
    fn text_in_cuts_to_its_width_before_the_edge_clips() {
        // autorewritten
        let text_in = |col, w, t: &str| drawn(1, 6, |c| c.text_in(0, col, w, &ours(t), DIALOG));
        assert_eq!(text_in(0, 4, "abcdef"), "abc> \u{20}\n");
        assert_eq!(text_in(4, 4, "abcdef"), "    ab\n");
        assert_eq!(text_in(0, 6, "abcdef"), "abcdef\n");
        assert_eq!(text_in(0, 6, "ab\ncdefgh"), "ab    \n");
        assert_eq!(text_in(0, 0, "abc"), "      \n");
        // Padded to exactly `w`, over what was there.
        let mut c = Canvas::new(1, 6, BACKGROUND);
        c.text(0, 0, &ours("xxxxxx"), BACKGROUND);
        c.text_in(0, 1, 3, &ours("a"), DIALOG);
        let d = c.dump(Lines::Ascii, true);
        assert!(d.starts_with("xa  xx\n\nbdddbb\n"), "{d}");
    }

    #[test]
    fn frames_of_every_small_size() {
        // autorewritten
        let frame = |h, w| {
            drawn(3, 4, |c| {
                c.text(1, 1, &ours("xx"), DIALOG);
                c.frame(0, 0, h, w, DIALOG);
            })
        };
        let untouched = "    \n xx \n    \n";
        for (h, w) in [(0, 0), (0, 4), (1, 4), (3, 0), (3, 1)] {
            assert_eq!(frame(h, w), untouched, "{h}x{w}");
        }
        assert_eq!(frame(2, 2), "++  \n++x \n    \n");
        assert_eq!(frame(3, 4), "+--+\n|  |\n+--+\n");
        // Clipped on the right and at the bottom.
        assert_eq!(frame(4, 5), "+---\n|   \n|   \n");
        let mut c = Canvas::new(3, 3, BACKGROUND);
        c.frame(0, 0, 3, 3, DIALOG);
        let d = c.dump(Lines::Utf8, true);
        assert!(d.starts_with("┌─┐\n│ │\n└─┘\n\nddd\nddd\nddd\n"), "{d}");
    }

    #[test]
    fn a_shadow_is_one_right_and_one_down() {
        // autorewritten
        let shadow = |h, w| {
            let mut c = Canvas::new(4, 6, BACKGROUND);
            c.text(2, 0, &ours("abcdef"), BACKGROUND);
            c.shadow(0, 0, h, w);
            let d = c.dump(Lines::Ascii, true);
            assert!(d.contains("\nabcdef\n"), "the glyphs stay: {d}");
            d.split("\n\n").nth(1).unwrap().to_string()
        };
        assert_eq!(shadow(2, 4), "bbbbbb\nbbbbsb\nbssssb\nbbbbbb");
        // Clipped, and with no height or no width still the other strip.
        assert_eq!(shadow(4, 5), "bbbbbb\nbbbbbs\nbbbbbs\nbbbbbs");
        assert_eq!(shadow(0, 2), "bssbbb\nbbbbbb\nbbbbbb\nbbbbbb");
        assert_eq!(shadow(2, 0), "bbbbbb\nsbbbbb\nsbbbbb\nbbbbbb");
    }

    #[test]
    fn huge_sizes_reach_the_edge_and_no_further() {
        // autorewritten
        const MAX: u16 = u16::MAX;
        let mut c = Canvas::new(2, 3, BACKGROUND);
        c.cursor = Some((1, 1));
        c.fill(1, 1, 1, MAX, DIALOG);
        c.fill(0, 2, MAX, 1, SHADOW);
        c.recolour(1, 1, MAX, 1, SHADOW);
        c.recolour(0, 0, 1, MAX, DIALOG);
        c.hline(0, 1, MAX, Glyph::Horiz, DIALOG);
        c.vline(1, 0, MAX, Glyph::Vert, DIALOG);
        let d = c.dump(Lines::Ascii, true);
        assert!(d.starts_with(" --\n|  \n\nddd\ndss\n"), "{d}");
        let before = c.clone();
        c.fill(MAX, MAX, MAX, MAX, SHADOW);
        c.recolour(MAX, 0, MAX, MAX, SHADOW);
        c.recolour(0, MAX, MAX, MAX, SHADOW);
        c.hline(0, MAX, MAX, Glyph::Vert, SHADOW);
        c.vline(MAX, 0, MAX, Glyph::Vert, SHADOW);
        c.text_in(0, MAX, MAX, &ours("abc"), SHADOW);
        assert_eq!(c, before, "nor is the cursor anyone else's");
    }

    // The dump.

    #[test]
    fn dump_letters_and_legend() {
        // autorewritten
        let mut c = Canvas::new(2, 6, BACKGROUND);
        c.frame(0, 0, 2, 4, DIALOG);
        c.recolour(0, 4, 1, 1, DIALOG.focus());
        c.recolour(1, 4, 1, 1, RED_ON_GREEN);
        c.recolour(0, 5, 2, 1, SHADOW);
        assert_eq!(
            c.dump(Lines::Ascii, true),
            "+--+  \n+--+  \n\nddddDs\ndddd0s\n\n0 0;31;42\nD 0;1;7;30;47\nd 0;30;47\ns 0;40\n"
        );
        assert_eq!(
            c.dump(Lines::Ascii, false),
            "+--+  \n+--+  \n\nppppPp\npppppp\n\nP 0;1;7\np 0\n"
        );
    }

    #[test]
    fn every_named_attribute_has_its_letter() {
        // autorewritten
        let bold = |a| Attr { bold: true, ..a };
        let named = [
            (Attr::PLAIN, 'p'),
            (Attr::PLAIN.focus(), 'P'),
            (Attr::PLAIN.reverse(), 'R'),
            (bold(Attr::PLAIN), 'o'),
            (BACKGROUND, 'b'),
            (BACKGROUND.focus(), 'B'),
            (DIALOG, 'd'),
            (DIALOG.focus(), 'D'),
            (DIALOG.reverse(), 'r'),
            (bold(DIALOG), 'h'),
            (SHADOW, 's'),
        ];
        for (attr, letter) in named {
            let d = Canvas::new(1, 1, attr).dump(Lines::Ascii, true);
            assert_eq!(d, format!(" \n\n{letter}\n\n{letter} {}\n", sgr(attr)));
        }
    }

    /// After 9 comes 0 again: two legend lines of one digit, the first
    /// seen first.
    #[test]
    fn other_attributes_get_digits_by_first_appearance() {
        // autorewritten
        use Colour::{Blue, Green, Magenta, Red, White, Yellow};
        let mut c = Canvas::new(2, 7, BACKGROUND);
        for (row, bg) in [(0, Green), (1, Red)] {
            for (col, fg) in (0..).zip([White, Red, Green, Yellow, Blue, Magenta]) {
                c.recolour(row, col, 1, 1, Attr::colours(fg, bg));
            }
        }
        c.recolour(1, 6, 1, 1, Attr::colours(Red, Green));
        let d = c.dump(Lines::Ascii, true);
        let (_, letters) = d.split_once("\n\n").unwrap();
        assert_eq!(
            letters,
            "012345b\n6789011\n\n\
             0 0;37;42\n0 0;34;41\n1 0;31;42\n1 0;35;41\n2 0;32;42\n3 0;33;42\n4 0;34;42\n\
             5 0;35;42\n6 0;37;41\n7 0;31;41\n8 0;32;41\n9 0;33;41\nb 0;37;44\n"
        );
    }

    #[test]
    fn dumps_per_line_style_and_of_nothing() {
        // autorewritten
        let mut c = Canvas::new(1, 3, Attr::PLAIN);
        c.glyph(0, 0, Glyph::TeeLeft, Attr::PLAIN);
        c.text(0, 1, &ours("é|"), Attr::PLAIN);
        for (lines, row) in [
            (Lines::Utf8, "├é|"),
            (Lines::Dec, "├?|"),
            (Lines::Ascii, "+?|"),
        ] {
            assert_eq!(c.dump(lines, true), format!("{row}\n\nppp\n\np 0\n"));
        }
        let empty = |rows, cols| Canvas::new(rows, cols, DIALOG).dump(Lines::Utf8, true);
        assert_eq!(empty(0, 0), "\n\n");
        assert_eq!(empty(0, 2), "\n\n");
        assert_eq!(empty(2, 0), "\n\n\n\n\n\n");
    }

    #[test]
    fn sgr_parameters_in_out_s_order() {
        // autorewritten
        assert_eq!(sgr(Attr::PLAIN), "0");
        assert_eq!(sgr(RED_ON_GREEN.focus()), "0;1;7;31;42");
        assert_eq!(sgr(SHADOW.reverse()), "0;7;40");
        let bold_white = Attr {
            fg: Some(Colour::White),
            bold: true,
            ..Attr::PLAIN
        };
        assert_eq!(sgr(bold_white), "0;1;37");
    }

    // What a frame sends when little changed.

    #[test]
    fn one_changed_cell_is_one_move_and_one_byte() {
        let mut s = Screen::new(Lines::Utf8, true, Caps::ALL, S80);
        let mut c = Canvas::standard();
        let first = s.frame(&c);
        c.text(5, 10, &ours("x"), BACKGROUND);
        let d = s.frame(&c);
        assert_eq!(d, b"\x1b[6;11Hx");
        assert!(s.frame(&c).is_empty(), "nothing changed, nothing sent");
        checked(&s, &[&first, &d]);
    }

    #[test]
    fn close_changes_are_joined_and_far_ones_moved_to() {
        // autorewritten
        let mut s = Screen::new(Lines::Ascii, true, Caps::ALL, S80);
        let mut c = Canvas::standard();
        s.frame(&c);
        for (col, t) in [(0, "a"), (3, "b"), (40, "c")] {
            c.text(0, col, &ours(t), BACKGROUND);
        }
        assert_eq!(sent(&mut s, &c), "\\e[1;1Ha  b\\e[1;41Hc");
        // Four unchanged cells between are written again, five are not.
        for (col, t) in [(10, "d"), (15, "e"), (21, "f")] {
            c.text(1, col, &ours(t), BACKGROUND);
        }
        assert_eq!(sent(&mut s, &c), "\\e[2;11Hd    e\\e[2;22Hf");
        // Never across rows.  After the last column the place is unknown.
        c.text(3, 79, &ours("g"), BACKGROUND);
        c.text(4, 0, &ours("h"), BACKGROUND);
        assert_eq!(sent(&mut s, &c), "\\e[4;80Hg\\e[5;1Hh");
        // The cursor is already where the next frame's change is.
        c.text(4, 1, &ours("i"), BACKGROUND);
        assert_eq!(sent(&mut s, &c), "i");
    }

    #[test]
    fn spaces_keep_the_attributes_when_only_the_foreground_differs() {
        // autorewritten
        let mut s = Screen::new(Lines::Ascii, true, Caps::ALL, S80);
        let mut c = Canvas::standard();
        s.frame(&c);
        let black_on_blue = Attr::colours(Colour::Black, Colour::Blue);
        c.fill(2, 0, 1, 3, black_on_blue);
        let bold = Attr {
            bold: true,
            ..BACKGROUND
        };
        c.fill(3, 0, 1, 3, bold);
        assert!(
            s.frame(&c).is_empty(),
            "spaces in another foreground or bold look the same"
        );
        c.text(2, 0, &ours("y"), black_on_blue);
        assert_eq!(sent(&mut s, &c), "\\e[3;1H\\e[30my");
        // Written again, such a space takes what the terminal has.
        c.text(2, 0, &ours("z z"), black_on_blue);
        c.recolour(2, 1, 1, 1, BACKGROUND);
        assert_eq!(sent(&mut s, &c), "\\e[3;1Hz z");
        // Reverse shows the foreground, so it counts.
        c.recolour(2, 1, 1, 1, black_on_blue.reverse());
        assert_eq!(sent(&mut s, &c), "\\e[3;2H\\e[7m ");
        c.recolour(2, 1, 1, 1, BACKGROUND.reverse());
        assert_eq!(sent(&mut s, &c), "\\e[3;2H\\e[37m ");
        c.recolour(2, 1, 1, 1, BACKGROUND);
        assert_eq!(sent(&mut s, &c), "\\e[3;2H\\e[0;37;44m ");
    }

    #[test]
    fn colours_never_count_in_mono() {
        let mut s = Screen::new(Lines::Ascii, false, Caps::ALL, S80);
        let mut c = Canvas::standard();
        c.text(0, 0, &ours("ab"), BACKGROUND);
        s.frame(&c);
        c.recolour(0, 0, 24, 80, DIALOG);
        assert_eq!(sent(&mut s, &c), "");
        c.recolour(0, 0, 1, 1, DIALOG.focus());
        assert_eq!(sent(&mut s, &c), "\\e[1;1H\\e[1;7ma");
    }

    /// Cells are compared as stored: two characters that ASCII shows
    /// alike are still a change, and so are `-` and the line glyph.
    #[test]
    fn a_change_the_line_style_hides_is_sent() {
        let mut s = Screen::new(Lines::Ascii, true, Caps::ALL, S80);
        let mut c = Canvas::standard();
        c.text(0, 0, &ours("é-"), BACKGROUND);
        s.frame(&c);
        c.text(0, 0, &ours("ß"), BACKGROUND);
        assert_eq!(sent(&mut s, &c), "\\e[1;1H?");
        c.glyph(0, 1, Glyph::Horiz, BACKGROUND);
        assert_eq!(sent(&mut s, &c), "-");
    }

    #[test]
    fn dec_switches_only_around_line_glyphs() {
        // autorewritten
        let mut s = Screen::new(Lines::Dec, false, Caps::ALL, S80);
        let mut c = Canvas::new(ROWS, COLS, Attr::PLAIN);
        let first = s.frame(&c);
        c.frame(1, 1, 3, 5, Attr::PLAIN);
        c.text(2, 2, &ours("a"), Attr::PLAIN);
        let f = s.frame(&c);
        assert_eq!(
            String::from_utf8_lossy(&f),
            "\x1b[2;2H\x1b(0lqqqk\x1b[3;2Hx\x1b(Ba  \x1b(0x\x1b[4;2Hmqqqj\x1b(B"
        );
        checked(&s, &[&first, &f]);
    }

    /// Only gone to: a write there would scroll some consoles.
    #[test]
    fn a_change_in_the_last_cell_alone_only_moves() {
        // autorewritten
        let mut s = Screen::new(Lines::Ascii, true, Caps::ALL, S80);
        let mut c = Canvas::standard();
        s.frame(&c);
        c.text(23, 79, &ours("x"), BACKGROUND);
        assert_eq!(sent(&mut s, &c), "\\e[24;80H");
        assert_eq!(sent(&mut s, &c), "");
        c.text(23, 78, &ours("yz"), BACKGROUND);
        assert_eq!(sent(&mut s, &c), "\\e[24;79Hy");
        // It is the terminal's last cell, not the canvas's.
        let mut s = Screen::new(Lines::Ascii, true, Caps::ALL, size(25, 80));
        s.frame(&Canvas::standard());
        assert_eq!(sent(&mut s, &c), "\\e[24;79Hyz");
    }

    // Full frames.

    #[test]
    fn a_full_frame_at_80x24_writes_every_cell_but_the_last() {
        // autorewritten
        for caps in [Caps::ALL, Caps::NONE] {
            let mut s = Screen::new(Lines::Utf8, true, caps, S80);
            let c = Canvas::standard();
            let f = s.frame(&c);
            let mut ck = checker(&s);
            ck.feed(&f);
            assert_eq!(ck.result(), Ok(()));
            assert_eq!(ck.cells, 24 * 80 - 1);
            // The first frame clears where the console clears; a full
            // redraw after it doesn't.
            assert_eq!(has_clear(&f), caps.clear);
            s.invalidate();
            assert!(!has_clear(&s.frame(&c)), "no clear on a redraw at 80x24");
            s.written_over();
            assert_eq!(has_clear(&s.frame(&c)), caps.clear);
        }
    }

    /// Whatever was on the terminal before (a shell prompt, a kernel
    /// message) is gone from the last cell too, which is never written,
    /// where the console clears.  Where it doesn't, that cell keeps it.
    #[test]
    fn the_first_frame_empties_the_last_cell() {
        // autorewritten
        for caps in [Caps::ALL, Caps::NONE] {
            let mut s = Screen::new(Lines::Utf8, true, caps, S80);
            let mut ck = checker(&s);
            ck.foreign('#', false);
            ck.feed(&s.frame(&Canvas::standard()));
            assert_eq!(ck.result(), Ok(()));
            let last = ck.shown(24, 80).map(|(ch, _)| ch);
            assert_eq!(last, Some(if caps.clear { ' ' } else { '#' }), "{caps:?}");
            assert_eq!(
                ck.shown(24, 79).map(|(ch, a)| (ch, a.bg)),
                Some((' ', BACKGROUND.bg))
            );
        }
    }

    /// A DEC terminal left with DEC on (a bko-rescue killed mid-frame, or
    /// another program): the first frame switches it off before any text.
    #[test]
    fn a_dec_first_frame_switches_dec_off_first() {
        // autorewritten
        let mut s = Screen::new(Lines::Dec, true, Caps::ALL, S80);
        let mut c = Canvas::standard();
        c.text(0, 0, &ours("abc"), BACKGROUND);
        c.frame(2, 2, 4, 10, DIALOG);
        let f = s.frame(&c);
        assert!(
            f.starts_with(b"\x1b(B\x1b[?25l\x1b[0m\x1b[2J\x1b[1;1H\x1b[37;44mabc"),
            "ESC ( B before the first letter"
        );
        let mut ck = checker(&s);
        ck.foreign('q', true);
        ck.feed(&f);
        assert_eq!(ck.result(), Ok(()));
        assert_eq!(ck.shown(1, 1), Some(('a', BACKGROUND)));
        assert_eq!(
            ck.shown(3, 3).map(|(ch, _)| ch),
            Some(Glyph::TopLeft.utf8())
        );
        // A full redraw sends it again.
        s.invalidate();
        assert!(s.frame(&c).starts_with(b"\x1b(B"));
    }

    #[test]
    fn a_bigger_terminal_centres_the_canvas_in_the_background() {
        // autorewritten
        let big = size(30, 100);
        let mut s = Screen::new(Lines::Utf8, true, Caps::ALL, big);
        let mut c = Canvas::standard();
        c.text(0, 0, &ours("T"), BACKGROUND);
        let f = s.frame(&c);
        let text = String::from_utf8_lossy(&f);
        assert!(text.contains("\x1b[4;1H"), "rows above written too");
        assert!(
            text.contains(&format!("{}T", " ".repeat(10))),
            "the margin, then the canvas at column 11"
        );
        checked(&s, &[&f]);
        // In mono the margin is plain, so ESC [ 2 J clears it and only the
        // canvas is written.
        let mut s = Screen::new(Lines::Ascii, false, Caps::ALL, big);
        let f = s.frame(&c);
        assert!(has_clear(&f));
        let mut ck = checker(&s);
        ck.feed(&f);
        assert_eq!((ck.result(), ck.cells), (Ok(()), 24 * 80));
    }

    /// A plain margin is cleared at every full frame, with no wipe too;
    /// a coloured one is spaces, and so is a plain one that can't be
    /// cleared.  What is left over halves, rounded down.
    #[test]
    fn the_margin_is_cleared_or_written() {
        // autorewritten
        let mut c = Canvas::new(1, 2, DIALOG);
        c.text(0, 0, &ours("ab"), DIALOG);
        let mut s = Screen::new(Lines::Ascii, true, Caps::ALL, size(2, 5));
        s.margin = Attr::PLAIN;
        let cleared = "\\e[?25l\\e[0m\\e[2J\\e[1;2H\\e[30;47mab";
        assert_eq!(sent(&mut s, &c), cleared);
        s.invalidate();
        assert_eq!(sent(&mut s, &c), cleared);
        // A new margin waits for the next full frame.
        s.margin = SHADOW;
        assert_eq!(sent(&mut s, &c), "");
        s.invalidate();
        assert_eq!(
            sent(&mut s, &c),
            "\\e[?25l\\e[1;1H\\e[0;40m \\e[30;47mab\\e[0;40m  \\e[2;1H    "
        );
        s.written_over();
        assert_eq!(
            sent(&mut s, &c),
            "\\e[?25l\\e[0m\\e[2J\\e[1;1H\\e[40m \\e[30;47mab\\e[0;40m  \\e[2;1H    "
        );
        // Where the canvas leaves nothing over, nothing is cleared again;
        // one row or one column over is margin enough.
        for (term, clears) in [(size(1, 2), false), (size(2, 2), true), (size(1, 3), true)] {
            let mut s = Screen::new(Lines::Ascii, false, Caps::ALL, term);
            s.frame(&c);
            s.invalidate();
            assert_eq!(has_clear(&s.frame(&c)), clears, "{term:?}");
        }
        let mut s = Screen::new(Lines::Ascii, false, Caps::NONE, size(2, 5));
        assert_eq!(sent(&mut s, &c), "\\e[1;1H\\e[0m ab  \\e[2;1H    ");
    }

    #[test]
    fn a_canvas_bigger_than_the_terminal_is_clipped() {
        // autorewritten
        let mut s = Screen::new(Lines::Utf8, true, Caps::ALL, size(14, 60));
        let mut c = Canvas::standard();
        let f = s.frame(&c);
        c.text(20, 70, &ours("off"), BACKGROUND);
        c.text(13, 0, &ours("on"), BACKGROUND);
        let d = s.frame(&c);
        assert_eq!(d, b"\x1b[14;1Hon");
        checked(&s, &[&f, &d]);
        // The too-small notice is drawn at the terminal's own size.
        let f = s.frame(&Canvas::new(14, 60, BACKGROUND));
        assert!(!has_clear(&f), "another canvas isn't a wipe");
        let mut ck = checker(&s);
        ck.feed(&f);
        assert_eq!((ck.result(), ck.cells), (Ok(()), 14 * 60 - 1));
    }

    #[test]
    fn terminals_and_canvases_of_almost_nothing() {
        // autorewritten
        let first = |term, rows, cols| {
            let mut s = Screen::new(Lines::Ascii, false, Caps::ALL, term);
            sent(&mut s, &Canvas::new(rows, cols, Attr::PLAIN))
        };
        let clear = "\\e[?25l\\e[0m\\e[2J";
        for (rows, cols) in [(0, 0), (0, 5), (5, 0)] {
            assert_eq!(first(size(rows, cols), 24, 80), clear, "{rows}x{cols}");
            assert_eq!(first(size(3, 9), rows, cols), clear, "{rows}x{cols}");
        }
        // The one cell is the last one.
        assert_eq!(first(size(1, 1), 24, 80), format!("{clear}\\e[1;1H"));
        assert_eq!(first(size(1, 2), 1, 2), format!("{clear}\\e[1;1H "));
        assert_eq!(first(size(2, 1), 2, 1), format!("{clear}\\e[1;1H \\e[2;1H"));
    }

    // What makes the next frame a full one.

    #[test]
    fn resize_and_profile_changes_redraw_in_full() {
        // autorewritten
        let mut s = Screen::new(Lines::Utf8, true, Caps::ALL, S80);
        let c = Canvas::standard();
        assert!(s.pending_full(), "nothing is shown yet");
        let full = s.frame(&c).len();
        assert!(!s.pending_full());
        assert!(s.frame(&c).is_empty());
        s.resize(S80);
        assert!(!s.pending_full());
        assert!(s.frame(&c).is_empty(), "the same size isn't a resize");
        let taller = size(25, 80);
        // The same numbers, but now only assumed, are a resize.
        let assumed = Size {
            assumed: true,
            ..taller
        };
        for to in [taller, assumed] {
            s.resize(to);
            assert!(s.pending_full());
            assert_eq!(s.size(), to);
            let f = s.frame(&c);
            assert!(f.len() >= full && has_clear(&f));
        }
        for _ in 0..2 {
            // The second time to the same profile.
            s.set_profile(Lines::Dec, true, Caps::ALL);
            assert!(s.pending_full());
            let f = s.frame(&c);
            assert!(f.len() >= full && !has_clear(&f));
        }
        s.invalidate();
        assert!(s.pending_full());
        assert!(s.frame(&c).len() >= full);
        s.written_over();
        assert!(s.pending_full());
        // What still has to be cleared isn't forgotten with a new profile.
        s.set_profile(Lines::Ascii, false, Caps::ALL);
        assert!(has_clear(&s.frame(&c)));
        assert_eq!(
            (s.lines(), s.colour(), s.caps()),
            (Lines::Ascii, false, Caps::ALL)
        );
    }

    #[test]
    fn a_canvas_fits_up_to_the_terminal_s_size() {
        let s = Screen::new(Lines::Utf8, true, Caps::ALL, S80);
        assert!(s.fits(24, 80) && s.fits(0, 0));
        assert!(!s.fits(25, 80) && !s.fits(24, 81));
    }

    #[test]
    fn a_profile_change_shows_a_cursor_the_new_caps_cant_hide() {
        // autorewritten
        let show = b"\x1b[?25h";
        let c = Canvas::standard();
        let mut s = Screen::new(Lines::Utf8, true, Caps::ALL, S80);
        assert!(s.frame(&c).starts_with(b"\x1b[?25l"));
        s.set_profile(Lines::Utf8, true, Caps::NONE);
        assert!(s.frame(&c).starts_with(show));
        let mut s = Screen::new(Lines::Utf8, true, Caps::ALL, S80);
        s.frame(&c);
        s.set_profile(Lines::Ascii, true, Caps::ALL);
        let f = s.frame(&c);
        assert!(!f.windows(6).any(|w| w == show), "still hidden: not shown");
        // Bytes not yet sent aren't lost when the profile changes again.
        for caps in [Caps::NONE, Caps::ALL, Caps::NONE] {
            s.set_profile(Lines::Dec, true, caps);
        }
        let f = sent(&mut s, &c);
        assert!(f.starts_with("\\e[?25h\\e[?25h\\e(B\\e[1;1H"), "{f}");
    }

    // The cursor.

    #[test]
    fn the_cursor_is_parked_only_where_it_cant_hide() {
        // autorewritten
        let mut c = Canvas::standard();
        c.cursor = Some((9, 23));
        let mut s = Screen::new(Lines::Ascii, true, Caps::NONE, S80);
        let f = s.frame(&c);
        assert!(f.ends_with(b"\x1b[10;24H"));
        assert!(s.frame(&c).is_empty(), "already there");
        // Only the cursor moved: the terminal's last cell will do.
        c.cursor = Some((23, 79));
        assert_eq!(sent(&mut s, &c), "\\e[24;80H");
        // Nowhere to go: it stays.
        for cursor in [None, Some((24, 0)), Some((0, 80))] {
            c.cursor = cursor;
            assert_eq!(sent(&mut s, &c), "", "{cursor:?}");
        }
        // Just after the cell written last: there already.
        c.text(4, 4, &ours("x"), BACKGROUND);
        c.cursor = Some((4, 5));
        assert_eq!(sent(&mut s, &c), "\\e[5;5Hx");
        let mut s = Screen::new(Lines::Ascii, true, Caps::ALL, S80);
        let f = s.frame(&c);
        assert!(f.starts_with(b"\x1b[?25l") && !f.ends_with(b"\x1b[5;6H"));
        c.cursor = Some((9, 23));
        assert!(s.frame(&c).is_empty());
    }

    #[test]
    fn parking_follows_the_canvas_and_the_terminal_s_edge() {
        // autorewritten
        let mut c = Canvas::new(2, 4, DIALOG);
        let mut s = Screen::new(Lines::Dec, true, Caps::NONE, size(5, 9));
        s.frame(&c);
        c.cursor = Some((1, 3));
        assert_eq!(sent(&mut s, &c), "\\e[3;6H", "centred: one down, two right");
        // The move comes before DEC is switched off.
        c.glyph(0, 0, Glyph::Vert, DIALOG);
        assert_eq!(
            sent(&mut s, &c),
            "\\e[2;3H\\e[30m\\e[47m\\e(0x\\e[3;6H\\e(B"
        );
        // On the canvas, but not on a smaller terminal.
        s.resize(size(2, 3));
        s.frame(&c);
        assert_eq!(sent(&mut s, &c), "");
        c.cursor = Some((1, 2));
        assert_eq!(sent(&mut s, &c), "\\e[2;3H");
        c.cursor = Some((2, 0));
        assert_eq!(sent(&mut s, &c), "");
        // Parked where a full frame starts, which moves there all the same:
        // something else may have moved the cursor.
        c.cursor = Some((0, 0));
        assert_eq!(sent(&mut s, &c), "\\e[1;1H");
        s.invalidate();
        let f = sent(&mut s, &c);
        assert!(f.starts_with("\\e(B\\e[1;1H"), "{f}");
    }

    // Everything together.

    #[test]
    fn hostile_text_never_reaches_the_terminal() {
        let mut s = Screen::new(Lines::Utf8, true, Caps::ALL, S80);
        let mut c = Canvas::standard();
        let first = s.frame(&c);
        let evil = Clean::line("\x1b[2J\x1b]0;x\x07\u{9b}31m\u{202e}中é", 64);
        c.text(3, 3, &evil, DIALOG);
        let d = s.frame(&c);
        checked(&s, &[&first, &d]);
        assert!(String::from_utf8_lossy(&d).contains("?[2J?]0;x??31m??é"));
    }

    /// Whatever is drawn, in whatever order, the terminal ends up showing
    /// the canvas and its margin, all but the last cell.
    #[test]
    fn random_frames_leave_the_canvas_on_the_terminal() {
        // autorewritten
        let mut rng = Rng::new(24);
        let attrs = [
            BACKGROUND,
            DIALOG,
            DIALOG.focus(),
            SHADOW,
            Attr::PLAIN,
            RED_ON_GREEN,
        ];
        let texts = ["a", " ", "ab  cd", "é-", "x    y     z"].map(ours);
        for case in 0..300 {
            let flag = |bit: u32| (case >> bit) & 1 == 1;
            let caps = Caps {
                joined_sgr: flag(0),
                hide_cursor: flag(1),
                clear: flag(2),
            };
            let lines = *rng.pick(&[Lines::Utf8, Lines::Dec, Lines::Ascii]);
            let mut below = |n: u64| rng.below(n) as u16;
            let (rows, cols) = (1 + below(6), 1 + below(20));
            let mut s = Screen::new(lines, flag(3), caps, size(rows, cols));
            let mut c = Canvas::new(1 + below(7), 1 + below(22), BACKGROUND);
            let mut ck = checker(&s);
            ck.foreign('#', lines == Lines::Dec);
            for _ in 0..12 {
                let (row, col) = (rng.below(7) as u16, rng.below(22) as u16);
                let (h, w) = (rng.below(5) as u16, rng.below(12) as u16);
                let attr = *rng.pick(&attrs);
                match rng.below(8) {
                    0 => c.frame(row, col, h, w, attr),
                    1 => c.recolour(row, col, h, w, attr),
                    2 => c.shadow(row, col, h, w),
                    3 => c.cursor = Some((row, col)),
                    4 => s.invalidate(),
                    5 => {
                        ck.foreign('#', false);
                        s.written_over();
                    }
                    _ => {
                        c.text(row, col, rng.pick(&texts), attr);
                    }
                }
                ck.feed(&s.frame(&c));
                assert_eq!(ck.result(), Ok(()), "case {case}");
                assert_shows(&ck, &s, &c, case);
            }
        }
    }

    fn assert_shows(ck: &Checker, s: &Screen, c: &Canvas, case: u32) {
        // autorewritten
        let Size { rows, cols, .. } = s.size();
        let top = rows.saturating_sub(c.rows()) / 2;
        let left = cols.saturating_sub(c.cols()) / 2;
        for (r, col) in (0..rows).flat_map(|r| (0..cols).map(move |col| (r, col))) {
            if (r + 1, col + 1) == (rows, cols) {
                continue;
            }
            let on_canvas = r.checked_sub(top).zip(col.checked_sub(left));
            let cell = on_canvas.and_then(|(r, col)| c.get(r, col));
            let Cell { ch, mut attr } = cell.unwrap_or(Cell::blank(s.margin));
            if !s.colour() {
                (attr.fg, attr.bg) = (None, None);
            }
            let ch = match ch {
                Ch::Text(ch) => text::shown(ch, s.lines()),
                Ch::Line(g) if s.lines() == Lines::Ascii => char::from(g.ascii()),
                Ch::Line(g) => g.utf8(),
            };
            let (shown, mut has) = ck.shown(r + 1, col + 1).unwrap();
            if ch == ' ' && !attr.reverse {
                // A space shows no foreground and no bold.
                (has.fg, has.bold) = (attr.fg, attr.bold);
            }
            assert_eq!((shown, has), (ch, attr), "case {case}, cell {r},{col}");
        }
    }
}
