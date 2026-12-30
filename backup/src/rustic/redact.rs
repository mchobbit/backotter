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

    #[test]
    fn encoded_as_bs1_rustic() {
        assert_eq!(percent_encode(b"a-Z_0.9~"), "a-Z_0.9~");
        assert_eq!(percent_encode(b"p@ss w/rd:%"), "p%40ss%20w%2Frd%3A%25");
        assert_eq!(percent_encode("é".as_bytes()), "%C3%A9");
        assert_eq!(percent_decode("p%40ss%2fx").as_deref(), Some("p@ss/x"));
        assert_eq!(percent_decode("%C3%A9").as_deref(), Some("é"));
        assert_eq!(percent_decode("bad%4"), None);
        assert_eq!(percent_decode("bad%zz"), None);
        assert_eq!(percent_decode("%ff"), None);
    }

    #[test]
    fn url_passwords() {
        assert_eq!(
            url_password("rest:https://bko:p%40ss@nas:8000/m/r"),
            Some("p%40ss")
        );
        assert_eq!(url_password("rest:https://bko@nas:8000/m/r"), None);
        assert_eq!(url_password("rest:https://nas/a:b@c"), None);
        assert_eq!(url_password("rest:http://u:@nas/r"), None);
        assert_eq!(url_password("/mnt/x/repo"), None);
        // The last @ ends the userinfo, as in config.rs.
        assert_eq!(url_password("rest:http://u:a@b@nas/r"), Some("a@b"));
    }

    #[test]
    fn every_form_goes() {
        let mut r = Redactor::new();
        assert!(r.is_empty());
        // As the URL holds it: lower-case hex, an encoded unreserved byte.
        r.learn_url_password("p%40ss%2fw%6Frd");
        for line in [
            "error: rest:http://bko:p%40ss%2fw%6Frd@nas/r won't parse",
            "error: rest:http://bko:p%40ss%2Fword@nas/r",
            "the password p@ss/word, raw",
        ] {
            let out = r.line(line);
            assert!(!out.contains("p@ss/word"), "{out}");
            assert!(!out.contains("p%40ss"), "{out}");
            // `***`, or REDACTED where bko-holt's scrub then takes a
            // URL's password (`USER:***@` included).
            assert!(out.contains("***") || out.contains(":REDACTED@"), "{out}");
        }
        assert_eq!(r.line("nothing secret"), "nothing secret");
        assert!(format!("{r:?}").contains("secret form"));
        assert!(!format!("{r:?}").contains("p%40"));
    }

    #[test]
    fn holt_scrubs_too() {
        let r = Redactor::new();
        let out = r.line("mount -o password=hunter2,uid=0");
        assert!(!out.contains("hunter2"), "{out}");
    }
}
