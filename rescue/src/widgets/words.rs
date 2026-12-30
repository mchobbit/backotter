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

    fn typing(w: &mut Words, s: &str) {
        for ch in s.chars() {
            w.key(if ch == ' ' { Key::Space } else { Key::Char(ch) });
        }
    }

    #[test]
    fn completion_space_and_backspace() {
        let mut w = Words::new();
        typing(&mut w, "harv ");
        assert_eq!((w.word(0), w.cur), ("harvest", 1));
        typing(&mut w, "act ");
        assert_eq!((w.word(1), w.cur), ("act", 2), "a whole word that starts longer ones");
        typing(&mut w, "ribb");
        assert_eq!(w.line(true).as_str(), "Word 3: ribb -> ribbon.  Space takes it and moves to word 4.");
        typing(&mut w, "x");
        assert_eq!(w.line(true).as_str(), "Word 3 isn't one of the recovery words.");
        assert!(!w.key(Key::Space), "an unknown word isn't taken");
        for _ in 0..5 {
            w.key(Key::Backspace);
        }
        assert_eq!((w.word(2), w.cur), ("", 2));
        assert!(w.key(Key::Backspace));
        assert_eq!(w.cur, 1, "Backspace in an empty field goes back a word");
        assert!(!w.key(Key::Char('7')), "only letters");
        typing(&mut w, "ZZZZZZZZZZ");
        assert_eq!(w.word(1).len(), WORD_MAX, "at most the longest word");
    }

    #[test]
    fn take_needs_twelve_list_words() {
        let mut w = Words::new();
        assert!(w.take().err().unwrap().as_str().contains("word 1 is empty"));
        typing(&mut w, "legal winner thank year wave sausage worth useful legal winner thank yell");
        let s = w.take().ok().unwrap();
        assert_eq!(s.expose(), b"legal winner thank year wave sausage worth useful legal winner thank yellow");
        w.cur = 10;
        for _ in 0..5 {
            w.key(Key::Backspace);
        }
        typing(&mut w, "tha");
        assert_eq!(w.take().err().unwrap().as_str(), "Word 11: type more of it (tha: thank, that).");
    }

    #[test]
    fn it_draws_as_the_mock_does() {
        let mut w = Words::new();
        typing(&mut w, "harvest orbit velvet cannon noble tiger quantum elbow ribb");
        let mut c = Canvas::new(6, 80, DIALOG);
        w.draw(&mut c, 0, true);
        let d = c.dump(crate::term::out::Lines::Utf8, false);
        let rows: Vec<&str> = d.lines().collect();
        assert_eq!(&rows[0][..58], "       1 [harvest  ]      2 [orbit    ]      3 [velvet   ]");
        assert_eq!(&rows[3][..58], "      10 [         ]     11 [         ]     12 [         ]");
        assert!(rows[5].contains("Word 9: ribb -> ribbon.  Space takes it and moves to word 10."));
    }
}
