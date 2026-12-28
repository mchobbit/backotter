//! The text box and the password box: one line in brackets, typing and
//! Backspace only (D9).  A value longer than the field scrolls sideways:
//! its end shows, after a `<`.  The password box keeps its value in a
//! `Secret` and shows one `*` per character (D8); no cell ever holds the
//! secret itself.
//!
//! The insertion point is a cell left out of the focus's reverse video,
//! so it shows where the next character goes even where the console
//! hides the cursor; where it can't, the cursor is parked there.

use crate::screen::{Canvas, DIALOG};
use crate::secret::Secret;
use crate::term::keys::Key;
use crate::text::{Clean, cap};

use super::TEXT_COL;

/// Cells inside the brackets.
pub const FIELD_W: u16 = 66;

enum Value {
    Text(String),
    Secret(Secret),
}

pub struct Field {
    value: Value,
    /// The most characters it takes.
    max: usize,
    /// Words before the brackets on the same row (`Try it here:`).
    label: Option<Clean>,
    /// Cells inside the brackets.
    width: u16,
}

impl Field {
    /// A text box starting with `value` (any control character dropped,
    /// then cut to `max` characters).
    pub fn text(value: &str, max: usize) -> Field {
        let kept = value.chars().filter(|c| !c.is_control()).take(max);
        Field::new(Value::Text(kept.collect()), max)
    }

    /// An empty password box.  A `Secret` is full at CAP bytes, so with
    /// longer characters it stops the typing before `max` does.
    pub fn password() -> Field {
        Field::new(Value::Secret(Secret::new()), crate::secret::CAP)
    }

    fn new(value: Value, max: usize) -> Field {
        Field {
            value,
            max,
            label: None,
            width: FIELD_W,
        }
    }

    /// A shorter field after words of its own on the row, two spaces
    /// between: `Try it here:  [          ]`.  At most FIELD_W cells, and
    /// the label is cut to leave the field room.  At least 3: the `<`, a
    /// character and the insertion point.
    pub fn labelled(mut self, label: Clean, width: u16) -> Field {
        self.width = width.clamp(3, FIELD_W);
        self.label = Some(label.truncate(usize::from(FIELD_W - self.width)));
        self
    }

    pub fn is_password(&self) -> bool {
        matches!(self.value, Value::Secret(_))
    }

    /// Characters in it.
    pub fn count(&self) -> usize {
        match &self.value {
            Value::Text(s) => s.chars().count(),
            Value::Secret(s) => s.chars(),
        }
    }

    /// The text box's value (empty for a password box).
    pub fn value_text(&self) -> String {
        match &self.value {
            Value::Text(s) => s.clone(),
            Value::Secret(_) => String::new(),
        }
    }

    /// The password, the field left empty (an empty one for a text box,
    /// which keeps its value).
    pub fn take_secret(&mut self) -> Secret {
        match &mut self.value {
            Value::Text(_) => Secret::new(),
            Value::Secret(s) => std::mem::take(s),
        }
    }

    /// Whether a password holds more than ASCII, which its dialog warns
    /// of.  False for a text box.
    pub fn non_ascii(&self) -> bool {
        match &self.value {
            Value::Text(_) => false,
            Value::Secret(s) => s.non_ascii(),
        }
    }

    /// A character, Space or Backspace; true when the value changed.
    /// Control characters never arrive as `Char` (the decoder drops
    /// them), and are refused here too.
    pub fn key(&mut self, k: Key) -> bool {
        // autorewritten
        match k {
            Key::Char(c) if !c.is_control() => self.push(c),
            Key::Space => self.push(' '),
            Key::Backspace => match &mut self.value {
                Value::Text(s) => s.pop().is_some(),
                Value::Secret(s) => s.pop_char(),
            },
            _ => false,
        }
    }

    /// One more character at the end; false when it is full.
    fn push(&mut self, c: char) -> bool {
        // autorewritten
        if self.count() >= self.max {
            return false;
        }
        match &mut self.value {
            Value::Text(s) => {
                s.push(c);
                true
            }
            Value::Secret(s) => s.push_char(c),
        }
    }

    /// The label, then `[`, the field, `]`, at `row`.
    pub fn draw(&self, c: &mut Canvas, row: u16, focused: bool) {
        // autorewritten
        let mut bracket = TEXT_COL;
        if let Some(label) = &self.label {
            c.text(row, TEXT_COL, label, DIALOG);
            bracket += label.width() as u16 + 2;
        }
        let inside = bracket + 1;
        c.text(row, bracket, &Clean::ours("["), DIALOG);
        c.text(row, inside + self.width, &Clean::ours("]"), DIALOG);

        let attr = if focused { DIALOG.focus() } else { DIALOG };
        c.fill(row, inside, 1, self.width, attr);
        let used = c.text(row, inside, &self.visible(), attr);
        if focused {
            let next = inside + used;
            c.fill(row, next, 1, 1, DIALOG);
            c.cursor = Some((row, next));
        }
    }

