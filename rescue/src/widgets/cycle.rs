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

/// Cells a choice takes before the row's state.
const CHOICE_W: usize = 9;

impl Cycle {
    /// A row's text: its label, its choice, its state.
    fn row_text(&self, i: usize) -> Clean {
        let r = &self.rows[i];
        let state = match (r.choices.len(), self.choice[i]) {
            (0 | 1, _) => &self.words[2],
            (_, 0) => &self.words[0],
            _ => &self.words[1],
        };
        let choice =
            if r.choices.len() > 1 { r.choices[self.choice[i]].clone() } else { r.choices.first().cloned().unwrap_or_default() };
        let pad = " ".repeat(CHOICE_W.saturating_sub(choice.width()));
        r.label.join("", &choice).join(&pad, state)
    }

    pub fn draw(&self, c: &mut Canvas, row: u16, focused: bool) {
        c.frame(row, FRAME_COL, self.window + 2, FRAME_W, DIALOG);
        let (first, count, above, below) = list_window(self.rows.len(), usize::from(self.window), self.cur, self.top);
        let mut r = row + 1;
        if above {
            c.text_in(r, ROW_COL, ROW_W, &Clean::ours("^ more above"), DIALOG);
            r += 1;
        }
        for i in (first..self.rows.len()).take(count) {
            let a = if self.cur == i && focused { DIALOG.focus() } else { DIALOG };
            c.text_in(r, ROW_COL, ROW_W, &self.row_text(i), a);
            if self.cur == i && focused {
                c.cursor = Some((r, ROW_COL));
            }
            r += 1;
        }
        if below {
            c.text_in(r, ROW_COL, ROW_W, &Clean::ours("v more below"), DIALOG);
        }
        // The focused row's note, under the list and a blank row.
        if let Some(note) = self.rows.get(self.cur).map(|r| &r.note) {
            let at = row + self.window + 3;
            for (k, l) in text::wrap(note, usize::from(TEXT_W)).iter().take(usize::from(NOTE_ROWS)).enumerate() {
                c.text(at + k as u16, TEXT_COL, l, DIALOG);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::out::Lines;

    fn o(s: &str) -> Clean {
        Clean::ours(s)
    }

    fn rows() -> Vec<CycleRow> {
        // autorewritten
        vec![
            CycleRow {
                label: o("/boot      ext4    ->  "),
                choices: vec![o("ext4")],
                start: 0,
                note: o("/boot: GRUB reads it."),
            },
            CycleRow {
                label: o("/srv       ext4    ->  "),
                choices: vec![o("ext4"), o("XFS"), o("btrfs")],
                start: 0,
                note: Clean::default(),
            },
        ]
    }

    #[test]
    fn space_cycles_a_row_that_can_change() {
        let mut c = Cycle::new(&rows(), [o("as it was"), o("changed"), o("can't change: see below")]);
        c.window = 2;
        assert_eq!(c.cur, 1, "the first row that can change");
        assert!(c.key(Key::Space));
        assert_eq!(c.choice, vec![0, 1]);
        assert!(c.key(Key::Space) && c.key(Key::Space));
        assert_eq!(c.choice[1], 0, "round to what it was");
        assert!(c.key(Key::Up));
        assert!(!c.key(Key::Space), "one choice: no change");
        let mut cv = Canvas::new(10, 80, DIALOG);
        c.draw(&mut cv, 0, true);
        let d = cv.dump(Lines::Ascii, true);
        assert!(d.contains("/boot      ext4    ->  ext4     can't change: see below"), "{d}");
        assert!(d.contains("/srv       ext4    ->  ext4     as it was"), "{d}");
        assert!(d.contains("/boot: GRUB reads it."), "the focused row's note: {d}");
    }
}
