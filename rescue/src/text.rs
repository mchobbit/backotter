//! Every string from outside goes through here before it can be shown:
//! bko-holt's output, rustic-bko's, the config partition, the disks'
//! models, serials and labels, hostnames, paths, log lines and errors.
//! `Clean` is the only string type the screen takes, so an unsanitised
//! string can't reach a terminal (docs/design/rescue-tui.md, "Security").
//!
//! - C0 controls and DEL become `?`; a tab becomes a space.  A newline
//!   survives only in `Clean::text`, which a widget splits or wraps.
//! - C1 controls (U+0080-U+009F) become `?`: a terminal not in UTF-8 mode
//!   reads 0x9B as CSI.
//! - Non-ASCII is kept only from a table of width-1 letters (Latin-1,
//!   Latin Extended-A and -B, Greek, Cyrillic, less combining marks and
//!   unassigned code points).  Everything else becomes `?`: bidi controls,
//!   zero-width characters, wide characters, emoji, private use.
//! - In the DEC and ASCII line styles every non-ASCII character is shown
//!   as `?`.  That happens at render (`shown`), so a change of profile
//!   needs no cleaning again.
//!
//! So every character of a `Clean` is one cell wide, and its width is its
//! length in characters.

use crate::term::out::Lines;

/// The caps on fields from outside, in characters, applied before
/// wrapping.  A longer string is cut, its last character `>`.
pub mod cap {
    pub const HOSTNAME: usize = 64;
    pub const MODEL: usize = 48;
    pub const SERIAL: usize = 48;
    /// A problem's text.
    pub const PROBLEM: usize = 2048;
    pub const LOG_LINE: usize = 512;
    /// Anything else on one line: a label, a path, a snapshot's tag.
    pub const LINE: usize = 256;
}

/// The mark at the end of a string cut short, by a cap or to fit.
pub const CUT: char = '>';

/// Whether `c` may stay in a `Clean`: printable ASCII, or a width-1
/// letter from the table.
pub fn allowed(c: char) -> bool {
    // autoreviewed: original kept
    match c as u32 {
        0x20..=0x7e => true,
        // Latin-1's letters and signs; the soft hyphen is width 0 on some
        // consoles.
        0xa0..=0xff => c != '\u{ad}',
        // Latin Extended-A and -B.
        0x100..=0x24f => true,
        // Greek, less its unassigned code points.
        0x370..=0x3ff => !matches!(
            c as u32,
            0x378 | 0x379 | 0x380..=0x383 | 0x38b | 0x38d | 0x3a2
        ),
        // Cyrillic, less its combining marks (U+0483-U+0489).
        0x400..=0x482 | 0x48a..=0x4ff => true,
        _ => false,
    }
}

/// A character as a profile shows it: what `allowed` keeps in UTF-8, only
/// printable ASCII in DEC and ASCII; anything else is `?`.
pub fn shown(c: char, lines: Lines) -> char {
    if c.is_ascii() {
        return if (' '..='~').contains(&c) { c } else { '?' };
    }
    if lines == Lines::Utf8 && allowed(c) {
        c
    } else {
        '?'
    }
}

/// A string from outside (argv, the environment, a tty's name) as any
/// console may print it: printable ASCII only, no cap.  For messages
/// outside the screen (stderr, `--profile`).
pub fn ascii(s: &str) -> String {
    s.chars().map(|c| shown(c, Lines::Ascii)).collect()
}

/// A sanitised string: every character is `allowed` (one cell wide), or a
/// newline in one made by `Clean::text`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clean(String);

impl Clean {
    /// One line: a newline becomes `?` like any control character.
    pub fn line(s: &str, cap: usize) -> Clean {
        Clean::make(s, cap, false)
    }

    /// Text that a widget wraps or splits: newlines kept, `\r\n` read as
    /// one newline.
    pub fn text(s: &str, cap: usize) -> Clean {
        Clean::make(s, cap, true)
    }

    /// One of our own strings (later `app/strings.rs`), which never needs
    /// cleaning: debug builds and the tests check it comes out unchanged.
    pub fn ours(s: &str) -> Clean {
        let c = Clean::text(s, usize::MAX);
        debug_assert_eq!(c.0, s, "our own string isn't clean");
        c
    }