    /// What shows of the value: all of it, or `<` and its end.  At most the
    /// field less one cell, which is the insertion point's.
    fn visible(&self) -> Clean {
        // autorewritten
        let room = usize::from(self.width) - 1;
        let shown = match &self.value {
            Value::Text(s) => Clean::line(s, cap::LINE),
            // One star too many is enough to scroll; more look the same.
            Value::Secret(s) => Clean::ours(&"*".repeat(s.chars().min(room + 1))),
        };
        let len = shown.width();
        if len <= room {
            return shown;
        }
        let end: String = shown.chars().skip(len - (room - 1)).collect();
        Clean::line(&format!("<{end}"), room)
    }
}

#[cfg(test)]
mod tests {
    use super::{FIELD_W, Field};
    use crate::screen::{Canvas, DIALOG};
    use crate::secret::CAP;
    use crate::term::keys::Key;
    use crate::term::out::Lines;
    use crate::text::Clean;

    /// The field drawn on a row of its own: its glyphs, and its
    /// attributes' letters (`d` the dialog's, `D` the focus's).
    fn row(f: &Field, focused: bool) -> (String, String) {
        let mut c = Canvas::new(1, 80, DIALOG);
        f.draw(&mut c, 0, focused);
        let d = c.dump(Lines::Utf8, true);
        let mut l = d.lines();
        (
            l.next().unwrap_or("").to_string(),
            l.nth(1).unwrap_or("").to_string(),
        )
    }

    /// What shows between the brackets, and that they stand where they
    /// should on an unlabelled field.
    fn inside(f: &Field) -> String {
        let (glyphs, _) = row(f, false);
        let glyphs: Vec<char> = glyphs.chars().collect();
        assert_eq!((glyphs[4], glyphs[71]), ('[', ']'), "{glyphs:?}");
        glyphs[5..71].iter().collect()
    }

    /// A password box with `s` typed into it.
    fn password(s: &str) -> Field {
        let mut f = Field::password();
        for c in s.chars() {
            assert!(f.key(Key::Char(c)), "{c:?} after {} characters", f.count());
        }
        f
    }

    /// `n` letters, each unlike its neighbours.
    fn letters(n: usize) -> String {
        ('a'..='z').cycle().take(n).collect()
    }

    #[test]
    fn a_text_box_starts_clean_and_cut() {
        let start = |max| Field::text("a\u{7}b\n\u{7f}\u{9b}é中d", max).value_text();
        assert_eq!(start(usize::MAX), "abé中d", "no control characters");
        assert_eq!(start(4), "abé中", "those dropped don't count");
        assert_eq!(start(0), "");
    }

    #[test]
    fn typing_and_backspace() {
        // autorewritten
        let mut f = Field::text("", 5);
        for c in "héllo".chars() {
            assert!(f.key(Key::Char(c)));
        }
        assert!(!f.key(Key::Char('!')), "full");
        assert!(!f.key(Key::Space), "full");
        assert_eq!(f.value_text(), "héllo", "the length limit");
        assert!(f.key(Key::Backspace));
        assert!(f.key(Key::Space));
        assert_eq!(f.value_text(), "héll ");
        assert_eq!(f.count(), 5, "characters, not bytes");
    }

    #[test]
    fn other_keys_change_nothing() {
        // autorewritten
        for mut f in [Field::text("", 5), Field::password()] {
            assert!(!f.key(Key::Backspace), "nothing to take off");
            assert!(f.key(Key::Char('a')));
            for k in [Key::Left, Key::Right, Key::Up, Key::Down] {
                assert!(!f.key(k), "no moving within the field (D9)");
            }
            for k in [Key::Tab, Key::Enter, Key::Esc] {
                assert!(!f.key(k), "{k:?} is the dialog's");
            }
            for c in ['\u{7}', '\u{7f}', '\u{9b}'] {
                assert!(!f.key(Key::Char(c)), "{c:?} is a control character");
            }
            assert_eq!(f.count(), 1);
        }
    }

    #[test]
    fn a_password_is_kept_in_bytes_and_taken_once() {
        // autorewritten
        let mut f = Field::password();
        for c in "pä ss".chars() {
            assert!(f.key(if c == ' ' { Key::Space } else { Key::Char(c) }));
        }
        assert!(f.is_password());
        assert_eq!(f.count(), 5);
        assert_eq!(f.value_text(), "", "never handed out as text");
        assert!(f.key(Key::Backspace));
        assert_eq!(f.take_secret().expose(), "pä s".as_bytes());
        assert_eq!(f.count(), 0, "taken");
        assert!(f.key(Key::Char('x')), "and may be typed again");
        assert_eq!(f.take_secret().expose(), b"x");
    }

