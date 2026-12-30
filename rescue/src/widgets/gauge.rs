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
    use crate::term::out::Lines;

    #[test]
    fn the_bar_fills_in_reverse_video() {
        let mut g = Gauge::new();
        g.set(Some(50), Clean::ours("38.2 of 61.2 GB"));
        g.elapsed_s = 3725;
        let mut c = Canvas::new(2, 80, DIALOG);
        g.draw(&mut c, 0);
        let d = c.dump(Lines::Ascii, true);
        let l: Vec<&str> = d.lines().collect();
        assert!(l[0].starts_with("    [") && l[0].contains("]  50 %"), "{}", l[0]);
        assert_eq!(l[0].len(), 80);
        assert_eq!(l[0].find(']'), Some(45));
        assert!(l[1].starts_with("    38.2 of 61.2 GB") && l[1].trim_end().ends_with("1:02:05"), "{}", l[1]);
        // 20 reverse cells after the bracket, then plain ones.
        assert_eq!(&l[3][5..5 + 20], "r".repeat(20));
        assert_eq!(&l[3][25..26], "d");
        g.set(Some(200), Clean::default());
        assert_eq!(g.pct, Some(100));
    }

    #[test]
    fn no_percentage_no_bar() {
        let mut g = Gauge::new();
        g.set(None, Clean::ours("running"));
        let mut c = Canvas::new(2, 80, DIALOG);
        g.draw(&mut c, 0);
        let d = c.dump(Lines::Ascii, true);
        assert!(!d.lines().next().unwrap_or("").contains('['));
        assert_eq!(clock(59), "0:59");
        assert_eq!(clock(61), "1:01");
    }
}