    fn make(s: &str, cap: usize, newlines: bool) -> Clean {
        // autoreviewed: original kept
        let mut out = String::with_capacity(s.len().min(cap.saturating_mul(2)).min(64 * 1024));
        let mut n = 0;
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            if c == '\r' && newlines && it.peek() == Some(&'\n') {
                continue;
            }
            if n == cap {
                // There is more: the last kept character becomes the mark.
                if out.pop().is_some() {
                    out.push(CUT);
                }
                break;
            }
            out.push(match c {
                '\t' => ' ',
                '\n' if newlines => '\n',
                c if allowed(c) => c,
                _ => '?',
            });
            n += 1;
        }
        Clean(out)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Cells it takes on one line: its length in characters (newlines
    /// counted as one each, though a widget splits on them first).
    pub fn width(&self) -> usize {
        self.0.chars().count()
    }

    pub fn chars(&self) -> std::str::Chars<'_> {
        self.0.chars()
    }

    /// The lines of a `Clean::text`, each with no newline.
    pub fn lines(&self) -> Vec<Clean> {
        self.0.split('\n').map(|l| Clean(l.to_string())).collect()
    }

    /// At most `w` cells: a longer string keeps `w - 1` characters and
    /// ends in `>`.  A newline counts as a cell, as in `width`.
    pub fn truncate(&self, w: usize) -> Clean {
        // autoreviewed: original kept
        if self.width() <= w {
            return self.clone();
        }
        if w == 0 {
            return Clean::default();
        }
        let mut s: String = self.0.chars().take(w - 1).collect();
        s.push(CUT);
        Clean(s)
    }

    /// Joined with another, as one string.
    pub fn join(&self, sep: &str, other: &Clean) -> Clean {
        let mut s = self.0.clone();
        s.push_str(Clean::ours(sep).as_str());
        s.push_str(&other.0);
        Clean(s)
    }
}