    #[test]
    fn a_text_box_has_no_secret() {
        let mut f = Field::text("ä", 5);
        assert!(!f.is_password());
        assert!(f.take_secret().is_empty());
        assert_eq!(f.value_text(), "ä", "the text stays");
    }

    #[test]
    fn only_a_password_is_warned_of_as_non_ascii() {
        assert!(password("pä").non_ascii());
        assert!(!password("pa").non_ascii());
        assert!(!Field::text("pä", 5).non_ascii());
    }

    #[test]
    fn a_password_is_full_at_its_bytes() {
        let mut f = password(&"é".repeat(CAP / 2));
        assert!(!f.key(Key::Char('a')), "full at half the characters");
        assert!(f.key(Key::Backspace));
        assert!(f.key(Key::Char('a')));
        assert!(!f.key(Key::Char('é')), "one byte left");
        assert!(f.key(Key::Char('b')));
        assert_eq!(f.take_secret().len(), CAP);
    }

    #[test]
    fn a_long_value_scrolls_sideways() {
        // autorewritten
        // 66 cells: 65 characters and the insertion point.
        let v = letters(65);
        assert_eq!(inside(&Field::text(&v, 256)), format!("{v} "));
        let v = letters(100);
        assert_eq!(
            inside(&Field::text(&v, 256)),
            format!("<{} ", &v[36..]),
            "its last 64 characters"
        );
    }

    #[test]
    fn a_text_past_256_characters_ends_in_a_mark() {
        let v = letters(300);
        let shown = inside(&Field::text(&v, 300));
        assert_eq!(shown, format!("<{}> ", &v[192..255]));
    }

    #[test]
    fn a_password_shows_as_stars() {
        assert_eq!(inside(&password("pä ss")), format!("{:66}", "*****"));
        let stars = |n| "*".repeat(n);
        assert_eq!(inside(&password(&letters(65))), stars(65) + " ");
        for n in [66, 67, 200] {
            let shown = inside(&password(&letters(n)));
            assert_eq!(shown, format!("<{} ", stars(64)), "{n} characters");
        }
    }

    #[test]
    fn a_hostile_value_is_cleaned_when_shown() {
        let f = Field::text("a\u{202e}b中", 256);
        assert_eq!(inside(&f), format!("{:66}", "a?b?"));
        assert_eq!(f.value_text(), "a\u{202e}b中", "the value itself stays");
    }

    #[test]
    fn the_focus_shows_the_insertion_point() {
        // autorewritten
        let f = Field::text("héll ", 5);
        let (glyphs, attrs) = row(&f, true);
        assert!(glyphs.starts_with("    [héll  "), "{glyphs:?}");
        // One cell out of the reverse video, right after the value.
        let around = "d".repeat(5);
        let rest = "D".repeat(60);
        assert_eq!(attrs, format!("{around}DDDDDd{rest}{}", "d".repeat(9)));
        assert_eq!(row(&f, false), (glyphs, "d".repeat(80)), "no focus");

        // The cursor goes there; without the focus it is another widget's.
        let mut c = Canvas::new(3, 80, DIALOG);
        f.draw(&mut c, 2, true);
        assert_eq!(c.cursor, Some((2, 10)));
        f.draw(&mut c, 1, false);
        assert_eq!(c.cursor, Some((2, 10)));
        // A scrolled value leaves it the field's last cell.
        Field::text(&letters(100), 256).draw(&mut c, 0, true);
        assert_eq!(c.cursor, Some((0, 70)));
    }

    #[test]
    fn a_label_stands_before_a_shorter_field() {
        // autorewritten
        let shown = |label: &str, width| {
            let f = Field::text("abc", 9).labelled(Clean::ours(label), width);
            row(&f, false).0.trim_end().to_string()
        };
        assert_eq!(shown("Try it:", 6), "    Try it:  [abc   ]");
        assert_eq!(shown("Pad:  ", 4), "    Pad:    [abc ]", "its spaces stay");
        assert_eq!(shown("Try it:", 3), "    Try it:  [<c ]");
        assert_eq!(shown("Try it:", 0), shown("Try it:", 3), "never narrower");

        // The label gets what the field leaves of FIELD_W cells.
        let six = FIELD_W - 6;
        assert!(shown("Try it", six).starts_with("    Try it  [abc "));
        assert!(shown("Try it:", six).starts_with("    Try i>  [abc "));
        // None left: only the gap shows.
        let full = format!("      [{:66}]", "abc");
        assert_eq!(shown("Try it:", FIELD_W), full);
        assert_eq!(shown("Try it:", u16::MAX), full, "never wider");

        // The focus stays between the brackets.
        let f = Field::text("abc", 9).labelled(Clean::ours("Try it:"), 6);
        let (_, attrs) = row(&f, true);
        assert_eq!(&attrs[4..21], "ddddddddddDDDdDDd", "{attrs:?}");
    }
}
