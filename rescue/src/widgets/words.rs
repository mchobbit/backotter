//! The recovery key's twelve word fields (rescue-screens.md, "Recovery
//! key"): rows of three, as the recovery sheet prints them, and a line
//! under them for the completion or the word that can't be on the list.
//!
//! - Letters type into the word with the focus (a-z, either case; any
//!   other character is ignored).  Space takes the completion, or the
//!   letters as typed when they make a whole word already, and moves to
//!   the next word.  Backspace in an empty field goes back a word.  Tab
//!   is the dialog's: it leaves the fields for the buttons.
//! - The completion shows on its own line, never inside the field, so it
//!   can't be taken for typed letters with colour off or in ASCII.
//! - The words are shown in clear (they are read off paper) but kept in
//!   fixed buffers wiped on drop, and handed on as one `Secret`.

use crate::bip39::{self, Typed, COUNT, WORD_MAX};
use crate::screen::{Canvas, DIALOG};
use crate::secret::{self, Secret};
use crate::term::keys::Key;
use crate::text::Clean;

use super::{NOTE, TEXT_COL};

/// Cells inside a word's brackets: the longest word and the insertion
/// point.
pub const CELL_W: u16 = WORD_MAX as u16 + 1;
/// A word's number, right-aligned in this many cells, then ` [`.
const NUM_W: usize = 4;
/// From one word's number to the next one's: the number, ` [`, the
/// cells, `]` and three spaces.
const STRIDE: u16 = NUM_W as u16 + 2 + CELL_W + 1 + 3;
/// Words a row.
pub const PER_ROW: usize = 3;
/// Rows the part takes: four of words, a blank one, the line under.
pub const HEIGHT: u16 = (COUNT / PER_ROW) as u16 + 2;

#[derive(Default)]
pub struct Words {
    /// Each word's letters, a-z, then zeros to the end of its buffer: the
    /// first zero is where the word ends, so nothing can be left past it.
    letters: [[u8; WORD_MAX]; COUNT],
    /// The word with the focus.
    pub cur: usize,
}

impl Drop for Words {
    fn drop(&mut self) {
        secret::wipe(self.letters.as_flattened_mut());
    }
}

impl Words {
    pub fn new() -> Words {
        Words::default()
    }

    /// Word `i`'s letters as typed.
    pub fn word(&self, i: usize) -> &str {
        let field = &self.letters[i];
        let len = field.iter().position(|&b| b == 0).unwrap_or(WORD_MAX);
        // Never the default: only a-z is ever stored.
        std::str::from_utf8(&field[..len]).unwrap_or_default()
    }

