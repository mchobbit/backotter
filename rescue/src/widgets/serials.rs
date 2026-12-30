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
    use crate::term::out::Lines;

    fn o(s: &str) -> Clean {
        Clean::ours(s)
    }

    #[test]
    fn typed_into_the_field_with_the_focus_and_scrolled() {
        let rows: Vec<(Clean, u16)> = (0..5).map(|i| (o(&format!("ERASED  1.00 TB  disk{i}")), 6)).collect();
        let mut s = Serials::new(&rows, &["a3".to_string()]);
        s.window = 3;
        assert_eq!(s.values, vec!["a3", "", "", "", ""]);
        for c in "cF".chars() {
            assert!(s.key(Key::Char(c)));
        }
        assert!(s.key(Key::Backspace));
        assert_eq!(s.values[0], "a3c");
        assert!(s.key(Key::Down) && s.key(Key::Char('x')));
        assert_eq!(s.values[1], "x");
        assert!(s.advance() && s.advance() && s.advance());
        assert!(!s.advance(), "the last");
        assert!(!s.key(Key::Down));
        let mut c = Canvas::new(6, 80, DIALOG);
        s.draw(&mut c, 0, true);
        let d = c.dump(Lines::Ascii, true);
        assert!(d.contains("^ more above") && d.contains("disk4") && d.contains("disk3"), "{d}");
        let line = d.lines().find(|l| l.contains("disk0") || l.contains("disk3")).unwrap_or("");
        assert!(line.contains("] |") || line.contains("]  |"), "the field at the row's end: {line:?}");
        assert_eq!(c.cursor.map(|(r, _)| r), Some(3));
    }

    #[test]
    fn a_row_of_two_lines_scrolls_whole() {
        let rows: Vec<(Clean, u16)> = (0..3).map(|i| (Clean::text(&format!("ERASED   500 GB  Samsung SSD 870 EVO 500GB\n{:40}S6PXNM0T41234{i}A", ""), 99), 6)).collect();
        assert!(room(6) == 56 && room(16) == 46);
        let mut s = Serials::new(&rows, &[]);
        assert_eq!(s.lines_len(), 6);
        s.window = 4;
        s.focus(2);
        let mut c = Canvas::new(6, 80, DIALOG);
        s.draw(&mut c, 0, true);
        let d = c.dump(Lines::Ascii, false);
        // The focused row, both its lines; the field on its first.
        assert!(d.contains("S6PXNM0T412342A") && d.contains("^ more above") && !d.contains("S6PXNM0T412340A"), "{d}");
        let first = d.lines().find(|l| l.contains("Samsung")).unwrap_or("");
        assert!(first.contains("[      ]"), "{first:?}");
        assert_eq!(c.cursor.map(|(r, _)| r), d.lines().position(|l| l.contains("Samsung")).map(|r| r as u16));
        // However few rows it has, the field typed into is on the screen.
        for window in 3..=6 {
            s.window = window;
            for i in [0, 1, 2, 1, 0] {
                s.focus(i);
                let mut c = Canvas::new(8, 80, DIALOG);
                s.draw(&mut c, 0, true);
                let d = c.dump(Lines::Ascii, false);
                assert!(c.cursor.is_some(), "field {i} in {window} rows: {d}");
                // Its serial too, but for a middle one between both markers.
                assert!(d.contains(&format!("S6PXNM0T41234{i}A")) || (i == 1 && window == 3), "serial {i} in {window} rows: {d}");
            }
        }
    }
}
