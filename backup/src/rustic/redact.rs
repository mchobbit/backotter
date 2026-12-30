//! Takes the secrets out of what rustic-bko and the hooks write, before a
//! log or a message sees it (docs/design/bko-backup.md, "Secrets" and
//! "Hooks"): each one, percent-encoded or raw, becomes `***`.
//!
//! For rustic-bko's standard error, this is the port of
//! testvm/realworld/backshot1/bs1-rustic's awk filter.  A REST login's
//! password reaches rustic-bko only in `RUSTIC_REPOSITORY`.  rustic-bko
//! writes it as `***` in its own lines, but some of its errors name the
//! repository as it got it (a backend that won't load, a URL that won't
//! parse).  Its standard output (dump's bytes, JSON) is left alone, as
//! bs1-rustic leaves it.
//!
//! The repository password isn't looked for there: rustic-bko reads it from
//! its file and never writes it.  A hook may write it, so the hooks' filter
//! learns it.
//!
//! bko-holt's scrubs (`password=`, recovery keys) run after, as a last net.

// As bko-holt's own --repo-file reads a login (holt/src/repofile.rs), and
// as bs1-rustic's `urlenc` encodes one.
pub use bko_holt::repofile::{percent_decode, percent_encode, url_password};

use bko_holt::recovery::zeroize_string;
use bko_holt::redact::{scrub_passwords, scrub_recovery_keys};
use std::borrow::Cow;

/// The secrets to take out of each line, wiped from memory when dropped.
#[derive(Default)]
pub struct Redactor {
    /// Every form a secret may be written in, none empty and none twice.
    /// Longest first, so that one that holds another goes whole; those of
    /// one length in the order learned.
    secrets: Vec<String>,
}

/// How many forms it holds, never one of them.
impl std::fmt::Debug for Redactor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Redactor({} secret form(s))", self.secrets.len())
    }
}

impl Drop for Redactor {
    fn drop(&mut self) {
        self.secrets.iter_mut().for_each(zeroize_string);
    }
}

