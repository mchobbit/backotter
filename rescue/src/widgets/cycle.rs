//! Advanced's filesystems (rescue-screens.md, "Advanced: another
//! filesystem"): rows in their own frame, as a list's, each with choices
//! that Space goes round, the first being what it was.
//!
//! - Up and Down move the focus.  A row with one choice takes the focus
//!   too, for its note; its state says that it can't change.
//! - Under the frame and a blank row is the note of the row with the focus
//!   (why a type can't be had), wrapped, in NOTE_ROWS rows.
//! - More rows than fit scroll, with the list's markers.

use crate::screen::{Canvas, DIALOG};
use crate::term::keys::Key;
use crate::text::{self, Clean};
use crate::ui::CycleRow;

use super::list::{list_window, FRAME_COL, FRAME_W, ROW_COL, ROW_W};
use super::{TEXT_COL, TEXT_W};

/// Rows for the note; what doesn't fit in them isn't shown.
pub const NOTE_ROWS: u16 = 3;

pub struct Cycle {
    rows: Vec<CycleRow>,
    /// Each row's choice, an index into its choices.
    pub choice: Vec<usize>,
    /// The row with the focus.
    pub cur: usize,
    /// The first row shown when the focus last moved.
    top: usize,
    /// Rows shown, set by the dialog's layout.
    pub window: u16,
    /// A row's state: on its first choice, on another, with no other to have.
    words: [Clean; 3],
}

