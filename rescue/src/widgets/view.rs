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
use crate::text::{self, Clean};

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

    /// What shows of a line: from column `left` on, with `<` over the
    /// first character left and `>` over the last that fits.
    fn visible(&self, line: &Clean) -> Clean {
        let mut rest = line.chars().skip(self.left);
        let mut s = String::new();
        if self.left > 0 && rest.next().is_some() {
            s.push('<');
        }
        s.extend(rest);
        // Characters of a Clean, still clean: this only cuts at the right.
        Clean::line(&s, usize::from(TEXT_W))
    }

    pub fn draw(&self, c: &mut Canvas, row: u16, focused: bool) {
        // autorewritten
        let (count, above, below) = self.shown(self.top);
        // Text shares the box, so a marker shows its focus: the way on,
        // else the way back.
        let focus = if self.text && focused {
            DIALOG.focus()
        } else {
            DIALOG
        };
        let mut put = |r, t: &Clean, attr| c.text_in(r, TEXT_COL, TEXT_W, t, attr);
        let mut r = row;
        if above {
            let attr = if below { DIALOG } else { focus };
            put(r, &Clean::ours("^ more above"), attr);
            r += 1;
        }
        for line in self.lines.iter().skip(self.top).take(count) {
            put(r, &self.visible(line), DIALOG);
            r += 1;
        }
        if below {
            put(r, &Clean::ours("v more below"), focus);
        }
        if focused {
            let at = if self.text && below { r } else { row };
            c.cursor = Some((at, TEXT_COL));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::BACKGROUND;
    use crate::term::out::Lines;

    /// The row the tests draw a view at, and one no view sets the cursor in.
    const ROW: u16 = 2;
    const ELSEWHERE: Option<(u16, u16)> = Some((0, 7));

    fn view(lines: &[&str], window: u16) -> View {
        let mut v = View::new(lines.iter().map(|l| Clean::ours(l)).collect());
        v.window = window;
        v
    }

    /// N lines, "line 0" on.
    fn numbered(n: usize, window: u16) -> View {
        let lines: Vec<String> = (0..n).map(|i| format!("line {i}")).collect();
        view(&[&lines.join("\n")], window)
    }

    /// The same as a dialog's own text.
    fn numbered_text(n: usize, window: u16) -> View {
        let mut v = numbered(n, window);
        v.text = true;
        v
    }

    fn press(v: &mut View, k: Key, times: usize) {
        for _ in 0..times {
            v.key(k);
        }
    }

    fn drawn(v: &View, focused: bool) -> Canvas {
        let mut c = Canvas::new(12, 80, BACKGROUND);
        c.cursor = ELSEWHERE;
        v.draw(&mut c, ROW, focused);
        c
    }

    /// The rows drawn, each checked to be the dialog's from edge to edge
    /// and nothing beside it touched.
    fn shown(v: &View) -> Vec<String> {
        // autorewritten
        let c = drawn(v, false);
        let ours = |row, col| c.get(row, col).is_some_and(|cell| cell.attr == DIALOG);
        let text = c.dump(Lines::Utf8, false);
        let mut rows = Vec::new();
        for (row, line) in (0..c.rows()).zip(text.lines()) {
            let cols: Vec<u16> = (0..c.cols()).filter(|&col| ours(row, col)).collect();
            if cols.is_empty() {
                continue;
            }
            assert_eq!(usize::from(row), usize::from(ROW) + rows.len(), "no gap");
            assert!(cols.into_iter().eq(TEXT_COL..TEXT_COL + TEXT_W), "{line}");
            let cells = line.chars().skip(usize::from(TEXT_COL));
            let cells: String = cells.take(usize::from(TEXT_W)).collect();
            rows.push(cells.trim_end().to_string());
        }
        rows
    }

    /// The rows in the focus's colours, and the cursor's, from the view's first.
    fn focus(v: &View) -> (Vec<u16>, u16) {
        // autorewritten
        let c = drawn(v, true);
        let lit = |row: &u16| {
            let mut cells = (TEXT_COL..TEXT_COL + TEXT_W).filter_map(|col| c.get(*row, col));
            cells.all(|cell| cell.attr == DIALOG.focus())
        };
        let rows = (ROW..c.rows()).filter(lit).map(|row| row - ROW).collect();
        let (row, col) = c.cursor.expect("a cursor");
        assert_eq!(col, TEXT_COL);
        (rows, row - ROW)
    }

    // The lines.

    #[test]
    fn newlines_inside_a_line_split_it() {
        let v = view(&["a\nb", "", "c\n"], 9);
        assert_eq!(shown(&v), ["a", "b", "", "c", ""]);
        assert_eq!((v.len(), v.is_empty()), (5, false));
    }

    #[test]
    fn a_new_view_is_at_its_start_with_one_row() {
        let v = View::new(vec![Clean::ours("a"), Clean::ours("b")]);
        assert_eq!((v.at(), v.window, v.text), ((0, 0), 1, false));
    }

    #[test]
    fn no_lines_draw_nothing_and_dont_move() {
        let mut v = view(&[], 5);
        assert_eq!((v.len(), v.is_empty()), (0, true));
        assert!(shown(&v).is_empty());
        assert_eq!(focus(&v), (vec![], 0));
        for k in [Key::Up, Key::Down, Key::Space, Key::Backspace, Key::Right] {
            assert!(!v.key(k), "{k:?}");
        }
    }

    #[test]
    fn a_dialogs_text_is_wrapped() {
        let first = "x".repeat(72);
        let mut v = View::of_text(&Clean::ours(&format!("{first}x y\nz")));
        assert_eq!((v.len(), v.window, v.text), (3, 1, true));
        v.window = 3;
        assert_eq!(shown(&v), [first.as_str(), "x y", "z"]);
    }

    // Up and down.

    #[test]
    fn lines_pages_and_the_ends() {
        // autorewritten
        let mut v = numbered(20, 5);
        assert_eq!(
            shown(&v),
            ["line 0", "line 1", "line 2", "line 3", "v more below"]
        );
        assert!(!v.key(Key::Up), "already at the top");
        assert!(!v.key(Key::Backspace), "already at the top");
        assert!(v.key(Key::Down));
        assert_eq!(
            shown(&v),
            ["^ more above", "line 1", "line 2", "line 3", "v more below"]
        );
        assert!(v.key(Key::Space));
        assert_eq!(v.at().0, 3, "a page is the rows shown less one");
        press(&mut v, Key::Down, 30);
        assert_eq!(
            shown(&v),
            ["^ more above", "line 16", "line 17", "line 18", "line 19"]
        );
        assert!(!v.key(Key::Down), "already at the end");
        assert!(!v.key(Key::Space), "already at the end");
        assert!(v.key(Key::Backspace));
        assert_eq!(v.at().0, 13, "no marker below: a longer page");
        assert!(v.key(Key::Up));
        assert_eq!(v.at().0, 12);
    }

    #[test]
    fn pages_stop_at_the_ends() {
        // autorewritten
        let mut v = numbered(7, 5);
        press(&mut v, Key::Space, 1);
        assert_eq!(v.at().0, 3);
        press(&mut v, Key::Up, 1);
        assert!(v.key(Key::Space));
        assert_eq!(v.at().0, 3);
        press(&mut v, Key::Up, 2);
        assert!(v.key(Key::Backspace));
        assert_eq!(v.at().0, 0);
    }

    #[test]
    fn a_marker_shows_only_when_there_is_more_that_way() {
        // autorewritten
        let mut v = numbered(5, 3);
        for want in [
            ["line 0", "line 1", "v more below"],
            ["^ more above", "line 1", "v more below"],
            ["^ more above", "line 2", "v more below"],
            ["^ more above", "line 3", "line 4"],
        ] {
            assert_eq!(shown(&v), want);
            v.key(Key::Down);
        }
        assert!(!v.key(Key::Down), "already at the end");
    }

    /// Two rows have room for a line and one marker: the way on, and at
    /// the end the way back.
    #[test]
    fn two_rows_show_a_line_and_the_way_on() {
        // autorewritten
        let mut v = numbered(4, 2);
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

    /// One row has room for a line only, and a window of none is one of
    /// one.  A page is still a line.
    #[test]
    fn one_row_shows_a_line_and_no_marker() {
        // autorewritten
        for window in [0, 1] {
            let mut v = numbered(3, window);
            for want in ["line 0", "line 1", "line 2"] {
                assert_eq!(shown(&v), [want]);
                v.key(Key::Space);
            }
            assert!(!v.key(Key::Down), "already at the end");
            assert!(v.key(Key::Backspace));
            assert_eq!(shown(&v), ["line 1"]);
        }
    }

    #[test]
    fn short_text_doesnt_scroll() {
        for window in [3, 5] {
            let mut v = numbered(3, window);
            assert!(!v.key(Key::Down) && !v.key(Key::Space));
            assert_eq!(shown(&v), ["line 0", "line 1", "line 2"]);
        }
    }

    /// The layout may give a scrolled view more rows: it stays where it
    /// is until Down or Space take it back to the last full window.
    #[test]
    fn a_window_grown_past_the_end() {
        // autorewritten
        for k in [Key::Down, Key::Space] {
            for (window, last) in [(10, 0), (6, 5)] {
                let mut v = numbered(10, 3);
                press(&mut v, Key::Down, 9);
                assert_eq!(v.at().0, 8);
                v.window = window;
                let rows = shown(&v);
                assert_eq!(rows[rows.len() - 2..], ["line 8", "line 9"]);
                assert!(v.key(k));
                assert_eq!(v.at().0, last);
            }
        }
    }

    #[test]
    fn other_keys_do_nothing() {
        let mut v = numbered(20, 5);
        press(&mut v, Key::Down, 4);
        for k in [Key::Enter, Key::Esc, Key::Tab] {
            assert!(!v.key(k), "{k:?}");
        }
        assert_eq!(v.at(), (4, 0));
    }

    // Sideways.

    #[test]
    fn long_lines_are_cut_and_scroll_sideways() {
        // autorewritten
        let long = format!("start{}end", "x".repeat(100));
        let mut v = view(&[&long, "short"], 2);
        assert_eq!(
            shown(&v),
            [format!("start{}>", "x".repeat(66)).as_str(), "short"]
        );
        assert!(v.key(Key::Right));
        // The mark stands in for a character, so the rest keep their columns.
        let both = format!("<{}>", "x".repeat(70));
        assert_eq!(
            shown(&v),
            [both.as_str(), ""],
            "a short line scrolled past is empty"
        );
        press(&mut v, Key::Right, 20);
        assert_eq!(v.at(), (0, 40));
        assert_eq!(shown(&v)[0], format!("<{}end", "x".repeat(64)));
        assert!(!v.key(Key::Right), "already at the end");
        assert!(v.key(Key::Left));
        assert_eq!(v.at(), (0, 40 - SIDEWAYS));
        press(&mut v, Key::Left, 4);
        assert_eq!(v.at(), (0, 0));
        assert!(!v.key(Key::Left), "already at the start");
    }

    /// Characters count, not bytes.
    #[test]
    fn a_line_as_wide_as_the_text_is_not_cut() {
        let fits = "éЖ".repeat(36);
        let cut = format!("{}é>", "éЖ".repeat(35));
        let v = view(&[&fits, &format!("{fits}é")], 2);
        assert_eq!(shown(&v), [fits, cut]);
    }

    #[test]
    fn a_line_scrolled_past_to_its_last_character_is_empty() {
        let wide = "x".repeat(80);
        let mut v = view(&[&wide, "éЖéЖéЖéЖ", "123456789", "1234567890"], 4);
        v.key(Key::Right);
        assert_eq!(v.at(), (0, 8));
        let full = format!("<{}", "x".repeat(71));
        assert_eq!(shown(&v), [full.as_str(), "", "<", "<0"]);
    }

    /// In steps of 8, the widest of all the lines decides, seen or not.
    #[test]
    fn right_stops_at_the_widest_lines_end() {
        assert_eq!(SIDEWAYS, 8);
        for (width, last) in [(71, 0), (72, 8), (79, 8), (80, 16), (87, 16), (88, 24)] {
            let wide = "é".repeat(width);
            let mut v = view(&["a", "b", &wide, "c"], 2);
            press(&mut v, Key::Right, 9);
            assert_eq!(v.at(), (0, last), "{width} wide");
        }
    }

    #[test]
    fn a_dialogs_text_goes_up_and_down_only() {
        // autorewritten
        let mut v = View::of_text(&Clean::ours(&"word ".repeat(100)));
        assert!(!v.key(Key::Right));
        assert!(v.key(Key::Down) && v.key(Key::Up));
        assert!(v.key(Key::Space) && v.key(Key::Backspace));
        // Even one that stands sideways already.
        let mut v = view(&[&"x".repeat(100)], 1);
        v.key(Key::Right);
        v.text = true;
        assert!(!v.key(Key::Left) && !v.key(Key::Right));
        assert_eq!(v.at(), (0, 8));
    }

    // The focus.

    /// A dialog's text shows it on one marker: the way on, else the way back.
    #[test]
    fn a_dialogs_text_shows_its_focus_on_a_marker() {
        let mut v = numbered_text(9, 4);
        assert_eq!(focus(&v), (vec![3], 3));
        v.key(Key::Down);
        assert_eq!(focus(&v), (vec![3], 3), "not on the way back too");
        press(&mut v, Key::Down, 9);
        assert_eq!(focus(&v), (vec![0], 0));
        assert_eq!(focus(&numbered_text(3, 4)), (vec![], 0), "no marker");
    }

    #[test]
    fn a_view_of_its_own_has_only_the_cursor() {
        let mut v = numbered(9, 4);
        for _ in 0..9 {
            assert_eq!(focus(&v), (vec![], 0));
            v.key(Key::Down);
        }
    }

    #[test]
    fn without_the_focus_the_cursor_stays_where_it_was() {
        for v in [numbered(9, 4), numbered_text(9, 4)] {
            assert_eq!(drawn(&v, false).cursor, ELSEWHERE);
            // `shown` finds every row in the dialog's plain colours.
            assert_eq!(shown(&v).len(), 4);
        }
    }
}
