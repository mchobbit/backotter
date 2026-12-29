//! The escape sequences bko-rescue may send, and nothing else: move, clear,
//! SGR 0, 1, 7, 30-37 and 40-47, cursor hide and show, and DEC line drawing
//! on and off.  Never `38;5` or `48;5`, no queries, no `ESC [ K`.
//! Text goes through `text::shown`, so nothing else can be sent.
//!
//! An `Out` builds one frame's bytes in a Vec for a single write, and
//! keeps what the terminal's attributes and charset are, so it sends only
//! changes.  `screen.rs` diffs frames on top of it.

use crate::text::shown;

/// How boxes are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lines {
    Utf8,
    Dec,
    Ascii,
}

impl Lines {
    pub fn parse(s: &str) -> Option<Lines> {
        match s.to_ascii_lowercase().as_str() {
            "utf8" | "utf-8" => Some(Lines::Utf8),
            "dec" => Some(Lines::Dec),
            "ascii" => Some(Lines::Ascii),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Lines::Utf8 => "utf8",
            Lines::Dec => "dec",
            Lines::Ascii => "ascii",
        }
    }

    pub fn next(self) -> Lines {
        match self {
            Lines::Utf8 => Lines::Dec,
            Lines::Dec => Lines::Ascii,
            Lines::Ascii => Lines::Utf8,
        }
    }

    /// The next style after this one that `set` draws: what `L` gives.
    /// ASCII is in every set, so it always ends.
    pub fn next_in(self, set: LineSet) -> Lines {
        let mut l = self.next();
        while !set.has(l) {
            l = l.next();
        }
        l
    }
}

/// The line styles a console draws right (RT3's spike), for `L` to cycle
/// through.  ASCII is always one of them.  `--lines` and BKO_RESCUE_LINES
/// still force any style: a real console may do better than QEMU's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineSet {
    utf8: bool,
    dec: bool,
}

impl LineSet {
    pub const ALL: LineSet = LineSet {
        utf8: true,
        dec: true,
    };
    /// The Linux VT and illumos's tem: no DEC (ESC ( 0 is ignored or printed).
    pub const NO_DEC: LineSet = LineSet {
        utf8: true,
        dec: false,
    };
    /// wscons: no UTF-8 (each byte is a glyph).
    pub const NO_UTF8: LineSet = LineSet {
        utf8: false,
        dec: true,
    };
    /// syscons, and wscons on a framebuffer: ASCII only.
    pub const ASCII: LineSet = LineSet {
        utf8: false,
        dec: false,
    };

    pub fn has(self, l: Lines) -> bool {
        match l {
            Lines::Utf8 => self.utf8,
            Lines::Dec => self.dec,
            Lines::Ascii => true,
        }
    }

    /// `utf8 dec ascii`, for `--profile`.
    pub fn names(self) -> String {
        [Lines::Utf8, Lines::Dec, Lines::Ascii]
            .into_iter()
            .filter(|&l| self.has(l))
            .map(Lines::name)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The capability flags: the sequences a console was seen to take (RT3
/// fills in the table in profile.rs).  Each has a fallback: one SGR
/// parameter at a time, the cursor parked at the focus, and clearing
/// with spaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub joined_sgr: bool,
    pub hide_cursor: bool,
    pub clear: bool,
}

impl Caps {
    pub const ALL: Caps = Caps {
        joined_sgr: true,
        hide_cursor: true,
        clear: true,
    };
    pub const NONE: Caps = Caps {
        joined_sgr: false,
        hide_cursor: false,
        clear: false,
    };
}

/// The eight colours by their SGR number, which goes on top of 30 for the
/// foreground and 40 for the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    Black = 0,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
}

/// How a character looks.  A colour of None is the console's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Attr {
    pub fg: Option<Colour>,
    pub bg: Option<Colour>,
    pub bold: bool,
    pub reverse: bool,
}

impl Attr {
    pub const PLAIN: Attr = Attr {
        fg: None,
        bg: None,
        bold: false,
        reverse: false,
    };

    pub const fn colours(fg: Colour, bg: Colour) -> Attr {
        Attr {
            fg: Some(fg),
            bg: Some(bg),
            ..Attr::PLAIN
        }
    }

