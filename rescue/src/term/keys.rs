//! Bytes to keys: a pure state machine, with no I/O, so it can be tested
//! and fuzzed alone.  The caller feeds every byte read, and calls `timeout`
//! when nothing more came within the Esc timeout while `pending` is true
//! (`event.rs` does both).
//!
//! - Arrows: `ESC [ A`-`D` and `ESC O A`-`D`, and their modifier forms
//!   (`ESC [ 1 ; 5 A`, `ESC O 5 A`) as the plain arrow.
//! - Enter: CR or LF, CR LF as one; keypad Enter `ESC O M` too.
//!   Backspace: 0x7F or 0x08.  Tab 0x09, Space 0x20.
//! - Esc: an ESC with nothing after it within the timeout.  ESC then any
//!   byte that doesn't start a sequence is Esc, then that byte's key.
//! - Any other CSI or SS3 sequence is read to its final byte and dropped,
//!   at most MAX_SEQ bytes; a longer one is dropped and the decoder starts
//!   again from the next byte.
//! - The Linux console's F1 to F5, `ESC [ [ A`-`E`, are dropped whole.  Some
//!   consoles send `ESC [ [` alone for a key: with any other byte after it,
//!   it is dropped and that byte is read as after any key.
//! - Other control bytes are dropped.  Printable bytes, and whole UTF-8
//!   sequences of non-control characters, are `Char`s.

/// The keys bko-rescue takes.  Text and password boxes take every `Char`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Tab,
    Enter,
    Esc,
    Space,
    Backspace,
    Char(char),
}

impl Key {
    /// A short name, for the spike's key log.  A `Char` is its character,
    /// which the caller still sanitises before showing.
    pub fn name(self) -> String {
        // autoreviewed: original kept
        match self {
            Key::Up => "Up".into(),
            Key::Down => "Down".into(),
            Key::Left => "Left".into(),
            Key::Right => "Right".into(),
            Key::Tab => "Tab".into(),
            Key::Enter => "Enter".into(),
            Key::Esc => "Esc".into(),
            Key::Space => "Space".into(),
            Key::Backspace => "BS".into(),
            Key::Char(c) => c.to_string(),
        }
    }
}

/// The longest escape sequence read; a longer one is dropped and the
/// decoder starts again.
pub const MAX_SEQ: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ground,
    /// ESC seen.
    Esc,
    /// ESC [ seen, then `len` more bytes.
    Csi,
    /// ESC [ [ seen: F1 to F5 on the Linux console have one letter more.
    LinuxF,
    /// ESC O seen, then `len` more bytes.
    Ss3,
    /// A UTF-8 lead byte seen: `need` more continuation bytes.
    Utf8 {
        need: u8,
        len: u8,
    },
}

