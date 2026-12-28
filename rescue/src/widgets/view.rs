//! The text view: lines that never wrap (the command plan, the log, raw
//! output, the report).  A long line is cut with `>` at the right edge,
//! and `<` at the left once scrolled sideways.  Up and Down move a line,
//! Space a page down, Backspace a page back, Left and Right 8 columns.
//! `^ more above` and `v more below` take the first or last row only
//! when there is more that way.
//!
//! Also a dialog's own text, wrapped, where it doesn't fit (`View::of_text`:
//! Review's warnings and changes, a long problem's help): up and down only,
//! and one of its markers shows when it has the focus.

use crate::screen::{Canvas, DIALOG};
use crate::term::keys::Key;
use crate::text::{self, CUT, Clean};

use super::{TEXT_COL, TEXT_W};

/// Columns Left and Right move.
pub const SIDEWAYS: usize = 8;

pub struct View {
    lines: Vec<Clean>,
    /// The first line shown.
    top: usize,
    /// Columns scrolled past at the left.
    left: usize,
    /// Rows shown, set by the dialog's layout.
    pub window: u16,
    /// A dialog's own text (`of_text`).
    pub text: bool,
}

impl View {
    /// Newlines inside a line start lines of their own.
    pub fn new(lines: Vec<Clean>) -> View {
        View {
            lines: lines.iter().flat_map(Clean::lines).collect(),
            top: 0,
            left: 0,
            window: 1,
            text: false,
        }
    }

