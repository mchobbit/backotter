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
    use super::*;
    use crate::term::out::Lines;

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

    #[test]
    fn typing_and_backspace() {
        let mut f = Field::text("", 5);
        for c in "héllo!".chars() {
            f.key(Key::Char(c));
        }
        assert_eq!(f.value_text(), "héllo", "the length limit");
        assert!(f.key(Key::Backspace));
        f.key(Key::Space);
        assert_eq!(f.value_text(), "héll ");
        assert!(!f.key(Key::Left), "no moving within the field (D9)");
        assert!(!f.key(Key::Char('\u{7}')));
        let (glyphs, attrs) = row(&f, true);
        assert!(glyphs.starts_with("    [héll  "), "{glyphs:?}");
        // The insertion point: one cell out of the reverse video.
        assert_eq!(&attrs[5..12], "DDDDDdD", "{attrs:?}");
    }

    #[test]
    fn a_long_value_scrolls_sideways() {
        let v: String = (0..100)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let f = Field::text(&v, 256);
        let (glyphs, _) = row(&f, true);
        let inside = &glyphs[5..5 + 66];
        assert!(inside.starts_with('<'));
        assert!(
            inside.trim_end().ends_with(&v[v.len() - 10..]),
            "the end shows: {inside:?}"
        );
        assert_eq!(&glyphs[71..72], "]");
    }

    #[test]
    fn the_password_box_shows_stars_and_keeps_bytes() {
        let mut f = Field::password();
        for c in "pä ss".chars() {
            f.key(if c == ' ' { Key::Space } else { Key::Char(c) });
        }
        assert_eq!(f.count(), 5);
        assert!(f.non_ascii());
        let (glyphs, _) = row(&f, false);
        assert!(glyphs.starts_with("    [*****      "), "{glyphs:?}");
        assert!(!glyphs.contains('p'));
        f.key(Key::Backspace);
        let s = f.take_secret();
        assert_eq!(s.expose(), "pä s".as_bytes());
        assert_eq!(f.count(), 0, "taken");
    }

    #[test]
    fn a_hostile_value_is_cleaned_when_shown() {
        let f = Field::text("a\u{202e}b中", 256);
        let (glyphs, _) = row(&f, false);
        assert!(glyphs.starts_with("    [a?b?"), "{glyphs:?}");
    }
}