impl Redactor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether it knows no secret.
    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }

    /// Learns a REST login's password from ENCODED, as the URL holds it: that
    /// text, the password decoded, and that encoded again as bs1-rustic's
    /// `urlenc` writes it (the URL may have lower-case hex, or encode a
    /// character that needs none).  One that can't be decoded is learned only
    /// as it is.
    pub fn learn_url_password(&mut self, encoded: &str) {
        self.learn(encoded.to_string());
        if let Some(raw) = percent_decode(encoded) {
            self.learn(percent_encode(raw.as_bytes()));
            self.learn(raw);
        }
    }

    /// Learns a password as it is (the repository's, for what hooks write:
    /// docs/design/bko-backup.md, "Hooks"), and percent-encoded.
    pub fn learn_password(&mut self, pw: &str) {
        self.learn(pw.to_string());
        self.learn(percent_encode(pw.as_bytes()));
    }

    /// Takes FORM itself, not a copy: it is kept, to be wiped at the drop, or
    /// wiped here.  An empty one is no secret.
    fn learn(&mut self, mut form: String) {
        if form.is_empty() || self.secrets.contains(&form) {
            zeroize_string(&mut form);
        } else {
            let at = self.secrets.partition_point(|f| f.len() >= form.len());
            self.secrets.insert(at, form);
        }
    }

    /// LINE with every secret written as `***`, then bko-holt's scrubs.
    pub fn line(&self, line: &str) -> String {
        let mut text = Cow::Borrowed(line);
        for form in &self.secrets {
            // Most lines hold none, and replace() would copy them all the same.
            if text.contains(form) {
                text = Cow::Owned(text.replace(form, "***"));
            }
        }
        scrub_recovery_keys(&scrub_passwords(&text)).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recovery key's shape (Ubuntu Core's), which bko-holt's scrub knows.
    const KEY: &str = "11111-22222-33333-44444-55555-66666-77777-88888";

    /// Knows the login's password that a URL holds as ENCODED.
    fn login(encoded: &str) -> Redactor {
        let mut r = Redactor::new();
        r.learn_url_password(encoded);
        r
    }

    /// Knows PASSWORDS, learned in this order.
    fn knowing(passwords: &[&str]) -> Redactor {
        let mut r = Redactor::new();
        for password in passwords {
            r.learn_password(password);
        }
        r
    }

    /// How many forms R holds, as its Debug says.
    fn count(r: &Redactor) -> usize {
        let text = format!("{r:?}");
        let n = text.strip_prefix("Redactor(").unwrap();
        n.strip_suffix(" secret form(s))").unwrap().parse().unwrap()
    }

    #[test]
    fn forms_of_a_login_password() {
        // autorewritten
        for (encoded, forms, line, filtered) in [
            ("hush", 1, "<hush>hushhus HUSH", "<***>***hus HUSH"),
            // Lower-case hex and an encoded letter: encoded again it differs.
            (
                "p%40ss%2fw%6Frd",
                3,
                "p%40ss%2fw%6Frd p%40ss%2Fword p@ss/word p%40ss%2fword",
                "*** *** *** p%40ss%2fword",
            ),
            // The URL's own text goes before the same encoded again.
            ("%2f%2F", 3, "%2f%2F%2F", "***%2F"),
            // The encoded one holds the raw one.
            ("%25", 2, "%25 %", "*** ***"),
            ("p%40ss", 2, "p%40ss p@ss p%2540ss", "*** *** p%2540ss"),
            // A character that should have been encoded.
            ("a:b", 2, "a:b a%3Ab a%3ab", "*** *** a%3ab"),
            ("é%c3%A9", 3, "é%c3%A9 %C3%A9%C3%A9 éé", "*** *** ***"),
            // A `+` is no blank, and blanks at the ends are part of it.
            (" a+b ", 2, "< a+b > <a+b> < a b >", "<***> <a+b> < a b >"),
            // Decoded once only.
            ("%2541", 2, "%2541 %41 A", "*** *** A"),
            // These can't be decoded: only as they are.
            ("hush%ff", 1, "hush%ff hush%FF hush", "*** hush%FF hush"),
            ("hush%4", 1, "hush%4 hush%254 hush", "*** hush%254 hush"),
            ("", 0, "a line", "a line"),
        ] {
            let r = login(encoded);
            assert_eq!(count(&r), forms, "{encoded:?}");
            assert_eq!(r.is_empty(), forms == 0, "{encoded:?}");
            assert_eq!(r.line(line), filtered, "{encoded:?}");
        }
    }

    #[test]
    fn forms_of_a_password() {
        // autorewritten
        for (password, forms, line, filtered) in [
            ("hush", 1, "hush", "***"),
            // It is no URL's: never decoded.
            (
                "old%20 horse",
                2,
                "old%20 horse old%2520%20horse old%2520+horse old  horse",
                "*** *** old%2520+horse old  horse",
            ),
            // Text, not a pattern.
            (".*[a]$\\", 2, "x.*[a]$\\y xaa$\\y", "x***y xaa$\\y"),
            ("\u{1f9a6}\n\0", 2, "\u{1f9a6}\n\0\n\0", "***\n\0"),
            ("\u{1f9a6}\0", 2, "%F0%9F%A6%A6%00%00", "***%00"),
            (" ", 2, "a b%20c", "a***b***c"),
            ("", 0, "a line", "a line"),
        ] {
            let r = knowing(&[password]);
            assert_eq!(count(&r), forms, "{password:?}");
            assert_eq!(r.is_empty(), forms == 0, "{password:?}");
            assert_eq!(r.line(line), filtered, "{password:?}");
        }
    }

    #[test]
    fn no_form_is_held_twice() {
        let mut r = knowing(&["p@ss", "hush", "p@ss", "", "hush"]);
        for (encoded, forms) in [("", 3), ("p%40ss", 3), ("hush", 3), ("%70%40ss", 4)] {
            r.learn_url_password(encoded);
            assert_eq!(count(&r), forms, "with {encoded:?}");
        }
        assert_eq!(r.line("%70%40ss p%40ss p@ss hush"), "*** *** *** ***");
    }

    /// Where two overlap, only the one taken first goes.
    #[test]
    fn longest_first_then_as_learned() {
        // autorewritten
        for (passwords, line, filtered) in [
            (&["hush", "hushhush"][..], "hushhush hush", "*** ***"),
            (&["hushhush", "hush"], "hushhush hush", "*** ***"),
            (&["abc", "cdefg", "gh12"], "abcdefgh12", "ab***h12"),
            (&["gh12", "cdefg", "abc"], "abcdefgh12", "ab***h12"),
            // Longest in bytes: five with four characters, six with three.
            (&["abcé", "ééé"], "abcééé", "abc***"),
            // Of one length, the one learned first.
            (&["abc", "cde", "efg"], "abcde cdefg", "***de ***fg"),
            (&["efg", "cde", "abc"], "abcde cdefg", "ab*** cd***"),
            // A longer one learned between them changes nothing.
            (&["bc", "long", "ab", "cd"], "abcd", "a***d"),
        ] {
            assert_eq!(knowing(passwords).line(line), filtered, "{passwords:?}");
        }
    }

    /// Each form is looked for in what those before it left.
    #[test]
    fn stars_are_text_too() {
        // autorewritten
        for (passwords, line, filtered) in [
            (&["*"][..], "%2A *", "********* ***"),
            (&["*", "*"], "a*b", "a***b"),
            (&["**"], "%2A%2A **", "**** ***"),
            (&["**", "hush"], "hush", "****"),
            (&["hush", "*"], "hush", "*********"),
            (&["hush", "*!"], "hush!", "*****"),
        ] {
            assert_eq!(knowing(passwords).line(line), filtered, "{passwords:?}");
        }
    }

    #[test]
    fn other_text_stays() {
        let odd = " \ta\u{301}\u{1f9a6}\0\u{fffd} *** % %4 %zz \\\"' \r\n\n ";
        for line in ["", " ", "nothing secret", "HUSH hus ush", odd] {
            assert_eq!(Redactor::default().line(line), line);
            assert_eq!(knowing(&["hush", "p@ss"]).line(line), line);
        }
    }

    #[test]
    fn holt_scrubs_come_last() {
        // autorewritten
        let none = Redactor::new();
        let some = knowing(&["p@ss", "password", "22222"]);
        for (r, line, filtered) in [
            (&none, "x password=hunter2 x", "x password=<password> x"),
            (&none, "http://u:hunter2@nas/r", "http://u:REDACTED@nas/r"),
            (&none, "x KEY.", "x <recovery-key>."),
            // The passwords' first: a `<recovery-key>` after the quote would
            // end the password there.
            (&none, "password=x'KEY", "password=<password>"),
            (
                &some,
                "rest:http://u:p%40ss@nas/r: p@ss",
                "rest:http://u:REDACTED@nas/r: ***",
            ),
            // The secrets go before either scrub sees the line.
            (&some, "password=hunter2", "***=hunter2"),
            (&some, "KEY", &KEY.replace("22222", "***")),
        ] {
            assert_eq!(r.line(&line.replace("KEY", KEY)), filtered, "{line}");
        }
    }

    #[test]
    fn debug_never_shows_a_secret() {
        let r = login("p%40ss");
        for text in [format!("{r:?}"), format!("{r:#?}"), format!("{r:>40.3?}")] {
            assert_eq!(text, "Redactor(2 secret form(s))");
        }
    }

    /// Looks at the memory the secret was in.  Another thread may have it by
    /// then, but never writes this secret there.
    #[cfg(target_os = "linux")]
    #[test]
    fn wiped_when_dropped() {
        // autorewritten
        use std::os::unix::fs::FileExt;
        let Ok(memory) = std::fs::File::open("/proc/self/mem") else {
            return; // Not every sandbox lets a process read it.
        };
        let r = knowing(&[&"wipe/me".repeat(50), &"wipe/me".repeat(40)]);
        // The buffers are made first: a later one could get a secret's memory.
        let mut places: Vec<_> = r
            .secrets
            .iter()
            .map(|s| (s.as_ptr().addr() as u64, vec![0; s.len()]))
            .collect();
        let mut left = || {
            places
                .iter_mut()
                .filter_map(|(at, now)| memory.read_exact_at(now, *at).is_ok().then_some(now))
                .filter(|now| now.windows(4).any(|w| w == b"wipe"))
                .count()
        };
        assert_eq!(left(), 4);
        drop(r);
        assert_eq!(left(), 0);
    }

    /// What bko-holt's own tests of `url_password` (repofile.rs) lack.
    #[test]
    fn a_folder_has_no_password() {
        assert_eq!(url_password("/mnt/x/repo"), None);
    }
}