    /// A dialog's text, wrapped as it is where it fits.
    pub fn of_text(t: &Clean) -> View {
        View {
            text: true,
            ..View::new(text::wrap(t, usize::from(TEXT_W)))
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The first line shown, and how far scrolled sideways.
    pub fn at(&self) -> (usize, usize) {
        (self.top, self.left)
    }

    /// The window's rows; one of none still shows a line.
    fn rows(&self) -> usize {
        usize::from(self.window).max(1)
    }

    /// How many lines show from `top` on, and whether `^ more above` and
    /// `v more below` do.
    fn shown(&self, top: usize) -> (usize, bool, bool) {
        // autorewritten
        let (n, rows) = (self.len(), self.rows());
        if n <= rows {
            return (n, false, false);
        }
        match rows {
            // The line itself takes the only row.
            1 => (1, false, false),
            // Room for one marker: the way on, else the way back.
            2 => {
                let below = top + 1 < n;
                (1, !below, below)
            }
            _ => {
                let above = top > 0;
                let room = rows - usize::from(above);
                let below = top + room < n;
                (room - usize::from(below), above, below)
            }
        }
    }

    /// The last `top` that still fills the window.
    fn max_top(&self) -> usize {
        let (n, rows) = (self.len(), self.rows());
        if n <= rows {
            return 0;
        }
        // At the end only the "more above" marker shows, and not even
        // that in a window of one row.
        n - (rows - 1).max(1)
    }

    /// The last `left`: the first whole step that shows the widest line's
    /// end.  `<` is counted as a column of its own, so a line that just
    /// fits scrolls too.
    fn max_left(&self) -> usize {
        let widest = self.lines.iter().map(Clean::width).max().unwrap_or(0);
        (widest + 1)
            .saturating_sub(usize::from(TEXT_W))
            .next_multiple_of(SIDEWAYS)
    }

    /// True when the view moved.
    pub fn key(&mut self, k: Key) -> bool {
        // autorewritten
        let before = self.at();
        // One line of the old page stays in sight, where it has two.
        let page = self.shown(self.top).0.saturating_sub(1).max(1);
        match k {
            Key::Up => self.top = self.top.saturating_sub(1),
            Key::Down => self.top = (self.top + 1).min(self.max_top()),
            Key::Backspace => self.top = self.top.saturating_sub(page),
            Key::Space => self.top = (self.top + page).min(self.max_top()),
            // Wrapped: nothing stands past the edge.
            Key::Left | Key::Right if self.text => {}
            Key::Left => self.left = self.left.saturating_sub(SIDEWAYS),
            Key::Right => self.left = (self.left + SIDEWAYS).min(self.max_left()),
            _ => {}
        }
        self.at() != before
    }

    pub fn draw(&self, c: &mut Canvas, row: u16, focused: bool) {
        let (rows, above, below) = self.shown(self.top);
        let w = usize::from(TEXT_W);
        // Text shares the box, so a marker shows its focus: the way on,
        // else the way back.
        let marker = |here: bool| {
            if self.text && focused && here {
                DIALOG.focus()
            } else {
                DIALOG
            }
        };
        let mut r = row;
        if above {
            c.text_in(
                r,
                TEXT_COL,
                TEXT_W,
                &Clean::ours("^ more above"),
                marker(!below),
            );
            r += 1;
        }
        for l in self.lines.iter().skip(self.top).take(rows) {
            let rest: String = l.chars().skip(self.left).collect();
            let mut s: String = if self.left > 0 && l.width() > self.left {
                std::iter::once('<').chain(rest.chars().skip(1)).collect()
            } else {
                rest
            };
            if s.chars().count() > w {
                s = s.chars().take(w - 1).chain(std::iter::once(CUT)).collect();
            }
            // Characters of a Clean, cut: still clean.
            c.text_in(r, TEXT_COL, TEXT_W, &Clean::line(&s, w), DIALOG);
            r += 1;
        }
        if below {
            c.text_in(
                r,
                TEXT_COL,
                TEXT_W,
                &Clean::ours("v more below"),
                marker(true),
            );
        }
        if focused {
            c.cursor = Some((if self.text && below { r } else { row }, TEXT_COL));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::out::Lines;

    fn view(n: usize, window: u16) -> View {
        let mut v = View::new((0..n).map(|i| Clean::ours(&format!("line {i}"))).collect());
        v.window = window;
        v
    }

    fn shown(v: &View) -> Vec<String> {
        let mut c = Canvas::new(v.window, 80, DIALOG);
        v.draw(&mut c, 0, true);
        c.dump(Lines::Ascii, false)
            .lines()
            .take(usize::from(v.window))
            .map(|l| l[4..].trim_end().to_string())
            .collect()
    }

    #[test]
    fn lines_pages_and_the_ends() {
        let mut v = view(20, 5);
        assert_eq!(
            shown(&v),
            ["line 0", "line 1", "line 2", "line 3", "v more below"]
        );
        assert!(!v.key(Key::Up), "already at the top");
        v.key(Key::Down);
        assert_eq!(
            shown(&v),
            ["^ more above", "line 1", "line 2", "line 3", "v more below"]
        );
        v.key(Key::Space);
        assert_eq!(v.at().0, 3, "a page is the rows shown less one");
        for _ in 0..30 {
            v.key(Key::Down);
        }
        assert_eq!(
            shown(&v),
            ["^ more above", "line 16", "line 17", "line 18", "line 19"]
        );
        assert!(!v.key(Key::Space), "already at the end");
        v.key(Key::Backspace);
        assert_eq!(v.at().0, 13);
    }

    /// Two rows have room for a line and one marker: the way on, and at
    /// the end the way back.
    #[test]
    fn two_rows_show_a_line_and_the_way_on() {
        let mut v = view(4, 2);
        for want in [
            ["line 0", "v more below"],
            ["line 1", "v more below"],
            ["line 2", "v more below"],
            ["^ more above", "line 3"],
        ] {
            assert_eq!(shown(&v), want);
            v.key(Key::Down);
        }
        assert!(!v.key(Key::Down), "already at the end");
    }

    #[test]
    fn short_text_doesnt_scroll() {
        let mut v = view(3, 5);
        assert!(!v.key(Key::Down) && !v.key(Key::Space));
        assert_eq!(shown(&v)[..3], ["line 0", "line 1", "line 2"]);
    }

    #[test]
    fn long_lines_are_cut_and_scroll_sideways() {
        let long = format!("start{}end", "x".repeat(100));
        let mut v = View::new(vec![Clean::ours(&long), Clean::ours("short")]);
        v.window = 2;
        let s = shown(&v);
        assert_eq!(s[0].chars().count(), 72);
        assert!(s[0].starts_with("start") && s[0].ends_with('>'), "{}", s[0]);
        for _ in 0..20 {
            v.key(Key::Right);
        }
        let s = shown(&v);
        assert!(s[0].starts_with('<') && s[0].ends_with("end"), "{}", s[0]);
        assert_eq!(s[1], "", "a short line scrolled past is empty");
        assert!(v.key(Key::Left));
    }

    #[test]
    fn newlines_inside_a_line_split_it() {
        let v = View::new(vec![Clean::text("a\nb", 10)]);
        assert_eq!(v.len(), 2);
    }
}