impl Cycle {
    /// The focus starts on the first row that can change.  A `start` that
    /// is no choice counts as the first.
    pub fn new(rows: &[CycleRow], words: [Clean; 3]) -> Cycle {
        // autorewritten
        let start = |r: &CycleRow| if r.start < r.choices.len() { r.start } else { 0 };
        Cycle {
            rows: rows.to_vec(),
            choice: rows.iter().map(start).collect(),
            cur: rows.iter().position(|r| r.choices.len() > 1).unwrap_or(0),
            top: 0,
            window: 1,
            words,
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Up, Down and Space; true when something changed.
    pub fn key(&mut self, k: Key) -> bool {
        // autorewritten
        if self.is_empty() {
            return false;
        }
        match k {
            Key::Up if self.cur > 0 => self.focus(self.cur - 1),
            Key::Down if self.cur + 1 < self.len() => self.focus(self.cur + 1),
            Key::Space => return self.next_choice(),
            _ => return false,
        }
        true
    }

    /// Put the focus on row `i`, and scroll to it.
    fn focus(&mut self, i: usize) {
        self.cur = i;
        self.top = list_window(self.len(), usize::from(self.window), i, self.top).0;
    }

    /// The next choice of the row with the focus, the first after the last;
    /// false when it has no other.
    fn next_choice(&mut self) -> bool {
        let n = self.rows[self.cur].choices.len();
        if n < 2 {
            return false;
        }
        self.choice[self.cur] = (self.choice[self.cur] + 1) % n;
        true
    }
}

/// Cells a choice takes, so that the states line up.
const CHOICE_W: usize = 9;

impl Cycle {
    /// Row `i`: its label, its choice, its state.
    fn row_text(&self, i: usize) -> Clean {
        // autorewritten
        let row = &self.rows[i];
        let chosen = self.choice[i];
        let [as_was, changed, cant] = &self.words;
        let nothing = Clean::default();
        let (choice, state) = match row.choices.as_slice() {
            [] => (&nothing, cant),
            [only] => (only, cant),
            all => (&all[chosen], if chosen == 0 { as_was } else { changed }),
        };
        let pad = " ".repeat(CHOICE_W.saturating_sub(choice.width()));
        row.label.join("", choice).join(&pad, state)
    }

    /// The frame at `row`, the rows inside it, the note under it.
    pub fn draw(&self, c: &mut Canvas, row: u16, focused: bool) {
        // autorewritten
        c.frame(row, FRAME_COL, self.window + 2, FRAME_W, DIALOG);
        let (first, count, above, below) = list_window(self.rows.len(), usize::from(self.window), self.cur, self.top);
        let mut r = row + 1;
        if above {
            c.text_in(r, ROW_COL, ROW_W, &Clean::ours("^ more above"), DIALOG);
            r += 1;
        }
        // At the list's end `count` may be more than the rows left.
        for i in (first..self.rows.len()).take(count) {
            let lit = focused && i == self.cur;
            let attr = if lit { DIALOG.focus() } else { DIALOG };
            c.text_in(r, ROW_COL, ROW_W, &self.row_text(i), attr);
            if lit {
                c.cursor = Some((r, ROW_COL));
            }
            r += 1;
        }
        if below {
            c.text_in(r, ROW_COL, ROW_W, &Clean::ours("v more below"), DIALOG);
        }

        // Shown without the focus too: a row's state points to it.
        if let Some(current) = self.rows.get(self.cur) {
            // Past the frame's two borders and the blank row.
            let under = row + self.window + 3;
            let note = text::wrap(&current.note, usize::from(TEXT_W));
            for (k, line) in (0..NOTE_ROWS).zip(&note) {
                c.text(under + k, TEXT_COL, line, DIALOG);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::BACKGROUND;
    use crate::term::out::Lines;

    fn o(s: &str) -> Clean {
        Clean::ours(s)
    }

    fn row(label: &str, choices: &[&str], start: usize, note: &str) -> CycleRow {
        CycleRow { label: o(label), choices: choices.iter().map(|s| o(s)).collect(), start, note: o(note) }
    }

    fn cycle(rows: &[CycleRow], window: u16) -> Cycle {
        let mut c = Cycle::new(rows, [o("as it was"), o("changed"), o("can't change")]);
        c.window = window;
        c
    }

    /// Rows like the mock's: `/boot` can't change.
    fn mock() -> Cycle {
        let types = ["ext4", "XFS", "btrfs"];
        let boot = row("/boot  ext4  ->  ", &["ext4"], 0, "/boot: GRUB reads it.");
        cycle(&[boot, row("/      ext4  ->  ", &types, 0, ""), row("/srv   ext4  ->  ", &types, 1, "/srv: a note.")], 3)
    }

    /// Ten rows, r0 to r9, in a window of four.
    fn ten() -> Cycle {
        let rows: Vec<CycleRow> = (0..10).map(|i| row(&format!("r{i} "), &["a", "b"], 0, &format!("note {i}"))).collect();
        cycle(&rows, 4)
    }

    /// The cursor as another part left it: without the focus it stays.
    const ELSEWHERE: Option<(u16, u16)> = Some((0, 0));

    /// Drawn from the second row on.
    fn drawn(c: &Cycle, focused: bool) -> Canvas {
        let mut cv = Canvas::new(13, 80, BACKGROUND);
        cv.cursor = ELSEWHERE;
        c.draw(&mut cv, 1, focused);
        cv
    }

    /// The canvas's rows, less the blanks at their ends.
    fn screen(cv: &Canvas) -> Vec<String> {
        cv.dump(Lines::Ascii, true).lines().take(13).map(|r| r.trim_end().to_string()).collect()
    }

    /// The canvas with these rows in the frame and this note, as `drawn`
    /// has it.
    fn framed(rows: &[&str], note: &[&str]) -> Vec<String> {
        let border = format!("     +{}+", "-".repeat(68));
        let mut s = vec![String::new(), border.clone()];
        s.extend(rows.iter().map(|r| format!("     | {r:66} |")));
        s.extend([border, String::new()]);
        s.extend(note.iter().map(|l| format!("    {l}").trim_end().to_string()));
        s.resize(13, String::new());
        s
    }

    #[test]
    fn it_starts_on_the_first_row_that_can_change() {
        let c = mock();
        assert_eq!((c.cur, c.len(), c.is_empty()), (1, 3, false));
        assert_eq!(c.choice, [0, 0, 1]);
        // Two choices are enough.
        assert_eq!(cycle(&[row("a", &["x"], 0, ""), row("b", &["x", "y"], 0, "")], 2).cur, 1);
        // None can: the first.
        let c = Cycle::new(&[row("a", &["x"], 0, ""), row("b", &[], 0, "")], Default::default());
        assert_eq!((c.cur, c.window), (0, 1));
    }

    #[test]
    fn a_start_that_is_no_choice_is_the_first() {
        let rows = [(2, 1), (2, 2), (2, 9), (1, 1), (0, 0)].map(|(n, start)| row("", &["a", "b"][..n], start, ""));
        assert_eq!(cycle(&rows, 5).choice, [1, 0, 0, 0, 0]);
    }

    #[test]
    fn space_takes_the_next_choice_of_its_row() {
        // autorewritten
        let mut c = mock();
        for want in [1, 2, 0, 1] {
            assert!(c.key(Key::Space));
            assert_eq!((&c.choice[..], c.cur), (&[0, want, 1][..], 1));
        }
        c.cur = 0;
        assert!(!c.key(Key::Space), "one choice");
        assert_eq!(c.choice, [0, 1, 1]);
        let mut c = cycle(&[row("a", &["x", "y"], 0, "")], 1);
        assert!(c.key(Key::Space), "two choices");
        assert_eq!(c.choice, [1]);
        let mut c = cycle(&[row("a", &[], 0, "")], 1);
        assert!(!c.key(Key::Space), "no choice");
        assert_eq!(c.choice, [0]);
    }

    #[test]
    fn the_arrows_stop_at_either_end() {
        let mut c = mock();
        let keys = [Key::Up, Key::Up, Key::Down, Key::Down, Key::Down];
        assert_eq!(keys.map(|k| (c.key(k), c.cur)), [(true, 0), (false, 0), (true, 1), (true, 2), (false, 2)]);
        for k in [Key::Left, Key::Right, Key::Tab, Key::Enter, Key::Esc, Key::Backspace, Key::Char(' '), Key::Char('x')] {
            assert!(!c.key(k), "{k:?} is the dialog's");
        }
        assert_eq!((c.cur, &c.choice[..]), (2, &[0, 0, 1][..]));
    }

    #[test]
    fn no_rows() {
        // autorewritten
        let mut c = cycle(&[], 1);
        assert_eq!(c.cur, 0);
        // Even with a focus and a choice from elsewhere.
        (c.cur, c.choice) = (1, vec![0]);
        assert_eq!((c.len(), c.is_empty()), (0, true));
        for k in [Key::Up, Key::Down, Key::Space] {
            assert!(!c.key(k), "{k:?}");
        }
        assert_eq!(c.cur, 1);
        let cv = drawn(&c, true);
        assert_eq!(screen(&cv), framed(&[""], &[]));
        assert_eq!(cv.cursor, ELSEWHERE);
    }

    #[test]
    fn a_row_has_its_label_its_choice_and_its_state() {
        let mut c = mock();
        let boot = "/boot  ext4  ->  ext4     can't change";
        let srv = "/srv   ext4  ->  XFS      changed";
        assert_eq!(screen(&drawn(&c, true)), framed(&[boot, "/      ext4  ->  ext4     as it was", srv], &[]));
        c.key(Key::Space);
        c.key(Key::Space);
        c.key(Key::Down);
        assert_eq!(screen(&drawn(&c, true)), framed(&[boot, "/      ext4  ->  btrfs    changed", srv], &["/srv: a note."]));
    }

    #[test]
    fn a_choice_wider_than_its_column_moves_the_state() {
        // autorewritten
        let rows = [
            row("a ", &[], 0, ""),
            row("b ", &["12345678"], 0, ""),
            row("c ", &["123456789"], 0, ""),
            row("d ", &["1234567890", "x"], 0, ""),
            // The whole row is cut to its 66 cells.
            row(&"y".repeat(60), &["ext4"], 0, ""),
            // One cell, shown as `?` in ASCII, though two bytes.
            row("e ", &["é"], 0, ""),
        ];
        let cut = format!("{}ext4 >", "y".repeat(60));
        let want = [
            "a          can't change",
            "b 12345678 can't change",
            "c 123456789can't change",
            "d 1234567890as it was",
            &cut,
            "e ?        can't change",
        ];
        assert_eq!(screen(&drawn(&cycle(&rows, 6), true)), framed(&want, &[]));
    }

    /// The row with the focus stands out, all its 66 cells, and has the
    /// cursor.  Without the focus nothing does, and the note still shows.
    #[test]
    fn colours_and_the_cursor() {
        // autorewritten
        let mut c = mock();
        c.cur = 2;
        for focused in [true, false] {
            let cv = drawn(&c, focused);
            assert_eq!(cv.cursor, if focused { Some((4, 7)) } else { ELSEWHERE });
            assert_eq!(screen(&cv)[7], "    /srv: a note.");
            for (r, col) in (0..13).flat_map(|r| (0..80).map(move |col| (r, col))) {
                let want = match (r, col) {
                    (4, 7..=72) if focused => DIALOG.focus(),
                    (1..=5, 5..=74) | (7, 4..=16) => DIALOG,
                    _ => BACKGROUND,
                };
                assert_eq!(cv.get(r, col).map(|x| x.attr), Some(want), "focus {focused}: row {r}, column {col}");
            }
        }
    }

    #[test]
    fn rows_scroll_with_the_focus() {
        // autorewritten
        let mut c = ten();
        let r = |i: usize| format!("r{i} a        as it was");
        // (the key, how often, the first row shown, how many, the cursor's row)
        for (k, times, first, count, at) in [
            (Key::Down, 0, 0, 3, 2),
            (Key::Down, 2, 0, 3, 4),
            (Key::Down, 1, 2, 2, 4),
            (Key::Down, 5, 7, 3, 4),
            (Key::Down, 1, 7, 3, 5),
            (Key::Up, 2, 7, 3, 3),
            (Key::Up, 1, 6, 2, 3),
            (Key::Up, 5, 1, 2, 3),
            (Key::Up, 1, 0, 3, 2),
        ] {
            assert!((0..times).all(|_| c.key(k)));
            let mut rows: Vec<String> = (first..first + count).map(r).collect();
            if first > 0 {
                rows.insert(0, "^ more above".into());
            }
            if first + count < 10 {
                rows.push("v more below".into());
            }
            let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
            let cv = drawn(&c, true);
            assert_eq!(screen(&cv), framed(&rows, &[&format!("note {}", c.cur)]), "the focus on r{}", c.cur);
            assert_eq!(screen(&drawn(&c, false)), screen(&cv), "the same without the focus");
            assert_eq!(cv.cursor, Some((at, 7)), "the focus on r{}", c.cur);
            // The markers have the list's own colours.
            for r in 2..6 {
                let want = if r == at { DIALOG.focus() } else { DIALOG };
                assert_eq!(cv.get(r, 7).map(|x| x.attr), Some(want), "the focus on r{}: row {r}", c.cur);
            }
        }
    }

    /// Only a move of the focus scrolls: not Space, not an arrow at the end,
    /// not drawing.
    #[test]
    fn the_list_stays_where_it_was_scrolled() {
        // autorewritten
        let mut c = ten();
        c.cur = 8;
        assert!(c.key(Key::Down));
        assert_eq!(c.top, 7);
        c.window = 10;
        assert!(!c.key(Key::Down) && c.key(Key::Space));
        drawn(&c, true);
        assert_eq!(c.top, 7);
        assert!(c.key(Key::Up));
        assert_eq!(c.top, 0, "all ten fit");
    }

    #[test]
    fn a_long_note_wraps_to_three_rows() {
        // autorewritten
        let word = |ch: &str| ch.repeat(40);
        let (a, b, c, d) = (word("a"), word("b"), word("c"), word("d"));
        for (note, want) in [
            // As wide as text runs, and a cell more.
            (format!("{a} {}", &b[..31]), vec![format!("{a} {}", &b[..31])]),
            (format!("{a} {}", &b[..32]), vec![a.clone(), b[..32].to_string()]),
            (format!("{a}\n\n{b}"), vec![a.clone(), String::new(), b.clone()]),
            (format!("{a} {b} {c} {d}"), vec![a.clone(), b.clone(), c.clone()]),
        ] {
            // Its place goes by the window, not by the rows there are.
            let part = cycle(&[row("x ", &["ext4"], 0, &note)], 2);
            let want: Vec<&str> = want.iter().map(String::as_str).collect();
            assert_eq!(screen(&drawn(&part, true)), framed(&["x ext4     can't change", ""], &want));
        }
    }
}
