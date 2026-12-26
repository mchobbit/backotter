//! rustic-bko's standard error, filtered (docs/design/bko-backup.md,
//! "Secrets"): the port of testvm/realworld/backshot1/bs1-rustic's awk
//! filter.  A REST login's password reaches rustic-bko only in
//! `RUSTIC_REPOSITORY`; rustic-bko writes it as `***` in its own lines,
//! but some of its errors name the repository as it got it (a backend
//! that won't load, a URL that won't parse), so every line it writes on
//! standard error is filtered before a log or a message sees it: each
//! secret, percent-encoded and raw, becomes `***`.  Its standard output
//! (dump's bytes, JSON) is left alone, as bs1-rustic leaves it.
//!
//! The repository password is never read by bko-backup (state.rs):
//! rustic-bko reads it from its file and never writes it.  bko-holt's
//! scrubs (`password=`, recovery keys) run after, as a last net.

// As bko-holt's own --repo-file reads a login (holt/src/repofile.rs), and
// as bs1-rustic's `urlenc` encodes one.
pub use bko_holt::repofile::{percent_decode, percent_encode, url_password};

/// The secrets to take out of each line, longest form first.
#[derive(Default)]
pub struct Redactor {
    secrets: Vec<String>,
}

impl std::fmt::Debug for Redactor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Redactor({} secret form(s))", self.secrets.len())
    }
}

impl Drop for Redactor {
    fn drop(&mut self) {
        for s in &mut self.secrets {
            bko_holt::recovery::zeroize_string(s);
        }
    }
}

impl Redactor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Learns a REST login's password as the URL holds it (ENCODED, its
    /// percent-encoding as written): that text, its decoded bytes, and
    /// the decoded bytes encoded again as bs1-rustic's `urlenc` writes
    /// them (when either differs).  An empty one is no secret.
    pub fn learn_url_password(&mut self, encoded: &str) {
        self.learn(encoded);
        if let Some(raw) = percent_decode(encoded) {
            let again = percent_encode(raw.as_bytes());
            self.learn(&again);
            self.learn(&raw);
            let mut raw = raw;
            bko_holt::recovery::zeroize_string(&mut raw);
        }
    }

    /// Learns a password as it is (the repository's, for what hooks
    /// write: docs/design/bko-backup.md, "Hooks"), and percent-encoded.
    pub fn learn_password(&mut self, pw: &str) {
        self.learn(pw);
        let mut enc = percent_encode(pw.as_bytes());
        if enc != pw {
            self.learn(&enc);
        }
        bko_holt::recovery::zeroize_string(&mut enc);
    }

    fn learn(&mut self, s: &str) {
        if s.is_empty() || self.secrets.iter().any(|k| k == s) {
            return;
        }
        self.secrets.push(s.to_string());
        // Longest first: a form that holds another goes whole.
        self.secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    }

    /// Whether it knows any secret.
    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }

    /// LINE with every secret written as `***`, then bko-holt's scrubs.
    pub fn line(&self, line: &str) -> String {
        let mut out = line.to_string();
        for s in &self.secrets {
            if out.contains(s.as_str()) {
                out = out.replace(s.as_str(), "***");
            }
        }
        let out = bko_holt::redact::scrub_passwords(&out).into_owned();
        bko_holt::redact::scrub_recovery_keys(&out).into_owned()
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
