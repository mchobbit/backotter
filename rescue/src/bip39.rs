//! BIP39's English word list, for the recovery key screen
//! (rescue-screens.md, "Recovery key"): there a word is completed from its
//! first four letters, and one that can't be on the list is named as it is
//! typed.
//!
//! The list isn't secret and is fixed by BIP39.  holt-json.md's open
//! question 9 (where bko-rescue gets it) is unanswered; this takes the
//! list as a copy of holt's own `holt/src/bip39-english.txt` beside this
//! file, so a build still needs only `rescue/` and `holt/src/json.rs`,
//! and a test checks the copy is holt's, byte for byte.  The check of a
//! whole key stays in bko-holt (`recovery-words OUT --json`, J21): this
//! only completes and names words.

use std::sync::OnceLock;

/// How many words a recovery key has.
pub const COUNT: usize = 12;

/// The longest word on the list.
pub const WORD_MAX: usize = 8;

/// Letters that pick a word: BIP39's words differ in their first four.
pub const UNIQUE: usize = 4;

const LIST_TEXT: &str = include_str!("bip39-english.txt");

/// The 2048 words, in the list's (alphabetical) order.
pub fn list() -> &'static [&'static str] {
    static LIST: OnceLock<Vec<&'static str>> = OnceLock::new();
    LIST.get_or_init(|| LIST_TEXT.lines().collect())
}

/// The words starting with `prefix` (lower case a-z).
pub fn starting(prefix: &str) -> &'static [&'static str] {
    // In alphabetical order they are neighbours, from where `prefix` itself would be.
    let words = list();
    let rest = &words[words.partition_point(|w| *w < prefix)..];
    &rest[..rest.partition_point(|w| w.starts_with(prefix))]
}

/// What the letters typed so far say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    /// Nothing typed.
    Empty,
    /// No word starts with these letters: it can't be on the list.
    Unknown,
    /// A whole word already (`act`, `zoo`, or all of `harvest`).
    Whole(&'static str),
    /// Four letters or more that pick one word: `ribb` -> `ribbon`.
    Completes(&'static str),
    /// The start of more than one word, or fewer than four letters.
    Partial,
}

/// What `letters` say.  They must be lower case, as the list is: `ACT` is
/// `Unknown`.
pub fn typed(letters: &str) -> Typed {
    // autorewritten
    if letters.is_empty() {
        return Typed::Empty;
    }
    match starting(letters) {
        [] => Typed::Unknown,
        // A word comes before the longer ones it starts (`act`, `action`).
        [first, ..] if *first == letters => Typed::Whole(first),
        [only] if letters.len() >= UNIQUE => Typed::Completes(only),
        _ => Typed::Partial,
    }
}

/// The word a typed word stands for, as bko-holt reads it: the word
/// itself, or four letters or more that pick one.
pub fn complete(letters: &str) -> Option<&'static str> {
    match typed(letters) {
        Typed::Whole(w) | Typed::Completes(w) => Some(w),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_is_holts() {
        // D2: shared, never edited apart.
        let copy = include_str!("bip39-english.txt");
        let holt = concat!(env!("CARGO_MANIFEST_DIR"), "/../holt/src/bip39-english.txt");
        match std::fs::read_to_string(holt) {
            Ok(h) => assert!(h == copy, "the list isn't holt's: copy holt/src/bip39-english.txt over it"),
            Err(e) => eprintln!("{holt}: {e}: the copy isn't compared (it needs a repo-shaped tree)"),
        }
    }

    #[test]
    fn the_list_and_the_keys_length_are_bip39s() {
        let l = list();
        assert_eq!((l.len(), l[0], l[2047]), (2048, "abandon", "zoo"), "how many, first, last");
        for pair in l.windows(2) {
            assert!(pair[0] < pair[1], "{pair:?}: sorted, no duplicates");
        }
        for w in l {
            assert!(w.len() >= 3 && w.bytes().all(|b| b.is_ascii_lowercase()), "{w:?}: 3 or more of a-z");
        }
        assert_eq!(l.iter().map(|w| w.len()).max(), Some(WORD_MAX), "the longest word");
        assert_eq!(COUNT, 12, "128 bits and 4 of checksum, 11 bits a word");
    }

    #[test]
    fn every_word_can_be_typed_whole_or_by_its_first_four_letters() {
        for w in list() {
            assert_eq!(typed(w), Typed::Whole(w), "{w}");
            assert_eq!(complete(w), Some(*w), "{w}");
            let four = &w[..w.len().min(UNIQUE)];
            assert_eq!(complete(four), Some(*w), "{four}");
        }
    }

    #[test]
    fn what_the_letters_say() {
        for (letters, want) in [
            ("", Typed::Empty),
            ("ri", Typed::Partial),
            ("rib", Typed::Whole("rib")), // and the start of ribbon
            ("ribb", Typed::Completes("ribbon")),
            ("ribbo", Typed::Completes("ribbon")),
            ("ribbx", Typed::Unknown),
            ("ribbons", Typed::Unknown),
            ("act", Typed::Whole("act")), // and the start of action, actor, actress, actual
            ("rhy", Typed::Partial),      // rhythm alone, but three letters
            ("zx", Typed::Unknown),
            ("aaaa", Typed::Unknown), // before the first word
            ("zzzz", Typed::Unknown), // after the last
            ("ACT", Typed::Unknown),
            (" ", Typed::Unknown),
            ("act ", Typed::Unknown),
            ("\u{e9}tat", Typed::Unknown),
        ] {
            assert_eq!(typed(letters), want, "{letters:?}");
        }
        for no_word_yet in ["", "ri", "rhy", "quax"] {
            assert_eq!(complete(no_word_yet), None, "{no_word_yet:?}");
        }
    }

    #[test]
    fn words_starting_with() {
        for (prefix, want) in [
            ("", list()),
            ("x", &[]),
            ("z", &["zebra", "zero", "zone", "zoo"]),
            ("zoo", &["zoo"]),
            ("tha", &["thank", "that"]),
            ("act", &["act", "action", "actor", "actress", "actual"]),
        ] {
            assert_eq!(starting(prefix), want, "{prefix:?}");
        }
    }
}
