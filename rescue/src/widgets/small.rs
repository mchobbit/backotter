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

    fn notice(rows: u16, cols: u16) -> Canvas {
        let c = too_small(Size { rows, cols, assumed: false });
        assert_eq!((c.rows(), c.cols()), (rows.max(1), cols.max(1)), "the terminal's own size");
        assert_eq!(c.cursor, None, "no focus");
        c
    }

    /// The glyph rows, less the blanks at their ends.
    fn screen(c: &Canvas) -> Vec<String> {
        let dump = c.dump(Lines::Ascii, true);
        dump.lines().take(c.rows().into()).map(|l| l.trim_end().into()).collect()
    }

    /// The attribute letters: b the background, d the box, s its shadow.
    fn attrs(c: &Canvas) -> Vec<String> {
        let dump = c.dump(Lines::Ascii, true);
        dump.lines().skip(usize::from(c.rows()) + 1).take(c.rows().into()).map(String::from).collect()
    }

    /// The narrowest box in the fewest rows.
    #[test]
    fn the_smallest_box() {
        // autorewritten
        let glyphs = [
            " BackOtter rescue",
            "",
            "  +---- This window is too small ----+",
            "  |                                  |",
            "  | bko-rescue needs 80 columns and  |",
            "  | 24 rows.                         |",
            "  | This one has 40 columns and 15   |",
            "  | rows.                            |",
            "  |                                  |",
            "  | Make the window bigger, or press |",
            "  | p for plain mode: the same       |",
            "  | questions, one line at a time.   |",
            "  |                                  |",
            "  +----------------------------------+",
            " p: plain mode | s: shell | Enter: che>",
        ];
        let c = notice(15, 40);
        assert_eq!(screen(&c), glyphs);
        let (plain, top, side) = ("b".repeat(40), format!("bb{}bb", "d".repeat(36)), format!("bb{}sb", "d".repeat(36)));
        let mut want = vec![plain.clone(), plain.clone(), top];
        want.extend(vec![side; 11]);
        want.push(plain);
        assert_eq!(attrs(&c), want);
    }

    /// The shadow is under the box from its second column to one past its
    /// last.  Where the box just fits, that is the key line's row, and the
    /// shadow shows past the keys.
    #[test]
    fn the_shadow_under_the_box() {
        assert_eq!(attrs(&notice(13, 53))[11..], [format!("bbb{}b", "s".repeat(49)), "b".repeat(53)]);
        assert_eq!(attrs(&notice(12, 53))[11], format!("{}{}b", "b".repeat(46), "s".repeat(6)));
    }

    const TITLE: &str = " This window is too small ";

    /// A narrower box wraps its text to more lines, so it needs more rows.
    #[test]
    fn the_box_shows_from_the_first_size_it_fits() {
        for (cols, rows) in [(40, 15), (43, 15), (44, 14), (47, 14), (48, 13), (52, 13), (53, 12), (79, 12), (80, 12), (300, 12)]
        {
            let has_box = |rows| screen(&notice(rows, cols)).iter().any(|l| l.contains(TITLE));
            assert!(has_box(rows) && has_box(rows + 1), "{cols} columns, {rows} rows");
            assert!(!has_box(rows - 1), "{cols} columns, {} rows", rows - 1);
        }
        assert!(screen(&notice(100, 39))[2].starts_with("p: plain | "), "under 40 columns never");
    }

    /// Two columns are left on each side, but it is never wider than a
    /// dialog; the title is in the middle.
    #[test]
    fn a_wider_terminal_has_a_wider_box() {
        // autorewritten
        for (cols, w) in [(53, 49), (54, 50), (79, 75), (80, 76), (81, 76), (300, 76)] {
            let s = screen(&notice(20, cols));
            assert_eq!(s[0], " BackOtter rescue");
            // An odd cell goes after the title.
            assert_eq!(s[2], format!("  +{TITLE:-^0$}+", w - 2), "{cols} columns");
            assert_eq!(s[5], format!("  | {:1$} |", format!("This one has {cols} columns and 20 rows."), w - 4));
            assert_eq!(s[19], " p: plain mode | s: shell | Enter: check again");
        }
        // The key line's 46 cells, and one that stays free.
        assert!(screen(&notice(20, 47))[19].ends_with("again"));
        assert!(screen(&notice(20, 46))[19].ends_with("aga>"));
    }

    #[test]
    fn three_lines_where_no_box_fits() {
        // autorewritten
        const BIGGER: &str = "Make it bigger, or press p for plain mode.";
        const KEYS: &str = "p: plain | s: shell | Enter: check again";
        for (rows, cols, want) in [
            (11, 80, &["bko-rescue needs 80x24; this is 80x11.", BIGGER, KEYS][..]),
            (9, 42, &["bko-rescue needs 80x24; this is 42x9.", BIGGER, KEYS]),
            (2, 60, &["bko-rescue needs 80x24; this is 60x2.", BIGGER]),
            (100, 39, &["bko-rescue needs 80x24; this is 39x100.", &format!("{}>", &BIGGER[..38]), &format!("{}>", &KEYS[..38])]),
            (3, 2, &["b>", "M>", "p>"]),
            (1, 1, &[">"]),
            // A side of 0 is drawn as 1.
            (0, 60, &["bko-rescue needs 80x24; this is 60x1."]),
            (0, 0, &[">"]),
        ] {
            let c = notice(rows, cols);
            let mut lines = screen(&c);
            let under = lines.split_off(want.len());
            assert_eq!(lines, want);
            assert!(under.iter().all(String::is_empty), "{under:?}");
            assert!(attrs(&c).iter().all(|r| r.chars().all(|a| a == 'b')));
        }
    }
}
