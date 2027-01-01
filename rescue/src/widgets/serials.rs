//! Review's disks, each with a field for its confirmation
//! (rescue-screens.md, "8. Review"): rows in their own frame, as a list's,
//! the field at each row's end, `[F3A9C1]`.  What is typed is shown as
//! it is (a serial isn't a secret); typing and Backspace only (D9).
//!
//! - Letters type into the field with the focus, so a serial with a C in
//!   it is typed, never taken for `c`.
//! - Up and Down move between the fields; Enter and Tab go to the next
//!   one, and from the last the dialog takes the focus on (to the first
//!   button for Enter, as Review's Restore).
//! - More disks than fit scroll, with the list's markers.
//! - A row may take several lines (a newline in it): the field is on its
//!   first, the rest take the row's whole width, so a long serial goes on
//!   a line of its own and is never cut (`room` says what fits beside the
//!   field).  It scrolls whole, as a list's item.

use crate::screen::{Canvas, DIALOG};
use crate::term::keys::Key;
use crate::text::{cap, Clean};

use super::list::{items_need, items_window, FRAME_COL, FRAME_W, ROW_COL, ROW_W};

/// The most characters a field takes.
pub const VALUE_MAX: usize = 32;

/// The cells drawn for a field asked to be `w` wide: at least the `<` of
/// a long value, a character and the insertion point.
fn cells(w: u16) -> u16 {
    w.clamp(3, 24)
}

/// The cells a row's first line has beside a field of `w` cells: the
/// rest goes on lines of its own.
pub fn room(w: u16) -> usize {
    // Less the field, its brackets and a blank on either side of them.
    usize::from(ROW_W - 4 - cells(w))
}

pub struct Serials {
    /// Each row's lines; the field is on the first.
    rows: Vec<Vec<Clean>>,
    /// Each field's cells, between its brackets.
    widths: Vec<u16>,
    /// What is typed in each field.
    pub values: Vec<String>,
    /// The field with the focus.
    pub cur: usize,
    /// The first row shown when the focus was last put on a field.
    top: usize,
    /// Lines shown, set by the dialog's layout.
    pub window: u16,
}