    /// Focus: reverse and bold, in colour and in mono.
    pub const fn focus(self) -> Attr {
        Attr {
            bold: true,
            reverse: true,
            ..self
        }
    }

    pub const fn reverse(self) -> Attr {
        Attr {
            reverse: true,
            ..self
        }
    }
}

/// A line-drawing glyph, turned into bytes by the profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Horiz,
    Vert,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    TeeLeft,
    TeeRight,
    TeeTop,
    TeeBottom,
}

impl Glyph {
    /// The glyph in every line style: UTF-8, DEC's line set, ASCII.
    fn forms(self) -> (char, u8, u8) {
        // autorewritten
        match self {
            Glyph::Horiz => ('─', b'q', b'-'),
            Glyph::Vert => ('│', b'x', b'|'),
            Glyph::TopLeft => ('┌', b'l', b'+'),
            Glyph::TopRight => ('┐', b'k', b'+'),
            Glyph::BottomLeft => ('└', b'm', b'+'),
            Glyph::BottomRight => ('┘', b'j', b'+'),
            Glyph::TeeLeft => ('├', b't', b'+'),
            Glyph::TeeRight => ('┤', b'u', b'+'),
            Glyph::TeeTop => ('┬', b'w', b'+'),
            Glyph::TeeBottom => ('┴', b'v', b'+'),
        }
    }

    pub fn utf8(self) -> char {
        self.forms().0
    }

    /// The letter that draws it once DEC line drawing is on.
    pub fn dec(self) -> u8 {
        self.forms().1
    }

    pub fn ascii(self) -> u8 {
        self.forms().2
    }
}

/// DEC line drawing: from `ESC ( 0` to `ESC ( B`, letters print as line
/// glyphs.
const DEC_ON: &str = "\x1b(0";
const DEC_OFF: &str = "\x1b(B";

/// One frame's bytes, and what the terminal is set to once it has them.
pub struct Out {
    pub buf: Vec<u8>,
    pub lines: Lines,
    pub colour: bool,
    pub caps: Caps,
    /// The attributes the terminal has; None when that isn't known.
    cur: Option<Attr>,
    /// DEC line drawing is on.
    dec_on: bool,
}

impl Out {
    pub fn new(lines: Lines, colour: bool, caps: Caps) -> Out {
        Out {
            buf: Vec::with_capacity(8192),
            lines,
            colour,
            caps,
            cur: None,
            dec_on: false,
        }
    }