pub struct Decoder {
    state: State,
    seq: [u8; MAX_SEQ],
    len: usize,
    cp: u32,
    after_cr: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        Decoder::new()
    }
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder {
            state: State::Ground,
            seq: [0; MAX_SEQ],
            len: 0,
            cp: 0,
            after_cr: false,
        }
    }

    /// True while a sequence is half read: the caller then waits only the
    /// Esc timeout before calling `timeout`.
    pub fn pending(&self) -> bool {
        self.state != State::Ground
    }

    /// Nothing more came: a lone ESC is Esc, anything else half read is
    /// dropped.
    pub fn timeout(&mut self, out: &mut Vec<Key>) {
        if self.state == State::Esc {
            out.push(Key::Esc);
        }
        self.reset();
    }

    fn reset(&mut self) {
        self.state = State::Ground;
        self.len = 0;
        self.cp = 0;
    }

    pub fn feed(&mut self, b: u8, out: &mut Vec<Key>) {
        // autoreviewed: original kept
        let after_cr = std::mem::take(&mut self.after_cr);
        match self.state {
            State::Ground => self.ground(b, after_cr, out),
            State::Esc => match b {
                b'[' => {
                    self.state = State::Csi;
                    self.len = 0;
                }
                b'O' => {
                    self.state = State::Ss3;
                    self.len = 0;
                }
                0x1b => out.push(Key::Esc),
                _ => {
                    // ESC then a key (no Alt keys here): Esc, then the key.
                    out.push(Key::Esc);
                    self.reset();
                    self.ground(b, false, out);
                }
            },
            State::Csi if self.len == 0 && b == b'[' => self.state = State::LinuxF,
            State::LinuxF => {
                self.reset();
                if !(b'A'..=b'E').contains(&b) {
                    self.ground(b, false, out);
                }
            }
            State::Csi | State::Ss3 => {
                if !(0x20..=0x7e).contains(&b) {
                    // Not part of a sequence: drop what was read, start again.
                    self.reset();
                    self.ground(b, false, out);
                } else if (0x40..=0x7e).contains(&b) {
                    let params = &self.seq[..self.len];
                    let k = if self.state == State::Csi {
                        csi_key(params, b)
                    } else {
                        ss3_key(params, b)
                    };
                    if let Some(k) = k {
                        out.push(k);
                    }
                    self.reset();
                } else if self.len + 2 >= MAX_SEQ {
                    // ESC, [ or O, and this byte make it longer than MAX_SEQ.
                    self.reset();
                } else {
                    self.seq[self.len] = b;
                    self.len += 1;
                }
            }
            State::Utf8 { need, len } => {
                if b & 0xc0 != 0x80 {
                    self.reset();
                    self.ground(b, false, out);
                    return;
                }
                self.cp = (self.cp << 6) | u32::from(b & 0x3f);
                if need > 1 {
                    self.state = State::Utf8 {
                        need: need - 1,
                        len,
                    };
                    return;
                }
                let min = match len {
                    2 => 0x80,
                    3 => 0x800,
                    _ => 0x1_0000,
                };
                if self.cp >= min {
                    if let Some(c) = char::from_u32(self.cp) {
                        if !c.is_control() {
                            out.push(Key::Char(c));
                        }
                    }
                }
                self.reset();
            }
        }
    }

    fn ground(&mut self, b: u8, after_cr: bool, out: &mut Vec<Key>) {
        // autoreviewed: original kept
        match b {
            0x1b => self.state = State::Esc,
            b'\r' => {
                out.push(Key::Enter);
                self.after_cr = true;
            }
            b'\n' if after_cr => {}
            b'\n' => out.push(Key::Enter),
            0x7f | 0x08 => out.push(Key::Backspace),
            b'\t' => out.push(Key::Tab),
            b' ' => out.push(Key::Space),
            0x21..=0x7e => out.push(Key::Char(char::from(b))),
            0xc2..=0xdf => self.lead(b & 0x1f, 1, 2),
            0xe0..=0xef => self.lead(b & 0x0f, 2, 3),
            0xf0..=0xf4 => self.lead(b & 0x07, 3, 4),
            // Other control bytes, stray continuation bytes, bad leads.
            _ => {}
        }
    }

    fn lead(&mut self, bits: u8, need: u8, len: u8) {
        self.cp = u32::from(bits);
        self.state = State::Utf8 { need, len };
    }
}

fn arrow(b: u8) -> Option<Key> {
    match b {
        b'A' => Some(Key::Up),
        b'B' => Some(Key::Down),
        b'C' => Some(Key::Right),
        b'D' => Some(Key::Left),
        _ => None,
    }
}

/// `ESC [ A`, and the modifier form `ESC [ 1 ; 5 A`, are arrows; every
/// other CSI sequence is dropped.
fn csi_key(params: &[u8], fin: u8) -> Option<Key> {
    match params {
        [] => arrow(fin),
        [b'1', b';', digits @ ..] if !digits.is_empty() && all_digits(digits) => arrow(fin),
        _ => None,
    }
}

/// `ESC O A`, the old modifier form `ESC O 5 A`, and keypad Enter
/// `ESC O M` (a keypad left in application mode); the rest is dropped.
fn ss3_key(params: &[u8], fin: u8) -> Option<Key> {
    match fin {
        _ if !all_digits(params) => None,
        b'M' => Some(Key::Enter),
        _ => arrow(fin),
    }
}