impl Serials {
    /// Rows of (text, field's width), and what was typed before (any
    /// control character dropped, then cut to VALUE_MAX characters): a
    /// field without a value starts empty.
    pub fn new(rows: &[(Clean, u16)], values: &[String]) -> Serials {
        // autorewritten
        let typable = |v: &String| v.chars().filter(|c| !c.is_control()).take(VALUE_MAX).collect();
        let mut values: Vec<String> = values.iter().map(typable).collect();
        values.resize(rows.len(), String::new());
        Serials {
            rows: rows.iter().map(|(text, _)| text.lines()).collect(),
            widths: rows.iter().map(|&(_, w)| cells(w)).collect(),
            values,
            cur: 0,
            top: 0,
            window: 1,
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Lines all the rows take.
    pub fn lines_len(&self) -> usize {
        self.rows.iter().map(Vec::len).sum()
    }

    /// Lines each row takes.
    fn heights(&self) -> Vec<usize> {
        self.rows.iter().map(Vec::len).collect()
    }

    /// Lines that show any one disk whole, its serial too (`items_need`).
    pub fn need(&self) -> usize {
        items_need(&self.heights())
    }

    /// Put the focus on field `i`, if there is one, and scroll to it.
    pub fn focus(&mut self, i: usize) {
        if i < self.rows.len() {
            self.cur = i;
            self.top = items_window(&self.heights(), usize::from(self.window), i, self.top).0;
        }
    }

    /// The next field; false at the last.
    pub fn advance(&mut self) -> bool {
        let more = self.cur + 1 < self.rows.len();
        if more {
            self.focus(self.cur + 1);
        }
        more
    }

    /// A character, Space, Backspace, Up or Down; true when something
    /// changed.
    pub fn key(&mut self, k: Key) -> bool {
        // autorewritten
        let Some(value) = self.values.get_mut(self.cur) else { return false };
        match k {
            Key::Char(c) if !c.is_control() && value.chars().count() < VALUE_MAX => {
                value.push(c);
                true
            }
            Key::Space => self.key(Key::Char(' ')),
            Key::Backspace => value.pop().is_some(),
            Key::Up if self.cur > 0 => {
                self.focus(self.cur - 1);
                true
            }
            Key::Down => self.advance(),
            _ => false,
        }
    }

    /// The frame at `row`, the rows inside it.
    pub fn draw(&self, c: &mut Canvas, row: u16, focused: bool) {
        // autorewritten
        c.frame(row, FRAME_COL, self.window + 2, FRAME_W, DIALOG);
        let (first, count, above, below) = items_window(&self.heights(), usize::from(self.window), self.cur, self.top);
        let start = row + 1;
        let end = start + self.window - u16::from(below);
        if above {
            c.text_in(start, ROW_COL, ROW_W, &Clean::ours("^ more above"), DIALOG);
        }
        // The canvas's rows left for the disks, between the markers.
        let mut free = start + u16::from(above)..end;
        for (i, disk) in self.rows.iter().enumerate().skip(first).take(count) {
            // A disk taller than the window is cut where the free rows end.
            for (k, (line, r)) in disk.iter().zip(&mut free).enumerate() {
                if k == 0 {
                    c.text_in(r, ROW_COL, room(self.widths[i]) as u16, line, DIALOG);
                    self.draw_field(c, r, i, focused && i == self.cur);
                } else {
                    c.text_in(r, ROW_COL, ROW_W, line, DIALOG);
                }
            }
        }
        if below {
            c.text_in(end, ROW_COL, ROW_W, &Clean::ours("v more below"), DIALOG);
        }
    }

    /// Field `i` in its brackets, the `]` one cell before row `r`'s end.
    /// With the focus it is lit but for the cell of the insertion point,
    /// where the cursor is.
    fn draw_field(&self, c: &mut Canvas, r: u16, i: usize, focused: bool) {
        // autorewritten
        let width = self.widths[i];
        let right = ROW_COL + ROW_W - 2;
        let inside = right - width;
        c.text(r, inside - 1, &Clean::ours("["), DIALOG);
        c.text(r, right, &Clean::ours("]"), DIALOG);

        let attr = if focused { DIALOG.focus() } else { DIALOG };
        c.fill(r, inside, 1, width, attr);
        let value = Clean::line(&self.values[i], cap::LINE);
        let shown = tail(value, usize::from(width - u16::from(focused)));
        let next = inside + c.text(r, inside, &shown, attr);
        if focused {
            c.fill(r, next, 1, 1, DIALOG);
            c.cursor = Some((r, next));
        }
    }
}

/// `value` in at most `w` cells: all of it, or `<` and its end.
fn tail(value: Clean, w: usize) -> Clean {
    let len = value.width();
    if len <= w {
        return value;
    }
    let end: String = value.chars().skip(len - (w - 1)).collect();
    Clean::line(&format!("<{end}"), w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::BACKGROUND;
    use crate::term::out::Lines;

    /// Rows of these texts, each with a field of six cells, in `window` lines.
    fn serials(rows: &[&str], window: u16) -> Serials {
        let rows: Vec<_> = rows.iter().map(|t| (Clean::ours(t), 6)).collect();
        let mut s = Serials::new(&rows, &[]);
        s.window = window;
        s
    }

    /// The cursor as another part left it: without the focus it stays.
    const ELSEWHERE: Option<(u16, u16)> = Some((0, 0));

    /// Drawn from the second row on.
    fn drawn(s: &Serials, focused: bool) -> Canvas {
        let mut c = Canvas::new(8, 80, BACKGROUND);
        c.cursor = ELSEWHERE;
        s.draw(&mut c, 1, focused);
        c
    }

    /// The canvas's rows, less the blanks at their ends, then as many of
    /// its colours: `d` the dialog's, `D` the focus, `b` the background.
    fn dump(c: &Canvas) -> (Vec<String>, Vec<String>) {
        let dump = c.dump(Lines::Ascii, true);
        let mut parts = dump.split("\n\n").map(|p| p.lines().map(|l| l.trim_end().to_string()).collect());
        (parts.next().unwrap(), parts.next().unwrap())
    }

    /// The canvas with these rows in the frame, as `drawn` has it.
    fn framed(rows: &[&str]) -> Vec<String> {
        let border = format!("     +{}+", "-".repeat(68));
        let mut all = vec![String::new(), border.clone()];
        all.extend(rows.iter().map(|r| format!("     | {r:66} |")));
        all.push(border);
        all.resize(8, String::new());
        all
    }

    /// The same text with the focus and without; only the row with the
    /// cursor is lit.
    #[track_caller]
    fn shows(s: &Serials, rows: &[&str]) {
        for focused in [true, false] {
            let c = drawn(s, focused);
            let (text, colours) = dump(&c);
            assert_eq!(text, framed(rows), "focus {focused}");
            for (r, row) in (0..).zip(colours) {
                assert_eq!(row.contains('D'), focused && c.cursor == Some((r, 65)), "focus {focused}, row {r}: {row}");
            }
        }
    }

    #[test]
    fn new_takes_what_can_be_typed() {
        // autorewritten
        let long = "é".repeat(32);
        let typed = ["\u{1b}a\n b\u{9b}\t".to_string(), format!("\0{long}z"), String::new(), "a fourth".into()];
        let rows = ["one", "two\n\nthree", "three\nof"].map(|t| (Clean::ours(t), 6));
        let s = Serials::new(&rows, &typed);
        assert_eq!(s.values, ["a b", &long, ""]);
        assert_eq!((s.cur, s.window, s.len(), s.is_empty()), (0, 1, 3, false));
        assert_eq!((s.lines_len(), s.heights(), s.need()), (6, vec![1, 3, 2], 5));
        assert_eq!(Serials::new(&rows, &typed[..1]).values, ["a b", "", ""]);
        assert_eq!(serials(&["a\nb", "c\nd", "e\nf"], 1).need(), 4, "one disk and both markers");

        let none = Serials::new(&[], &typed);
        assert_eq!((none.values.len(), none.len(), none.is_empty()), (0, 0, true));
        assert_eq!((none.lines_len(), none.need()), (0, 0));
        assert!(!serials(&["one"], 1).is_empty());
    }

    #[test]
    fn keys_type_into_the_field_with_the_focus() {
        // autorewritten
        let mut s = serials(&["one", "two", "three"], 3);
        s.focus(1);
        // (the key, whether it changed something, the field after it)
        for (k, changed, value) in [
            (Key::Backspace, false, ""),
            (Key::Space, true, " "),
            (Key::Char('c'), true, " c"),
            (Key::Char('É'), true, " cÉ"),
            (Key::Char('\u{7f}'), false, " cÉ"),
            (Key::Char('\u{9b}'), false, " cÉ"),
            (Key::Char('-'), true, " cÉ-"),
            (Key::Backspace, true, " cÉ"),
            (Key::Backspace, true, " c"),
        ] {
            assert_eq!(s.key(k), changed, "{k:?}");
            assert_eq!((s.cur, s.values.join("|")), (1, format!("|{value}|")), "{k:?}");
        }
        for k in [Key::Left, Key::Right, Key::Tab, Key::Enter, Key::Esc] {
            assert!(!s.key(k), "{k:?} is the dialog's");
        }
        assert_eq!((s.cur, s.values.join("|").as_str()), (1, "| c|"));
        // Characters are counted, not bytes.
        for k in [Key::Char('é'), Key::Space] {
            for len in 31..34 {
                s.values[1] = "é".repeat(len);
                assert_eq!(s.key(k), len < 32, "{k:?} after {len}");
            }
        }
        s.values.clear();
        for k in [Key::Char('a'), Key::Space, Key::Backspace, Key::Up, Key::Down] {
            assert!(!s.key(k), "{k:?} with the values taken away");
        }
        assert!(!s.is_empty() && s.advance(), "the disks are still there");
        assert_eq!((s.cur, s.values.len()), (2, 0));
    }

    #[test]
    fn the_focus_stops_at_either_end() {
        // autorewritten
        let mut s = serials(&["one", "two", "three"], 3);
        let keys = [Key::Up, Key::Down, Key::Down, Key::Down, Key::Up, Key::Up];
        let moves = keys.map(|k| (s.key(k), s.cur));
        assert_eq!(moves, [(false, 0), (true, 1), (true, 2), (false, 2), (true, 1), (true, 0)]);
        assert!(s.advance() && s.advance() && !s.advance());
        assert_eq!(s.cur, 2);
        s.focus(0);
        s.focus(3);
        assert_eq!(s.cur, 0, "no such field");
    }

    #[test]
    fn rows_scroll_with_the_focus() {
        // autorewritten
        let mut s = serials(&["disk0", "disk1", "disk2", "disk3", "disk4"], 4);
        let [d0, d1, d2, d3, d4] = [0, 1, 2, 3, 4].map(|i| format!("disk{i}{:51} [      ]", ""));
        let (above, below) = ("^ more above", "v more below");
        // (the key, the row the cursor is on then, the rows)
        for (k, at, rows) in [
            (Key::Down, 1, [&d0, &d1, &d2, below]),
            (Key::Down, 2, [&d0, &d1, &d2, below]),
            (Key::Down, 2, [above, &d2, &d3, &d4]),
            (Key::Up, 1, [above, &d2, &d3, &d4]),
            (Key::Up, 1, [above, &d1, &d2, below]),
            (Key::Down, 2, [above, &d1, &d2, below]),
            (Key::Up, 1, [above, &d1, &d2, below]),
            (Key::Up, 0, [&d0, &d1, &d2, below]),
        ] {
            assert!(s.key(k), "{k:?}");
            assert_eq!(drawn(&s, true).cursor, Some((2 + at, 65)), "{k:?} to disk{}", s.cur);
            shows(&s, &rows);
        }
        s.window = 5;
        shows(&s, &[&d0, &d1, &d2, &d3, &d4]);
        // Too small a window for a disk: the markers alone.
        s.cur = 2;
        s.window = 1;
        shows(&s, &[below]);
        s.window = 2;
        shows(&s, &[above, below]);
        assert_eq!(drawn(&s, true).cursor, ELSEWHERE);
        shows(&serials(&[], 1), &[""]);
    }

    #[test]
    fn a_disk_of_several_lines_has_its_field_on_the_first() {
        // autorewritten
        let (long, cut) = ("x".repeat(70), format!("{}>", "x".repeat(65)));
        let first = format!("{}> [      ]", "x".repeat(55));
        let two = format!("two{:53} [      ]", "");
        let mut s = serials(&[&format!("{long}\nS6PX\n{long}"), "two\nS7QY"], 5);
        shows(&s, &[&first, "S6PX", &cut, &two, "S7QY"]);
        s.window = 4;
        shows(&s, &[&first, "S6PX", &cut, "v more below"]);
        // One that doesn't fit even alone is cut.
        s.window = 3;
        shows(&s, &[&first, "S6PX", "v more below"]);
        assert_eq!(drawn(&s, true).cursor, Some((2, 65)));
        // Any other shows whole or not at all.
        s = serials(&["two\nS7QY", "a\nb\nc"], 4);
        shows(&s, &[&two, "S7QY", "", "v more below"]);
    }

    #[test]
    fn a_field_shows_the_end_of_its_value() {
        // autorewritten
        // As long as fits beside its field.
        let second = " b".repeat(29);
        // (its width, the value, the field with the focus, where in it the
        // cursor is, the field without the focus)
        for (w, value, lit, cursor, unlit) in [
            (6, "", "[      ]", 0, "[      ]"),
            (6, "a\u{4e2d}\t", "[a?    ]", 3, "[a?    ]"),
            (6, "F3A9C", "[F3A9C ]", 5, "[F3A9C ]"),
            (6, "F3A9C1", "[<A9C1 ]", 5, "[F3A9C1]"),
            (6, "F3A9C12", "[<9C12 ]", 5, "[<A9C12]"),
            (0, "abcd", "[<d ]", 2, "[<cd]"),
            (99, "0123456789abcdefghijklmnopq", "[<56789abcdefghijklmnopq ]", 23, "[<456789abcdefghijklmnopq]"),
        ] {
            let mut s = Serials::new(&[(Clean::ours("a"), w), (Clean::ours(&second), 4)], &["".into(), "z".into()]);
            (s.window, s.values[0]) = (2, value.into());
            // Its closing bracket is one cell before the row's end, at 71.
            let field = 72 - lit.len();
            let on = drawn(&s, true);
            let (rows, attrs) = dump(&on);
            assert_eq!(rows[2], format!("     | a{lit:>64}  |"), "{value:?} in {w}");
            // Lit between its brackets, but for the cell of the cursor.
            let plain = format!("bbbbb{}bbbbb", "d".repeat(70));
            let mut colours = plain.clone();
            colours.replace_range(field + 1..71, &"D".repeat(lit.len() - 2));
            colours.replace_range(field + 1 + cursor..field + 2 + cursor, "d");
            assert_eq!(attrs[2], colours, "{value:?} in {w}");
            assert_eq!(rows[3], format!("     | {second} [z   ]  |"), "the other field");
            assert_eq!(attrs[3], plain, "the other field");
            assert_eq!(on.cursor, Some((2, (field + 1 + cursor) as u16)), "{value:?} in {w}");

            let off = drawn(&s, false);
            let (rows, attrs) = dump(&off);
            assert_eq!(rows[2], format!("     | a{unlit:>64}  |"), "{value:?} in {w}, no focus");
            assert_eq!((&attrs[2], off.cursor), (&plain, ELSEWHERE), "{value:?} in {w}, no focus");
            assert_eq!(room(w), field - 1 - usize::from(ROW_COL), "a blank between the text and `[`");
        }
    }

    #[test]
    fn a_small_canvas_cuts_the_field() {
        let mut s = serials(&["one"], 1);
        s.values[0] = "abcd".into();
        // The insertion point is after the characters the canvas has room for.
        for (cols, cursor) in [(67, 67), (65, 65), (20, 65)] {
            let mut c = Canvas::new(2, cols, DIALOG);
            s.draw(&mut c, 0, true);
            assert_eq!(c.cursor, Some((1, cursor)), "{cols} columns");
        }
    }
}