/// Wrap at word boundaries to `width` cells.  Each newline starts a new
/// paragraph, and an empty one is an empty line.  A paragraph's leading
/// spaces indent its first line, if the first word fits after them.  The
/// spaces between two words on one line are kept as they are (two after a
/// full stop stay two); at a break they go.  A word longer than the width
/// goes on lines of its own, cut every `width` cells: a serial or a path
/// is shown whole, if broken.
pub fn wrap(t: &Clean, width: usize) -> Vec<Clean> {
    // autorewritten
    let width = width.max(1);
    let mut lines = Vec::new();
    for para in t.as_str().split('\n') {
        // Only ' ' parts words: plain `trim` would take no-break spaces too.
        let mut rest = para.trim_end_matches(' ');
        // While a character stands past the width, the rest needs a break.
        while let Some((end, past)) = rest.char_indices().nth(width) {
            let gap = if past == ' ' {
                Some(end)
            } else {
                rest[..end].rfind(' ')
            };
            if let Some(gap) = gap {
                let line = rest[..gap].trim_end_matches(' ');
                // Nothing but spaces: an indent too wide for its word.  It
                // goes, and leaves no empty line.
                if !line.is_empty() {
                    lines.push(Clean(line.to_string()));
                }
                rest = rest[gap..].trim_start_matches(' ');
            } else {
                // One word fills the width and goes on.
                lines.push(Clean(rest[..end].to_string()));
                rest = &rest[end..];
            }
        }
        lines.push(Clean(rest.to_string()));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Rng, fuzz_cases};

    fn line(s: &str) -> String {
        Clean::line(s, cap::LINE).as_str().to_string()
    }

    fn text(s: &str, cap: usize) -> String {
        Clean::text(s, cap).as_str().to_string()
    }

    fn strs(lines: &[Clean]) -> Vec<&str> {
        lines.iter().map(Clean::as_str).collect()
    }

    #[track_caller]
    fn wraps(s: &str, width: usize, want: &[&str]) {
        let got = wrap(&Clean::text(s, cap::PROBLEM), width);
        assert_eq!(strs(&got), want, "{s:?} to {width}");
    }

    // Characters and caps.

    #[test]
    fn the_whole_width_one_table() {
        // autorewritten
        let table = [
            0x20..=0x7e,
            // Latin, less the soft hyphen.
            0xa0..=0xac,
            0xae..=0x24f,
            // Greek, less what is unassigned.
            0x370..=0x377,
            0x37a..=0x37f,
            0x384..=0x38a,
            0x38c..=0x38c,
            0x38e..=0x3a1,
            0x3a3..=0x3ff,
            // Cyrillic, less the combining marks.
            0x400..=0x482,
            0x48a..=0x4ff,
        ];
        for c in '\0'..=char::MAX {
            let listed = table.iter().any(|range| range.contains(&u32::from(c)));
            assert_eq!(allowed(c), listed, "{c:?}");
        }
    }

    #[test]
    fn shown_per_line_style() {
        // autorewritten
        for (c, utf8, others) in [
            ('x', 'x', 'x'),
            ('-', '-', '-'),
            (' ', ' ', ' '),
            ('~', '~', '~'),
            ('é', 'é', '?'),
            ('Ж', 'Ж', '?'),
            ('中', '?', '?'),
            ('\u{ad}', '?', '?'),
            ('\u{9b}', '?', '?'),
            ('\x1b', '?', '?'),
            ('\x7f', '?', '?'),
            // `Clean` has a use for these two; a cell has none.
            ('\t', '?', '?'),
            ('\n', '?', '?'),
        ] {
            assert_eq!(shown(c, Lines::Utf8), utf8, "{c:?}");
            assert_eq!(shown(c, Lines::Dec), others, "{c:?}");
            assert_eq!(shown(c, Lines::Ascii), others, "{c:?}");
        }
    }

    #[test]
    fn ascii_has_a_question_mark_per_character_and_no_cap() {
        assert_eq!(ascii("pts/3\x1b]0;x\x07é中\t\n"), "pts/3?]0;x?????");
        let long = "x".repeat(10_000);
        assert_eq!(ascii(&long), long);
    }

    #[test]
    fn the_caps() {
        assert_eq!((cap::HOSTNAME, cap::MODEL, cap::SERIAL), (64, 48, 48));
        assert_eq!((cap::PROBLEM, cap::LOG_LINE, cap::LINE), (2048, 512, 256));
        assert_eq!(CUT, '>');
    }

    // Clean.

    #[test]
    fn controls_and_escapes_become_question_marks() {
        assert_eq!(line("a\x1b[31mb\u{9b}1m\x07\x7f\n"), "a?[31mb?1m???");
        assert_eq!(line("tab\there"), "tab here");
        assert_eq!(line("\u{202e}evil\u{200b}\u{feff}"), "?evil??");
    }

    #[test]
    fn only_width_one_letters_stay() {
        let letters = "Łódź Ελλάδα Москва é ñ ß a\u{a0}b";
        assert_eq!(line(letters), letters);
        // Wide, emoji, combining, private use, soft hyphen, unassigned
        // Greek, combining Cyrillic.
        assert_eq!(line("中😀e\u{301}\u{e000}\u{ad}\u{378}\u{483}"), "??e?????");
    }

    #[test]
    fn newlines_stay_in_text_only() {
        assert_eq!(line("a\nb\r\nc"), "a?b??c");
        assert_eq!(text("one\r\ntwo\nthree\r", 99), "one\ntwo\nthree?");
        // Only the CR right before the LF belongs to it.
        assert_eq!(text("a\r\r\nb\rc\n", 99), "a?\nb?c\n");
        assert_eq!(text("tab\there\x1b", 99), "tab here?");
    }

    #[test]
    fn caps_cut_with_the_mark() {
        // autorewritten
        for (cap, want) in [(0, ""), (1, ">"), (4, "abc>"), (6, "abcdef"), (7, "abcdef")] {
            assert_eq!(Clean::line("abcdef", cap).as_str(), want, "cap {cap}");
            assert_eq!(text("abcdef", cap), want, "cap {cap}");
        }
        assert_eq!(text("", 0), "");
        // Characters, not bytes.
        assert_eq!(text("éèê", 3), "éèê");
        assert_eq!(text("éèêë", 3), "éè>");
        let host = Clean::line(&"h".repeat(100), cap::HOSTNAME);
        assert_eq!(host.width(), cap::HOSTNAME);
        assert_eq!(Clean::line("abc", usize::MAX).as_str(), "abc");
    }

    #[test]
    fn a_cap_at_a_newline() {
        // autorewritten
        // CR LF counts once.
        assert_eq!(text("ab\r\ncd", 5), "ab\ncd");
        assert_eq!(text("ab\r\ncd", 4), "ab\n>");
        assert_eq!(text("ab\r\nc", 3), "ab>");
        assert_eq!(text("ab\r\n", 3), "ab\n");
        assert_eq!(text("ab\r\n", 2), "a>");
        assert_eq!(text("ab\r", 2), "a>");
        // The mark takes the place of a newline too.
        assert_eq!(text("a\nbc", 2), "a>");
    }

    #[test]
    fn our_strings_pass_unchanged() {
        // autorewritten
        for s in [
            "",
            "BackOtter rescue",
            "<  OK  >",
            "^ more above",
            "Tab: move | Enter: choose",
            "a\nb",
        ] {
            assert_eq!(Clean::ours(s).as_str(), s);
        }
        let long = "x".repeat(100_000);
        assert_eq!(Clean::ours(&long).as_str(), long);
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "our own string isn't clean")]
    fn an_unclean_string_of_ours_panics_in_debug() {
        Clean::ours("a\x1b[2J");
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "our own string isn't clean")]
    fn an_unclean_separator_panics_in_debug() {
        Clean::default().join("\t", &Clean::default());
    }

    #[test]
    #[cfg(not(debug_assertions))]
    fn an_unclean_string_of_ours_is_cleaned_in_release() {
        assert_eq!(Clean::ours("a\x1b[2J").as_str(), "a?[2J");
        let joined = Clean::ours("a").join("\t\x07", &Clean::ours("b"));
        assert_eq!(joined.as_str(), "a ?b");
    }

    #[test]
    fn empty_and_width() {
        assert!(Clean::default().is_empty());
        assert!(Clean::line("abc", 0).is_empty());
        assert!(!Clean::line(" ", 9).is_empty());
        assert!(!Clean::text("\n", 9).is_empty());
        assert_eq!(Clean::default().width(), 0);
        assert_eq!(Clean::text("é\nЖ", 9).width(), 3);
    }

    #[test]
    fn lines_split_at_every_newline() {
        // autorewritten
        for (s, want) in [
            ("a\n\nb", &["a", "", "b"][..]),
            ("", &[""]),
            ("a\n", &["a", ""]),
            ("\n", &["", ""]),
            (" a ", &[" a "]),
        ] {
            assert_eq!(strs(&Clean::text(s, 10).lines()), want, "{s:?}");
        }
    }

    #[test]
    fn truncate_to_a_width() {
        // autorewritten
        let path = Clean::line("/dev/disk/by-id/ata-SAMSUNG", cap::LINE);
        assert_eq!(path.truncate(10).as_str(), "/dev/disk>");
        assert_eq!(path.truncate(1).as_str(), ">");
        assert_eq!(path.truncate(0).as_str(), "");
        assert_eq!(path.truncate(path.width()), path);
        assert_eq!(path.truncate(100), path);
        assert_eq!(Clean::default().truncate(0).as_str(), "");
        assert_eq!(Clean::text("éè\nê", 9).truncate(3).as_str(), "éè>");
        assert_eq!(Clean::text("a\nbc", 9).truncate(3).as_str(), "a\n>");
    }

    #[test]
    fn join_keeps_all_three_and_has_no_cap() {
        let (a, b) = (Clean::text("a\né", 9), Clean::line("b", 9));
        assert_eq!(a.join(", ", &b).as_str(), "a\né, b");
        assert_eq!(b.join("\n", &a).as_str(), "b\na\né");
        assert_eq!(a.join("", &Clean::default()), a);
        assert_eq!(Clean::default().join(" ", &b).as_str(), " b");
        let long = Clean::line(&"x".repeat(5000), 5000);
        assert_eq!(long.join(" ", &long).width(), 10_001);
    }

    // Wrapping.

    #[test]
    fn wrap_at_words() {
        // autorewritten
        wraps(
            "the quick brown fox jumps",
            10,
            &["the quick", "brown fox", "jumps"],
        );
        wraps("exactly10c", 10, &["exactly10c"]);
        // Cells, not bytes.
        wraps("éé éé éé", 5, &["éé éé", "éé"]);
        // A no-break space is part of its word.
        wraps("a b\u{a0}c", 3, &["a", "b\u{a0}c"]);
        wraps("ab cd", usize::MAX, &["ab cd"]);
    }

    #[test]
    fn spaces_stay_within_a_line_and_go_at_a_break() {
        wraps("a  b   c", 10, &["a  b   c"]);
        wraps("One.  Two.  Three.", 11, &["One.  Two.", "Three."]);
        wraps("ab  cd", 6, &["ab  cd"]);
        wraps("ab  cd", 5, &["ab", "cd"]);
        wraps("trailing   ", 20, &["trailing"]);
        wraps("   ", 10, &[""]);
    }

    #[test]
    fn leading_spaces_indent_if_the_first_word_fits() {
        wraps("  1) lovelace newest", 13, &["  1) lovelace", "newest"]);
        wraps("  ab", 4, &["  ab"]);
        wraps("   ab", 4, &["ab"]);
        wraps("   ab c", 4, &["ab c"]);
        wraps("  abcde", 4, &["abcd", "e"]);
        // Each paragraph has its own.
        wraps("\n  x\n y", 10, &["", "  x", " y"]);
    }

    #[test]
    fn each_newline_starts_a_paragraph() {
        wraps("one\n\ntwo", 10, &["one", "", "two"]);
        wraps("", 10, &[""]);
        wraps("one\n", 10, &["one", ""]);
        wraps("\n", 10, &["", ""]);
    }

    #[test]
    fn a_long_word_goes_on_lines_of_its_own() {
        // autorewritten
        wraps(
            "serial ABCDEFGHIJKLMNOPQRSTUVWXYZ end",
            10,
            &["serial", "ABCDEFGHIJ", "KLMNOPQRST", "UVWXYZ end"],
        );
        // An exact multiple leaves no empty line.
        wraps("ABCDEFGHIJ", 5, &["ABCDE", "FGHIJ"]);
        wraps("abcd e", 4, &["abcd", "e"]);
        wraps("abcdefgh i", 4, &["abcd", "efgh", "i"]);
        wraps("éèêë a", 3, &["éèê", "ë a"]);
    }

    #[test]
    fn a_width_of_0_wraps_as_1() {
        wraps("ab c", 0, &["a", "b", "c"]);
        wraps("", 0, &[""]);
    }

    // Random strings.

    /// A random string of the kinds of characters that matter: ASCII, C0,
    /// C1, DEL, ESC sequences, bidi and zero-width, combining, wide and
    /// emoji, the width-1 table's letters, and their neighbours.
    fn hostile(r: &mut Rng, max: usize) -> String {
        // autorewritten
        const PICKS: &[&str] = &[
            "\x1b[2J",
            "\x1b]0;title\x07",
            "\x1bP",
            "\u{9b}31m",
            "\r\n",
            "\n",
            "\t",
            "\x7f",
            "\u{202e}",
            "\u{200b}",
            "\u{feff}",
            "e\u{301}",
            "中",
            "😀",
            "\u{e000}",
            "\u{ad}",
            "Łódź",
            "Ελλάδα",
            "Москва",
            "\u{483}",
            "\u{378}",
            "\u{10ffff}",
            "\u{2500}",
        ];
        let mut s = String::new();
        for _ in 0..r.below(max as u64 + 1) {
            match r.below(4) {
                0 => s.push_str(r.pick::<&str>(PICKS)),
                1 => s.push(char::from(r.below(0x80) as u8)),
                2 => s.push(char::from_u32(r.below(0x600) as u32).unwrap_or('x')),
                _ => s.push(char::from_u32(r.below(0x11_0000) as u32).unwrap_or('y')),
            }
        }
        s
    }

    /// Fuzz-style (BKO_RESCUE_FUZZ=N for more): no control character or
    /// escape comes out, the width is the length, the caps hold and cut as
    /// `truncate` does, cleaning is idempotent, each profile shows only
    /// what it may, and wrapping keeps to the width and loses only spaces.
    #[test]
    fn random_strings() {
        // autorewritten
        let mut r = Rng::new(0x5eed_c1ea);
        for case in 0..fuzz_cases(100_000) {
            let s = hostile(&mut r, 24);
            let cap = 1 + r.below(40) as usize;
            let newlines = r.below(2) == 0;
            let clean = if newlines { Clean::text } else { Clean::line };

            let c = clean(&s, cap);
            assert!(c.width() <= cap, "case {case}: {s:?} cap {cap}: {c:?}");
            assert_eq!(c.width(), c.as_str().chars().count());
            for ch in c.chars() {
                assert!(
                    allowed(ch) || (newlines && ch == '\n'),
                    "case {case}: {s:?} gave {ch:?}"
                );
                if ch == '\n' {
                    continue;
                }
                assert_eq!(shown(ch, Lines::Utf8), ch, "case {case}");
                for lines in [Lines::Dec, Lines::Ascii] {
                    let sh = shown(ch, lines);
                    assert!((' '..='~').contains(&sh), "case {case}: {sh:?}");
                }
            }
            assert_eq!(clean(c.as_str(), cap), c, "case {case}: not idempotent");
            assert_eq!(
                clean(&s, usize::MAX).truncate(cap),
                c,
                "case {case}: {s:?} cap {cap}"
            );

            let width = 1 + r.below(30) as usize;
            let wrapped = wrap(&c, width);
            for line in &wrapped {
                assert!(
                    line.width() <= width,
                    "case {case}: {line:?} wider than {width}"
                );
                assert!(!line.as_str().contains('\n'));
            }
            let solid = |ch: &char| !matches!(ch, ' ' | '\n');
            assert!(
                wrapped
                    .iter()
                    .flat_map(Clean::chars)
                    .filter(solid)
                    .eq(c.chars().filter(solid)),
                "case {case}: {c:?} to {width} gave {wrapped:?}"
            );
        }
    }
}
