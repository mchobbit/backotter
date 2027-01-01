//! The gauge: a bar with its percentage in figures, and under it a line
//! of text with the time since the start at its right.  The bar is
//! reverse-video spaces in brackets, so it needs no block glyphs and no
//! colour.  With no percentage there is no bar, and its row isn't drawn.

use crate::screen::{Canvas, DIALOG};
use crate::text::Clean;

use super::{TEXT_COL, TEXT_W};

/// Cells in the bar.  No wider: at 40 a step of 5 % is two cells and
/// takes under 40 bytes in every profile (rescue-tui.md, "Byte budget");
/// at 62, the mock's width, it took 40.
pub const BAR: u16 = 40;

pub struct Gauge {
    /// None while nobody knows how much there is to do.
    pub pct: Option<u8>,
    pub line: Clean,
    pub elapsed_s: u64,
}

/// At 0 %, not without a bar.
impl Default for Gauge {
    fn default() -> Self {
        Gauge::new()
    }
}

/// `m:ss`, or `h:mm:ss` from an hour.
pub fn clock(s: u64) -> String {
    let (hours, minutes, seconds) = (s / 3600, s / 60 % 60, s % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

impl Gauge {
    /// An empty bar, no text, 0:00.
    pub fn new() -> Gauge {
        Gauge { pct: Some(0), line: Clean::default(), elapsed_s: 0 }
    }

    /// The time is left alone: it runs on between two reports.
    pub fn set(&mut self, pct: Option<u8>, line: Clean) {
        self.pct = pct.map(|p| p.min(100));
        self.line = line;
    }

    /// Two rows from `row`: the bar, then the line and the time.
    pub fn draw(&self, c: &mut Canvas, row: u16) {
        // autorewritten
        if let Some(pct) = self.pct {
            let bar = TEXT_COL + 1;
            // Rounded down: the bar is full at 100 % only.
            let filled = BAR * u16::from(pct) / 100;
            c.text(row, TEXT_COL, &Clean::ours("["), DIALOG);
            c.fill(row, bar, 1, filled, DIALOG.reverse());
            c.fill(row, bar + filled, 1, BAR - filled, DIALOG);
            c.text(row, bar + BAR, &Clean::ours(&format!("]{pct:4} %")), DIALOG);
        }
        // The time ends where text does; the line is cut a cell before it.
        let time = Clean::ours(&clock(self.elapsed_s));
        let room = TEXT_W - time.width() as u16;
        c.text_in(row + 1, TEXT_COL, room - 1, &self.line, DIALOG);
        c.text(row + 1, TEXT_COL + room, &time, DIALOG);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::BACKGROUND;
    use crate::term::out::Lines;

    /// Drawn on the second of four rows of `#`, so what isn't drawn over
    /// shows: the glyphs, then the colours (b not drawn, d the dialog, r the
    /// filled cells).
    fn drawn(g: &Gauge) -> Vec<String> {
        let mut c = Canvas::new(4, 80, BACKGROUND);
        for r in 0..4 {
            c.text(r, 0, &Clean::ours(&"#".repeat(80)), BACKGROUND);
        }
        g.draw(&mut c, 1);
        assert_eq!(c.cursor, None, "a gauge takes no focus");
        c.dump(Lines::Ascii, true).lines().take(9).map(String::from).collect()
    }

    fn gauge(pct: Option<u8>, line: &str, elapsed_s: u64) -> Gauge {
        Gauge { pct, line: Clean::ours(line), elapsed_s }
    }

    #[test]
    fn the_clock() {
        // autorewritten
        for (s, want) in [
            (0, "0:00"),
            (59, "0:59"),
            (60, "1:00"),
            (754, "12:34"),
            (3599, "59:59"),
            (3600, "1:00:00"),
            (3725, "1:02:05"),
            (100 * 3600 - 1, "99:59:59"),
            (u64::MAX, "5124095576030431:00:15"),
        ] {
            assert_eq!(clock(s), want, "{s} s");
        }
    }

    #[test]
    fn it_starts_at_nothing_done() {
        for g in [Gauge::new(), Gauge::default()] {
            assert_eq!((g.pct, g.line.as_str(), g.elapsed_s), (Some(0), "", 0));
        }
    }

    #[test]
    fn set_takes_a_percentage_and_a_line() {
        // autorewritten
        let mut g = gauge(None, "before", 7);
        for (pct, kept) in
            [(Some(0), Some(0)), (Some(99), Some(99)), (Some(101), Some(100)), (Some(255), Some(100)), (None, None)]
        {
            g.set(pct, Clean::ours("after"));
            assert_eq!((g.pct, g.line.as_str(), g.elapsed_s), (kept, "after", 7), "{pct:?}");
        }
        g.set(None, Clean::default());
        assert_eq!(g.line.as_str(), "", "an empty line too");
    }

    #[test]
    fn it_draws_a_bar_a_line_and_the_time() {
        // autorewritten
        let d = drawn(&gauge(Some(50), "38.2 of 61.2 GB", 3725));
        let (untouched, plain) = ("#".repeat(80), "b".repeat(80));
        assert_eq!(d[0], untouched);
        assert_eq!(d[1], format!("####[{:40}]  50 %{}", "", "#".repeat(28)));
        // The cell before the time isn't drawn.
        assert_eq!(d[2], format!("####{:64}#1:02:05####", "38.2 of 61.2 GB"));
        assert_eq!(d[3], untouched);
        assert_eq!(d[5], plain);
        assert_eq!(d[6], format!("bbbbd{}{}{}", "r".repeat(20), "d".repeat(27), "b".repeat(28)));
        assert_eq!(d[7], format!("bbbb{}b{}bbbb", "d".repeat(64), "d".repeat(7)));
        assert_eq!(d[8], plain);
    }

    #[test]
    fn a_cell_fills_when_all_of_it_is_done() {
        for pct in 0..=100 {
            let d = drawn(&gauge(Some(pct), "", 0));
            let cells: String = (1..=40).map(|n| if n * 100 <= 40 * u32::from(pct) { 'r' } else { 'd' }).collect();
            assert_eq!(d[6][5..45], cells, "{pct} %");
            assert_eq!(d[1][45..52], format!("] {pct:>3} %"), "{pct} %");
        }
    }

    #[test]
    fn with_no_percentage_the_bars_row_is_left_alone() {
        let d = drawn(&gauge(None, "running", 61));
        assert_eq!((&d[1], &d[6]), (&d[0], &d[5]));
        assert_eq!(d[2], format!("####{:67}#1:01####", "running"));
    }

    #[test]
    fn a_long_line_is_cut_before_the_time() {
        for (elapsed_s, room, time) in [(0, 67, "0:00"), (3599, 66, "59:59"), (3600, 64, "1:00:00")] {
            let fits = "x".repeat(room);
            assert_eq!(drawn(&gauge(None, &fits, elapsed_s))[2], format!("####{fits}#{time}####"));
            let cut = format!("{}>", "x".repeat(room - 1));
            assert_eq!(drawn(&gauge(None, &format!("{fits}x"), elapsed_s))[2], format!("####{cut}#{time}####"));
        }
    }
}
