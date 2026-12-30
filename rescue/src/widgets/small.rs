//! The notice drawn instead of any screen when the terminal is smaller
//! than 80x24 (D10; rescue-screens.md, "Too small a terminal"), at the
//! terminal's own size.
//!
//! - It has no focus and only shows the keys, which are the runner's: `p`
//!   goes on in plain mode, `s` opens a shell, Enter measures the window
//!   again.  A resize to 80x24 or more draws the screen that was due.
//! - Under 40 columns, or where the box doesn't fit (it never does under
//!   12 rows), it is three lines with no box.

use crate::screen::{Canvas, BACKGROUND, DIALOG};
use crate::term::tty::Size;
use crate::text::{self, Clean};

use super::{BOX_LEFT, BOX_W, TEXT_COL};

/// The box's first row, under the title line and a blank row.
const BOX_TOP: u16 = 2;

pub fn too_small(size: Size) -> Canvas {
    // `tty::size` never gives a side of 0; another caller could.
    let (rows, cols) = (size.rows.max(1), size.cols.max(1));
    boxed(rows, cols).unwrap_or_else(|| three_lines(rows, cols))
}

/// The notice as a dialog, as wide as the terminal lets it be; None where
/// it doesn't fit.
fn boxed(rows: u16, cols: u16) -> Option<Canvas> {
    // autorewritten
    if cols < 40 {
        return None;
    }
    let w = (cols - 2 * BOX_LEFT).min(BOX_W);
    let body = Clean::ours(&format!(
        "bko-rescue needs 80 columns and 24 rows.\nThis one has {cols} columns and {rows} rows.\n\n\
         Make the window bigger, or press p for plain mode: the same questions, one line at a time."
    ));
    // A border and a blank on each side of the text, and above and below.
    let lines = text::wrap(&body, usize::from(w - 4));
    let h = lines.len() as u16 + 4;
    let key_row = rows - 1;
    // The last row is the key line's; the shadow may reach into it.
    if BOX_TOP + h > key_row {
        return None;
    }

    let mut c = Canvas::new(rows, cols, BACKGROUND);
    c.text(0, 0, &Clean::ours(" BackOtter rescue"), BACKGROUND);
    c.frame(BOX_TOP, BOX_LEFT, h, w, DIALOG);
    c.shadow(BOX_TOP, BOX_LEFT, h, w);
    let title = Clean::ours(" This window is too small ");
    c.text(BOX_TOP, BOX_LEFT + (w - title.width() as u16) / 2, &title, DIALOG);
    for (row, line) in (BOX_TOP + 2..).zip(&lines) {
        c.text(row, TEXT_COL, line, DIALOG);
    }
    // Cut before the terminal's last cell, which `Screen` never writes: the
    // `>` would be lost there.
    let keys = Clean::ours(" p: plain mode | s: shell | Enter: check again");
    c.text(key_row, 0, &keys.truncate(usize::from(cols - 1)), BACKGROUND);
    Some(c)
}

fn three_lines(rows: u16, cols: u16) -> Canvas {
    let mut c = Canvas::new(rows, cols, BACKGROUND);
    let size = format!("bko-rescue needs 80x24; this is {cols}x{rows}.");
    let lines = [size.as_str(), "Make it bigger, or press p for plain mode.", "p: plain | s: shell | Enter: check again"];
    for (row, line) in (0..).zip(lines) {
        c.text(row, 0, &Clean::ours(line).truncate(usize::from(cols)), BACKGROUND);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::out::Lines;

    fn sz(rows: u16, cols: u16) -> Size {
        Size { rows, cols, assumed: false }
    }

    #[test]
    fn small_sizes_get_three_lines() {
        for s in [sz(9, 60), sz(24, 39), sz(1, 1), sz(10, 40)] {
            let c = too_small(s);
            assert_eq!((c.rows(), c.cols()), (s.rows, s.cols));
            let d = c.dump(Lines::Ascii, true);
            assert!(!d.contains('+'), "no box at {s:?}");
        }
        let d = too_small(sz(3, 50)).dump(Lines::Ascii, true);
        assert!(d.starts_with("bko-rescue needs 80x24; this is 50x3."), "{d}");
    }

    #[test]
    fn a_box_where_it_fits() {
        let d = too_small(sz(20, 79)).dump(Lines::Utf8, true);
        assert!(d.contains("This one has 79 columns and 20 rows.") && d.contains("This window is too small"));
    }
}