/// True for no bytes at all, too.
fn all_digits(bytes: &[u8]) -> bool {
    bytes.iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Rng, fuzz_cases};
    use Key::*;

    /// A decoder that has read `bytes`, and the keys it gave.
    fn fed(bytes: &[u8]) -> (Decoder, Vec<Key>) {
        let mut d = Decoder::new();
        let mut out = Vec::new();
        for &b in bytes {
            d.feed(b, &mut out);
        }
        (d, out)
    }

    /// The keys of `bytes` when nothing comes after them.
    fn keys(bytes: &[u8]) -> Vec<Key> {
        let (mut d, mut out) = fed(bytes);
        d.timeout(&mut out);
        assert!(!d.pending(), "{bytes:x?}: not at rest after a timeout");
        out
    }

    /// Every character of `text` as its key.
    fn chars(text: &str) -> Vec<Key> {
        text.chars().map(Char).collect()
    }

    /// `start`, `n` digits, then `end`.
    fn with_digits(start: &[u8], n: usize, end: &[u8]) -> Vec<u8> {
        [start, &vec![b'7'; n], end].concat()
    }

    #[test]
    fn names_are_short() {
        // autorewritten
        let named = [Up, Down, Left, Right, Tab, Enter, Esc, Space, Backspace];
        assert_eq!(
            named.map(Key::name),
            [
                "Up", "Down", "Left", "Right", "Tab", "Enter", "Esc", "Space", "BS"
            ]
        );
        // A character is itself: the caller sanitises it.
        for c in ['q', 'é', '\u{202e}', '\u{7}'] {
            assert_eq!(Char(c).name(), c.to_string());
        }
    }

    #[test]
    fn plain_bytes() {
        assert_eq!(keys(b"\x7f\x08\t "), [Backspace, Backspace, Tab, Space]);
        for b in 0x21..=0x7e {
            assert_eq!(keys(&[b]), [Char(char::from(b))]);
        }
    }

    #[test]
    fn control_bytes_are_dropped() {
        assert_eq!(keys(b"\x00\x01\x03\x1a\x1ca\x7f"), [Char('a'), Backspace]);
        for b in (0x00..=0x1f).filter(|b| !b"\x08\t\n\r\x1b".contains(b)) {
            let (d, out) = fed(&[b]);
            assert!(out.is_empty() && !d.pending(), "{b:#x}");
        }
    }

    #[test]
    fn cr_lf_is_one_enter() {
        // autorewritten
        assert_eq!(keys(b"\r\n"), [Enter]);
        assert_eq!(keys(b"\r\r"), [Enter, Enter]);
        assert_eq!(keys(b"\n\n"), [Enter, Enter]);
        assert_eq!(keys(b"\n\r"), [Enter, Enter]);
        assert_eq!(keys(b"\r\n\n"), [Enter, Enter]);
        assert_eq!(keys(b"\r\r\n"), [Enter, Enter]);
        // Only the very next byte, even if the one between is no key.
        assert_eq!(keys(b"\r\x00\n"), [Enter, Enter]);
        assert_eq!(keys(b"\r\x1b\n"), [Enter, Esc, Enter]);
        assert_eq!(keys(b"\r\x1b[Z\n"), [Enter, Enter]);
        // A CR that breaks off a sequence is a CR; keypad Enter isn't.
        for cut in [&b"\x1b[1"[..], b"\x1b[[", b"\x1bO", b"\xc2"] {
            assert_eq!(keys(&[cut, b"\r\n"].concat()), [Enter], "{cut:x?}");
        }
        assert_eq!(keys(b"\x1bOM\n"), [Enter, Enter]);
    }

    /// The LF may come in a later read: a CR is not half of anything, and
    /// a timeout between them changes nothing.
    #[test]
    fn cr_lf_is_one_enter_across_a_timeout() {
        let (mut d, mut out) = fed(b"\r");
        assert!(!d.pending());
        d.timeout(&mut out);
        d.feed(b'\n', &mut out);
        assert_eq!(out, [Enter]);
        d.feed(b'\n', &mut out);
        assert_eq!(out, [Enter, Enter]);
    }

    #[test]
    fn esc_alone_needs_the_timeout() {
        let (mut d, mut out) = fed(b"\x1b");
        assert!(out.is_empty() && d.pending());
        d.timeout(&mut out);
        assert_eq!(out, [Esc]);
        assert!(!d.pending());
        // Only once.
        d.timeout(&mut out);
        assert_eq!(out, [Esc]);
    }

    #[test]
    fn esc_then_a_key_is_both() {
        // autorewritten
        assert_eq!(keys(b"\x1bq"), [Esc, Char('q')]);
        assert_eq!(keys(b"\x1b\r"), [Esc, Enter]);
        assert_eq!(keys(b"\x1b\x00a"), [Esc, Char('a')]);
        assert_eq!(keys(b"\x1b\xc3\xa9"), [Esc, Char('é')]);
        // The second ESC may itself start a sequence.
        let (d, out) = fed(b"\x1b\x1b");
        assert_eq!(out, [Esc]);
        assert!(d.pending());
        assert_eq!(keys(b"\x1b\x1b"), [Esc, Esc]);
        assert_eq!(keys(b"\x1b\x1b[A"), [Esc, Up]);
    }

    #[test]
    fn arrows_in_both_forms_and_with_modifiers() {
        assert_eq!(keys(b"\x1b[A\x1b[B\x1b[C\x1b[D"), [Up, Down, Right, Left]);
        assert_eq!(keys(b"\x1bOA\x1bOB\x1bOC\x1bOD"), [Up, Down, Right, Left]);
        assert_eq!(keys(b"\x1b[1;5A\x1b[1;2D\x1b[1;10B"), [Up, Left, Down]);
        assert_eq!(keys(b"\x1bO5A\x1bO2C\x1bO123B"), [Up, Right, Down]);
        // Keypad Enter, with a modifier too.
        assert_eq!(keys(b"\x1bOM\x1bO5M"), [Enter, Enter]);
    }

    #[test]
    fn other_sequences_are_dropped() {
        // autorewritten
        // Delete, F1 (both forms), F5, Shift-Tab.
        assert_eq!(
            keys(b"\x1b[3~x\x1bOPy\x1b[11~\x1b[15~\x1b[Zz"),
            chars("xyz")
        );
        // The final bytes of arrows and Enter, but not their parameters.
        for almost in [
            "[2A", "[1A", "[;5A", "[1;A", "[1;5;6A", "[01;5A", "[2;5A", "[1;5 A", "[ A", "[?A",
            "[M", "[1;5M", "O1;5B", "O;M", "O A",
        ] {
            let (d, out) = fed(format!("\x1b{almost}").as_bytes());
            assert!(out.is_empty() && !d.pending(), "ESC {almost}");
        }
        // The first and the last final byte end a sequence like any other.
        assert_eq!(keys(b"\x1b[@a\x1b[~b\x1bO@c\x1bO~d"), chars("abcd"));
        // Only a `[` right after `ESC [` isn't a final byte.
        assert_eq!(keys(b"\x1b[1[A\x1bO[A"), [Char('A'), Char('A')]);
    }

    /// A byte that can't be in a sequence ends it, and counts afresh.
    #[test]
    fn a_broken_off_sequence_is_dropped() {
        // autorewritten
        for start in ["\x1b[", "\x1b[12", "\x1bO", "\x1bO5"] {
            let then = |rest: &[u8]| keys(&[start.as_bytes(), rest].concat());
            assert_eq!(then(b"\rk"), [Enter, Char('k')], "{start:?}");
            assert_eq!(then(b"\x7fA"), [Backspace, Char('A')], "{start:?}");
            assert_eq!(then(b"\x1fA"), [Char('A')], "{start:?}");
            assert_eq!(then(b"\x80A"), [Char('A')], "{start:?}");
            assert_eq!(then("é".as_bytes()), [Char('é')], "{start:?}");
            // ESC starts a new one: it is no Esc.
            assert_eq!(then(b"\x1b[B"), [Down], "{start:?}");
        }
    }

    /// F1 to F5 on the Linux console: `ESC [ [ A` to `ESC [ [ E`, whose
    /// second `[` isn't the end of the sequence.
    #[test]
    fn the_linux_consoles_f1_to_f5_are_dropped() {
        // autorewritten
        assert_eq!(
            keys(b"a\x1b[[Ab\x1b[[Bc\x1b[[Cd\x1b[[De\x1b[[Ef"),
            chars("abcdef")
        );
        // Pressed twice, and next to an arrow, F6 and Esc.
        assert_eq!(
            keys(b"\x1b[[A\x1b[[A\x1b[A\x1b[[B\x1b[17~\x1b[[C\x1b"),
            [Up, Esc]
        );
    }

    /// `ESC [ [` is a whole key on some consoles: it is dropped alone, and
    /// the key after it is taken, whatever it is.
    #[test]
    fn esc_bracket_bracket_alone_is_dropped() {
        // autorewritten
        for c in ['x', '1', '~', 'F', '@', '['] {
            assert_eq!(keys(format!("\x1b[[{c}A").as_bytes()), [Char(c), Char('A')]);
        }
        assert_eq!(
            keys(b"\x1b[[\r\x1b[[\x7f\x1b[[ \x1b[[\xc3\xa9"),
            [Enter, Backspace, Space, Char('é')]
        );
        assert_eq!(keys(b"\x1b[[\x1b[B\x1b[[\x1b[[Az\x1b[["), [Down, Char('z')]);
        // Nothing more within the timeout: the next `A` is typed.
        let (mut d, mut out) = fed(b"\x1b[[");
        assert!(out.is_empty() && d.pending());
        d.timeout(&mut out);
        assert!(out.is_empty() && !d.pending());
        d.feed(b'A', &mut out);
        assert_eq!(out, [Char('A')]);
    }

    /// `MAX_SEQ` bytes may wait for their final byte; one more that isn't
    /// it goes with them, and what follows is read as keys.
    #[test]
    fn a_too_long_sequence_is_dropped() {
        // autorewritten
        assert_eq!(MAX_SEQ, 32);
        for (start, end, key) in [
            ("\x1b[1;", "A", Up),
            ("\x1bO", "B", Down),
            ("\x1bO", "M", Enter),
        ] {
            let (start, end) = (start.as_bytes(), end.as_bytes());
            let room = MAX_SEQ - start.len();
            assert!(fed(&with_digits(start, room, b"")).0.pending());
            assert_eq!(keys(&with_digits(start, room, end)), [key]);

            let (d, out) = fed(&with_digits(start, room + 1, b""));
            assert!(out.is_empty() && !d.pending());
            let typed = Char(char::from(end[0]));
            assert_eq!(keys(&with_digits(start, room + 1, end)), [typed]);
            assert_eq!(keys(&with_digits(start, room + 2, end)), [Char('7'), typed]);
        }
    }

    #[test]
    fn utf8_characters() {
        // autorewritten
        assert_eq!(keys("é€😀a".as_bytes()), chars("é€😀a"));
        // The first and the last of each length, and next to the
        // surrogates.  Odd characters are the widgets' business.
        for c in [
            '\u{a0}',
            '\u{7ff}',
            '\u{800}',
            '\u{202e}',
            '\u{d7ff}',
            '\u{e000}',
            '\u{ffff}',
            '\u{10000}',
            '\u{10ffff}',
        ] {
            assert_eq!(keys(c.to_string().as_bytes()), [Char(c)], "{c:?}");
        }
    }

    /// What isn't a character gives nothing, and doesn't touch the next
    /// key.
    #[test]
    fn bad_utf8_is_dropped() {
        // autorewritten
        for bad in [
            // Stray continuation bytes, and leads that never are.
            &b"\x80\xbf"[..],
            b"\xc0\xaf",
            b"\xc1\xbf",
            b"\xf5\x80\x80\x80",
            b"\xff",
            // Overlong: the first and the last of each length.
            b"\xe0\x80\xaf",
            b"\xe0\x9f\xbf",
            b"\xf0\x80\x80\x80",
            b"\xf0\x8f\xbf\xbf",
            // The surrogates, and past the last code point.
            b"\xed\xa0\x80",
            b"\xed\xbf\xbf",
            b"\xf4\x90\x80\x80",
            // C1 controls.
            b"\xc2\x80",
            b"\xc2\x9b",
            b"\xc2\x9f",
        ] {
            let (d, out) = fed(bad);
            assert!(out.is_empty() && !d.pending(), "{bad:x?}");
            assert_eq!(keys(&[bad, b"x"].concat()), [Char('x')], "{bad:x?}");
        }
    }

    /// Only a byte that can start a character waits for more.
    #[test]
    fn utf8_lead_bytes() {
        for b in 0x80..=0xff {
            let (d, out) = fed(&[b]);
            assert!(out.is_empty(), "{b:#x}");
            assert_eq!(d.pending(), (0xc2..=0xf4).contains(&b), "{b:#x}");
        }
    }

    #[test]
    fn a_character_cut_short_is_dropped() {
        // autorewritten
        for cut in [&b"\xc3"[..], b"\xe2\x82", b"\xf0\x9f\x98"] {
            assert_eq!(keys(cut), [], "{cut:x?}");
            assert_eq!(keys(&[cut, b"z"].concat()), [Char('z')], "{cut:x?}");
            assert_eq!(
                keys(&[cut, "€".as_bytes()].concat()),
                [Char('€')],
                "{cut:x?}"
            );
            assert_eq!(keys(&[cut, b"\x1b[A"].concat()), [Up], "{cut:x?}");
        }
    }

    /// The caller times the Esc timeout by `pending`, so it counts after
    /// every byte: true up to the last one, also in a character that
    /// already can't be one.
    #[test]
    fn pending_until_the_last_byte() {
        // autorewritten
        for whole in [
            &b"\x1b[A"[..],
            b"\x1b[1;5A",
            b"\x1b[15~",
            b"\x1b[[A",
            b"\x1b[[x",
            b"\x1bOA",
            b"\x1bO5M",
            b"\x1bq",
            b"\xc3\xa9",
            b"\xe2\x82\xac",
            b"\xf0\x9f\x98\x80",
            b"\xe0\x80\x80",
            b"\xed\xa0\x80",
            b"\xf0\x80\x80\x80",
            b"\xf4\x90\x80\x80",
        ] {
            for n in 0..=whole.len() {
                let waits = 0 < n && n < whole.len();
                assert_eq!(fed(&whole[..n]).0.pending(), waits, "{:x?}", &whole[..n]);
            }
        }
    }

    /// Where reads end is nothing to the decoder, but a timeout may come
    /// there: a mixed stream gives its keys with one after any whole key.
    #[test]
    fn a_mixed_stream_with_a_timeout_between_keys() {
        // autorewritten
        let all = b"ab\x1b[A\xc3\xa9\r\n\x1bOD\x1b[[E\x1b[1;5C\t";
        let want = [Char('a'), Char('b'), Up, Char('é'), Enter, Left, Right, Tab];
        assert_eq!(keys(all), want);
        for cut in 0..all.len() {
            let (mut d, mut out) = fed(&all[..cut]);
            if !d.pending() {
                d.timeout(&mut out);
            }
            for &b in &all[cut..] {
                d.feed(b, &mut out);
            }
            assert_eq!(out, want, "cut at {cut}");
        }
    }

    /// Fuzz-style (`BKO_RESCUE_FUZZ=N` for more): random bytes, skewed to
    /// where the states are, with timeouts at random moments.  It never
    /// panics, a timeout always leaves it at rest, and it never makes a
    /// control character.
    #[test]
    fn random_bytes_with_timeouts() {
        // autorewritten
        let mut r = Rng::new(0x2545_f491_4f6c_dd1d);
        for case in 0..fuzz_cases(100_000) {
            let mut d = Decoder::new();
            let mut out = Vec::new();
            let mut bytes = Vec::new();
            for _ in 0..r.below(48) {
                let b = match r.below(8) {
                    0 => 0x1b,
                    1 => *r.pick(b"[O"),
                    2 => *r.pick(b"0123456789"),
                    3 => *r.pick(b";ABCDM~\r\n"),
                    _ => r.below(256) as u8,
                };
                bytes.push(b);
                d.feed(b, &mut out);
                if r.below(16) == 0 {
                    d.timeout(&mut out);
                    assert!(!d.pending(), "case {case}: {bytes:x?}");
                }
            }
            d.timeout(&mut out);
            assert!(!d.pending(), "case {case}: {bytes:x?}");
            assert!(
                !out.iter().any(|k| matches!(k, Char(c) if c.is_control())),
                "case {case}: a control Char: {bytes:x?}"
            );
        }
    }

    /// A sequence never stays pending past `MAX_SEQ` bytes.
    #[test]
    fn never_held_past_max_seq() {
        // autorewritten
        let mut r = Rng::new(0x9e37_79b9);
        let mut d = Decoder::new();
        let mut out = Vec::new();
        let mut held = 0;
        for _ in 0..fuzz_cases(100_000) * 2 {
            let b = match r.below(6) {
                0 => 0x1b,
                1 => b'[',
                2 => *r.pick(b"0123456789"),
                3 => b';',
                _ => r.below(256) as u8,
            };
            d.feed(b, &mut out);
            held = if !d.pending() {
                0
            } else if b == 0x1b {
                1
            } else {
                held + 1
            };
            assert!(held <= MAX_SEQ, "held {held} bytes");
            out.clear();
        }
    }

    /// Random keys, each sent in one of its forms, with sequences that
    /// mean nothing and control bytes between them: exactly those keys
    /// come out.  Esc is an ESC with the timeout after it; after anything
    /// else a timeout may come or not.
    #[test]
    fn random_keys_round_trip() {
        // autorewritten
        const FORMS: &[(Key, &[&[u8]])] = &[
            (Up, &[b"\x1b[A", b"\x1bOA", b"\x1b[1;5A", b"\x1bO2A"]),
            (Down, &[b"\x1b[B", b"\x1bOB", b"\x1b[1;5B", b"\x1bO2B"]),
            (Right, &[b"\x1b[C", b"\x1bOC", b"\x1b[1;5C", b"\x1bO2C"]),
            (Left, &[b"\x1b[D", b"\x1bOD", b"\x1b[1;5D", b"\x1bO2D"]),
            (Enter, &[b"\r", b"\r\n", b"\x1bOM", b"\n"]),
            (Esc, &[b"\x1b"]),
            (Backspace, &[b"\x7f", b"\x08"]),
            (Tab, &[b"\t"]),
            (Space, &[b" "]),
        ];
        const CHARS: &[&str] = &["a", "Z", "0", "~", "[", "O", "é", "Ж", "€", "😀", "ß"];
        const NOISE: &[&[u8]] = &[
            b"\x1b[15~",
            b"\x1b[Z",
            b"\x1b[3~",
            b"\x1bOP",
            b"\x1b[[A",
            b"\x1b[[E",
            b"\x1b[[",
            b"\x1b[2;5A",
            b"\x00",
            b"\x03",
            b"\x1c",
        ];
        let mut r = Rng::new(0x0dd_ba11);
        for case in 0..fuzz_cases(100_000) / 10 {
            let mut d = Decoder::new();
            let (mut want, mut got) = (Vec::new(), Vec::new());
            // The bytes, and whether a timeout came after them.
            let mut sent: Vec<(&[u8], bool)> = Vec::new();
            for _ in 0..r.below(12) {
                let (key, bytes) = match r.below(8) {
                    0 | 1 => (None, *r.pick(NOISE)),
                    2..=4 => {
                        let c = *r.pick(CHARS);
                        (Some(chars(c)[0]), c.as_bytes())
                    }
                    _ => {
                        let &(key, forms) = r.pick(FORMS);
                        (Some(key), *r.pick(forms))
                    }
                };
                if bytes == b"\n" && matches!(sent.last(), Some((b"\r", _))) {
                    // It would be that CR's own LF.
                    continue;
                }
                for &b in bytes {
                    d.feed(b, &mut got);
                }
                let timeout = key == Some(Esc) || r.below(4) == 0;
                if timeout {
                    d.timeout(&mut got);
                }
                want.extend(key);
                sent.push((bytes, timeout));
            }
            d.timeout(&mut got);
            assert_eq!(got, want, "case {case}: {sent:x?}");
        }
    }
}