    /// The frame so far, leaving the Out empty (its state kept).
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.buf)
    }

    /// Forget what the terminal's attributes and charset are (something
    /// else may have written to it), so the next `attr` sends them in full
    /// and the next glyph switches DEC on again.  In DEC, `ESC ( B` is sent
    /// whatever this Out thought: a terminal left with DEC on (a killed
    /// bko-rescue, another program) would show letters as line glyphs.
    pub fn forget(&mut self) {
        self.cur = None;
        self.dec_on = false;
        if self.lines == Lines::Dec {
            self.send(DEC_OFF);
        }
    }

    /// The attributes the terminal has now, as far as this Out knows.
    pub fn current(&self) -> Option<Attr> {
        self.cur
    }

    /// `a` as this profile sends it: without colours in mono.
    pub fn effective(&self, mut a: Attr) -> Attr {
        if !self.colour {
            a.fg = None;
            a.bg = None;
        }
        a
    }

    fn send(&mut self, s: &str) {
        self.buf.extend_from_slice(s.as_bytes());
    }

    fn repeat(&mut self, byte: u8, n: usize) {
        self.buf.resize(self.buf.len() + n, byte);
    }

    /// Move to `row`, `col`, both from 1.
    pub fn move_to(&mut self, row: u16, col: u16) {
        self.send(&format!("\x1b[{row};{col}H"));
    }

    /// `ESC [ 2 J` where the console takes it; false when it doesn't, and
    /// the caller clears with spaces.
    pub fn clear(&mut self) -> bool {
        if !self.caps.clear {
            return false;
        }
        self.attr(Attr::PLAIN);
        self.send("\x1b[2J");
        true
    }

    pub fn hide_cursor(&mut self) {
        if self.caps.hide_cursor {
            self.send("\x1b[?25l");
        }
    }

    pub fn show_cursor(&mut self) {
        if self.caps.hide_cursor {
            self.send("\x1b[?25h");
        }
    }

    /// Set the attributes, sending only what changes: bold or reverse
    /// added, and colours changed, are sent alone; taking bold, reverse or
    /// a colour away needs `0` and everything again (22, 27, 39 and 49
    /// aren't in the set every console takes).
    pub fn attr(&mut self, a: Attr) {
        // autorewritten
        let a = self.effective(a);
        if self.cur == Some(a) {
            return;
        }
        let takes_away = |c: Attr| {
            (c.bold && !a.bold)
                || (c.reverse && !a.reverse)
                || (c.fg.is_some() && a.fg.is_none())
                || (c.bg.is_some() && a.bg.is_none())
        };
        let mut params: Vec<u8> = Vec::with_capacity(5);
        // What is set already, and so isn't sent: nothing after a `0`.
        let from = match self.cur {
            Some(c) if !takes_away(c) => c,
            _ => {
                params.push(0);
                Attr::PLAIN
            }
        };
        if a.bold && !from.bold {
            params.push(1);
        }
        if a.reverse && !from.reverse {
            params.push(7);
        }
        if a.fg != from.fg {
            params.extend(a.fg.map(|fg| 30 + fg as u8));
        }
        if a.bg != from.bg {
            params.extend(a.bg.map(|bg| 40 + bg as u8));
        }
        // All in one sequence, or each in a sequence of its own.
        let between = if self.caps.joined_sgr { ";" } else { "m\x1b[" };
        for (i, p) in params.iter().enumerate() {
            self.send(if i == 0 { "\x1b[" } else { between });
            self.send(&p.to_string());
        }
        self.send("m");
        self.cur = Some(a);
    }

    /// DEC line drawing on or off, sent only when that is a change.
    fn dec(&mut self, on: bool) {
        if self.dec_on != on {
            self.send(if on { DEC_ON } else { DEC_OFF });
            self.dec_on = on;
        }
    }

    /// Text, each character as `text::shown` lets it through for this
    /// line style, so no control character or escape is ever sent.
    pub fn text(&mut self, s: &str) {
        for c in s.chars() {
            self.char(c);
        }
    }

    /// One character, as `text::shown` lets it through.  A space is a
    /// space in DEC's line set too, so it leaves DEC as it is.
    pub fn char(&mut self, c: char) {
        if c == ' ' {
            self.buf.push(b' ');
            return;
        }
        self.dec(false);
        self.send(shown(c, self.lines).encode_utf8(&mut [0; 4]));
    }

    /// Spaces: they leave DEC as it is, as `char` does.
    pub fn spaces(&mut self, n: usize) {
        self.repeat(b' ', n);
    }

    /// `g`, `n` times.  DEC stays on after it, for the next glyph.
    pub fn glyphs(&mut self, g: Glyph, n: usize) {
        // autorewritten
        match self.lines {
            Lines::Utf8 => {
                // Encoded once, not again for every repeat.
                let mut bytes = [0; 4];
                let glyph = g.utf8().encode_utf8(&mut bytes);
                for _ in 0..n {
                    self.send(glyph);
                }
            }
            Lines::Dec => {
                self.dec(true);
                self.repeat(g.dec(), n);
            }
            Lines::Ascii => self.repeat(g.ascii(), n),
        }
    }

    pub fn glyph(&mut self, g: Glyph) {
        self.glyphs(g, 1);
    }

    /// End a frame: DEC drawing off, so nothing after (a panic message,
    /// the shell) prints in line glyphs.
    pub fn end(&mut self) {
        self.dec(false);
    }

    /// What puts the terminal back: attributes reset, DEC off, the cursor
    /// shown, the screen cleared, the cursor home.  Where `ESC [ 2 J` isn't
    /// used, spaces over every row of a `rows` x `cols` screen, the last
    /// row one cell short so nothing scrolls.
    pub fn reset_bytes(lines: Lines, caps: Caps, rows: u16, cols: u16) -> Vec<u8> {
        // autorewritten
        let mut o = Out::new(lines, false, caps);
        o.attr(Attr::PLAIN);
        if lines == Lines::Dec {
            o.send(DEC_OFF);
        }
        o.show_cursor();
        if !o.clear() {
            for row in 1..=rows {
                let short = u16::from(row == rows);
                o.move_to(row, 1);
                o.spaces(cols.saturating_sub(short).into());
            }
        }
        o.send("\x1b[H");
        o.buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Lines::{Ascii, Dec, Utf8};

    const BG: Attr = Attr::colours(Colour::White, Colour::Blue);
    const DLG: Attr = Attr::colours(Colour::Black, Colour::White);

    const COLOURS: [Colour; 8] = [
        Colour::Black,
        Colour::Red,
        Colour::Green,
        Colour::Yellow,
        Colour::Blue,
        Colour::Magenta,
        Colour::Cyan,
        Colour::White,
    ];

    /// An Out in colour, for a console that takes every sequence.
    fn out(lines: Lines) -> Out {
        Out::new(lines, true, Caps::ALL)
    }

    /// What was sent since the last call.  A String, so a failure prints
    /// the escapes readably.
    fn sent(o: &mut Out) -> String {
        String::from_utf8(o.take()).unwrap()
    }

    fn reset(lines: Lines, caps: Caps, rows: u16, cols: u16) -> String {
        String::from_utf8(Out::reset_bytes(lines, caps, rows, cols)).unwrap()
    }

    #[test]
    fn styles_by_name() {
        // autorewritten
        for (name, want) in [
            ("utf8", Some(Utf8)),
            ("utf-8", Some(Utf8)),
            ("UTF-8", Some(Utf8)),
            ("Dec", Some(Dec)),
            ("ASCII", Some(Ascii)),
            ("", None),
            (" dec", None),
            ("dec ", None),
            ("utf_8", None),
        ] {
            assert_eq!(Lines::parse(name), want, "{name:?}");
        }
        for lines in [Utf8, Dec, Ascii] {
            assert_eq!(Lines::parse(lines.name()), Some(lines));
        }
        assert_eq!(
            [Utf8, Dec, Ascii].map(Lines::name),
            ["utf8", "dec", "ascii"]
        );
    }

    #[test]
    fn l_cycles_only_what_the_console_draws() {
        // autorewritten
        assert_eq!([Utf8, Dec, Ascii].map(Lines::next), [Dec, Ascii, Utf8]);
        // The style after Utf8, Dec and Ascii in each set.  A forced style
        // the console doesn't draw still leaves to one it does.
        for (set, names, after) in [
            (LineSet::ALL, "utf8 dec ascii", [Dec, Ascii, Utf8]),
            (LineSet::NO_DEC, "utf8 ascii", [Ascii, Ascii, Utf8]),
            (LineSet::NO_UTF8, "dec ascii", [Dec, Ascii, Dec]),
            (LineSet::ASCII, "ascii", [Ascii; 3]),
        ] {
            assert_eq!(set.names(), names);
            assert_eq!([Utf8, Dec, Ascii].map(|l| l.next_in(set)), after, "{names}");
        }
    }

    #[test]
    fn focus_and_reverse_keep_the_rest() {
        // autorewritten
        let bold = Attr { bold: true, ..BG };
        let reversed = Attr {
            reverse: true,
            ..BG
        };
        let both = Attr {
            reverse: true,
            ..bold
        };
        assert_eq!([BG, bold, reversed].map(Attr::focus), [both; 3]);
        assert_eq!([BG, bold].map(Attr::reverse), [reversed, both]);
        assert_eq!(Attr::default(), Attr::PLAIN);
    }

    #[test]
    fn attributes_joined_and_one_by_one() {
        let mut o = out(Utf8);
        o.attr(BG);
        o.attr(BG);
        o.attr(DLG.focus());
        assert_eq!(sent(&mut o), "\x1b[0;37;44m\x1b[1;7;30;47m");
        let mut o = Out::new(Utf8, true, Caps::NONE);
        o.attr(DLG);
        assert_eq!(sent(&mut o), "\x1b[0m\x1b[30m\x1b[47m");
    }

    #[test]
    fn plain_is_sent_until_the_terminal_is_known_to_be() {
        let mut o = out(Utf8);
        assert_eq!(o.current(), None);
        o.attr(Attr::PLAIN);
        o.attr(Attr::PLAIN);
        assert_eq!(sent(&mut o), "\x1b[0m");
        assert_eq!(o.current(), Some(Attr::PLAIN));
    }

    #[test]
    fn adding_sends_only_what_is_new() {
        // autorewritten
        let mut o = out(Utf8);
        o.attr(DLG);
        o.take();
        o.attr(DLG.reverse());
        assert_eq!(sent(&mut o), "\x1b[7m");
        o.attr(DLG.focus());
        assert_eq!(sent(&mut o), "\x1b[1m");
        // One colour changed, the other left alone.
        o.attr(Attr::colours(Colour::Red, Colour::White).focus());
        assert_eq!(sent(&mut o), "\x1b[31m");
        o.attr(Attr::colours(Colour::Red, Colour::Cyan).focus());
        assert_eq!(sent(&mut o), "\x1b[46m");
    }

    #[test]
    fn taking_away_resets_and_adding_doesnt() {
        // autorewritten
        let mut o = out(Utf8);
        let bold = Attr { bold: true, ..DLG };
        for (from, to, want) in [
            (DLG.reverse(), DLG, "\x1b[0;30;47m"),
            (bold, DLG, "\x1b[0;30;47m"),
            (DLG, Attr { fg: None, ..DLG }, "\x1b[0;47m"),
            (DLG, Attr { bg: None, ..DLG }, "\x1b[0;30m"),
            // Bold goes, so the reverse that comes isn't sent alone.
            (bold, DLG.reverse(), "\x1b[0;7;30;47m"),
        ] {
            o.attr(from);
            o.take();
            o.attr(to);
            assert_eq!(sent(&mut o), want, "{from:?} to {to:?}");
        }

        let mut o = Out::new(Utf8, true, Caps::NONE);
        o.attr(BG);
        o.take();
        o.attr(DLG);
        assert_eq!(sent(&mut o), "\x1b[30m\x1b[47m");
        o.attr(Attr::PLAIN);
        assert_eq!(sent(&mut o), "\x1b[0m");
        o.attr(BG.focus());
        assert_eq!(sent(&mut o), "\x1b[1m\x1b[7m\x1b[37m\x1b[44m");
        o.attr(BG);
        assert_eq!(sent(&mut o), "\x1b[0m\x1b[37m\x1b[44m");
    }

    /// What a terminal set to `a` is set to after `bytes`, which may hold
    /// only the SGR parameters every console takes.
    fn after(mut a: Attr, bytes: &str) -> Attr {
        // autorewritten
        for sequence in bytes.split_terminator('m') {
            for p in sequence.strip_prefix("\x1b[").unwrap().split(';') {
                match p.parse::<usize>().unwrap() {
                    0 => a = Attr::PLAIN,
                    1 => a.bold = true,
                    7 => a.reverse = true,
                    n @ 30..=37 => a.fg = Some(COLOURS[n - 30]),
                    n @ 40..=47 => a.bg = Some(COLOURS[n - 40]),
                    n => panic!("SGR {n} in {bytes:?}"),
                }
            }
        }
        a
    }

    #[test]
    fn every_change_ends_in_what_was_asked() {
        // autorewritten
        let mut attrs = Vec::new();
        for fg in [None, Some(Colour::Black), Some(Colour::Cyan)] {
            for bg in [None, Some(Colour::Black), Some(Colour::Red)] {
                for (bold, reverse) in [(false, false), (false, true), (true, false), (true, true)]
                {
                    attrs.push(Attr {
                        fg,
                        bg,
                        bold,
                        reverse,
                    });
                }
            }
        }
        for caps in [Caps::ALL, Caps::NONE] {
            let mut o = Out::new(Utf8, true, caps);
            for &from in &attrs {
                for &to in &attrs {
                    o.attr(from);
                    o.take();
                    o.attr(to);
                    let bytes = sent(&mut o);
                    assert_eq!(after(from, &bytes), to, "{from:?}: {bytes:?}");
                    assert_eq!(o.current(), Some(to));
                }
            }
        }
    }

    #[test]
    fn never_256_colours_or_bright() {
        // autorewritten
        for (n, c) in COLOURS.into_iter().enumerate() {
            let mut o = out(Dec);
            o.attr(Attr::colours(c, c).focus());
            o.attr(Attr::colours(c, c));
            assert_eq!(
                sent(&mut o),
                format!("\x1b[0;1;7;3{n};4{n}m\x1b[0;3{n};4{n}m")
            );
        }
    }

    #[test]
    fn mono_drops_colours_only() {
        let mut o = Out::new(Ascii, false, Caps::ALL);
        o.attr(BG);
        o.attr(DLG);
        o.attr(DLG.focus());
        assert_eq!(sent(&mut o), "\x1b[0m\x1b[1;7m");
        assert_eq!(o.effective(BG.focus()), Attr::PLAIN.focus());
        assert_eq!(o.current(), Some(Attr::PLAIN.focus()));
        assert_eq!(out(Ascii).effective(BG.focus()), BG.focus());
    }

    #[test]
    fn glyphs_in_every_style() {
        // autorewritten
        for (g, utf8, dec, ascii) in [
            (Glyph::Horiz, '─', b'q', b'-'),
            (Glyph::Vert, '│', b'x', b'|'),
            (Glyph::TopLeft, '┌', b'l', b'+'),
            (Glyph::TopRight, '┐', b'k', b'+'),
            (Glyph::BottomLeft, '└', b'm', b'+'),
            (Glyph::BottomRight, '┘', b'j', b'+'),
            (Glyph::TeeLeft, '├', b't', b'+'),
            (Glyph::TeeRight, '┤', b'u', b'+'),
            (Glyph::TeeTop, '┬', b'w', b'+'),
            (Glyph::TeeBottom, '┴', b'v', b'+'),
        ] {
            assert_eq!((g.utf8(), g.dec(), g.ascii()), (utf8, dec, ascii), "{g:?}");
        }
    }

    #[test]
    fn line_styles() {
        // autorewritten
        for (lines, want) in [
            (Utf8, "┌──x│"),
            (Dec, "\x1b(0lqq\x1b(Bx\x1b(0x\x1b(B"),
            (Ascii, "+--x|"),
        ] {
            let mut o = out(lines);
            o.glyph(Glyph::TopLeft);
            o.glyphs(Glyph::Horiz, 2);
            o.text("x");
            o.glyph(Glyph::Vert);
            o.end();
            o.end();
            assert_eq!(sent(&mut o), want, "{lines:?}");
        }
    }

    #[test]
    fn a_run_of_no_glyphs_draws_nothing() {
        for (lines, want) in [(Utf8, ""), (Dec, "\x1b(0"), (Ascii, "")] {
            let mut o = out(lines);
            o.glyphs(Glyph::Horiz, 0);
            assert_eq!(sent(&mut o), want, "{lines:?}");
        }
    }

    #[test]
    fn text_is_sanitised() {
        // autorewritten
        let mut o = out(Utf8);
        o.text("a\x1b[31mb\u{9b}c\u{202e}é\u{4e00}\u{1f600}\u{301}");
        assert_eq!(sent(&mut o), "a?[31mb?c?é???");
        for lines in [Dec, Ascii] {
            let mut o = out(lines);
            o.text("é\n\t");
            o.char('\x1b');
            assert_eq!(sent(&mut o), "????", "{lines:?}");
        }
    }

    #[test]
    fn spaces_keep_dec_on() {
        let mut o = out(Dec);
        o.glyph(Glyph::Vert);
        o.spaces(2);
        o.char(' ');
        o.glyph(Glyph::Vert);
        o.char('a');
        o.end();
        assert_eq!(sent(&mut o), "\x1b(0x   x\x1b(Ba");
    }

    #[test]
    fn state_outlives_a_frame() {
        let mut o = out(Dec);
        o.attr(BG);
        o.glyph(Glyph::Horiz);
        o.take();
        o.attr(BG);
        o.glyph(Glyph::Horiz);
        assert_eq!(sent(&mut o), "q");
    }

    #[test]
    fn dec_goes_off_after_a_change_of_style() {
        // autorewritten
        let mut o = out(Dec);
        o.glyph(Glyph::Horiz);
        o.lines = Ascii;
        o.end();
        assert_eq!(sent(&mut o), "\x1b(0q\x1b(B");

        let mut o = out(Dec);
        o.glyph(Glyph::Horiz);
        o.lines = Ascii;
        o.char('a');
        assert_eq!(sent(&mut o), "\x1b(0q\x1b(Ba");
    }

    #[test]
    fn forget_sends_everything_again() {
        // autorewritten
        let mut o = out(Dec);
        o.attr(BG);
        o.glyph(Glyph::Horiz);
        o.forget();
        assert_eq!(o.current(), None);
        o.attr(BG);
        o.glyph(Glyph::Horiz);
        o.end();
        assert_eq!(
            sent(&mut o),
            "\x1b[0;37;44m\x1b(0q\x1b(B\x1b[0;37;44m\x1b(0q\x1b(B"
        );
        assert_eq!(o.current(), Some(BG));
        // DEC off is sent even when this Out thinks it is off already.
        let mut o = out(Dec);
        o.forget();
        o.text("a");
        assert_eq!(sent(&mut o), "\x1b(Ba");
        for lines in [Utf8, Ascii] {
            let mut o = out(lines);
            o.forget();
            assert_eq!(sent(&mut o), "", "no ESC ( B outside DEC");
        }
    }

    #[test]
    fn moves_count_from_one() {
        let mut o = out(Utf8);
        o.move_to(1, 1);
        o.move_to(24, 80);
        assert_eq!(sent(&mut o), "\x1b[1;1H\x1b[24;80H");
    }

    #[test]
    fn clears_in_plain_or_not_at_all() {
        // autorewritten
        let mut o = out(Utf8);
        o.attr(BG);
        o.take();
        assert!(o.clear());
        assert!(o.clear());
        assert_eq!(sent(&mut o), "\x1b[0m\x1b[2J\x1b[2J");

        o.caps = Caps {
            clear: false,
            ..Caps::ALL
        };
        o.attr(BG);
        o.take();
        assert!(!o.clear());
        assert_eq!(sent(&mut o), "");
        assert_eq!(o.current(), Some(BG));
    }

    #[test]
    fn the_cursor_hides_only_where_it_can() {
        // autorewritten
        for (hide_cursor, want) in [(true, "\x1b[?25l\x1b[?25h"), (false, "")] {
            let caps = Caps {
                hide_cursor,
                ..Caps::ALL
            };
            let mut o = Out::new(Utf8, true, caps);
            o.hide_cursor();
            o.show_cursor();
            assert_eq!(sent(&mut o), want);
        }
    }

    #[test]
    fn reset_bytes_per_profile() {
        // autorewritten
        assert_eq!(
            reset(Dec, Caps::ALL, 24, 80),
            "\x1b[0m\x1b(B\x1b[?25h\x1b[2J\x1b[H"
        );
        assert_eq!(
            reset(Utf8, Caps::ALL, 24, 80),
            "\x1b[0m\x1b[?25h\x1b[2J\x1b[H"
        );
        // The fallback blanks with spaces, the last cell left alone.
        assert_eq!(
            reset(Ascii, Caps::NONE, 3, 4),
            "\x1b[0m\x1b[1;1H    \x1b[2;1H    \x1b[3;1H   \x1b[H"
        );
        let blanks = reset(Utf8, Caps::NONE, 24, 80).matches(' ').count();
        assert_eq!(blanks, 24 * 80 - 1);
    }

    #[test]
    fn reset_bytes_of_any_size() {
        assert_eq!(reset(Utf8, Caps::NONE, 0, 80), "\x1b[0m\x1b[H");
        assert_eq!(
            reset(Utf8, Caps::NONE, 2, 0),
            "\x1b[0m\x1b[1;1H\x1b[2;1H\x1b[H"
        );
        let tallest = reset(Utf8, Caps::NONE, u16::MAX, 1);
        assert!(tallest.ends_with("\x1b[65534;1H \x1b[65535;1H\x1b[H"));
    }
}