    /// A key; true when something changed, or Space took a word.
    pub fn key(&mut self, k: Key) -> bool {
        // autorewritten
        let i = self.cur;
        match k {
            Key::Char(c) if c.is_ascii_alphabetic() => {
                let Some(free) = self.letters[i].iter_mut().find(|b| **b == 0) else {
                    return false; // as long as the longest word already
                };
                *free = c.to_ascii_lowercase() as u8;
            }
            Key::Space => {
                let Some(full) = bip39::complete(self.word(i)) else { return false };
                let field = &mut self.letters[i];
                secret::wipe(field);
                field[..full.len()].copy_from_slice(full.as_bytes());
                self.cur = (i + 1).min(COUNT - 1);
            }
            Key::Backspace => match self.letters[i].iter_mut().rfind(|b| **b != 0) {
                Some(last) => *last = 0,
                None if i > 0 => self.cur -= 1,
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// What the line under the fields says: the completion of the word
    /// with the focus, or that a word can't be on the list: the one with
    /// the focus, else the first such.
    pub fn line(&self, focused: bool) -> Clean {
        // autorewritten
        let focus = focused.then_some(self.cur);
        if let Some(i) = focus {
            let letters = self.word(i);
            if let Typed::Completes(full) = bip39::typed(letters) {
                let next = if i + 1 < COUNT { format!(" and moves to word {}", i + 2) } else { String::new() };
                return Clean::ours(&format!("Word {}: {letters} -> {full}.  Space takes it{next}.", i + 1));
            }
        }
        let unknown = focus.into_iter().chain(0..COUNT).find(|&i| bip39::typed(self.word(i)) == Typed::Unknown);
        unknown.map(Self::not_listed).unwrap_or_default()
    }

    /// The twelve words, each completed, one space between, in a
    /// `Secret`; or why not yet, in words: the first fault.
    pub fn take(&self) -> Result<Secret, Clean> {
        // autorewritten
        let mut key = Secret::new();
        for i in 0..COUNT {
            let (n, letters) = (i + 1, self.word(i));
            let full = match bip39::typed(letters) {
                Typed::Whole(full) | Typed::Completes(full) => full,
                Typed::Empty => return Err(Clean::ours(&format!("Type all {COUNT} words first: word {n} is empty."))),
                Typed::Unknown => return Err(Self::not_listed(i)),
                Typed::Partial => {
                    // A few of the words it could be, not up to hundreds.
                    let could_be = bip39::starting(letters);
                    let some = could_be[..could_be.len().min(3)].join(", ");
                    return Err(Clean::ours(&format!("Word {n}: type more of it ({letters}: {some}).")));
                }
            };
            if i > 0 {
                key.push_byte(b' ');
            }
            for b in full.bytes() {
                key.push_byte(b);
            }
        }
        Ok(key)
    }

    /// Says that no word on the list starts as word `i` does.
    fn not_listed(i: usize) -> Clean {
        Clean::ours(&format!("Word {} isn't one of the recovery words.", i + 1))
    }

    /// The fields from `row` down, and the line under them.  With the
    /// focus on them, the current word's field is lit but for the cell of
    /// the insertion point, where the cursor is.
    pub fn draw(&self, c: &mut Canvas, row: u16, focused: bool) {
        // autorewritten
        for i in 0..COUNT {
            let r = row + (i / PER_ROW) as u16;
            let number = TEXT_COL + (i % PER_ROW) as u16 * STRIDE;
            let field = number + NUM_W as u16 + 2;
            c.text(r, number, &Clean::ours(&format!("{:>NUM_W$} [", i + 1)), DIALOG);
            c.fill(r, field, 1, CELL_W, DIALOG);
            let end = field + c.text(r, field, &Clean::ours(self.word(i)), DIALOG);
            c.text(r, field + CELL_W, &Clean::ours("]"), DIALOG);
            if focused && i == self.cur {
                c.recolour(r, field, 1, CELL_W, DIALOG.focus());
                c.recolour(r, end, 1, 1, DIALOG);
                c.cursor = Some((r, end));
            }
        }
        let line = self.line(focused);
        if !line.is_empty() {
            c.text(row + HEIGHT - 1, TEXT_COL, &line, NOTE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::BACKGROUND;
    use crate::term::out::Lines;
    use std::mem::MaybeUninit;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    /// Types `s`, a space as Space; false at the first key that changes nothing.
    fn typing(w: &mut Words, s: &str) -> bool {
        s.chars().all(|ch| w.key(if ch == ' ' { Key::Space } else { Key::Char(ch) }))
    }

    fn typed_in(s: &str) -> Words {
        let mut w = Words::default();
        assert!(typing(&mut w, s), "{s}");
        w
    }

    /// Backspace, once for each letter of the word with the focus.
    fn clear(w: &mut Words) {
        for _ in 0..w.word(w.cur).len() {
            w.key(Key::Backspace);
        }
    }

    fn panics<T>(f: impl FnOnce() -> T) -> bool {
        catch_unwind(AssertUnwindSafe(f)).is_err()
    }

    /// A canvas of `#`, so what isn't drawn over shows.
    fn used_canvas(rows: u16, cols: u16) -> Canvas {
        let mut c = Canvas::new(rows, cols, BACKGROUND);
        for r in 0..rows {
            c.text(r, 0, &Clean::ours(&"#".repeat(cols.into())), BACKGROUND);
        }
        c
    }

    #[test]
    fn letters_type_into_the_word_with_the_focus() {
        // autorewritten
        // All of ASCII, and letters outside it, though some are a-z in the
        // other case (the Kelvin sign) or in their low byte (U+0141).
        for ch in ('\0'..='\x7f').chain(['é', 'ı', 'ſ', '\u{141}', '\u{161}', '\u{212a}']) {
            let mut w = typed_in("act harv");
            let letter = ch.is_ascii_alphabetic();
            assert_eq!(w.key(Key::Char(ch)), letter, "{ch:?}");
            let want = if letter { format!("harv{}", ch.to_ascii_lowercase()) } else { "harv".to_string() };
            assert_eq!((w.word(0), w.word(1), w.cur), ("act", want.as_str(), 1), "{ch:?}");
        }
        let mut w = Words::new();
        assert!(typing(&mut w, "azzabcde"));
        assert!(!w.key(Key::Char('f')), "at most the longest word");
        w.cur = 11;
        assert!(typing(&mut w, "q"));
        let words: Vec<&str> = (0..COUNT).map(|i| w.word(i)).collect();
        assert_eq!(words, ["azzabcde", "", "", "", "", "", "", "", "", "", "", "q"]);
    }

    #[test]
    fn space_alone_takes_a_word_and_moves_on() {
        // autorewritten
        let mut w = Words::new();
        assert!(!w.key(Key::Space), "nothing typed");
        assert!(typing(&mut w, "harv"));
        for k in [Key::Up, Key::Down, Key::Left, Key::Right, Key::Tab, Key::Enter, Key::Esc] {
            assert!(!w.key(k), "{k:?}");
            assert_eq!((w.word(0), w.cur), ("harv", 0), "{k:?}");
        }
        assert!(w.key(Key::Space));
        assert_eq!((w.word(0), w.cur), ("harvest", 1));
        assert!(typing(&mut w, "act "), "a whole word that starts longer ones");
        assert_eq!((w.word(1), w.cur), ("act", 2));
        for short in ["yar", "ribx"] {
            assert!(typing(&mut w, short));
            assert!(!w.key(Key::Space), "{short} isn't a word");
            assert_eq!((w.word(2), w.cur), (short, 2));
            clear(&mut w);
        }
        w.cur = 10;
        assert!(typing(&mut w, "abst "));
        assert_eq!((w.word(10), w.cur), ("abstract", 11));
        assert!(typing(&mut w, "zoo "));
        assert!(w.key(Key::Space), "taken again");
        assert_eq!((w.word(11), w.cur), ("zoo", 11), "the last word keeps the focus");
    }

    #[test]
    fn backspace_takes_a_letter_or_goes_back_a_word() {
        // autorewritten
        let mut w = typed_in("abstract act ab");
        for (cur, left) in [(2, "a"), (2, ""), (1, "act"), (1, "ac"), (1, "a"), (1, ""), (0, "abstract"), (0, "abstrac")] {
            assert!(w.key(Key::Backspace));
            assert_eq!((w.cur, w.word(cur)), (cur, left));
        }
        clear(&mut w);
        assert_eq!(w.word(0), "");
        assert!(!w.key(Key::Backspace), "the first word, and empty");
        assert_eq!(w.cur, 0);
        assert!(typing(&mut w, "zoo"));
        assert_eq!(w.word(0), "zoo");
    }

    #[test]
    fn no_letter_outlives_its_word() {
        // autorewritten
        let mut m = MaybeUninit::<Words>::uninit();
        // Zeroed in place: `MaybeUninit::zeroed` may lose the padding's
        // zeros as it returns.
        // SAFETY: `m` is a whole `Words`' memory, aligned and writable.
        unsafe { m.as_mut_ptr().write_bytes(0, 1) };
        // All of that memory, wherever in it the letters are kept.
        let memory = |m: &MaybeUninit<Words>| {
            // SAFETY: every byte of `m`, padding too, was zeroed above.  Since
            // then `m` hasn't moved and only integers in it were written, by
            // `drop` too, never a whole `Words`: every byte is initialised.
            unsafe { std::slice::from_raw_parts(m.as_ptr().cast::<u8>(), size_of::<Words>()) }.to_vec()
        };
        // SAFETY: `Words` is integers only, for which zeros are valid.
        let w = unsafe { m.assume_init_mut() };
        assert!(typing(w, "abstract"));
        clear(w);
        assert!(memory(&m).iter().all(|&b| b == 0), "letters taken back are zeroed");
        // SAFETY: as above; only its own methods have written to it.
        let w = unsafe { m.assume_init_mut() };
        assert!(typing(w, "harv orbit"));
        w.cur = 11;
        assert!(typing(w, "yellowzz"));
        w.cur = 0;
        let letters: Vec<u8> = memory(&m).into_iter().filter(u8::is_ascii_alphabetic).collect();
        assert_eq!(letters, b"harvestorbityellowzz", "each letter once");
        // SAFETY: a valid `Words`, dropped only here and not used as one after.
        unsafe { m.assume_init_drop() };
        assert!(memory(&m).iter().all(|&b| b == 0), "wiped on drop");
    }

    #[test]
    fn the_line_completes_or_names_a_word() {
        // autorewritten
        let mut w = Words::new();
        assert_eq!((w.line(true).as_str(), w.line(false).as_str()), ("", ""));
        typing(&mut w, "ribb");
        assert_eq!(w.line(true).as_str(), "Word 1: ribb -> ribbon.  Space takes it and moves to word 2.");
        assert_eq!(w.line(false).as_str(), "");
        w.cur = 11;
        typing(&mut w, "zz");
        assert_eq!(w.line(false).as_str(), "Word 12 isn't one of the recovery words.");
        w.cur = 4;
        typing(&mut w, "qq");
        // (the focus, the line with it, the line without)
        let five = "Word 5 isn't one of the recovery words.";
        for (cur, focused) in [
            (0, "Word 1: ribb -> ribbon.  Space takes it and moves to word 2."),
            (1, five),
            (4, five),
            (11, "Word 12 isn't one of the recovery words."),
        ] {
            w.cur = cur;
            assert_eq!((w.line(true).as_str(), w.line(false).as_str()), (focused, five), "focus on word {}", cur + 1);
        }
        w.cur = 0;
        typing(&mut w, "x");
        assert_eq!(w.line(false).as_str(), "Word 1 isn't one of the recovery words.");

        let mut w = Words::new();
        for (cur, line) in [
            (10, "Word 11: harv -> harvest.  Space takes it and moves to word 12."),
            (11, "Word 12: harv -> harvest.  Space takes it."),
        ] {
            w.cur = cur;
            typing(&mut w, "harv");
            assert_eq!(w.line(true).as_str(), line);
        }
        w.key(Key::Space);
        assert_eq!(w.line(true).as_str(), "", "a whole word needs no line");
    }

    #[test]
    fn take_gives_the_key_or_the_first_fault() {
        // autorewritten
        let refused = |w: &Words| w.take().err().map(|e| e.as_str().to_string()).unwrap_or_default();
        let mut w = Words::new();
        assert_eq!(refused(&w), "Type all 12 words first: word 1 is empty.");
        // The last word is only typed: `take` completes it.
        typing(&mut w, "legal winner thank year wave sausage worth useful legal winner thank yell");
        let key = w.take().expect("twelve words");
        assert_eq!(key.expose(), b"legal winner thank year wave sausage worth useful legal winner thank yellow");
        // Each fault stands before the ones made so far, so it is the one named.
        for (i, letters, why) in [
            (11, "", "Type all 12 words first: word 12 is empty."),
            (10, "tha", "Word 11: type more of it (tha: thank, that)."),
            (6, "yar", "Word 7: type more of it (yar: yard)."),
            (5, "qq", "Word 6 isn't one of the recovery words."),
            (3, "", "Type all 12 words first: word 4 is empty."),
            (1, "a", "Word 2: type more of it (a: abandon, ability, able)."),
            (0, "ribbx", "Word 1 isn't one of the recovery words."),
        ] {
            w.cur = i;
            clear(&mut w);
            typing(&mut w, letters);
            assert_eq!(refused(&w), why);
        }
    }

    #[test]
    fn it_draws_as_the_mock_does() {
        // autorewritten
        // The glyphs, then the colours: b not drawn, d the dialog, D the
        // focus, h bold.  Only the ninth word's cells show the focus, but
        // for the insertion point.
        let with_focus = "\
##################################################################
####   1 [harvest  ]###   2 [orbit    ]###   3 [velvet   ]########
####   4 [cannon   ]###   5 [noble    ]###   6 [tiger    ]########
####   7 [abstract ]###   8 [elbow    ]###   9 [ribb     ]########
####  10 [         ]###  11 [         ]###  12 [         ]########
##################################################################
####Word 9: ribb -> ribbon.  Space takes it and moves to word 10.#
##################################################################

bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
bbbbddddddddddddddddbbbddddddddddddddddbbbddddddddddddddddbbbbbbbb
bbbbddddddddddddddddbbbddddddddddddddddbbbddddddddddddddddbbbbbbbb
bbbbddddddddddddddddbbbddddddddddddddddbbbddddddDDDDdDDDDdbbbbbbbb
bbbbddddddddddddddddbbbddddddddddddddddbbbddddddddddddddddbbbbbbbb
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
bbbbhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhb
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        // No line, no focus shown, the cursor left where it was.
        let without = "\
##################################################################
####   1 [harvest  ]###   2 [orbit    ]###   3 [velvet   ]########
####   4 [cannon   ]###   5 [noble    ]###   6 [tiger    ]########
####   7 [abstract ]###   8 [elbow    ]###   9 [ribb     ]########
####  10 [         ]###  11 [         ]###  12 [         ]########
##################################################################
##################################################################
##################################################################

bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
bbbbddddddddddddddddbbbddddddddddddddddbbbddddddddddddddddbbbbbbbb
bbbbddddddddddddddddbbbddddddddddddddddbbbddddddddddddddddbbbbbbbb
bbbbddddddddddddddddbbbddddddddddddddddbbbddddddddddddddddbbbbbbbb
bbbbddddddddddddddddbbbddddddddddddddddbbbddddddddddddddddbbbbbbbb
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let w = typed_in("harvest orbit velvet cannon noble tiger abstract elbow ribb");
        for (focused, want, cursor) in [(true, with_focus, (3, 52)), (false, without, (7, 7))] {
            let mut c = used_canvas(8, 66);
            c.cursor = Some((7, 7));
            w.draw(&mut c, 1, focused);
            let dump = c.dump(Lines::Ascii, true);
            let (drawn, _legend) = dump.rsplit_once("\n\n").expect("the cells, then the legend");
            assert!(drawn == want, "focus {focused}, drawn:\n{drawn}\n\nwanted:\n{want}");
            assert_eq!(c.cursor, Some(cursor), "focus {focused}");
        }
    }

    #[test]
    fn each_word_shows_the_focus_but_for_the_insertion_point() {
        // autorewritten
        let mut w = typed_in("act orbit velvet abstract noble tiger quantum elbow ribbon zoo harvest a");
        for cur in 0..COUNT {
            w.cur = cur;
            let mut c = used_canvas(6, 80);
            w.draw(&mut c, 0, true);
            let (r, field) = (cur as u16 / 3, 10 + cur as u16 % 3 * 19);
            let len = w.word(cur).len() as u16;
            assert_eq!(c.cursor, Some((r, field + len)), "word {}", cur + 1);
            for (row, col) in (0..6).flat_map(|row| (0..80).map(move |col| (row, col))) {
                let lit = row == r && (field..field + 9).contains(&col) && col != field + len;
                let attr = c.get(row, col).map(|cell| cell.attr);
                assert_eq!(attr == Some(DIALOG.focus()), lit, "word {}, row {row}, column {col}", cur + 1);
                assert!(row < 4 || attr == Some(BACKGROUND), "word {}: nothing under the words, column {col}", cur + 1);
            }
        }
    }

    #[test]
    fn a_small_canvas_cuts_it_off() {
        // autorewritten
        let w = typed_in("act orbit abstracz");
        let drawn = |rows, cols| {
            let mut c = used_canvas(rows, cols);
            w.draw(&mut c, 0, true);
            c
        };
        let whole = drawn(6, 66);
        // The cursor goes after the letters that fit; rows don't count.
        for (rows, cols, end) in [(6, 57, 56), (6, 55, 55), (3, 49, 49), (6, 30, 48), (1, 7, 48), (0, 66, 56), (0, 0, 48)] {
            let c = drawn(rows, cols);
            for (r, col) in (0..rows).flat_map(|r| (0..cols).map(move |col| (r, col))) {
                assert_eq!(c.get(r, col), whole.get(r, col), "{rows} x {cols}: row {r}, column {col}");
            }
            assert_eq!(c.cursor, Some((0, end)), "{rows} x {cols}");
        }
    }

    #[test]
    fn a_row_too_far_down() {
        // autorewritten
        // Rows past u16's end panic where overflow is checked: the last row
        // of words always, the line's only when there is a line.
        let w = typed_in("harv");
        for (row, focused, overflows) in
            [(65529, true, false), (65530, true, true), (65530, false, false), (65532, false, false), (65533, false, true)]
        {
            let stopped = panics(|| w.draw(&mut Canvas::standard(), row, focused));
            assert_eq!(stopped, overflows && cfg!(debug_assertions), "row {row}, focus {focused}");
        }
    }

    #[test]
    fn a_focus_past_the_last_word() {
        // autorewritten
        let mut w = typed_in("qq");
        for cur in [COUNT, usize::MAX] {
            w.cur = cur;
            // What needs the word with the focus panics; the rest works.
            for k in [Key::Char('a'), Key::Space, Key::Backspace] {
                assert!(panics(|| w.key(k)), "{k:?}");
            }
            assert!(!w.key(Key::Tab) && !w.key(Key::Char('7')));
            assert!(panics(|| w.line(true).is_empty()));
            assert_eq!(w.line(false).as_str(), "Word 1 isn't one of the recovery words.");
            assert!(panics(|| w.draw(&mut Canvas::standard(), 0, true)));
            w.draw(&mut Canvas::standard(), 0, false);
            assert!(w.take().is_err());
            assert_eq!((w.word(0), w.cur), ("qq", cur));
        }
        assert!(panics(|| w.word(COUNT).len()));
    }
}
