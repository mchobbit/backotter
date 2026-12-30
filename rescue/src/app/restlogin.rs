//! A rest-server that wants a login (docs/design/bko-backup.md, "Secrets",
//! build step BB12; rescue-screens.md, "A server that wants a login").
//!
//! The address on the stick, or typed, holds the login's user name only
//! (`rest:https://USER@HOST/PATH`).  The password is typed on a screen of
//! its own and put, percent-encoded, into a copy of the address in one 0600
//! file of the session (`FILE`), which is wiped with its other secrets.
//! bko-holt is given that file's path (`--repo-file`), rustic-bko the
//! address in its own environment as it starts (`Address::vars`): the
//! password is never in an argument, a log or on the stick, and is taken out
//! of what rustic-bko says (`Address::scrub`).

use std::path::Path;

use crate::secret::{wipe, Secret};

/// The session's file with the address, password and all.
pub const FILE: &str = "repo-url";

/// The most bko-holt reads of `FILE` (holt/src/repofile.rs).
const MAX: usize = 4096;

/// The login a rest-server's address names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    /// As the address has it, `%XX` and all.
    pub user: String,
    pub host: String,
}

/// URL's login, when it is a rest-server's address with a user name in it.
pub fn login(url: &str) -> Option<Login> {
    let place = super::repo::place(url)?;
    let (_, address) = place.url.strip_prefix("rest:")?.split_once("://")?;
    // Only up to the '/': without a login, PATH may hold an '@'.
    let (server, _) = address.split_once('/')?;
    let (user, _) = server.split_once('@')?;
    (!user.is_empty()).then(|| Login { user: user.to_string(), host: place.host.unwrap_or_default() })
}

/// BYTES percent-encoded for a URL's login: all but RFC 3986's unreserved
/// characters.
fn encode(bytes: &[u8]) -> Vec<u8> {
    // autorewritten
    let digit = |value: u8| b"0123456789ABCDEF"[usize::from(value)];
    // Room for the longest result: growing would leave a copy behind.
    let mut out = Vec::with_capacity(bytes.len() * 3);
    for &b in bytes {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b),
            _ => out.extend([b'%', digit(b >> 4), digit(b & 15)]),
        }
    }
    out
}

/// BYTES with each `%XX` as the byte it stands for; a '%' without two hex
/// digits after it is left as it is.
fn decode(bytes: &[u8]) -> Vec<u8> {
    // autorewritten
    let value = |digit: u8| char::from(digit).to_digit(16).map(|v| v as u8);
    // Never longer than BYTES, so it doesn't grow either.
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        let (byte, after) = match rest {
            [b'%', h, l, after @ ..] if let (Some(high), Some(low)) = (value(*h), value(*l)) => (high << 4 | low, after),
            [byte, after @ ..] => (*byte, after),
            [] => return out,
        };
        out.push(byte);
        rest = after;
    }
}

/// An address with its login's password, wiped when dropped.  It can't be
/// printed.
pub struct Address(Vec<u8>);

impl Drop for Address {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

impl Address {
    /// URL (a login's: `login`) with the password PW; None when URL names
    /// no login, or the whole is longer than bko-holt reads.
    pub fn new(url: &str, pw: &Secret) -> Option<Address> {
        login(url)?;
        let at = url.trim();
        let (head, tail) = at.split_at(at.find("://")? + 3);
        let (user, rest) = tail.split_at(tail.split('/').next()?.rfind('@')?);
        let mut enc = encode(pw.expose());
        let mut v = Vec::with_capacity(at.len() + 1 + enc.len());
        for p in [head.as_bytes(), user.as_bytes(), b":", enc.as_slice(), rest.as_bytes()] {
            v.extend_from_slice(p);
        }
        wipe(&mut enc);
        let a = Address(v);
        (a.0.len() < MAX).then_some(a)
    }

    /// The address in the session's file PATH.
    pub fn read(path: &Path) -> std::io::Result<Address> {
        use std::io::Read as _;
        // Its room taken once: no copy of a shorter buffer left behind.
        let mut a = Address(Vec::with_capacity(MAX + 1));
        std::fs::File::open(path)?.take(MAX as u64).read_to_end(&mut a.0)?;
        if std::str::from_utf8(&a.0).is_err() {
            return Err(std::io::Error::other("not an address"));
        }
        Ok(a)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The variable rustic-bko reads its repository from, and its value.
    pub fn vars(&self) -> (&'static str, &str) {
        ("RUSTIC_REPOSITORY", std::str::from_utf8(&self.0).unwrap_or_default().trim_end())
    }

    /// TEXT with the login's password, in each form it may have there, as
    /// `REDACTED`.
    pub fn scrub(&self, text: &[u8]) -> Vec<u8> {
        let url = self.vars().1;
        let password = url
            .split_once("://")
            .and_then(|(_, r)| r.split('/').next())
            .and_then(|a| a.rsplit_once('@'))
            .and_then(|(u, _)| u.split_once(':'))
            .map(|(_, p)| p.as_bytes())
            .unwrap_or_default();
        let raw = decode(password);
        let mut forms = [password.to_vec(), encode(&raw), raw];
        // The longest first, so that one that holds another goes whole.
        forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
        let mut out = text.to_vec();
        for f in forms.iter().filter(|f| !f.is_empty()) {
            let mut next = Vec::with_capacity(out.len());
            let mut i = 0;
            while i < out.len() {
                if out[i..].starts_with(f) {
                    next.extend_from_slice(b"REDACTED");
                    i += f.len();
                } else {
                    next.push(out[i]);
                    i += 1;
                }
            }
            wipe(&mut out);
            out = next;
        }
        forms.iter_mut().for_each(|f| wipe(f));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_is_a_rest_addresss_user_name() {
        let l = |u: &str| login(u).map(|l| (l.user, l.host));
        assert_eq!(l("rest:https://m@nas.local:8000/lovelace"), Some(("m".into(), "nas.local".into())));
        assert_eq!(l(" rest:http://m%40x@[fd00::5]/a/b "), Some(("m%40x".into(), "fd00::5".into())));
        for none in ["rest:http://nas:8000/x", "rest:http://@nas/x", "rest:http://nas/x@y", "sftp://m@nas/x", "/srv/m@x", "rest:https://m:pw@nas/x"] {
            assert_eq!(l(none), None, "{none}");
        }
    }

    #[test]
    fn the_password_goes_in_encoded_and_comes_out_of_what_is_said() {
        let pw = "p@s/s: 100%\u{e9}";
        let a = Address::new("rest:https://m@nas.local:8000/lovelace", &Secret::from_bytes(pw.as_bytes())).unwrap();
        let url = "rest:https://m:p%40s%2Fs%3A%20100%25%C3%A9@nas.local:8000/lovelace";
        assert_eq!(a.bytes(), url.as_bytes());
        assert_eq!(a.vars(), ("RUSTIC_REPOSITORY", url));
        let said = a.scrub(format!("error at {url}: login {pw} refused").as_bytes());
        assert_eq!(String::from_utf8(said).unwrap(), "error at rest:https://m:REDACTED@nas.local:8000/lovelace: login REDACTED refused");
        assert!(Address::new("rest:https://nas.local/lovelace", &Secret::from_bytes(b"x")).is_none(), "no login");
        // More than bko-holt would read (Secret holds 1 KiB, each byte 3).
        let long = format!("rest:https://m@nas.local/{}", "a".repeat(1100));
        assert!(Address::new(&long, &Secret::from_bytes(&[b'/'; 1024])).is_none());
    }
}
